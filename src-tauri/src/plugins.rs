//! Desktop side of the plugin system (`crates/harness-plugins`): one shared host,
//! the services plugins get from the app, the Tauri commands behind the Plugin
//! window, and the hooks the agent loop uses to offer plugin tools.

use crate::runtime::Runtime;
use harness_plugins::{Context, PluginHost, Services};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tauri::Webview;

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();

const DRAFT_TOKENS: usize = 512;

struct DesktopServices {
    runtime: Arc<Runtime>,
}

impl Services for DesktopServices {
    fn draft(&self, system: &str, prompt: &str) -> Result<String, String> {
        let model = self.runtime.store.setting("model")?;
        if model.trim().is_empty() {
            return Err("Chọn một model Ollama trong Cài đặt để soạn bản nháp.".into());
        }
        crate::privacy::local_only(&model, "Soạn bản nháp cho plugin")?;
        let _model = self
            .runtime
            .model_gate
            .try_read()
            .map_err(|_| "Cookbook đang chuẩn bị model. Hãy thử lại.")?;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| "Không khởi tạo được Ollama.")?;
        let reply: Value = client
            .post("http://127.0.0.1:11434/api/chat")
            .json(&draft_request(&model, system, prompt))
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.json())
            .map_err(|_| "Ollama chưa trả được bản nháp. Kiểm tra model và thử lại.")?;
        draft_text(&reply)
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        crate::vault_setup::open_external_uri(url).map_err(|_| "Không mở được trình duyệt hệ thống.".into())
    }

    fn surface(&self) -> &'static str {
        "desktop"
    }
}

fn draft_request(model: &str, system: &str, prompt: &str) -> Value {
    json!({
        "model": model, "stream": false, "options": {"num_predict": DRAFT_TOKENS},
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]
    })
}

fn draft_text(reply: &Value) -> Result<String, String> {
    let text = reply["message"]["content"].as_str().unwrap_or_default().trim();
    if text.is_empty() {
        return Err("Model Ollama không trả nội dung.".into());
    }
    Ok(text.to_string())
}

/// Drafts with the selected local model; used by the Report module.
pub(crate) async fn local_draft(runtime: &Runtime, system: &str, prompt: &str) -> Result<String, String> {
    let model = runtime.store.setting("model")?;
    if model.trim().is_empty() {
        return Err("Chọn một model Ollama trong Cài đặt để soạn bản nháp.".into());
    }
    crate::privacy::local_only(&model, "Soạn bản nháp")?;
    let _model = runtime
        .model_gate
        .try_read()
        .map_err(|_| "Cookbook đang chuẩn bị model. Hãy thử lại.")?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "Không khởi tạo được Ollama.")?;
    let failed = |_| "Ollama chưa trả được bản nháp. Kiểm tra model và thử lại.".to_string();
    let reply: Value = client
        .post("http://127.0.0.1:11434/api/chat")
        .json(&draft_request(&model, system, prompt))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(failed)?
        .json()
        .await
        .map_err(failed)?;
    draft_text(&reply)
}

/// Creates the shared host and installs the bundled plugins on first run.
/// Desktop and CLI share `%APPDATA%\OpenHarness` (or `OPEN_HARNESS_HOME`).
pub fn init(runtime: Arc<Runtime>) {
    let host = PluginHost::new(harness_plugins::default_root(), Arc::new(DesktopServices { runtime }));
    if let Err(error) = host.seed() {
        eprintln!("Không cài được plugin dựng sẵn: {error}");
    }
    let _ = HOST.set(Arc::new(host));
}

fn host() -> Option<Arc<PluginHost>> {
    HOST.get().cloned()
}

