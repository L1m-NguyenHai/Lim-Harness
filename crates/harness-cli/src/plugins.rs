//! CLI side of the plugin system: the same host and plugin folder as the desktop app
//! (`%APPDATA%\OpenHarness`, or `OPEN_HARNESS_HOME`), with terminal prompts instead of UI.

use crate::safe_terminal;
use harness_plugins::{Context, PluginHost, Services};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();
/// Model for `host.llm.draft`: `--model`, or the model of the running TUI turn.
static MODEL: Mutex<Option<String>> = Mutex::new(None);
/// While the TUI owns the screen, plugin log lines go here instead of stderr.
static LOG_SINK: Mutex<Option<std::sync::mpsc::Sender<String>>> = Mutex::new(None);

struct CliServices;

impl Services for CliServices {
    fn draft(&self, system: &str, prompt: &str) -> Result<String, String> {
        let model = MODEL
            .lock()
            .map_err(|_| "CLI không khả dụng.")?
            .clone()
            .ok_or("Chọn model bằng --model NAME để plugin soạn nháp.")?;
        if crate::privacy::online(&model) {
            return Err("Soạn bản nháp cho plugin chỉ chạy với model trên máy; model đang chọn chạy online.".into());
        }
        if harness_core::providers::server::own(&model) {
            return Err("Soạn bản nháp cho plugin chỉ chạy với model Ollama trên máy; model đang chọn thuộc một máy chủ tự nhập.".into());
        }
        let request = json!({"model": model, "stream": false, "options": {"num_predict": 512},
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]});
        let reply = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Không khởi tạo được Ollama.")?
            .block_on(async { harness_core::ollama::Ollama::new()?.chat(&request, Duration::from_secs(120)).await })
            .map_err(|_| "Ollama chưa trả được bản nháp.")?;
        match reply["message"]["content"].as_str().map(str::trim) {
            Some(text) if !text.is_empty() => Ok(text.to_string()),
            _ => Err("Model Ollama không trả nội dung.".into()),
        }
    }

    /// Prints the URL (it may be needed on another device) and tries the system browser.
    fn open_url(&self, url: &str) -> Result<(), String> {
        eprintln!("Mở trong trình duyệt: {}", safe_terminal(url));
        #[cfg(windows)]
        let opened = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
        #[cfg(target_os = "macos")]
        let opened = std::process::Command::new("open").arg(url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let opened = std::process::Command::new("xdg-open").arg(url).spawn();
        if opened.is_err() {
            eprintln!("Không tự mở được trình duyệt; hãy mở URL ở trên.");
        }
        Ok(())
    }

    fn surface(&self) -> &'static str {
        "cli"
    }

    fn log(&self, plugin: &str, message: &str) {
        if let Some(sink) = LOG_SINK.lock().ok().and_then(|sink| sink.clone()) {
            let _ = sink.send(safe_terminal(message));
            return;
        }
        eprintln!("{} {} · {}", chrono::Local::now().format("%H:%M:%S"), safe_terminal(plugin), safe_terminal(message));
    }

    /// `host.chat`: one answer from the plugin's model, else `--model`, else the workspace's.
    /// Runs on a plugin thread, so it gets its own small runtime.
    fn complete(&self, _conversation: &str, model: Option<&str>, messages: &[Value]) -> Result<(String, String), String> {
        // Each answer masks with a new shield, so no placeholder outlives its own request.
        let model = match model {
            Some(model) => model.to_string(),
            None => MODEL
                .lock()
                .map_err(|_| "CLI không khả dụng.")?
                .clone()
                .ok_or("Chọn model: open-harness plugins listen ID --model NAME, hoặc /model trong Discord.")?,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Không khởi tạo được lượt hỏi model.")?;
        let text = runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(300), answer(&model, messages))
                .await
                .map_err(|_| "Model trả lời quá 5 phút.".to_string())?
        })?;
        Ok((text, model))
    }
}

