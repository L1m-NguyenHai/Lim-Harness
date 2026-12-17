//! Tools for plugin authors: inspect (validate) a plugin folder or zip, pack a folder into an
//! installable zip, and start a new plugin from the template in `sdk/plugin/template`.
use crate::{
    manifest::Manifest,
    registry::{self, Files},
    runtime,
};
use std::{io::Write, path::Path};

const TEMPLATE: [(&str, &str); 3] = [
    ("plugin.json", include_str!("../../../sdk/plugin/template/plugin.json")),
    ("main.js", include_str!("../../../sdk/plugin/template/main.js")),
    ("icon.svg", include_str!("../../../sdk/plugin/template/icon.svg")),
];
const TYPES: &str = include_str!("../../../sdk/plugin/harness-plugin.d.ts");
const SCHEMA: &str = include_str!("../../../sdk/plugin/plugin.schema.json");

/// What a valid plugin package contains.
#[derive(Debug)]
pub struct Inspection {
    pub manifest: Manifest,
    pub files: Files,
    /// Functions the entry module exports.
    pub exports: Vec<String>,
}

impl Inspection {
    pub fn bytes(&self) -> u64 {
        self.files.values().map(|b| b.len() as u64).sum()
    }
}

/// Everything `install` checks (manifest rules, size, entry file), plus: the module loads in
/// the sandbox and exports what the manifest promises (`tool` for tools, `action` for actions).
pub fn inspect(path: &Path) -> Result<Inspection, String> {
    let files = if path.is_dir() { registry::read_dir(path)? } else { registry::read_zip(path)? };
    let (manifest, files) = registry::package(files)?;
    let source = String::from_utf8(files[&manifest.entry].clone()).map_err(|_| "Mã plugin phải là UTF-8.")?;
    if !manifest.icon.is_empty() && !files.contains_key(&manifest.icon) {
        return Err(format!("Gói thiếu tệp icon {}.", manifest.icon));
    }
    let exports = runtime::exports(&manifest, &source).map_err(|e| format!("{} không nạp được: {e}", manifest.entry))?;
    let needs = [("tools", "tool", !manifest.tools.is_empty()), ("actions", "action", !manifest.actions.is_empty()), ("listener", "listen", manifest.listener.is_some())];
    for (field, name, needed) in needs {
        if needed && !exports.iter().any(|e| e == name) {
            return Err(format!("plugin.json khai báo {field} nhưng {} chưa export hàm {name}.", manifest.entry));
        }
    }
    Ok(Inspection { manifest, files, exports })
}

