//! Installing the extension's side on this machine: its files, and the entry that lets Chrome and
//! Edge start this app as its host. Written only when the person asks for it in Settings.
use super::{Shared, HOST_NAME, ORIGIN};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

const FILES: [(&str, &[u8]); 11] = [
    ("manifest.json", include_bytes!("../../../extension/manifest.json")),
    ("background.js", include_bytes!("../../../extension/background.js")),
    ("read.js", include_bytes!("../../../extension/read.js")),
    ("popup.html", include_bytes!("../../../extension/popup.html")),
    ("popup.js", include_bytes!("../../../extension/popup.js")),
    ("_locales/vi/messages.json", include_bytes!("../../../extension/_locales/vi/messages.json")),
    ("_locales/en/messages.json", include_bytes!("../../../extension/_locales/en/messages.json")),
    ("icons/16.png", include_bytes!("../../../extension/icons/16.png")),
    ("icons/32.png", include_bytes!("../../../extension/icons/32.png")),
    ("icons/48.png", include_bytes!("../../../extension/icons/48.png")),
    ("icons/128.png", include_bytes!("../../../extension/icons/128.png")),
];

/// Where each browser looks for hosts of this Windows account.
const KEYS: [&str; 2] = [r"Software\Google\Chrome\NativeMessagingHosts\dev.lim.harness", r"Software\Microsoft\Edge\NativeMessagingHosts\dev.lim.harness"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    installed: bool,
    /// The folder to load in the browser.
    folder: String,
    shared: Option<Shared>,
    /// Sites the model may read without asking.
    sites: Vec<String>,
}

fn folder(data: &Path) -> PathBuf {
    data.join("browser-extension")
}

fn manifest(data: &Path) -> PathBuf {
    data.join("webext-host.json")
}

/// The files both browsers need. Written again at every start once installed, so an updated or
/// moved app keeps working.
pub(super) fn write(data: &Path, exe: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Không ghi được tệp của tiện ích: {e}");
    for (name, bytes) in FILES {
        let path = folder(data).join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(data)).map_err(failed)?;
        if std::fs::read(&path).ok().as_deref() != Some(bytes) {
            std::fs::write(&path, bytes).map_err(failed)?;
        }
    }
    let host = json!({"name": HOST_NAME, "description": "Open Harness", "path": exe, "type": "stdio", "allowed_origins": [ORIGIN]});
    std::fs::write(manifest(data), host.to_string()).map_err(failed)
}

pub(super) fn refresh(data: &Path) {
    if registered(data) {
        if let Err(error) = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| write(data, &exe)) {
            eprintln!("Tiện ích trình duyệt: {error}");
        }
    }
}

/// Both browsers point at this app's host file.
fn registered(data: &Path) -> bool {
    manifest(data).is_file() && KEYS.iter().all(|key| registry::get(key).is_some_and(|path| Path::new(&path) == manifest(data)))
}

fn data(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("LIM_HARNESS_TEST_DATA") {
        return Ok(path.into());
    }
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn state(data: &Path) -> State {
    State { installed: registered(data), folder: folder(data).display().to_string(), shared: super::shared(), sites: super::tabs::sites() }
}

#[tauri::command]
pub fn webext_state(app: AppHandle) -> Result<State, String> {
    Ok(state(&data(&app)?))
}

/// Writes the extension's files, registers the host and shows the folder to load.
#[tauri::command]
pub fn webext_install(app: AppHandle) -> Result<State, String> {
    let data = data(&app)?;
    write(&data, &std::env::current_exe().map_err(|e| e.to_string())?)?;
    let path = manifest(&data).display().to_string();
    for key in KEYS {
        registry::set(key, &path)?;
    }
    let _ = std::process::Command::new("explorer").arg(folder(&data)).spawn();
    Ok(state(&data))
}

/// Takes the registration and the files away; the browser keeps its own entry until the person
/// removes the extension there.
#[tauri::command]
pub fn webext_remove(app: AppHandle) -> Result<State, String> {
    super::unshare();
    let data = data(&app)?;
    for key in KEYS {
        registry::remove(key)?;
    }
    let _ = std::fs::remove_file(manifest(&data));
    let _ = std::fs::remove_dir_all(folder(&data));
    Ok(state(&data))
}

#[tauri::command]
pub fn webext_unshare() {
    super::unshare();
}

#[cfg(windows)]
mod registry {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn get(key: &str) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: the buffer and its size in bytes describe the same live array.
        let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), std::ptr::null(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes) };
        (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..(bytes as usize / 2).saturating_sub(1)]))
    }

    pub fn set(key: &str, value: &str) -> Result<(), String> {
        let value = wide(value);
        // SAFETY: `value` is a live, zero-ended UTF-16 string and the size counts its bytes.
        let code = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), std::ptr::null(), REG_SZ, value.as_ptr().cast(), std::mem::size_of_val(value.as_slice()) as u32) };
        if code == ERROR_SUCCESS { Ok(()) } else { Err(format!("Windows không cho đăng ký kết nối với trình duyệt (mã {code}).")) }
    }

    pub fn remove(key: &str) -> Result<(), String> {
        // SAFETY: deletes only this app's own key under the current user.
        let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
        if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("Windows không cho gỡ kết nối với trình duyệt (mã {code}).")) }
    }
}

#[cfg(not(windows))]
mod registry {
    const ONLY_WINDOWS: &str = "Tiện ích trình duyệt mới chạy trên Windows.";
    pub fn get(_: &str) -> Option<String> { None }
    pub fn set(_: &str, _: &str) -> Result<(), String> { Err(ONLY_WINDOWS.into()) }
    pub fn remove(_: &str) -> Result<(), String> { Err(ONLY_WINDOWS.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_match_the_pinned_id_and_ask_for_little() {
        use base64::Engine;
        let m: serde_json::Value = serde_json::from_slice(FILES[0].1).unwrap();
        let key = base64::engine::general_purpose::STANDARD.decode(m["key"].as_str().unwrap()).unwrap();
        let hash = <sha2::Sha256 as sha2::Digest>::digest(&key);
        let id: String = hash.iter().take(16).flat_map(|b| [(b'a' + (b >> 4)) as char, (b'a' + (b & 15)) as char]).collect();
        assert_eq!(ORIGIN, format!("chrome-extension://{id}/"));
        // "alarms" shows no warning; it only joins the app again. Every site is optional, never at install.
        assert_eq!(m["permissions"], json!(["activeTab", "scripting", "nativeMessaging", "alarms"]), "a new permission needs a new decision");
        assert_eq!(m["optional_host_permissions"], json!(["http://*/*", "https://*/*"]));
        for key in ["host_permissions", "optional_permissions", "content_scripts", "externally_connectable", "web_accessible_resources"] {
            assert!(m[key].is_null(), "{key}");
        }
    }

    #[test]
    fn installing_writes_every_file_and_a_host_for_this_extension_only() {
        let dir = std::env::temp_dir().join(format!("lim-webext-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        write(&dir, Path::new(r"C:\App\open harness.exe")).unwrap();
        for (name, bytes) in FILES {
            assert_eq!(std::fs::read(folder(&dir).join(name)).unwrap(), bytes, "{name}");
        }
        let host: serde_json::Value = serde_json::from_slice(&std::fs::read(manifest(&dir)).unwrap()).unwrap();
        assert_eq!(host["path"], r"C:\App\open harness.exe");
        assert_eq!(host["allowed_origins"], json!([ORIGIN]));
        assert!(KEYS.iter().all(|key| key.ends_with(HOST_NAME)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