/// Accounts of the model providers, kept so a ChatGPT access token is reused.
fn accounts() -> &'static crate::connect::Accounts {
    static ACCOUNTS: OnceLock<crate::connect::Accounts> = OnceLock::new();
    ACCOUNTS.get_or_init(crate::connect::Accounts::system)
}

/// A chat answer without tools. An online model gets the masked request and the answer
/// is restored on this machine, as in a CLI turn.
pub async fn answer(model: &str, messages: &[Value]) -> Result<String, String> {
    let ollama = harness_core::ollama::Ollama::new()?;
    let backend = accounts().backend(&ollama, model).await?;
    let shield = crate::privacy::online(model).then(crate::privacy::shield);
    answer_with(&backend, model, messages, shield.as_ref()).await
}

pub(crate) async fn answer_with(
    backend: &harness_core::providers::Backend<'_>,
    model: &str,
    messages: &[Value],
    shield: Option<&harness_privacy::Shield>,
) -> Result<String, String> {
    use futures_util::StreamExt;
    let mut request = if backend.is_local() || harness_core::providers::server::own(model) {
        json!({"model": model, "messages": messages, "stream": true, "options": {"num_ctx": 8192, "num_predict": 1536}})
    } else {
        json!({"model": model, "messages": messages, "stream": true, "options": {"num_predict": 4096}})
    };
    let mut restore = None;
    if let Some(shield) = shield {
        shield.protect_request("plugin", &mut request).await?;
        restore = Some(shield.restorer("plugin"));
    }
    let stream = backend.stream(&request).await?;
    futures_util::pin_mut!(stream);
    let mut text = String::new();
    while let Some(frame) = stream.next().await {
        let mut frame = frame?;
        if let Some(restore) = restore.as_mut() {
            restore.frame(&mut frame);
        }
        if let Some(content) = frame["message"]["content"].as_str() {
            text.push_str(content);
            if text.len() > 64_000 {
                return Err("Câu trả lời của model quá dài.".into());
            }
        }
    }
    Ok(text)
}

/// The shared host; installs the bundled plugins on first use.
pub fn host(model: Option<&str>) -> Arc<PluginHost> {
    let host = HOST.get_or_init(|| {
        let services = Arc::new(CliServices);
        let host = PluginHost::new(harness_plugins::default_root(), services);
        if let Err(error) = host.seed() {
            eprintln!("Không cài được plugin dựng sẵn: {}", safe_terminal(&error));
        }
        Arc::new(host)
    });
    if let (Some(model), Ok(mut slot)) = (model, MODEL.lock()) {
        *slot = Some(model.to_string());
    }
    Arc::clone(host)
}

/// The model `host.chat` falls back to (the TUI's current model).
pub fn set_model(model: &str) {
    if let Ok(mut slot) = MODEL.lock() {
        *slot = (!model.trim().is_empty()).then(|| model.to_string());
    }
}

/// Enabled plugins with a background part, for `/<id>bot`: (id, name).
pub fn listeners() -> Vec<(String, String)> {
    if cfg!(test) {
        return Vec::new();
    }
    host(None)
        .list()
        .into_iter()
        .filter(|plugin| plugin.enabled && plugin.error.is_none())
        .filter_map(|plugin| {
            let manifest = plugin.manifest?;
            manifest.listener.as_ref()?;
            Some((plugin.id, manifest.name))
        })
        .collect()
}

/// `/plugins` rows: installed (on/off) then bundled ones not installed.
pub fn rows() -> Vec<(String, String, String)> {
    let host = host(None);
    let mut rows: Vec<(String, String, String)> = host
        .list()
        .into_iter()
        .map(|plugin| {
            let (name, version) = plugin.manifest.as_ref().map_or((plugin.id.clone(), String::new()), |m| (m.name.clone(), m.version.clone()));
            let bot = plugin.manifest.as_ref().is_some_and(|m| m.listener.is_some());
            let (mark, state, word) = if plugin.error.is_some() {
                ("○", "off", "lỗi")
            } else if plugin.enabled {
                ("✓", "on", "bật")
            } else {
                ("○", "off", "tắt")
            };
            let extra = if bot && plugin.enabled { format!(" · /{}bot", plugin.id) } else { String::new() };
            (plugin.id, format!("{mark} {name} {version} · {word}{extra}"), state.to_string())
        })
        .collect();
    rows.extend(host.available().into_iter().map(|item| (item.id, format!("+ {} {} · chưa cài", item.name, item.version), "available".to_string())));
    rows
}