/// Inspects a folder and writes it as a zip that `plugins install` accepts. Files only an
/// editor needs (`.d.ts`, `tsconfig.json`, dotfiles) are left out.
pub fn pack(dir: &Path, out: &Path) -> Result<Inspection, String> {
    if !dir.is_dir() {
        return Err("Đóng gói từ một thư mục plugin.".into());
    }
    let mut inspection = inspect(dir)?;
    inspection.files.retain(|path, _| {
        let name = path.rsplit('/').next().unwrap_or(path);
        !(name.starts_with('.') || name.ends_with(".d.ts") || name == "tsconfig.json" || name == "jsconfig.json")
    });
    let file = std::fs::File::create(out).map_err(|e| format!("Không tạo được {}: {e}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (path, bytes) in &inspection.files {
        let bytes = if path == "plugin.json" { strip_schema(bytes) } else { bytes.clone() };
        zip.start_file(path.as_str(), options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    // The written package must install.
    registry::package(registry::read_zip(out)?)?;
    Ok(inspection)
}

/// `$schema` points at a file next to the source folder; installed copies do not need it.
fn strip_schema(bytes: &[u8]) -> Vec<u8> {
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else { return bytes.to_vec() };
    if let Some(object) = value.as_object_mut() {
        object.remove("$schema");
    }
    serde_json::to_vec_pretty(&value).unwrap_or_else(|_| bytes.to_vec())
}

/// Writes a new plugin `id` into `dir` (which must not exist or be empty), with the type
/// definitions and schema beside it so editors check `main.js` and `plugin.json`.
pub fn scaffold(id: &str, dir: &Path) -> Result<(), String> {
    let valid = id.len() <= 32
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !valid {
        return Err("id plugin chỉ gồm chữ thường và số, bắt đầu bằng chữ, tối đa 32 ký tự.".into());
    }
    if dir.exists() && std::fs::read_dir(dir).map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("{} đã có nội dung.", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    let name = {
        let mut chars = id.chars();
        chars.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + chars.as_str())
    };
    for (path, text) in TEMPLATE {
        let text = text
            .replace("\"id\": \"example\"", &format!("\"id\": \"{id}\""))
            .replace("\"name\": \"Example\"", &format!("\"name\": \"{name}\""))
            .replace("example_", &format!("{id}_"))
            .replace("../plugin.schema.json", "plugin.schema.json")
            .replace("../harness-plugin.d.ts", "harness-plugin.d.ts");
        std::fs::write(dir.join(path), text).map_err(|e| e.to_string())?;
    }
    std::fs::write(dir.join("harness-plugin.d.ts"), TYPES).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("plugin.schema.json"), SCHEMA).map_err(|e| e.to_string())?;
    // The new plugin must pass the same checks as an installed one.
    let inspection = inspect(dir)?;
    if inspection.manifest.id != id {
        return Err("id plugin không hợp lệ.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("oh-kit-{name}-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn new_plugin_validates_packs_and_installs() {
        let dir = temp("new");
        scaffold("weather", &dir).unwrap();
        let inspection = inspect(&dir).unwrap();
        assert_eq!(inspection.manifest.id, "weather");
        assert_eq!(inspection.manifest.tools[0].name, "weather_repo");
        assert_eq!(inspection.exports, ["action", "status", "tool", "validate"]);
        let zip = dir.with_extension("zip");
        let packed = pack(&dir, &zip).unwrap();
        assert!(!packed.files.contains_key("harness-plugin.d.ts"));
        let (manifest, files) = registry::package(registry::read_zip(&zip).unwrap()).unwrap();
        assert_eq!(manifest.id, "weather");
        assert!(!String::from_utf8_lossy(&files["plugin.json"]).contains("$schema"));
        assert!(scaffold("weather", &dir).is_err(), "never overwrites");
        let bad = temp("bad");
        assert!(scaffold("Bad_Id", &bad).is_err());
        assert!(!bad.exists(), "a refused id leaves nothing behind");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(zip);
    }

    #[test]
    fn broken_plugins_say_what_is_wrong() {
        let dir = temp("broken");
        scaffold("broken", &dir).unwrap();
        let main = dir.join("main.js");
        let source = std::fs::read_to_string(&main).unwrap();
        std::fs::write(&main, source.replace("export function tool(", "function tool(")).unwrap();
        assert!(inspect(&dir).unwrap_err().contains("chưa export hàm tool"));
        std::fs::write(&main, "export function tool( {").unwrap();
        assert!(inspect(&dir).unwrap_err().contains("không nạp được"));
        std::fs::write(&main, "host.http.fetch('https://api.github.com');\nexport function tool() {}\nexport function action() {}").unwrap();
        assert!(inspect(&dir).unwrap_err().contains("không chạy khi nạp plugin"));
        let manifest = dir.join("plugin.json");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, text.replace("broken_repo", "repo")).unwrap();
        assert!(inspect(&dir).unwrap_err().contains("Tên tool phải bắt đầu bằng broken_"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_plugins_pass_the_same_checks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        for id in ["discord", "slack", "gdrive", "jira"] {
            let inspection = inspect(&root.join(id)).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(inspection.exports.contains(&"tool".to_string()), "{id}");
        }
        inspect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/plugin/template")).unwrap();
    }
}
