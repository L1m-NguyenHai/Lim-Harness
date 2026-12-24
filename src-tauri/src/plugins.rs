//! Desktop side of the plugin system (`crates/harness-plugins`): one shared host,
//! the services plugins get from the app, the Tauri commands behind the Plugin
//! window, and the hooks the agent loop uses to offer plugin tools.

use crate::runtime::Runtime;
use harness_plugins::{Context, Listening, PluginHost, Services};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc, Mutex, OnceLock},
    time::Duration,
};
use tauri::Webview;

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();

const DRAFT_TOKENS: usize = 512;
const LOG_LINES: usize = 50;

/// Listeners the person started from the Plugin window, their last lines and errors.
#[derive(Default)]
struct Background {
    running: HashMap<String, Listening>,
    logs: HashMap<String, VecDeque<String>>,
    errors: HashMap<String, String>,
}

fn background() -> &'static Mutex<Background> {
    static BACKGROUND: OnceLock<Mutex<Background>> = OnceLock::new();
    BACKGROUND.get_or_init(Mutex::default)
}

struct DesktopServices {
    runtime: Arc<Runtime>,
}

impl Services for DesktopServices {
    fn draft(&self, system: &str, prompt: &str) -> Result<String, String> {
        tauri::async_runtime::block_on(local_draft(&self.runtime, system, prompt))
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        crate::vault_setup::open_external_uri(url).map_err(|_| "Không mở được trình duyệt hệ thống.".into())
    }

    fn surface(&self) -> &'static str {
        "desktop"
    }

    fn log(&self, plugin: &str, message: &str) {
        let line = format!("{} {}", chrono::Local::now().format("%H:%M:%S"), message);
        if let Ok(mut state) = background().lock() {
            let lines = state.logs.entry(plugin.to_string()).or_default();
            lines.push_back(line);
            while lines.len() > LOG_LINES {
                lines.pop_front();
            }
        }
    }

    /// `host.chat` on the desktop: an Ollama model (local or -cloud), through the privacy
    /// filter when it runs online. Other providers' models run from the CLI.
    fn complete(&self, conversation: &str, model: Option<&str>, messages: &[Value]) -> Result<(String, String), String> {
        let model = match model {
            Some(model) => model.to_string(),
            None => self.runtime.store.setting("model")?,
        };
        if model.trim().is_empty() {
            return Err("Chọn một model trong Cài đặt, hoặc dùng /model trong Discord.".into());
        }
        if harness_core::providers::split(&model).is_some() {
            return Err("Bot trên desktop dùng model Ollama (trên máy hoặc -cloud). Model của nhà cung cấp khác chạy được với CLI: open-harness plugins listen discord.".into());
        }
        let runtime = self.runtime.clone();
        let conversation = conversation.to_string();
        tauri::async_runtime::block_on(async move {
            let _model = runtime.model_gate.try_read().map_err(|_| "Cookbook đang chuẩn bị model. Hãy thử lại.")?;
            let request = json!({"model": model, "stream": false, "messages": messages,
                "options": {"num_ctx": 8192, "num_predict": 1536}});
            let session = privacy_session(&conversation);
            let reply = crate::privacy::post_chat(&runtime, &session, request, Duration::from_secs(300))
                .await
                .map_err(|error| format!("Model chưa trả lời: {error}."))?;
            let text = draft_text(&reply)?;
            Ok((text, model))
        })
    }

    fn known(&self, session: &str, text: &str) -> Vec<harness_privacy::Kind> {
        self.runtime.privacy.shield.known(session, text)
    }

    fn forget(&self, conversation: &str) {
        self.runtime.privacy.shield.forget(&privacy_session(conversation));
    }
}

/// The privacy session of one `host.chat` conversation: placeholders are numbered and
/// restored within it alone, never across Discord threads or people.
fn privacy_session(conversation: &str) -> String {
    format!("plugin-chat\u{1f}{conversation}")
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

/// Drafts with the selected local model, for plugins and the Report module.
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
    let reply = runtime.ollama.chat(&draft_request(&model, system, prompt), Duration::from_secs(120)).await
        .map_err(|_| "Ollama chưa trả được bản nháp. Kiểm tra model và thử lại.")?;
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

pub(crate) fn host() -> Option<Arc<PluginHost>> {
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

/// Whether the message names a plugin or MCP server among the offered `tools`, or one of their
/// tools ("tra kho" for `mcpkho_tra_kho`). With or without accents, whole words only.
pub fn named(question: &str, tools: &Value) -> bool {
    let Some(host) = host() else { return false };
    tools.as_array().into_iter().flatten()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .any(|name| host.tool(name).is_some_and(|(plugin, _)| says(question, &plugin.name, name)))
}

fn says(question: &str, plugin: &str, tool: &str) -> bool {
    let plain = |text: &str| format!(" {} ", harness_memory::memory::normalize(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let asked = plain(question);
    let action = tool.split_once('_').map_or("", |(_, action)| action);
    // One word of a tool name ("read", "list") is too common to mean the tool.
    plugin.chars().any(char::is_alphanumeric) && asked.contains(&plain(plugin)) || action.contains('_') && asked.contains(&plain(action))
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

/// What the approval card of an MCP tool shows: every argument, and a warning about private values.
pub fn review(name: &str, args: &Value, session: &str) -> Option<Value> {
    let (args, warning) = host()?.review(name, args, &context(session, None))?;
    Some(json!({"args": args, "warning": warning}))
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

/// Adds the base plugins that are not installed yet; returns their names.
#[tauri::command]
pub async fn plugin_install_base(window: Webview) -> Result<Vec<String>, String> {
    main_only(&window)?;
    blocking(|host| Ok(host.install_base()?.into_iter().map(|manifest| manifest.name).collect())).await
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

/// The program and arguments a command line would run, shown before anything runs.
#[tauri::command]
pub async fn mcp_preview(window: Webview, command: String) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| host.mcp_preview(&command)).await
}

/// Runs the confirmed command once and returns the server's tools; nothing is saved yet.
#[tauri::command]
pub async fn mcp_probe(window: Webview, spec: harness_plugins::mcp::ServerSpec) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| host.mcp_probe(spec)).await
}

#[tauri::command]
pub async fn mcp_cancel(window: Webview) -> Result<(), String> {
    main_only(&window)?;
    blocking(|host| { host.mcp_cancel(); Ok(()) }).await
}

/// Adds the server just read, offering the model the tools in `on`.
#[tauri::command]
pub async fn mcp_add(window: Webview, on: Vec<String>) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| host.mcp_add(&on).map(|manifest| json!(manifest))).await
}

#[tauri::command]
pub async fn mcp_set_tools(window: Webview, id: String, on: Vec<String>) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |host| host.mcp_set_tools(&id, &on)).await
}