/// Turns a plugin on or off, removes it, or installs a bundled one. Returns what happened.
pub fn act(id: &str, action: &str) -> Result<String, String> {
    let host = host(None);
    match action {
        "enable" => host.set_enabled(id, true).map(|()| format!("Đã bật plugin {id}.")),
        "disable" => host.set_enabled(id, false).map(|()| format!("Đã tắt plugin {id}.")),
        "remove" => host.remove(id).map(|()| format!("Đã gỡ plugin {id} cùng cài đặt và token của nó.")),
        "install" => host.install_bundled(id).map(|m| format!("Đã cài {} {}.", m.name, m.version)),
        _ => Err("Thao tác plugin không hợp lệ.".into()),
    }
}

/// Installs a plugin from a .zip or a folder.
pub fn install(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("Dùng /plugins install ĐƯỜNG_DẪN tới tệp .zip hoặc thư mục plugin.".into());
    }
    host(None).install(Path::new(path)).map(|m| format!("Đã cài {} {}.", m.name, m.version))
}

/// A plugin's background part started from the TUI (`/discordbot`). Its log lines and state
/// go to the TUI as notices and a status-line label.
pub struct Background {
    listening: Arc<Mutex<Option<harness_plugins::Listening>>>,
    watcher: tokio::task::JoinHandle<()>,
}

fn listener_label(state: &Value) -> Option<String> {
    let bot = state["bot"].as_str().map(|b| format!(" · {b}")).unwrap_or_default();
    match state["state"].as_str()? {
        "running" => Some(format!("đang chạy{bot}")),
        "connecting" => Some("đang kết nối".into()),
        "error" => Some("lỗi".into()),
        _ => None,
    }
}

impl Background {
    pub fn start(id: &str, name: &str, root: &Path, model: &str, ui: tokio::sync::mpsc::Sender<crate::tui::Update>) -> Result<Self, String> {
        use crate::tui::Update;
        let host = host(Some(model).filter(|m| !m.is_empty()));
        let (sink, lines) = std::sync::mpsc::channel::<String>();
        *LOG_SINK.lock().map_err(|_| "CLI không khả dụng.")? = Some(sink);
        let listening = match host.listen(id, &context(root), Arc::new(AtomicBool::new(false))) {
            Ok(listening) => Arc::new(Mutex::new(Some(listening))),
            Err(error) => {
                *LOG_SINK.lock().map_err(|_| "CLI không khả dụng.")? = None;
                return Err(error);
            }
        };
        let shared = listening.clone();
        let id = id.to_string();
        let name = name.replace(' ', "-");
        let watcher = tokio::spawn(async move {
            let mut shown: Option<String> = Some(format!("{name} đang kết nối"));
            let _ = ui.send(Update::Bot(shown.clone())).await;
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                while let Ok(line) = lines.try_recv() {
                    let _ = ui.send(Update::Notice(format!("Bot {name}: {line}"))).await;
                }
                let finished = shared.lock().ok().is_some_and(|l| l.as_ref().is_none_or(|l| l.is_finished()));
                if finished {
                    let taken = shared.lock().ok().and_then(|mut l| l.take());
                    let ended = match taken {
                        Some(mut listening) => tokio::task::spawn_blocking(move || listening.join()).await.unwrap_or(Ok(())),
                        None => Ok(()),
                    };
                    if let Ok(mut sink) = LOG_SINK.lock() {
                        *sink = None;
                    }
                    let _ = ui.send(Update::Bot(None)).await;
                    let message = match ended {
                        Ok(()) => format!("Bot {name}: đã dừng."),
                        Err(error) => format!("Bot {name}: dừng vì lỗi: {}", safe_terminal(&error)),
                    };
                    let _ = ui.send(Update::Notice(message)).await;
                    return;
                }
                let label = listener_label(&host.stored(&id, "listener")).map(|state| format!("{name} {state}"));
                if label.is_some() && label != shown {
                    shown = label;
                    let _ = ui.send(Update::Bot(shown.clone())).await;
                }
            }
        });
        Ok(Self { listening, watcher })
    }

    pub fn running(&self) -> bool {
        !self.watcher.is_finished()
    }

    pub fn id(&self) -> Option<String> {
        self.listening.lock().ok().and_then(|l| l.as_ref().map(|l| l.id().to_string()))
    }

    /// Asks the bot to stop and waits for it (up to 10 s); the watcher reports the end.
    pub async fn stop(self) -> Result<(), String> {
        let taken = self.listening.lock().ok().and_then(|mut l| l.take());
        let result = match taken {
            Some(mut listening) => tokio::task::spawn_blocking(move || listening.stop(Duration::from_secs(10)))
                .await
                .map_err(|_| "Bot dừng bất thường.".to_string())?,
            None => Ok(()),
        };
        // The watcher sees the empty slot, clears the status line and says it stopped.
        let _ = tokio::time::timeout(Duration::from_secs(2), self.watcher).await;
        result
    }
}

