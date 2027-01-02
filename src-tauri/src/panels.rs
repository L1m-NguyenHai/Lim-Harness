//! Plugin panels: a plugin's own page (`"panel"` in plugin.json) shown in an app window.
//!
//! The page is served from the `plugin` scheme (`http://plugin.localhost/<id>/<file>` on
//! Windows) and the app frames it in an `<iframe sandbox="allow-scripts">`: its origin is opaque,
//! it cannot reach Tauri's IPC, and the Content-Security-Policy sent with every file lets it load
//! only files of its own package, with no network. It talks to the app with `postMessage` only
//! (`src/PluginPanels.tsx`): the app sends the turns of the chat and the cues the model wrote; the
//! panel can ask for a file the person picks.
//!
//! Cues: while a panel is open, the model is told it may write the panel's words as `[word]`
//! (`[happy]`, `[wave]`); the app takes them out of the shown answer and passes them on.

use crate::plugins::host;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
use tauri::{http, ipc::Response, Webview};

/// Largest file a person can pick for a panel (a VRM model is usually 10–50 MB).
const MAX_PICKED: u64 = 256 * 1024 * 1024;

/// Panels the person has open, by plugin id.
fn open_panels() -> &'static Mutex<BTreeSet<String>> {
    static OPEN: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    OPEN.get_or_init(Mutex::default)
}

/// Where the `plugin` scheme is reached from the app's webview.
fn base() -> &'static str {
    if cfg!(windows) {
        "http://plugin.localhost"
    } else {
        "plugin://localhost"
    }
}

/// Whether an IPC call came from somewhere other than the app's own page: a plugin panel, or any
/// page with an opaque origin (`null`, as a sandboxed frame has).
///
/// Tauri counts every scheme the app registers as local, so a panel page that ever got a real
/// origin (say, a frame given `allow-same-origin`) could call every command. Today the sandbox
/// alone stops that; `lib.rs` refuses these calls before any command runs as a second wall.
pub fn foreign_caller(origin: Option<&str>) -> bool {
    let Some(origin) = origin.map(str::trim) else {
        return false;
    };
    if origin.eq_ignore_ascii_case("null") {
        return true;
    }
    let Ok(url) = tauri::Url::parse(origin) else {
        return true;
    };
    url.scheme() == "plugin" || url.host_str().is_some_and(|h| h.eq_ignore_ascii_case("plugin.localhost"))
}

/// The policy of every file a panel loads: its own package and nothing else.
fn policy(origin: &str, id: &str) -> String {
    let own = format!("{origin}/{id}/");
    format!(
        "default-src 'none'; script-src {own}; style-src {own} 'unsafe-inline'; img-src {own} data: blob:; \
         font-src {own} data:; connect-src {own} data: blob:; worker-src blob:; media-src {own} blob: data:; \
         base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'"
    )
}

fn respond(status: u16, mime: &str, body: Vec<u8>, csp: Option<String>) -> http::Response<Vec<u8>> {
    let mut response = http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        // The sandboxed page has an opaque origin; module scripts and fetch need CORS.
        .header("Access-Control-Allow-Origin", "*");
    if let Some(csp) = csp {
        response = response.header("Content-Security-Policy", csp);
    }
    response.body(body).unwrap_or_else(|_| http::Response::new(Vec::new()))
}

/// `/<id>/<path>` of a request to the `plugin` scheme.
fn split(path: &str) -> Option<(&str, &str)> {
    let path = path.strip_prefix('/')?;
    let (id, file) = path.split_once('/')?;
    (!file.is_empty() && !file.contains('%')).then_some((id, file))
}

/// The `plugin` scheme handler.
pub fn protocol(request: &http::Request<Vec<u8>>) -> http::Response<Vec<u8>> {
    // The policy names the origin the page runs at (`base`), not the request's URI: on Windows
    // Tauri hands this handler `plugin://localhost/...` while the page is at
    // `http://plugin.localhost/...`, and a policy for the former blocks the page's own scripts.
    let Some((id, file)) = split(request.uri().path()) else {
        return respond(404, "text/plain; charset=utf-8", b"Not found".to_vec(), None);
    };
    let Some(host) = host() else {
        return respond(503, "text/plain; charset=utf-8", b"Plugins are not ready".to_vec(), None);
    };
    match host.panel_file(id, file) {
        Ok((bytes, mime)) => respond(200, mime, bytes, Some(policy(base(), id))),
        Err(error) => respond(404, "text/plain; charset=utf-8", error.into_bytes(), None),
    }
}