/// Ends the running MCP servers; the next approved call starts one again.
pub fn stop_servers() {
    if let Some(host) = host() {
        host.stop_servers();
    }
}

/// Starts a plugin's background part (the Discord bot) for as long as the app runs.
#[tauri::command]
pub async fn plugin_listen_start(window: Webview, id: String, session: String) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |host| {
        let mut state = background().lock().map_err(|_| "Plugin không khả dụng.")?;
        if state.running.get(&id).is_some_and(|running| !running.is_finished()) {
            return Err("Phần chạy nền đang chạy.".into());
        }
        if let Some(mut old) = state.running.remove(&id) {
            let _ = old.join();
        }
        state.errors.remove(&id);
        state.logs.remove(&id);
        let listening = host.listen(&id, &context(&session, None), Arc::new(AtomicBool::new(false)))?;
        state.running.insert(id, listening);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn plugin_listen_stop(window: Webview, id: String) -> Result<(), String> {
    main_only(&window)?;
    blocking(move |_| {
        let running = background().lock().map_err(|_| "Plugin không khả dụng.")?.running.remove(&id);
        match running {
            Some(mut running) => running.stop(Duration::from_secs(10)),
            None => Ok(()),
        }
    })
    .await
}

/// Whether each listener runs, how it ended, its last lines and what it reports.
#[tauri::command]
pub async fn plugin_listen_status(window: Webview) -> Result<Value, String> {
    main_only(&window)?;
    blocking(|host| {
        let mut state = background().lock().map_err(|_| "Plugin không khả dụng.")?;
        let finished: Vec<String> = state.running.iter().filter(|(_, l)| l.is_finished()).map(|(id, _)| id.clone()).collect();
        for id in finished {
            if let Some(mut listening) = state.running.remove(&id) {
                if let Err(error) = listening.join() {
                    state.errors.insert(id, error);
                }
            }
        }
        let mut ids: Vec<String> = state.running.keys().chain(state.errors.keys()).chain(state.logs.keys()).cloned().collect();
        ids.sort();
        ids.dedup();
        let mut out = Map::new();
        for id in ids {
            out.insert(id.clone(), json!({
                "running": state.running.contains_key(&id),
                "error": state.errors.get(&id),
                "logs": state.logs.get(&id).map(|lines| lines.iter().collect::<Vec<_>>()).unwrap_or_default(),
                "listener": host.stored(&id, "listener"),
            }));
        }
        Ok(Value::Object(out))
    })
    .await
}

/// Stops every listener when the app exits.
pub fn stop_listeners() {
    let running: Vec<Listening> = match background().lock() {
        Ok(mut state) => state.running.drain().map(|(_, l)| l).collect(),
        Err(_) => return,
    };
    for mut listening in running {
        let _ = listening.stop(Duration::from_secs(3));
    }
}

#[tauri::command]
pub async fn plugin_egress(window: Webview, id: String) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| Ok(json!(host.egress(&id)))).await
}

#[tauri::command]
pub async fn plugin_audit(window: Webview, id: String) -> Result<Value, String> {
    main_only(&window)?;
    blocking(move |host| Ok(json!(host.audit(&id)))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires local Ollama; LIM_DRAFT_MODEL (default granite4:3b)"]
    fn drafts_with_a_local_model_live() {
        let dir = std::env::temp_dir().join(format!("lim-draft-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Arc::new(Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap());
        runtime.store.set_setting("model", &std::env::var("LIM_DRAFT_MODEL").unwrap_or_else(|_| "granite4:3b".into())).unwrap();
        let services = DesktopServices { runtime: runtime.clone() };
        assert!(!services.draft("Answer with one short sentence.", "Say hello.").unwrap().is_empty());
        runtime.store.set_setting("model", "gpt-oss:120b-cloud").unwrap();
        assert!(services.draft("a", "b").unwrap_err().contains("online"), "an online model never drafts");
    }
}

#[cfg(test)]
mod naming_tests {
    #[test]
    fn a_message_names_a_plugin_or_its_tool() {
        for (question, plugin, tool, expected) in [
            ("tra kho xem còn bao nhiêu tai nghe", "Kho thử", "mcpkho_tra_kho", true),
            ("chạy tool hỏng trong kho thử", "Kho thử", "mcpkho_hong", true),
            ("ghi vào notion giúp tớ", "Notion", "notion_append", true),
            ("read this", "Files", "mcpfiles_read", false),
            ("thời tiết hôm nay", "Kho thử", "mcpkho_tra_kho", false),
            ("notional", "Notion", "notion_append", false),
            ("gì vậy", "???", "mcp_x", false),
        ] {
            assert_eq!(super::says(question, plugin, tool), expected, "{question}");
        }
    }
}
