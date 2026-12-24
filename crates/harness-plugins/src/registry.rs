//! Reading plugin packages (folder or .zip) and the on-disk layout:
//!
//! ```text
//! <root>/plugins/<id>/plugin.json, main.js, ...   installed code
//! <root>/plugins/state.json                         disabled and removed ids
//! <root>/plugin-data/<id>/config.json, audit.jsonl  settings and history
//! ```

use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_FILES: usize = 200;
const MAX_TOTAL: u64 = 5 * 1024 * 1024;

/// Files of a package keyed by relative path with `/` separators.
pub type Files = BTreeMap<String, Vec<u8>>;

#[derive(Default, Deserialize, Serialize)]
pub struct State {
    #[serde(default)]
    pub disabled: Vec<String>,
    /// Bundled plugins the person removed; they are not seeded again.
    #[serde(default)]
    pub removed: Vec<String>,
}

fn clean(path: &str) -> Result<String, String> {
    let path = path.replace('\\', "/");
    let candidate = Path::new(&path);
    if path.is_empty()
        || path.starts_with('/')
        || path.contains(':')
        || candidate
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!("Gói plugin có đường dẫn không an toàn: {path}"));
    }
    Ok(path)
}

fn add(files: &mut Files, total: &mut u64, path: String, bytes: Vec<u8>) -> Result<(), String> {
    *total += bytes.len() as u64;
    if files.len() >= MAX_FILES || *total > MAX_TOTAL {
        return Err("Gói plugin quá lớn (tối đa 200 tệp, 5 MB).".into());
    }
    files.insert(clean(&path)?, bytes);
    Ok(())
}

pub fn read_zip(path: &Path) -> Result<Files, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Không mở được {}: {e}", path.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| "Tệp không phải gói .zip hợp lệ.")?;
    let mut files = Files::new();
    let mut total = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| "Gói .zip bị hỏng.")?;
        if entry.is_dir() {
            continue;
        }
        if entry.is_symlink() {
            return Err("Gói plugin không được chứa liên kết tượng trưng.".into());
        }
        if entry.size() > MAX_TOTAL {
            return Err("Gói plugin quá lớn (tối đa 200 tệp, 5 MB).".into());
        }
        let name = entry.name().map_err(|_| "Tên tệp trong gói .zip không hợp lệ.")?.to_string();
        let mut bytes = Vec::new();
        (&mut entry)
            .take(MAX_TOTAL + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Gói .zip bị hỏng.")?;
        add(&mut files, &mut total, name, bytes)?;
    }
    Ok(files)
}

pub fn read_dir(root: &Path) -> Result<Files, String> {
    let mut files = Files::new();
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("Không đọc được {}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err("Thư mục plugin không được chứa liên kết tượng trưng.".into());
            }
            if kind.is_dir() {
                stack.push(entry.path());
                continue;
            }
            let relative = entry
                .path()
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = std::fs::read(entry.path()).map_err(|e| e.to_string())?;
            add(&mut files, &mut total, relative, bytes)?;
        }
    }
    Ok(files)
}

/// Accepts `plugin.json` at the top level or inside one top folder.
pub fn package(mut files: Files) -> Result<(Manifest, Files), String> {
    if !files.contains_key("plugin.json") {
        let tops: std::collections::BTreeSet<&str> =
            files.keys().filter_map(|path| path.split_once('/').map(|(top, _)| top)).collect();
        let only = (tops.len() == 1 && files.keys().all(|path| path.contains('/')))
            .then(|| tops.into_iter().next().unwrap().to_string());
        match only {
            Some(top) if files.contains_key(&format!("{top}/plugin.json")) => {
                let prefix = format!("{top}/");
                files = files
                    .into_iter()
                    .map(|(path, bytes)| (path[prefix.len()..].to_string(), bytes))
                    .collect();
            }
            _ => return Err("Không tìm thấy plugin.json trong gói.".into()),
        }
    }
    let manifest = Manifest::parse(
        std::str::from_utf8(&files["plugin.json"]).map_err(|_| "plugin.json phải là UTF-8.")?,
    )?;
    // A plugin is sandboxed; a server is any program. Only the person adds one, seeing its command.
    if manifest.mcp.is_some() {
        return Err("Gói plugin không được khai báo MCP server.".into());
    }
    let entry = files
        .get(&manifest.entry)
        .ok_or_else(|| format!("Gói thiếu tệp {}.", manifest.entry))?;
    std::str::from_utf8(entry).map_err(|_| "Mã plugin phải là UTF-8.")?;
    Ok((manifest, files))
}

/// Writes a small file in one step: the app and the CLI share these files, and one that reads a
/// half-written `state.json` would take every disabled plugin for enabled.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

/// Deletes a folder tree. Links are removed, never followed. Unlike `std::fs::remove_dir_all`,
/// this does not fail with os error 4395 on Windows setups that filter reparse lookups.
pub fn remove_tree(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        // A file, or a link to a file or folder: delete the entry itself.
        return std::fs::remove_file(path).or_else(|error| if meta.is_dir() { std::fs::remove_dir(path) } else { Err(error) });
    }
    for entry in std::fs::read_dir(path)? {
        remove_tree(&entry?.path())?;
    }
    std::fs::remove_dir(path)
}

/// Writes the package to a temporary folder, then swaps it in.
pub fn write(plugins: &Path, id: &str, files: &Files) -> Result<PathBuf, String> {
    std::fs::create_dir_all(plugins).map_err(|e| e.to_string())?;
    let target = plugins.join(id);
    let temp = plugins.join(format!(".install-{}", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        for (path, bytes) in files {
            let destination = temp.join(path);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&destination, bytes).map_err(|e| e.to_string())?;
        }
        if target.exists() {
            remove_tree(&target).map_err(|e| format!("Không thay được bản cũ: {e}"))?;
        }
        std::fs::rename(&temp, &target).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = remove_tree(&temp);
    }
    result.map(|_| target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_tree_deletes_nested_folders() {
        let root = std::env::temp_dir().join(format!("oh-tree-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/c.txt"), "x").unwrap();
        std::fs::write(root.join("top.txt"), "x").unwrap();
        remove_tree(&root).unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn paths_must_stay_inside_the_package() {
        assert!(clean("main.js").is_ok());
        assert!(clean("lib/util.js").is_ok());
        for bad in ["../x.js", "/etc/x", "C:/x.js", "a/../../x", "", "a\\..\\x"] {
            assert!(clean(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_single_top_folder_is_unwrapped() {
        let manifest = r#"{"id":"demo","name":"Demo","version":"1","api":1}"#;
        let mut files = Files::new();
        files.insert("demo/plugin.json".into(), manifest.as_bytes().to_vec());
        files.insert("demo/main.js".into(), b"export function tool() {}".to_vec());
        let (manifest, files) = package(files).unwrap();
        assert_eq!(manifest.id, "demo");
        assert!(files.contains_key("main.js"));
    }
}