/// What a panel with cues asks of the model.
///
/// Asked for at the end: a small model that must name the feeling before it wrote anything picks
/// almost at random (11 of 30 fitting, against 27 of 30 this way, qwen3.5 9B).
pub(crate) fn feeling_prompt(title: &str, cues: &[String], hint: &str) -> String {
    let words = cues.iter().map(|cue| format!("[{cue}]")).collect::<Vec<_>>().join(", ");
    let text = format!("{title} đang hiển thị cùng câu trả lời. Trả lời bình thường, rồi kết thúc câu trả lời bằng đúng một thẻ trong {words}. Người dùng không thấy thẻ; không giải thích thẻ, không bịa thẻ khác, không đặt thẻ trong khối mã.");
    if hint.is_empty() { text } else { format!("{text} {hint}") }
}

/// The model's instructions for the cues of the open panels; empty when none is open.
pub fn cue_prompt() -> String {
    let open = open_panels().lock().map(|open| open.clone()).unwrap_or_default();
    let character = crate::characters::active();
    if open.is_empty() && character.is_none() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut playing = None;
    if let Some(character) = character {
        parts.push(character.prompt());
        playing = character.panel;
    }
    let panels = host().map(|host| host.panels()).unwrap_or_default();
    for (id, panel) in panels {
        // The chosen character acts next to each answer, with or without its window.
        if !open.contains(&id) && playing.as_deref() != Some(id.as_str()) {
            continue;
        }
        let hint = panel.cue_hint.trim();
        if panel.cues.is_empty() {
            // A panel that follows the answer itself (diagrams): only its own hint.
            if !hint.is_empty() {
                parts.push(format!("{} đang mở cạnh khung chat. {hint}", panel.title));
            }
            continue;
        }
        let text = feeling_prompt(&panel.title, &panel.cues, hint);
        parts.push(text);
    }
    parts.join("\n")
}

fn main_only(window: &Webview) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Panel chỉ được mở từ cửa sổ chính.".into())
    }
}

/// The panels of enabled plugins: id, title, cues and the page's address.
#[tauri::command]
pub async fn plugin_panels(window: Webview) -> Result<Vec<Value>, String> {
    main_only(&window)?;
    let host = host().ok_or("Plugin chưa sẵn sàng.")?;
    tokio::task::spawn_blocking(move || {
        host.panels()
            .into_iter()
            .map(|(id, panel)| json!({"id": id, "title": panel.title, "cues": panel.cues, "languages": panel.languages, "character": panel.character, "url": format!("{}/{}/{}", base(), id, panel.entry)}))
            .collect()
    })
    .await
    .map_err(|_| "Không đọc được panel.".to_string())
}

/// The person opened or closed a panel: the model gets its cues only while it is open.
#[tauri::command]
pub fn plugin_panel_open(window: Webview, id: String, open: bool) -> Result<(), String> {
    main_only(&window)?;
    let mut panels = open_panels().lock().map_err(|_| "Panel không khả dụng.")?;
    if open {
        panels.insert(id);
    } else {
        panels.remove(&id);
    }
    Ok(())
}

fn has_panel(id: &str) -> Result<std::sync::Arc<harness_plugins::PluginHost>, String> {
    let host = host().ok_or("Plugin chưa sẵn sàng.")?;
    if !host.panels().iter().any(|(item, _)| item == id) {
        return Err("Plugin này không có panel đang bật.".into());
    }
    Ok(host)
}

fn read_picked(path: &PathBuf) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|_| format!("Không còn tệp {}.", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_PICKED {
        return Err(format!("Tệp {} quá lớn hoặc không đọc được (tối đa 256 MB).", path.display()));
    }
    std::fs::read(path).map_err(|_| format!("Không đọc được {}.", path.display()))
}

/// Asks the person for a file for a panel (`extensions` without dots) and returns its bytes;
/// an empty answer when they cancel. The path is remembered under `key` for `plugin_panel_file`.
#[tauri::command]
pub async fn plugin_panel_pick(window: Webview, id: String, key: String, extensions: Vec<String>) -> Result<Response, String> {
    main_only(&window)?;
    harness_plugins::panel_key(&key)?;
    if !harness_plugins::manifest::picked_extensions(&extensions) {
        return Err("Panel cần 1 đến 8 đuôi tệp, chỉ chữ và số.".into());
    }
    let host = has_panel(&id)?;
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new().set_title("Chọn tệp cho panel").add_filter("Tệp", &extensions).pick_file()
    })
    .await
    .map_err(|_| "Không mở được hộp chọn tệp.".to_string())?;
    let Some(path) = picked else { return Ok(Response::new(Vec::new())) };
    let bytes = read_picked(&path)?;
    host.panel_remember(&id, &key, &path)?;
    Ok(Response::new(bytes))
}

