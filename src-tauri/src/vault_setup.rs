//! Explicit first-run setup; Obsidian vault registration remains owned by Obsidian.
use crate::{memory, memory_runtime, runtime::Runtime, vault};
use std::{fs, path::Path, sync::Arc};
use tauri::{Manager, State};

fn initialize_directory(path: &Path) -> Result<String, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err("Vault mặc định không được là junction hoặc symlink.".into());
                }
            }
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err("Vault mặc định phải là thư mục thật.".into());
            }
            if !path.join("LimMemory").exists()
                && fs::read_dir(path)
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_some()
            {
                return Err(
                    "Thư mục mặc định đã có dữ liệu. Kết nối thủ công hoặc chọn thư mục khác."
                        .into(),
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|e| format!("Không tạo được vault: {e}"))?;
        }
        Err(e) => return Err(e.to_string()),
    }
    let canonical = vault::validate_vault_path(&path.to_string_lossy())?;
    let result = memory::initialize(&canonical)?;
    if result.truncated || !result.diagnostics.is_empty() {
        return Err(format!(
            "Kho memory cần kiểm tra trước khi kết nối: {}",
            result.diagnostics.join("; ")
        ));
    }
    Ok(canonical)
}

#[tauri::command]
pub fn initialize_memory_vault(
    app: tauri::AppHandle,
    state: State<'_, Arc<Runtime>>,
) -> Result<String, String> {
    let path = app
        .path()
        .document_dir()
        .map_err(|e| e.to_string())?
        .join("Lim Harness Memory");
    let _control = state
        .memory_control
        .lock()
        .map_err(|_| "Memory không khả dụng")?;
    let canonical = initialize_directory(&path)?;
    memory_runtime::invalidate(&state)?;
    memory_runtime::enable_initialized_vault(&state, &canonical)?;
    state.store.set_setting("vault", &canonical)?;
    Ok(canonical)
}

/// Where an installed Obsidian is: the usual per-user and per-machine install folders, or the
/// program the `obsidian://` link is registered to (any other install location).
#[cfg(windows)]
fn obsidian_install() -> Option<std::path::PathBuf> {
    use std::{os::windows::process::CommandExt, path::PathBuf, process::Command};
    let folders = [("LOCALAPPDATA", "Programs/Obsidian/Obsidian.exe"), ("ProgramFiles", "Obsidian/Obsidian.exe")];
    if let Some(found) = folders.iter().filter_map(|(var, rel)| std::env::var_os(var).map(|base| PathBuf::from(base).join(rel))).find(|path| path.is_file()) {
        return Some(found);
    }
    for key in [r"HKCU\Software\Classes\obsidian\shell\open\command", r"HKLM\Software\Classes\obsidian\shell\open\command"] {
        let output = Command::new("reg").args(["query", key, "/ve"]).creation_flags(0x0800_0000).output().ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        // `(Default)    REG_SZ    "C:\...\Obsidian.exe" "%1"` → the quoted program path.
        if let Some(exe) = text.split('"').nth(1).map(PathBuf::from).filter(|p| p.is_file()) {
            return Some(exe);
        }
    }
    None
}

/// For Settings → Bộ nhớ Obsidian: whether the Obsidian app is installed, where, whether it has
/// been opened once (it then writes obsidian.json, needed to register vaults), and whether
/// WinGet is there to install it.
#[tauri::command]
pub fn obsidian_status(app: tauri::AppHandle) -> serde_json::Value {
    #[cfg(windows)]
    let (path, installer) = (obsidian_install(), crate::runtime::ollama_installer().is_some());
    #[cfg(not(windows))]
    let (path, installer): (Option<std::path::PathBuf>, bool) = (None, false);
    let opened = app.path().config_dir().ok().is_some_and(|dir| dir.join("obsidian/obsidian.json").is_file());
    serde_json::json!({
        "installed": path.is_some(),
        "path": path.map(|p| p.display().to_string()),
        "opened": opened,
        "installer": installer,
    })
}

/// Installs Obsidian for the current user with WinGet (same way as Ollama), silently.
#[tauri::command]
pub async fn install_obsidian() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::time::Duration;
        static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = INSTALL.try_lock().map_err(|_| "Obsidian đang được cài.")?;
        if obsidian_install().is_some() {
            return Ok(());
        }
        let winget = crate::runtime::ollama_installer().ok_or("Không tìm thấy WinGet. Tải Obsidian tại obsidian.md.")?;
        let mut command = tokio::process::Command::new(winget);
        command.args(["install", "--id", "Obsidian.Obsidian", "--exact", "--source", "winget",
            "--scope", "user", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"])
            .creation_flags(0x0800_0000).kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(600), command.output()).await
            .map_err(|_| "WinGet chưa hoàn tất trong 10 phút. Thử tải Obsidian tại obsidian.md.")?
            .map_err(|e| format!("Không mở được WinGet: {e}"))?;
        if !output.status.success() || obsidian_install().is_none() {
            return Err(format!("WinGet kết thúc với mã {}. Thử tải Obsidian tại obsidian.md.", output.status));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Tải Obsidian tại obsidian.md cho hệ điều hành của bạn.".into())
}

/// Starts Obsidian once, so it registers the obsidian:// link and writes its vault list.
#[tauri::command]
pub fn launch_obsidian() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = obsidian_install().ok_or("Chưa cài Obsidian.")?;
        std::process::Command::new(exe).creation_flags(0x0000_0008).spawn().map(|_| ()).map_err(|e| format!("Không mở được Obsidian: {e}"))
    }
    #[cfg(not(windows))]
    Err("Mở Obsidian từ menu ứng dụng.".into())
}

