//! CLI side of the plugin system: the same host and plugin folder as the desktop app
//! (`%APPDATA%\OpenHarness`, or `OPEN_HARNESS_HOME`), with terminal prompts instead of UI.

use crate::safe_terminal;
use harness_plugins::{Context, PluginHost, Services};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();
/// Model for `host.llm.draft`: `--model`, or the model of the running TUI turn.
static MODEL: Mutex<Option<String>> = Mutex::new(None);

struct CliServices;

impl Services for CliServices {
    fn draft(&self, system: &str, prompt: &str) -> Result<String, String> {
        let model = MODEL
            .lock()
            .map_err(|_| "CLI không khả dụng.")?
            .clone()
            .ok_or("Chọn model bằng --model NAME để plugin soạn nháp.")?;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| "Không khởi tạo được Ollama.")?;
        let reply: Value = client
            .post(format!("{}/api/chat", harness_core::ollama::BASE))
            .json(&json!({"model": model, "stream": false, "options": {"num_predict": 512},
                "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]}))
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.json())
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
  open-harness plugins remove <ID>                 Gỡ plugin, cài đặt và bí mật của nó
  open-harness plugins enable|disable <ID>         Bật hoặc tắt plugin
  open-harness plugins config <ID> set <KEY> [VALUE]  Lưu cài đặt (bỏ VALUE để nhập ẩn)
  open-harness plugins config <ID> unset <KEY>     Xoá cài đặt
  open-harness plugins action <ID> <ACTION>        Chạy hành động, ví dụ connect
  open-harness plugins call <TOOL> [--args JSON]   Gọi tool; tool ghi sẽ hỏi Y/N
  open-harness plugins audit <ID>                  Xem lịch sử thao tác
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
        for (name, on) in [("secrets", p.secrets), ("oauth", p.oauth), ("llm", p.llm)] {
            if on {
                grants.push(name.into());
            }
        }
        println!("  quyền: {}", if grants.is_empty() { "không".into() } else { grants.join(", ") });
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
                if !confirm("Cho phép thao tác này? [y/N] ")? {
                    host.record_denied(tool, &args, &ctx);
                    println!("Đã từ chối.");
                    return Ok(1);
                }
            }
            println!("{}", safe_terminal(&host.call_tool(tool, &args, &ctx, approval)?));
        }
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
        _ => return Err(format!("Lệnh plugins không hợp lệ.\n{HELP}")),
    }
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