pub fn context(root: &Path) -> Context {
    Context { session: "cli".into(), workspace: root.display().to_string() }
}

// ───────────────────────────── Agent hooks ─────────────────────────────

/// Plugin tools for a turn. Without Build mode only tools that need no approval are offered.
pub fn specs(build: bool) -> Vec<Value> {
    // Unit tests must not read or seed the person's real plugin folder.
    if cfg!(test) {
        return Vec::new();
    }
    let host = host(None);
    host.tool_specs()
        .into_iter()
        .filter(|spec| {
            build || !host.needs_approval(spec["function"]["name"].as_str().unwrap_or_default()).unwrap_or(true)
        })
        .collect()
}

pub fn is_tool(name: &str) -> bool {
    !cfg!(test) && host(None).tool(name).is_some()
}

// ───────────────────────────── Commands ─────────────────────────────

pub const HELP: &str = "  open-harness plugins list                        Xem plugin đã cài
  open-harness plugins install <ZIP|THƯ MỤC>       Cài hoặc cập nhật plugin
  open-harness plugins restore <ID>                Cài lại plugin dựng sẵn đã gỡ
  open-harness plugins base                        Cài các plugin cơ bản còn thiếu
  open-harness plugins remove <ID>                 Gỡ plugin, cài đặt và bí mật của nó
  open-harness plugins enable|disable <ID>         Bật hoặc tắt plugin
  open-harness plugins config <ID> set <KEY> [VALUE]  Lưu cài đặt (bỏ VALUE để nhập ẩn)
  open-harness plugins config <ID> unset <KEY>     Xoá cài đặt
  open-harness plugins action <ID> <ACTION>        Chạy hành động, ví dụ connect
  open-harness plugins call <TOOL> [--args JSON]   Gọi tool; tool ghi sẽ hỏi Y/N
  open-harness plugins listen <ID> [--model M]     Chạy phần nền của plugin (bot Discord), Ctrl+C dừng
  open-harness plugins audit <ID>                  Xem lịch sử thao tác
  open-harness plugins egress <ID>                 Xem dữ liệu plugin đã gửi ra ngoài
  open-harness plugins new <ID> [THƯ MỤC]          Tạo plugin mới từ mẫu
  open-harness plugins validate <THƯ MỤC|ZIP>      Kiểm tra plugin như lúc cài
  open-harness plugins pack <THƯ MỤC> [-o ZIP]     Kiểm tra rồi đóng gói .zip
";