/// The file picked earlier for `key`; an empty answer when none was.
#[tauri::command]
pub async fn plugin_panel_file(window: Webview, id: String, key: String) -> Result<Response, String> {
    main_only(&window)?;
    harness_plugins::panel_key(&key)?;
    let host = has_panel(&id)?;
    let Some(path) = host.panel_picked(&id, &key) else { return Ok(Response::new(Vec::new())) };
    tokio::task::spawn_blocking(move || read_picked(&path).map(Response::new))
        .await
        .map_err(|_| "Không đọc được tệp.".to_string())?
}

/// File types a panel may save, and the largest file.
const SAVED: [&str; 6] = ["svg", "png", "txt", "md", "json", "csv"];
const MAX_SAVED: usize = 20 * 1024 * 1024;

/// A plain file name with an allowed extension, from what a panel suggests.
fn save_name(name: &str) -> Result<(String, &'static str), String> {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let extension = SAVED
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(extension))
        .ok_or_else(|| format!("Panel chỉ lưu được tệp {}.", SAVED.join(", ")))?;
    let stem: String = stem.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(60).collect();
    let stem = stem.trim();
    Ok((format!("{}.{extension}", if stem.is_empty() { "panel" } else { stem }), extension))
}

/// Saves what a panel made (a drawing, say) where the person chooses. The panel only suggests a
/// name; it never learns the path. Returns false when the person cancels.
#[tauri::command]
pub async fn plugin_panel_save(window: Webview, id: String, name: String, data: String) -> Result<bool, String> {
    use base64::Engine;
    main_only(&window)?;
    has_panel(&id)?;
    let (name, extension) = save_name(&name)?;
    if data.len() / 4 * 3 > MAX_SAVED {
        return Err("Tệp panel muốn lưu quá lớn (tối đa 20 MB).".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "Dữ liệu panel gửi không hợp lệ.")?;
    tokio::task::spawn_blocking(move || {
        let Some(path) = rfd::FileDialog::new().set_file_name(&name).add_filter(extension.to_uppercase(), &[extension]).save_file() else {
            return Ok(false);
        };
        // Whatever the person types, the file keeps the type the panel was allowed to write.
        let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension)) { path } else { PathBuf::from(format!("{}.{extension}", path.display())) };
        std::fs::write(&path, bytes).map(|()| true).map_err(|_| format!("Không ghi được {}.", path.display()))
    })
    .await
    .map_err(|_| "Không mở được hộp lưu tệp.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_save_only_plain_names_of_known_types() {
        assert_eq!(save_name("sơ đồ 1.svg").unwrap(), ("sơ đồ 1.svg".into(), "svg"));
        assert_eq!(save_name("..\\..\\x/y.PNG").unwrap().0, "xy.png");
        assert_eq!(save_name("???.md").unwrap().0, "panel.md");
        for bad in ["run.exe", "a.svg.bat", "svg", ""] {
            assert!(save_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn requests_name_a_plugin_and_a_file() {
        assert_eq!(split("/avatar/panel.html"), Some(("avatar", "panel.html")));
        assert_eq!(split("/avatar/lib/three.js"), Some(("avatar", "lib/three.js")));
        assert_eq!(split("/avatar/"), None);
        assert_eq!(split("/avatar"), None);
        assert_eq!(split("/avatar/%2e%2e/x.js"), None, "encoded paths are refused");
    }

    #[test]
    fn the_policy_keeps_a_panel_in_its_own_package() {
        let policy = policy("http://plugin.localhost", "avatar");
        assert!(policy.starts_with("default-src 'none';"));
        assert!(policy.contains("script-src http://plugin.localhost/avatar/;"));
        assert!(policy.contains("connect-src http://plugin.localhost/avatar/ data: blob:;"));
        assert!(!policy.contains("unsafe-eval") && !policy.contains("ipc"));
    }

    #[test]
    fn calls_from_panels_are_foreign() {
        for origin in ["http://plugin.localhost", "https://plugin.localhost", "HTTP://Plugin.Localhost",
            "plugin://localhost", "null", "not a url"] {
            assert!(foreign_caller(Some(origin)), "{origin}");
        }
        for origin in ["http://tauri.localhost", "tauri://localhost", "http://localhost:1420"] {
            assert!(!foreign_caller(Some(origin)), "{origin}");
        }
        assert!(!foreign_caller(None), "postMessage calls carry no Origin and come from the top page");
    }
}