fn obsidian_uri(path: &str) -> String {
    let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
    };
    let mut uri = reqwest::Url::parse("obsidian://open").expect("fixed URI");
    uri.query_pairs_mut().append_pair("path", &path);
    uri.to_string().replace('+', "%20")
}

#[tauri::command]
pub fn open_memory_obsidian(
    app: tauri::AppHandle,
    state: State<'_, Arc<Runtime>>,
) -> Result<String, String> {
    let path = state.store.setting("vault")?;
    if path.is_empty() {
        return Err("Khởi tạo hoặc kết nối vault trước.".into());
    }
    let canonical = vault::validate_vault_path(&path)?;
    let index = Path::new(&canonical).join("LimMemory/index.md");
    if !index.is_file() {
        return Err("Bật bộ nhớ cho vault để tạo trang tổng hợp trước.".into());
    }
    // Read only: Obsidian owns registration. Unknown installations use its vault manager.
    let registry = app
        .path()
        .config_dir()
        .ok()
        .map(|path| path.join("obsidian/obsidian.json"))
        .and_then(|path| {
            fs::metadata(&path)
                .ok()
                .filter(|meta| meta.len() <= 1_048_576)
                .and_then(|_| fs::read_to_string(path).ok())
        })
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let registered = registry
        .as_ref()
        .is_some_and(|value| registered_vault(value, Path::new(&canonical)));
    if registered {
        launch_uri(&obsidian_uri(&index.to_string_lossy()))?;
        Ok("Đã gửi yêu cầu mở LimMemory/index.md trong Obsidian.".into())
    } else {
        launch_uri("obsidian://choose-vault")?;
        let display = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
        Ok(format!("Đã mở trình quản lý vault. Chọn Open folder as vault → Open, rồi chọn {display}. Sau đó bấm Mở trong Obsidian lần nữa."))
    }
}

fn registered_vault(registry: &serde_json::Value, target: &Path) -> bool {
    registry
        .get("vaults")
        .and_then(|value| value.as_object())
        .is_some_and(|vaults| {
            vaults
                .values()
                .filter_map(|value| value.get("path").and_then(|path| path.as_str()))
                .filter_map(|path| fs::canonicalize(path).ok())
                .any(|root| target.starts_with(root))
        })
}

fn launch_uri(uri: &str) -> Result<(), String> {
    open_external_uri(uri).map_err(|_| {
        "Không mở được Obsidian. Cài và mở Obsidian một lần để đăng ký liên kết obsidian://.".into()
    })
}

#[cfg(windows)]
pub(crate) fn open_external_uri(uri: &str) -> std::io::Result<()> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let operation: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = OsStr::new(uri).encode_wide().chain(Some(0)).collect();
    // Fixed scheme, native-generated path; no command shell or user-supplied executable.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if result <= 32 {
        return Err(std::io::Error::other("ShellExecuteW could not open the URI"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_external_uri(uri: &str) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let status = std::process::Command::new(program)
        .arg(uri)
        .status()?;
    if !status.success() {
        return Err(std::io::Error::other("The system opener rejected the URI"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Whatever this machine has: a found Obsidian must be a real Obsidian.exe.
    #[cfg(windows)]
    #[test]
    fn obsidian_detection_points_at_the_program() {
        let found = obsidian_install();
        println!("Obsidian: {found:?}");
        assert!(found.is_none_or(|exe| exe.is_file() && exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Obsidian.exe"))));
    }
    #[test]
    fn initializes_reuses_and_preserves_unrecognized_directory() {
        let root = std::env::temp_dir().join(format!("lim-setup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let vault = root.join("Memory");
        let first = initialize_directory(&vault).unwrap();
        assert!(vault.join("LimMemory/index.md").is_file());
        assert_eq!(initialize_directory(&vault).unwrap(), first);
        let occupied = root.join("Existing");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("keep.md"), "keep").unwrap();
        assert!(initialize_directory(&occupied).is_err());
        assert_eq!(
            fs::read_to_string(occupied.join("keep.md")).unwrap(),
            "keep"
        );
        assert!(!occupied.join("LimMemory").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn uri_encodes_path_and_cannot_add_parameters() {
        let path = r"C:\Notes & riêng#1\LimMemory\index.md";
        let uri = reqwest::Url::parse(&obsidian_uri(path)).unwrap();
        assert_eq!(uri.scheme(), "obsidian");
        assert_eq!(
            uri.query_pairs().collect::<Vec<_>>(),
            vec![("path".into(), path.into())]
        );
    }

    #[test]
    fn only_registered_containing_vault_opens_note() {
        let root = std::env::temp_dir().join(format!("lim-registry-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let canonical = fs::canonicalize(&root).unwrap();
        let registry = serde_json::json!({"vaults":{"test":{"path":root}}});
        assert!(registered_vault(&registry, &canonical));
        assert!(registered_vault(&registry, &canonical.join("nested")));
        assert!(!registered_vault(
            &registry,
            &canonical.with_extension("other")
        ));
        assert!(!registered_vault(&serde_json::json!({}), &canonical));
        assert!(!registered_vault(
            &serde_json::json!({"vaults":{"bad":{"path":false}}}),
            &canonical
        ));
        fs::remove_dir(&root).unwrap();
    }
}