/// Author commands need no installed plugins and no host.
fn kit_command(args: &[&str]) -> Option<Result<u8, String>> {
    use harness_plugins::kit;
    let report = |inspection: &kit::Inspection| {
        let m = &inspection.manifest;
        println!("{} {} ({}) hợp lệ.", safe_terminal(&m.name), safe_terminal(&m.version), m.id);
        println!("  {} tệp, {} byte · export: {}", inspection.files.len(), inspection.bytes(), inspection.exports.join(", "));
        println!("  {} tool, {} hành động, {} cài đặt, {} agent", m.tools.len(), m.actions.len(), m.settings.len(), m.agents.len());
        let p = &m.permissions;
        let mut grants: Vec<String> = p.http.clone();
        grants.extend(p.ws.iter().cloned());
        for (name, on) in [("secrets", p.secrets), ("oauth", p.oauth), ("llm", p.llm), ("chat", p.chat)] {
            if on {
                grants.push(name.into());
            }
        }
        println!("  quyền: {}", if grants.is_empty() { "không".into() } else { grants.join(", ") });
        if let Some(listener) = &m.listener {
            println!("  chạy nền: {} (open-harness plugins listen {})", safe_terminal(&listener.label), m.id);
        }
    };
    let result = match args {
        ["new", id] | ["new", id, _] => {
            let dir = args.get(2).map_or_else(|| PathBuf::from(id), PathBuf::from);
            kit::scaffold(id, &dir).map(|()| {
                println!("Đã tạo plugin {id} ở {}.", dir.display());
                println!("Sửa plugin.json và main.js, rồi: open-harness plugins validate {}", dir.display());
                0
            })
        }
        ["validate", path] => kit::inspect(Path::new(path)).map(|inspection| {
            report(&inspection);
            0
        }),
        ["pack", dir] | ["pack", dir, "-o" | "--out", _] => {
            let dir = Path::new(dir);
            let out = match args.get(3) {
                Some(out) => PathBuf::from(out),
                None => {
                    let name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()));
                    PathBuf::from(format!("{}.zip", name.unwrap_or_else(|| "plugin".into())))
                }
            };
            kit::pack(dir, &out).map(|inspection| {
                report(&inspection);
                println!("Đã đóng gói {}.", out.display());
                0
            })
        }
        _ => return None,
    };
    Some(result)
}