fn context(session: &str, workspace: Option<&std::path::Path>) -> Context {
    Context {
        session: session.to_string(),
        workspace: workspace.map(|p| p.display().to_string()).unwrap_or_default(),
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce(Arc<PluginHost>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let host = host().ok_or("Hệ plugin chưa sẵn sàng.")?;
    tokio::task::spawn_blocking(move || work(host))
        .await
        .map_err(|_| "Plugin dừng bất thường.".to_string())?
}

// ───────────────────────────── Agent hooks ─────────────────────────────

/// Agents declared by enabled plugins, with the plugin id.
pub fn agents() -> Vec<(String, harness_plugins::manifest::Agent)> {
    host().map(|host| host.agents()).unwrap_or_default()
}

/// Adds the tools of enabled plugins to an agent turn.
pub fn extend_tools(tools: &mut Value) {
    let (Some(host), Some(list)) = (host(), tools.as_array_mut()) else { return };
    list.extend(host.tool_specs());
}

pub fn is_plugin_tool(name: &str) -> bool {
    host().is_some_and(|host| host.tool(name).is_some())
}

pub fn needs_approval(name: &str) -> bool {
    host().and_then(|host| host.needs_approval(name)).unwrap_or(false)
}

pub fn title(name: &str, args: &Value) -> Option<String> {
    host().and_then(|host| host.title(name, args))
}

/// The plugin's own checks (length limits, file names...) before asking the person.
pub async fn validate(name: &str, args: &Value, session: &str, workspace: Option<&std::path::Path>) -> Result<(), String> {
    let (name, args, ctx) = (name.to_string(), args.clone(), context(session, workspace));
    blocking(move |host| host.validate(&name, &args, &ctx)).await
}

/// Runs a plugin tool. The agent loop has already asked for approval when the tool needs it.
pub async fn call(name: &str, args: &Value, session: &str, workspace: Option<&std::path::Path>) -> Result<String, String> {
    let (name, args, ctx) = (name.to_string(), args.clone(), context(session, workspace));
    blocking(move |host| host.call_tool(&name, &args, &ctx, true)).await
}

pub fn record_denied(name: &str, args: &Value, session: &str) {
    if let Some(host) = host() {
        host.record_denied(name, args, &context(session, None));
    }
}

// ───────────────────────────── Commands ─────────────────────────────

fn main_only(window: &Webview) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Plugin chỉ được quản lý từ cửa sổ chính.".into())
    }
}

#[tauri::command]
pub async fn plugin_list(window: Webview) -> Result<Value, String> {
    main_only(&window)?;
    blocking(|host| Ok(json!({"installed": host.list(), "available": host.available(), "root": host.root()}))).await
}

/// Installs from a .zip or a folder. Without `path`, asks for one with the system picker.
#[tauri::command]
pub async fn plugin_install(window: Webview, path: Option<String>, folder: bool) -> Result<Value, String> {
    main_only(&window)?;
    let path = match path.filter(|p| !p.trim().is_empty()) {
        Some(path) => Some(PathBuf::from(path.trim())),
        None => tokio::task::spawn_blocking(move || {
            let dialog = rfd::FileDialog::new().set_title("Chọn plugin Open Harness");
            if folder {
                dialog.pick_folder()
            } else {
                dialog.add_filter("Gói plugin", &["zip"]).pick_file()
            }
        })
        .await
        .map_err(|_| "Không mở được hộp chọn tệp.".to_string())?,
    };
    let Some(path) = path else { return Ok(Value::Null) };
    blocking(move |host| host.install(&path).map(|manifest| json!(manifest))).await
}

#[tauri::command]
pub async fn plugin_install_bundled(window: Webview, id: String) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| host.install_bundled(&id).map(|manifest| json!(manifest))).await
}

#[tauri::command]
pub async fn plugin_remove(window: Webview, id: String) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |host| host.remove(&id)).await
}

#[tauri::command]
pub async fn plugin_set_enabled(window: Webview, id: String, enabled: bool) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |host| host.set_enabled(&id, enabled)).await
}

#[tauri::command]
pub async fn plugin_configure(window: Webview, id: String, key: String, value: Option<String>) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |host| host.configure(&id, &key, value.as_deref())).await
}

#[tauri::command]
pub async fn plugin_action(window: Webview, id: String, action: String, session: String) -> Result<String, String> {
    main_only(&window)?;
    blocking(move |host| host.action(&id, &action, &context(&session, None))).await
}

#[tauri::command]
pub async fn plugin_audit(window: Webview, id: String) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| Ok(json!(host.audit(&id)))).await
}
