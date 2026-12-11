use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

pub fn workspace_root(value: &str) -> Result<PathBuf, String> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err("Nhập đường dẫn tuyệt đối tới thư mục làm việc.".into());
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err("Chọn một thư mục trên ổ đĩa cục bộ.".into());
    }
    if path.components().any(|part| part == Component::ParentDir)
        || path
            .ancestors()
            .any(|ancestor| fs::symlink_metadata(ancestor).is_ok_and(|metadata| is_link(&metadata)))
    {
        return Err("Chọn thư mục gốc trực tiếp, không qua liên kết hoặc thư mục cha (..).".into());
    }
    let root = fs::canonicalize(path).map_err(|_| "Không mở được thư mục làm việc.")?;
    if !root.is_dir() || root.parent().is_none() {
        return Err("Chọn một thư mục làm việc cụ thể.".into());
    }
    verify_workspace_root(&root)?;
    Ok(root)
}

fn verify_workspace_root(root: &Path) -> Result<(), String> {
    let actual = fs::canonicalize(root).map_err(|_| "Thư mục làm việc không còn khả dụng.")?;
    if actual != root
        || !root.is_dir()
        || root
            .ancestors()
            .any(|path| fs::symlink_metadata(path).is_ok_and(|m| is_link(&m)))
    {
        return Err("Thư mục làm việc đã thay đổi. Hãy chọn lại.".into());
    }
    Ok(())
}

pub fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(windows)]
fn device_name(label: &str) -> bool {
    let stem = label
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub fn workspace_path(root: &Path, tool: &str, value: &str) -> Result<PathBuf, String> {
    verify_workspace_root(root)?;
    let path = Path::new(value);
    let relative = if path.is_absolute() {
        if let Ok(path) = path.strip_prefix(root) {
            path
        } else {
            #[cfg(windows)]
            {
                let display = root.to_string_lossy();
                path.strip_prefix(display.trim_start_matches(r"\\?\"))
                    .map_err(|_| "Đường dẫn nằm ngoài thư mục làm việc.")?
            }
            #[cfg(not(windows))]
            return Err("Đường dẫn nằm ngoài thư mục làm việc.".into());
        }
    } else {
        path
    };
    let mut target = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(part) = components.next() {
        let Component::Normal(name) = part else {
            if part == Component::CurDir {
                continue;
            }
            return Err("Đường dẫn tệp không hợp lệ trong thư mục làm việc.".into());
        };
        let label = name.to_string_lossy();
        if label.contains(':') || label.ends_with(['.', ' ']) {
            return Err("Tên tệp không hợp lệ trong thư mục làm việc.".into());
        }
        #[cfg(windows)]
        if device_name(&label) {
            return Err("Tên tệp trùng thiết bị Windows.".into());
        }
        target.push(name);
        let last = components.peek().is_none();
        match fs::symlink_metadata(&target) {
            Ok(metadata)
                if !is_link(&metadata)
                    && if !last || tool == "list_dir" {
                        metadata.is_dir()
                    } else {
                        metadata.is_file()
                    } => {}
            Err(error)
                if last && matches!(tool, "write_file" | "edit") && error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err("Tệp hoặc thư mục không khả dụng trong thư mục làm việc.".into()),
        }
    }
    if tool != "list_dir" && target == root {
        return Err("Chọn một tệp trong thư mục làm việc.".into());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_files_and_rejects_traversal() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = workspace_root(source.to_str().unwrap()).unwrap();
        assert_eq!(workspace_path(&root, "list_dir", "").unwrap(), root);
        assert_eq!(
            workspace_path(&root, "read_file", "Cargo.toml").unwrap(),
            root.join("Cargo.toml")
        );
        assert!(workspace_path(&root, "write_file", "new.txt").is_ok());
        assert!(workspace_path(&root, "edit", "new.txt").is_ok());
        assert!(workspace_path(&root, "read_file", "new.txt").is_err());
        assert!(workspace_path(&root, "write_file", "src/../../outside.txt").is_err());
        assert!(workspace_path(&root, "write_file", "src/invalid:stream").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_device_aliases() {
        for name in ["NUL.txt", "AUX", "LPT².txt", "CON .txt", "CONIN$"] {
            assert!(device_name(name), "{name}");
        }
        assert!(!device_name("CONTEXT.md"));
    }
}