pub fn command(args: &[&str], root: &Path, model: Option<&str>) -> Result<u8, String> {
    if let Some(result) = kit_command(args) {
        return result;
    }
    let host = host(model);
    let ctx = context(root);
    match args {
        ["list"] | [] => {
            let installed = host.list();
            if installed.is_empty() {
                println!("Chưa có plugin nào.");
            }
            for plugin in installed {
                let state = if plugin.error.is_some() { "lỗi" } else if plugin.enabled { "bật" } else { "tắt" };
                let (name, version) = plugin
                    .manifest
                    .as_ref()
                    .map(|m| (m.name.as_str(), m.version.as_str()))
                    .unwrap_or((plugin.id.as_str(), "?"));
                let account = plugin.status["account"].as_str().filter(|_| plugin.status["connected"] == true);
                println!(
                    "{:<10} {} {} · {}{}",
                    safe_terminal(&plugin.id),
                    safe_terminal(name),
                    safe_terminal(version),
                    state,
                    account.map(|a| format!(" · {}", safe_terminal(a))).unwrap_or_default()
                );
                if let Some(error) = &plugin.error {
                    println!("           {}", safe_terminal(error));
                }
                for tool in plugin.manifest.iter().flat_map(|m| &m.tools) {
                    println!(
                        "           {}{}",
                        safe_terminal(&tool.name),
                        if tool.approval { " (cần duyệt)" } else { "" }
                    );
                }
                for agent in plugin.manifest.iter().flat_map(|m| &m.agents) {
                    println!("           agent {} · {} (base {})", safe_terminal(&agent.id), safe_terminal(&agent.name), agent.base);
                }
            }
            for item in host.available() {
                println!("{:<10} {} {} · chưa cài (plugins restore {})", item.id, item.name, item.version, item.id);
            }
        }
        ["install", path] => {
            let manifest = host.install(Path::new(path))?;
            println!("Đã cài {} {}.", safe_terminal(&manifest.name), safe_terminal(&manifest.version));
        }
        ["restore", id] => {
            let manifest = host.install_bundled(id)?;
            println!("Đã cài lại {} {}.", manifest.name, manifest.version);
        }
        ["base"] => {
            let added = host.install_base()?;
            if added.is_empty() {
                println!("Bộ plugin cơ bản đã có đủ.");
            }
            for manifest in added {
                println!("Đã cài {} {}.", manifest.name, manifest.version);
            }
        }
        ["remove", id] => {
            host.remove(id)?;
            println!("Đã gỡ {}.", safe_terminal(id));
        }
        ["enable", id] => host.set_enabled(id, true)?,
        ["disable", id] => host.set_enabled(id, false)?,
        ["config", id, "set", key] => {
            let value = hidden(&format!("{key}: "))?;
            host.configure(id, key, Some(&value))?;
            println!("Đã lưu {}.", safe_terminal(key));
        }
        ["config", id, "set", key, value] => {
            host.configure(id, key, Some(value))?;
            println!("Đã lưu {}.", safe_terminal(key));
        }
        ["config", id, "unset", key] => {
            host.configure(id, key, None)?;
            println!("Đã xoá {}.", safe_terminal(key));
        }
        ["action", id, action] => println!("{}", safe_terminal(&host.action(id, action, &ctx)?)),
        ["call", tool, rest @ ..] => {
            let args: Value = match rest {
                [] => json!({}),
                ["--args", text] => serde_json::from_str(text).map_err(|_| "--args phải là JSON object.")?,
                _ => return Err("Dùng plugins call TOOL [--args JSON].".into()),
            };
            if !args.is_object() {
                return Err("--args phải là JSON object.".into());
            }
            let approval = host.needs_approval(tool).ok_or("Không có tool này trong plugin đang bật.")?;
            host.validate(tool, &args, &ctx)?;
            if approval {
                let title = host.title(tool, &args).unwrap_or_else(|| tool.to_string());
                println!("{}", safe_terminal(&title));
                println!("{}", safe_terminal(&serde_json::to_string_pretty(&args).unwrap_or_default()));
                if let Some((_, Some(warning))) = host.review(tool, &args, &ctx) {
                    println!("{}", safe_terminal(&warning));
                }
                if !confirm("Cho phép thao tác này? [y/N] ")? {
                    host.record_denied(tool, &args, &ctx);
                    println!("Đã từ chối.");
                    return Ok(1);
                }
            }
            println!("{}", safe_terminal(&host.call_tool(tool, &args, &ctx, approval)?));
        }
        ["listen", id] => return listen(&host, id, &ctx),
        ["audit", id] => {
            for entry in host.audit(id).into_iter().take(30) {
                println!(
                    "{} · {} · {}",
                    entry["at"],
                    safe_terminal(entry["outcome"].as_str().unwrap_or_default()),
                    safe_terminal(entry["title"].as_str().unwrap_or_default())
                );
            }
        }
        ["egress", id] => {
            for entry in host.egress(id).into_iter().take(30) {
                let kinds: Vec<&str> = entry["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                println!(
                    "{} · {} · {} {} · {} byte{} · {}",
                    entry["at"],
                    if entry["outcome"] == "blocked" { "đã chặn" } else { "đã gửi" },
                    safe_terminal(entry["method"].as_str().unwrap_or_default()),
                    safe_terminal(entry["origin"].as_str().unwrap_or_default()),
                    entry["bytes"],
                    if kinds.is_empty() { String::new() } else { format!(" · có {}", kinds.join(", ")) },
                    safe_terminal(entry["via"].as_str().unwrap_or_default()),
                );
            }
        }
        _ => return Err(format!("Lệnh plugins không hợp lệ.\n{HELP}")),
    }
    Ok(0)
}

/// Runs a plugin's listener in the foreground until it ends or Ctrl+C.
fn listen(host: &harness_plugins::PluginHost, id: &str, ctx: &Context) -> Result<u8, String> {
    let stop = Arc::new(AtomicBool::new(false));
    // Runs inside spawn_blocking, so the runtime's signal handling is reachable.
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        let flag = stop.clone();
        runtime.spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                flag.store(true, Ordering::SeqCst);
            }
        });
    }
    let mut running = host.listen(id, ctx, stop.clone())?;
    let model = MODEL.lock().ok().and_then(|m| m.clone());
    eprintln!(
        "Đang chạy {} · model mặc định: {} · Ctrl+C để dừng.",
        safe_terminal(id),
        model.as_deref().map(safe_terminal).unwrap_or_else(|| "chưa chọn (--model NAME)".into())
    );
    while !running.is_finished() && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(200));
    }
    if stop.load(Ordering::SeqCst) {
        eprintln!("Đang dừng…");
        running.stop(Duration::from_secs(10))?;
        eprintln!("Đã dừng.");
        return Ok(0);
    }
    running.join()?;
    Ok(0)
}

fn confirm(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err("Tool cần duyệt chỉ chạy được khi có người trả lời trong terminal.".into());
    }
    eprint!("{question}");
    io::stderr().flush().ok();
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes" | "có" | "co"))
}

/// Reads a secret without echoing it. Piped input is read as one line.
fn hidden(prompt: &str) -> Result<String, String> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    if !io::stdin().is_terminal() {
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_string());
    }
    eprint!("{prompt}");
    io::stderr().flush().ok();
    crossterm::terminal::enable_raw_mode().map_err(|e| e.to_string())?;
    let mut value = String::new();
    let result = loop {
        match event::read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err("Đã huỷ.".to_string()),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break Err("Đã huỷ.".to_string()),
                KeyCode::Backspace => {
                    value.pop();
                }
                KeyCode::Char(c) => value.push(c),
                _ => {}
            },
            Ok(Event::Paste(text)) => value.push_str(&text),
            Ok(_) => {}
            Err(error) => break Err(error.to_string()),
        }
    };
    let _ = crossterm::terminal::disable_raw_mode();
    eprintln!();
    result.map(|()| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn plugin_chat_masks_what_leaves_and_restores_the_answer() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut data = Vec::new();
            let mut chunk = [0; 8192];
            loop {
                let n = socket.read(&mut chunk).unwrap();
                data.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&data).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if data.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let body: String = [
                json!({"choices":[{"delta":{"content":"Gửi tới [EMA"}}]}),
                json!({"choices":[{"delta":{"content":"IL_1] nhé."},"finish_reason":"stop"}]}),
            ]
            .iter()
            .map(|e| format!("data: {e}\n\n"))
            .chain(["data: [DONE]\n\n".to_string()])
            .collect();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8_lossy(&data).to_string()
        });
        harness_privacy::network::isolate_for_tests();
        let backend = harness_core::providers::Backend::Remote {
            client: reqwest::Client::new(),
            route: harness_core::providers::Route { base, api: harness_core::providers::Api::ChatCompletions, model: "big-pickle".into() },
            token: "k".into(),
        };
        let shield = harness_privacy::Shield::new(None);
        let messages = [json!({"role": "system", "content": "Bạn là bot."}), json!({"role": "user", "content": "Email của tôi là an@example.test"})];
        let text = answer_with(&backend, "opencode:big-pickle", &messages, Some(&shield)).await.unwrap();
        let sent = server.join().unwrap();
        assert!(!sent.contains("an@example.test") && sent.contains("[EMAIL_1]"), "{sent}");
        assert!(!sent.contains("\"tools\""), "chat only: {sent}");
        assert_eq!(text, "Gửi tới an@example.test nhé.");
    }
}
