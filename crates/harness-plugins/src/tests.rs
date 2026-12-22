//! Host tests: registry lifecycle, sandbox permissions, approval gating and the
//! bundled Discord plugin against a local mock of the Discord API.

use super::*;
use secrets::SecretStore;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::Mutex as StdMutex,
    time::Duration,
};

struct TestServices;

impl Services for TestServices {
    fn draft(&self, _: &str, prompt: &str) -> Result<String, String> {
        Ok(format!("nháp: {prompt}"))
    }
    fn open_url(&self, _: &str) -> Result<(), String> {
        Err("không mở trình duyệt trong test".into())
    }
    fn surface(&self) -> &'static str {
        "cli"
    }
    fn log(&self, _: &str, _: &str) {}
    fn complete(&self, _: &str, model: Option<&str>, messages: &[Value]) -> Result<(String, String), String> {
        let last = messages.last().and_then(|m| m["content"].as_str()).unwrap_or_default();
        Ok((format!("trả lời: {last}"), model.unwrap_or("test-model").to_string()))
    }
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp() -> Temp {
    let dir = std::env::temp_dir().join(format!("oh-plugins-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

fn host(root: &Path) -> (PluginHost, Arc<secrets::MemorySecrets>) {
    harness_privacy::network::isolate_for_tests();
    let secrets = Arc::new(secrets::MemorySecrets::default());
    (PluginHost::with_secrets(root.to_path_buf(), Arc::new(TestServices), secrets.clone()), secrets)
}

fn write_plugin(dir: &Path, manifest: Value, source: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("main.js"), source).unwrap();
}

fn manifest(id: &str, permissions: Value, tools: Value) -> Value {
    json!({"id": id, "name": id, "version": "1.0.0", "api": 1,
           "permissions": permissions, "actions": [{"id": "run", "label": "Chạy"}], "tools": tools})
}

/// Installs every bundled plugin, as a person adding them all would.
fn install_all(host: &PluginHost) {
    for bundled in BUNDLED {
        host.install_bundled(bundled.id).unwrap();
    }
}

#[test]
fn panels_serve_only_their_package_files_while_enabled() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    let mut with_panel = manifest("avatar", json!({}), json!([]));
    with_panel["panel"] = json!({"entry": "panel.html", "title": "Avatar", "cues": ["happy"]});
    let plugin = dir.0.join("plugins").join("avatar");
    write_plugin(&plugin, with_panel, "export {};");
    std::fs::write(plugin.join("panel.html"), "<p>hi</p>").unwrap();
    std::fs::write(plugin.join("model.vrm"), "glb").unwrap();
    let panels = host.panels();
    assert_eq!(panels.len(), 1);
    assert_eq!((panels[0].0.as_str(), panels[0].1.cues.as_slice()), ("avatar", &["happy".to_string()][..]));
    let (bytes, mime) = host.panel_file("avatar", "panel.html").unwrap();
    assert_eq!((bytes.as_slice(), mime), (&b"<p>hi</p>"[..], "text/html; charset=utf-8"));
    for path in ["../avatar/panel.html", "model.vrm", "plugin.json/../panel.html", "missing.js"] {
        assert!(host.panel_file("avatar", path).is_err(), "{path} should not be served");
    }
    // Picked files are remembered per plugin and key.
    let picked = dir.0.join("me.vrm");
    host.panel_remember("avatar", "model", &picked).unwrap();
    assert_eq!(host.panel_picked("avatar", "model"), Some(picked));
    assert!(host.panel_picked("avatar", "other").is_none());
    assert!(host.panel_remember("avatar", "../x", &dir.0).is_err());
    host.set_enabled("avatar", false).unwrap();
    assert!(host.panels().is_empty());
    assert!(host.panel_file("avatar", "panel.html").is_err());
}

#[test]
fn agents_come_from_enabled_plugins_only() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    let mut with_agent = manifest("helper", json!({}), json!([]));
    with_agent["agents"] = json!([{"id": "helper_notes", "name": "Ghi chú", "base": "chat", "instructions": "Trả lời bằng gạch đầu dòng."}]);
    write_plugin(&dir.0.join("plugins").join("helper"), with_agent, "export function action() { return 'ok'; }");
    let agents = host.agents();
    assert_eq!(agents.len(), 1);
    assert_eq!((agents[0].0.as_str(), agents[0].1.id.as_str()), ("helper", "helper_notes"));
    host.set_enabled("helper", false).unwrap();
    assert!(host.agents().is_empty());
}

#[test]
fn bundled_plugins_wait_to_be_added_then_update_and_can_be_removed() {
    let dir = temp();
    let (host, secrets) = host(&dir.0);
    // Nothing is installed on its own: bundled plugins are only offered.
    host.seed().unwrap();
    assert!(host.list().is_empty());
    let offered: Vec<String> = host.available().into_iter().map(|p| p.id).collect();
    assert_eq!(offered, ["roles", "diagram", "discord", "slack", "gdrive", "jira", "avatar"]);
    assert!(host.tool_specs().is_empty());

    install_all(&host);
    let ids: Vec<String> = host.list().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["avatar", "diagram", "discord", "gdrive", "jira", "roles", "slack"]);
    for info in host.list() {
        assert!(info.error.is_none(), "{}: {:?}", info.id, info.error);
        // Only plugins with an account have a status() to report.
        if info.manifest.unwrap().category == Some(manifest::Category::Connect) {
            assert_eq!(info.status["connected"], false);
        }
    }
    // A bundled panel is installed with its page and script.
    assert!(host.panel_file("avatar", "panel.html").unwrap().0.starts_with(b"<!doctype html>"));
    assert!(host.panel_file("avatar", "panel.js").unwrap().0.len() > 100_000);
    assert!(host.available().is_empty());
    assert!(host.tool_specs().len() >= 8);

    // An installed bundled plugin is refreshed when the app ships another version.
    let manifest = dir.0.join("plugins/discord/plugin.json");
    let older = std::fs::read_to_string(&manifest).unwrap().replace("\"version\": \"2.0.1\"", "\"version\": \"1.0.0\"");
    std::fs::write(&manifest, older).unwrap();
    host.seed().unwrap();
    assert!(std::fs::read_to_string(&manifest).unwrap().contains("\"version\": \"2.0.1\""));

    host.configure("discord", "token", Some("secret-token-value-123456")).unwrap();
    assert!(secrets.get("OpenHarness/Plugins/discord/token").unwrap().is_some());
    host.remove("discord").unwrap();
    assert!(secrets.get("OpenHarness/Plugins/discord/token").unwrap().is_none());
    assert!(!dir.0.join("plugins/discord").exists());
    assert!(host.tool("discord_send").is_none());

    // A removed bundled plugin stays removed until the person installs it again.
    host.seed().unwrap();
    assert!(!dir.0.join("plugins/discord").exists());
    assert_eq!(host.available()[0].id, "discord");
    host.install_bundled("discord").unwrap();
    assert!(host.tool("discord_send").is_some());
}

#[test]
fn the_base_set_installs_at_once_and_respects_what_was_turned_off() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    host.install_bundled("roles").unwrap();
    host.set_enabled("roles", false).unwrap();
    let added: Vec<String> = host.install_base().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(added, ["diagram", "avatar"]);
    assert!(!host.list().iter().find(|p| p.id == "roles").unwrap().enabled);
    // Plugins that need an account are the person's own choice.
    assert!(host.available().iter().all(|p| p.category == Some(manifest::Category::Connect)));
    assert!(host.install_base().unwrap().is_empty());
}

/// What every plugin shipped with the app must meet (docs/plugins.md, "Tiêu chuẩn plugin đi kèm").
#[test]
fn bundled_plugins_meet_the_shipping_rules() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docs = std::fs::read_to_string(repo.join("docs/plugins.md")).unwrap();
    for bundled in BUNDLED {
        let id = bundled.id;
        // The same checks as `plugins validate`: size, icon, module loads, exports.
        let dir = temp();
        std::fs::create_dir_all(&dir.0).unwrap();
        for (path, text) in [("plugin.json", bundled.manifest), ("main.js", bundled.source), ("icon.svg", bundled.icon)].iter().chain(bundled.files) {
            std::fs::write(dir.0.join(path), text).unwrap();
        }
        let m = kit::inspect(&dir.0).unwrap_or_else(|e| panic!("{id}: {e}")).manifest;
        assert_eq!(m.id, id);
        assert!(m.category.is_some(), "{id}: thiếu category");
        assert!(!m.icon.is_empty() && !m.author.is_empty() && m.description.chars().count() >= 30, "{id}: thiếu icon, tác giả hoặc mô tả");
        assert!(docs.contains(&format!("| `{id}` |")), "{id}: chưa có trong bảng plugin của docs/plugins.md");

        // Rights it asks for are rights it uses.
        let used = |call: &str| bundled.source.contains(call);
        for (asked, call) in [
            (!m.permissions.http.is_empty(), "host.http."),
            (m.permissions.secrets, "host.secrets."),
            (m.permissions.oauth, "host.oauth."),
            (m.permissions.llm, "host.llm."),
            (!m.permissions.ws.is_empty(), "host.ws."),
            (m.permissions.chat, "host.chat."),
        ] {
            assert_eq!(asked, used(call), "{id}: quyền khai báo không khớp với {call} trong mã");
        }
        if m.category == Some(manifest::Category::Base) {
            assert!(!m.settings.iter().any(|s| s.required), "{id}: plugin cơ bản phải dùng được khi chưa cài đặt gì");
            assert!(!m.permissions.oauth, "{id}: plugin cơ bản không cần đăng nhập");
        } else {
            assert!(m.actions.iter().any(|a| a.id == "connect"), "{id}: plugin kết nối cần hành động connect");
        }
        for tool in &m.tools {
            assert!(!tool.title.is_empty() && tool.description.chars().count() >= 20, "{id}: {} thiếu tiêu đề hoặc mô tả", tool.name);
        }
    }
}

#[test]
fn disabled_plugins_offer_no_tools() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    install_all(&host);
    host.set_enabled("slack", false).unwrap();
    assert!(host.tool("slack_send").is_none());
    assert!(!host.tool_specs().iter().any(|spec| spec["function"]["name"] == "slack_read"));
    assert!(host.action("slack", "connect", &Context::default()).is_err());
    host.set_enabled("slack", true).unwrap();
    assert!(host.tool("slack_send").is_some());
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, body) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
    }
    buffer.into_inner()
}

#[test]
fn installs_from_zip_and_rejects_escaping_paths() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    let manifest = manifest("echo", json!({}), json!([{"name": "echo_say", "description": "Nhắc lại",
        "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}}]));
    let good = dir.0.join("echo.zip");
    std::fs::write(&good, zip(&[
        ("echo/plugin.json", &manifest.to_string()),
        ("echo/main.js", "export function tool(name, args) { return 'echo: ' + args.text; }"),
    ]))
    .unwrap();
    assert_eq!(host.install(&good).unwrap().id, "echo");
    let out = host.call_tool("echo_say", &json!({"text": "xin chào"}), &Context::default(), false).unwrap();
    assert_eq!(out, "echo: xin chào");

    let bad = dir.0.join("bad.zip");
    std::fs::write(&bad, zip(&[
        ("plugin.json", &manifest.to_string()),
        ("main.js", "export function tool() {}"),
        ("../evil.js", "x"),
    ]))
    .unwrap();
    assert!(host.install(&bad).is_err());
    assert!(!dir.0.join("evil.js").exists());
}

#[test]
fn sandbox_enforces_permissions_and_time() {
    let dir = temp();
    let (mut host, _) = host(&dir.0);
    host.set_budget(Duration::from_millis(500));
    write_plugin(
        &dir.0.join("plugins/probe"),
        manifest("probe", json!({"http": ["https://example.com"]}), json!([])),
        r#"
        export function action(id) {
          if (id === "run") {
            const results = [];
            for (const attempt of [
              () => host.http.fetch("https://other.example.org/x"),
              () => host.secrets.get("token"),
              () => host.llm.draft({ prompt: "x" }),
              () => host.oauth.relayPost({ setting: "relay", path: "/x", body: {} }),
            ]) {
              try { attempt(); results.push("allowed"); } catch (error) { results.push(error.message); }
            }
            host.config.set("seen", 1);
            return results.join(" | ");
          }
        }
        export function status() { while (true) {} }
        "#,
    );
    let out = host.action("probe", "run", &Context::default()).unwrap();
    assert!(!out.contains("allowed"), "{out}");
    assert!(out.contains("other.example.org"));
    assert!(out.contains("secrets"));
    assert!(out.contains("llm"));
    assert!(out.contains("oauth"));
    assert!(dir.0.join("plugin-data/probe/config.json").exists());

    let info = host.list().into_iter().find(|p| p.id == "probe").unwrap();
    assert_eq!(info.error.as_deref(), Some("Plugin chạy quá thời gian cho phép."));
}

/// A tiny HTTP/1.1 server that answers by path and records what it got.
struct Mock {
    origin: String,
    seen: Arc<StdMutex<Vec<String>>>,
}

fn mock(routes: Vec<(&'static str, &'static str, Value)>) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" || header.is_empty() {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut parts = line.split_whitespace();
            let method = parts.next().unwrap_or_default().to_string();
            let target = parts.next().unwrap_or_default().to_string();
            log.lock().unwrap().push(format!("{method} {target} {}", String::from_utf8_lossy(&body)));
            let path = target.split('?').next().unwrap_or_default();
            let reply = routes
                .iter()
                .find(|(m, p, _)| *m == method && *p == path)
                .map(|(_, _, value)| value.to_string());
            let (status, body) = match reply {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", "{}".to_string()),
            };
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Mock { origin, seen }
}

#[test]
fn discord_plugin_reads_and_sends_after_approval() {
    const CHANNEL: &str = "123456789012345678";
    const GUILD: &str = "223456789012345678";
    let server = mock(vec![
        ("GET", "/api/v10/users/@me", json!({"id": "323456789012345678", "username": "lim-bot", "bot": true})),
        ("GET", "/api/v10/channels/123456789012345678", json!({"id": CHANNEL, "guild_id": GUILD, "type": 0, "name": "chung"})),
        ("GET", "/api/v10/guilds/223456789012345678", json!({"id": GUILD, "name": "Nhóm đồ án"})),
        ("GET", "/api/v10/applications/@me", json!({"flags": 1 << 19})),
        ("GET", "/api/v10/channels/123456789012345678/messages", json!([
            {"content": "tin mới", "author": {"username": "b"}},
            {"content": "tin cũ", "author": {"username": "a"}}
        ])),
        ("POST", "/api/v10/channels/123456789012345678/messages", json!({"id": "423456789012345678"})),
    ]);
    let dir = temp();
    let (mut host, _) = host(&dir.0);
    host.override_origin("https://discord.com", &server.origin);
    install_all(&host);
    host.configure("discord", "token", Some("abcdefghijklmnopqrstuvwxyz.123")).unwrap();

    let message = host.action("discord", "connect", &Context::default()).unwrap();
    assert!(message.contains("lim-bot"), "{message}");
    let info = host.list().into_iter().find(|p| p.id == "discord").unwrap();
    assert_eq!(info.status["account"], "lim-bot");
    assert_eq!(info.secrets_set, ["token"]);

    let read = host.call_tool("discord_read", &json!({"channel": CHANNEL}), &Context::default(), false).unwrap();
    assert_eq!(read, "Nhóm đồ án / #chung\na: tin cũ\nb: tin mới");

    let args = json!({"channel": CHANNEL, "content": "Chào cả nhóm"});
    assert_eq!(host.needs_approval("discord_send"), Some(true));
    assert_eq!(host.title("discord_send", &args).unwrap(), format!("Gửi tin Discord tới kênh {CHANNEL}"));
    let before = server.seen.lock().unwrap().len();
    assert!(host.call_tool("discord_send", &args, &Context::default(), false).is_err());
    assert_eq!(server.seen.lock().unwrap().len(), before, "unapproved call must not reach the network");

    assert!(host.validate("discord_send", &json!({"channel": CHANNEL, "content": "x".repeat(2001)}), &Context::default()).is_err());
    let sent = host.call_tool("discord_send", &args, &Context::default(), true).unwrap();
    assert!(sent.contains(&format!("https://discord.com/channels/{GUILD}/{CHANNEL}/423456789012345678")), "{sent}");
    let posted = server.seen.lock().unwrap().iter().any(|line| {
        line.starts_with("POST") && line.contains("\"allowed_mentions\":{\"parse\":[]}") && line.contains("Chào cả nhóm")
    });
    assert!(posted);

    host.record_denied("discord_send", &args, &Context::default());
    let audit = host.audit("discord");
    assert_eq!(audit[0]["outcome"], "denied");
    assert_eq!(audit[1]["outcome"], "done");
}

#[test]
fn slack_plugin_checks_channel_and_mentions() {
    let server = mock(vec![
        ("GET", "/api/conversations.info", json!({"ok": true, "channel": {"name": "chung", "is_channel": true, "is_private": false, "is_member": true}})),
        ("GET", "/api/conversations.history", json!({"ok": true, "messages": [{"text": "mới", "user": "U2"}, {"text": "cũ", "user": "U1"}]})),
        ("POST", "/api/chat.postMessage", json!({"ok": true, "ts": "1700000000.000100"})),
    ]);
    let dir = temp();
    let (mut host, secrets) = host(&dir.0);
    host.override_origin("https://slack.com", &server.origin);
    install_all(&host);
    secrets.set("OpenHarness/Plugins/slack/session", &json!({"access": "xoxp-test", "refresh": null, "expires": null}).to_string()).unwrap();
    let ctx = Context::default();
    assert_eq!(host.call_tool("slack_read", &json!({"channel": "C0123456789"}), &ctx, false).unwrap(), "#chung\nU1: cũ\nU2: mới");
    assert!(host.validate("slack_send", &json!({"channel": "C0123456789", "text": "Chào <!channel>"}), &ctx).is_err());
    let sent = host.call_tool("slack_send", &json!({"channel": "C0123456789", "text": "Chào nhóm"}), &ctx, true).unwrap();
    assert!(sent.contains("https://app.slack.com/archives/C0123456789/p1700000000000100"), "{sent}");
}

#[test]
fn jira_plugin_reads_adf_and_comments() {
    let server = mock(vec![
        ("GET", "/oauth/token/accessible-resources", json!([{"id": "site-1", "name": "lim", "url": "https://lim.atlassian.net"}])),
        ("GET", "/ex/jira/site-1/rest/api/3/issue/DEMO-1", json!({"key": "DEMO-1", "fields": {
            "summary": "Sửa lỗi", "status": {"name": "Đang làm"},
            "description": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Mô tả"}]}]}}})),
        ("POST", "/ex/jira/site-1/rest/api/3/issue/DEMO-1/comment", json!({"id": "10001"})),
    ]);
    let dir = temp();
    let (mut host, secrets) = host(&dir.0);
    host.override_origin("https://api.atlassian.com", &server.origin);
    install_all(&host);
    secrets.set("OpenHarness/Plugins/jira/session", &json!({"access": "t", "refresh": null, "expires": null}).to_string()).unwrap();
    let ctx = Context::default();
    let read = host.call_tool("jira_read", &json!({"issue": "demo-1"}), &ctx, false).unwrap();
    // Same output as the old Rust adf_text: a paragraph opens with a line break.
    assert_eq!(read, "DEMO-1 · Sửa lỗi\nTrạng thái: Đang làm\n\nMô tả");
    let sent = host.call_tool("jira_comment", &json!({"issue": "DEMO-1", "body": "Dòng 1\n\nDòng 3"}), &ctx, true).unwrap();
    assert!(sent.contains("https://lim.atlassian.net/browse/DEMO-1?focusedCommentId=10001"), "{sent}");
    let posted = server.seen.lock().unwrap().iter().any(|line| line.starts_with("POST") && line.contains(r#"{"type":"paragraph","content":[]}"#));
    assert!(posted, "empty lines become empty ADF paragraphs");
}

#[test]
fn icons_come_from_the_package_or_fall_back() {
    assert_eq!(manifest::icon_mime("icon.svg"), Some("image/svg+xml"));
    assert_eq!(manifest::icon_mime("assets/Logo.PNG"), Some("image/png"));
    for bad in ["../icon.svg", "/icon.svg", "C:icon.png", r"a\icon.png", "icon.exe", "assets//x.svg"] {
        assert!(manifest::icon_mime(bad).is_none(), "{bad}");
    }
    let mut bad = manifest("bad", json!({}), json!([]));
    bad["icon"] = json!("../../secret.png");
    assert!(Manifest::parse(&bad.to_string()).is_err());

    let dir = temp();
    let (host, _) = host(&dir.0);
    install_all(&host);
    let discord = host.list().into_iter().find(|p| p.id == "discord").unwrap();
    assert!(discord.icon.as_deref().is_some_and(|icon| icon.starts_with("data:image/svg+xml;base64,")));
    assert_eq!(discord.manifest.unwrap().author, "Open Harness");
    host.remove("slack").unwrap();
    assert!(host.available().iter().any(|a| a.id == "slack" && a.icon.is_some()));

    // No icon declared, or a declared file that is missing: the UI uses its default icon.
    write_plugin(&dir.0.join("plugins").join("plain"), manifest("plain", json!({}), json!([])), "export function action() {}");
    let mut missing = manifest("missing", json!({}), json!([]));
    missing["icon"] = json!("icon.png");
    write_plugin(&dir.0.join("plugins").join("missing"), missing, "export function action() {}");
    let list = host.list();
    for id in ["plain", "missing"] {
        let plugin = list.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.error.is_none() && plugin.icon.is_none(), "{id}");
    }
}


fn listener_manifest(id: &str) -> Value {
    json!({"id": id, "name": id, "version": "1.0.0", "api": 1,
           "permissions": {"ws": ["wss://gateway.example.com"], "chat": true},
           "listener": {"label": "Chạy bot"}})
}

#[test]
fn a_listener_holds_a_socket_asks_the_model_and_stops_on_request() {
    let dir = temp();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (got, replies) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        socket.send(tungstenite::Message::text("xin chào bot")).unwrap();
        if let Ok(tungstenite::Message::Text(text)) = socket.read() {
            got.send(text.to_string()).unwrap();
        }
        // Wait for the plugin's close after stop.
        loop {
            match socket.read() {
                Ok(tungstenite::Message::Close(frame)) => {
                    got.send(format!("close {}", frame.map(|f| u16::from(f.code)).unwrap_or(0))).unwrap();
                    let _ = socket.flush();
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    write_plugin(
        &dir.0.join("plugins/bot"),
        listener_manifest("bot"),
        r#"export async function listen(ctx) {
            const h = host.ws.connect("wss://gateway.example.com/?v=10");
            for (;;) {
                const event = host.ws.recv(h, 2000);
                if (event.stop) { host.ws.close(h, 1000); return "stopped"; }
                if (event.closed) throw new Error("closed " + event.code);
                if (event.text) {
                    const job = host.chat.start({ conversation: "c1", text: event.text });
                    let answer = host.chat.result(job);
                    while (answer.pending) { if (host.sleep(20)) return "stopped"; answer = host.chat.result(job); }
                    host.ws.send(h, ctx.surface + "|" + answer.model + "|" + answer.text);
                    const again = host.chat.ask({ conversation: "c1", regenerate: true });
                    if (again.text !== answer.text) throw new Error("regenerate: " + again.text);
                }
            }
        }"#,
    );
    let (mut host, _) = host(&dir.0);
    host.override_origin("wss://gateway.example.com", &format!("ws://{address}"));
    let stop = Arc::new(AtomicBool::new(false));
    let mut running = host.listen("bot", &Context::default(), stop.clone()).unwrap();
    assert_eq!(replies.recv_timeout(Duration::from_secs(10)).unwrap(), "cli|test-model|trả lời: xin chào bot");
    // Runs past the 60 s budget? Host calls keep extending it; here, stop is enough.
    assert!(!running.is_finished());
    running.stop(Duration::from_secs(5)).unwrap();
    assert_eq!(replies.recv_timeout(Duration::from_secs(5)).unwrap(), "close 1000");
    server.join().unwrap();
    let audit = host.audit("bot");
    assert_eq!(audit[0]["outcome"], "stopped");
    assert_eq!(audit[1]["outcome"], "started");
}

#[test]
fn listeners_need_permissions_and_a_spinning_script_is_cut_off() {
    let dir = temp();
    let mut no_chat = listener_manifest("quiet");
    no_chat["permissions"] = json!({});
    write_plugin(
        &dir.0.join("plugins/quiet"),
        no_chat,
        r#"export function listen() {
            let errors = [];
            try { host.ws.connect("wss://gateway.example.com/"); } catch (e) { errors.push(e.message); }
            try { host.chat.ask({ conversation: "c", text: "x" }); } catch (e) { errors.push(e.message); }
            try { host.chat.start({ conversation: "c", text: "x" }); } catch (e) { errors.push(e.message); }
            throw new Error(errors.join(" | "));
        }"#,
    );
    write_plugin(&dir.0.join("plugins/spin"), listener_manifest("spin"), "export function listen() { for (;;) {} }");
    write_plugin(&dir.0.join("plugins/plain"), manifest("plain", json!({}), json!([])), "export function action() { return 'ok'; }");
    let (mut host, _) = host(&dir.0);
    host.set_budget(Duration::from_millis(300));
    let error = host.listen("quiet", &Context::default(), Arc::new(AtomicBool::new(false))).unwrap().join().unwrap_err();
    assert!(error.contains("chưa khai quyền ws") && error.contains("quyền chat"), "{error}");
    let error = host.listen("spin", &Context::default(), Arc::new(AtomicBool::new(false))).unwrap().join().unwrap_err();
    assert!(error.contains("quá thời gian"), "{error}");
    assert!(host.listen("plain", &Context::default(), Arc::new(AtomicBool::new(false))).is_err());
}

/// HTTP mock that answers every request through `route(method, path)` and logs it.
fn router(route: impl Fn(&str, &str) -> Value + Send + 'static) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut length = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).is_err() || header == "\r\n" || header.is_empty() {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let mut parts = line.split_whitespace();
            let method = parts.next().unwrap_or_default().to_string();
            let target = parts.next().unwrap_or_default().to_string();
            let path = target.split('?').next().unwrap_or_default().to_string();
            log.lock().unwrap().push(format!("{method} {path} {}", String::from_utf8_lossy(&body)));
            let body = route(&method, &path).to_string();
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Mock { origin, seen }
}

/// A scripted Discord Gateway: sends HELLO on each connection, then whatever the test
/// queues; answers heartbeats; reports every payload the client sends.
struct Gateway {
    origin: String,
    send: std::sync::mpsc::Sender<Value>,
    got: std::sync::mpsc::Receiver<Value>,
}

fn gateway() -> Gateway {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("ws://{}", listener.local_addr().unwrap());
    let (send, commands) = std::sync::mpsc::channel::<Value>();
    let (report, got) = std::sync::mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let Ok(mut socket) = tungstenite::accept(stream) else { continue };
            socket.get_ref().set_read_timeout(Some(Duration::from_millis(50))).unwrap();
            socket.send(tungstenite::Message::text(json!({"op": 10, "d": {"heartbeat_interval": 45000}}).to_string())).unwrap();
            loop {
                while let Ok(command) = commands.try_recv() {
                    socket.send(tungstenite::Message::text(command.to_string())).unwrap();
                }
                match socket.read() {
                    Ok(tungstenite::Message::Text(text)) => {
                        let payload: Value = serde_json::from_str(&text).unwrap();
                        if payload["op"] == 1 {
                            socket.send(tungstenite::Message::text(json!({"op": 11}).to_string())).unwrap();
                        } else {
                            report.send(payload).unwrap();
                        }
                    }
                    Ok(tungstenite::Message::Close(frame)) => {
                        report.send(json!({"closed": frame.map(|f| u16::from(f.code))})).unwrap();
                        let _ = socket.flush();
                        break;
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => break,
                }
            }
        }
    });
    Gateway { origin, send, got }
}

fn wait_for(seen: &Arc<StdMutex<Vec<String>>>, what: impl Fn(&str) -> bool) -> String {
    let until = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(line) = seen.lock().unwrap().iter().find(|line| what(line)) {
            return line.clone();
        }
        assert!(std::time::Instant::now() < until, "not seen; log:\n{}", seen.lock().unwrap().join("\n"));
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn discord_bot_answers_mentions_dms_commands_and_buttons_then_resumes() {
    const BOT: &str = "300000000000000001";
    const APP: &str = "300000000000000002";
    const OWNER: &str = "300000000000000003";
    const STRANGER: &str = "300000000000000004";
    const GUILD: &str = "300000000000000005";
    const CHANNEL: &str = "300000000000000006";
    const MESSAGE: &str = "300000000000000007";
    const THREAD: &str = "300000000000000008";
    const DM: &str = "300000000000000009";
    let token_one = "a".repeat(70);
    let token_two = "b".repeat(70);
    let rest = router(move |method, path| match (method, path) {
        ("GET", "/api/v10/users/@me") => json!({"id": BOT, "username": "lim-bot", "bot": true}),
        ("GET", "/api/v10/applications/@me") => json!({"id": APP, "owner": {"id": OWNER}, "flags": 1 << 19}),
        ("GET", "/api/v10/gateway/bot") => json!({"url": "wss://gateway.discord.gg"}),
        ("GET", p) if p == format!("/api/v10/channels/{CHANNEL}") => json!({"id": CHANNEL, "type": 0}),
        ("POST", p) if p.ends_with("/threads") => json!({"id": THREAD, "type": 11}),
        ("POST", p) if p.ends_with("/messages") => json!({"id": "399999999999999999"}),
        _ => json!({}),
    });
    let gw = gateway();
    let dir = temp();
    let (mut host, _) = host(&dir.0);
    host.override_origin("https://discord.com", &rest.origin);
    host.override_origin("wss://gateway.discord.gg", &gw.origin);
    install_all(&host);
    host.configure("discord", "token", Some("abcdefghijklmnopqrstuvwxyz.123")).unwrap();
    let mut running = host.listen("discord", &Context::default(), Arc::new(AtomicBool::new(false))).unwrap();

    let next = |op: u64| loop {
        let payload = gw.got.recv_timeout(Duration::from_secs(15)).expect("gateway payload");
        if payload["op"] == op {
            break payload;
        }
    };
    let identify = next(2);
    assert_eq!(identify["d"]["intents"], 1 | (1 << 9) | (1 << 12) | (1 << 15));
    assert_eq!(identify["d"]["token"], "abcdefghijklmnopqrstuvwxyz.123");
    let dispatch = |s: u64, t: &str, d: Value| gw.send.send(json!({"op": 0, "s": s, "t": t, "d": d})).unwrap();
    dispatch(1, "READY", json!({"session_id": "sess", "resume_gateway_url": "wss://gateway.discord.gg",
        "user": {"id": BOT, "username": "lim-bot"}, "application": {"id": APP}, "guilds": [{"id": GUILD}]}));
    let mention = |id: &str, author: &str, text: &str| json!({"id": id, "type": 0, "channel_id": CHANNEL, "guild_id": GUILD,
        "author": {"id": author, "username": "người"}, "content": format!("<@{BOT}> {text}"), "mentions": [{"id": BOT}]});
    dispatch(2, "MESSAGE_CREATE", mention("300000000000000010", STRANGER, "spam"));
    dispatch(3, "MESSAGE_CREATE", mention(MESSAGE, OWNER, "2+2 bằng mấy?"));
    dispatch(4, "MESSAGE_CREATE", json!({"id": "300000000000000011", "type": 0, "channel_id": DM,
        "author": {"id": OWNER, "username": "chủ"}, "content": "chào", "mentions": []}));
    dispatch(5, "INTERACTION_CREATE", json!({"id": "300000000000000012", "application_id": APP, "type": 2, "token": token_one,
        "channel_id": CHANNEL, "guild_id": GUILD, "member": {"user": {"id": OWNER, "username": "chủ"}},
        "data": {"name": "ask", "options": [{"name": "question", "value": "hỏi bằng lệnh"}]}}));

    wait_for(&rest.seen, |l| l.starts_with(&format!("PUT /api/v10/applications/{APP}/commands")) && l.contains("\"ask\""));
    let thread = wait_for(&rest.seen, |l| l.starts_with(&format!("POST /api/v10/channels/{CHANNEL}/messages/{MESSAGE}/threads")));
    assert!(thread.contains("2+2 bằng mấy?"), "{thread}");
    let answer = wait_for(&rest.seen, |l| l.starts_with(&format!("POST /api/v10/channels/{THREAD}/messages")) && l.contains("trả lời: 2+2"));
    assert!(answer.contains(&format!("oh:regen:{THREAD}")) && answer.contains("\"parse\":[]") && answer.contains("test-model"), "{answer}");
    let direct = wait_for(&rest.seen, |l| l.starts_with(&format!("POST /api/v10/channels/{DM}/messages")) && l.contains("trả lời: chào"));
    assert!(direct.contains("300000000000000011"), "a DM answer replies to the question: {direct}");
    wait_for(&rest.seen, |l| l.starts_with(&format!("POST /api/v10/interactions/300000000000000012/{token_one}/callback")) && l.contains("\"type\":5"));
    wait_for(&rest.seen, |l| l.starts_with(&format!("PATCH /api/v10/webhooks/{APP}/{token_one}/messages/@original")) && l.contains("trả lời: hỏi bằng lệnh"));
    assert!(!rest.seen.lock().unwrap().iter().any(|l| l.contains("spam")), "a stranger gets no answer");

    // "Answer again" under the thread's answer asks the same question again.
    dispatch(6, "INTERACTION_CREATE", json!({"id": "300000000000000013", "application_id": APP, "type": 3, "token": token_two,
        "channel_id": THREAD, "guild_id": GUILD, "member": {"user": {"id": OWNER, "username": "chủ"}},
        "data": {"custom_id": format!("oh:regen:{THREAD}")}}));
    wait_for(&rest.seen, |l| l.starts_with(&format!("PATCH /api/v10/webhooks/{APP}/{token_two}/messages/@original")) && l.contains("trả lời: 2+2"));

    // Discord asks for a reconnect: the bot resumes its session on a new connection.
    gw.send.send(json!({"op": 7, "d": null})).unwrap();
    let resume = next(6);
    assert_eq!(resume["d"]["session_id"], "sess");
    assert_eq!(resume["d"]["seq"], 6);

    running.stop(Duration::from_secs(5)).unwrap();
    let info = host.list().into_iter().find(|p| p.id == "discord").unwrap();
    assert_eq!(info.status["listener"]["state"], "stopped");
    assert_eq!(info.status["listener"]["bot"], "lim-bot");
    // Logs and the audit never carry an interaction token.
    assert!(!std::fs::read_to_string(dir.0.join("plugin-data/discord/audit.jsonl")).unwrap().contains(&token_one));
}

#[test]
fn discord_answers_are_split_at_lines_and_keep_code_fences() {
    let bundled = BUNDLED.iter().find(|b| b.id == "discord").unwrap();
    let manifest = Manifest::parse(bundled.manifest).unwrap();
    let dir = temp();
    let (host, _) = host(&dir.0);
    let text = format!("Mở đầu\n```rust\n{}\n```\nKết thúc", (0..40).map(|i| format!("let x{i} = {i};")).collect::<Vec<_>>().join("\n"));
    let parts = runtime::invoke(host.env(manifest, bundled.source.into()), "chunks", vec![json!(text), json!(200)], false).unwrap().unwrap();
    let parts: Vec<String> = serde_json::from_value(parts).unwrap();
    assert!(parts.len() > 2);
    for part in &parts {
        assert!(part.chars().count() <= 200, "{part}");
        assert_eq!(part.matches("```").count() % 2, 0, "fences balanced in: {part}");
    }
    assert!(parts[1].starts_with("```rust"));
    assert_eq!(parts.join("\n").matches("let x").count(), 40);
}

#[test]
fn discord_bot_waits_out_a_network_outage_but_not_a_missing_token() {
    let dir = temp();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let (mut host, _) = host(&dir.0);
    host.override_origin("https://discord.com", &format!("http://{closed}"));
    install_all(&host);
    let error = host.listen("discord", &Context::default(), Arc::new(AtomicBool::new(false))).unwrap().join().unwrap_err();
    assert!(error.contains("bot token"), "{error}");
    host.configure("discord", "token", Some("abcdefghijklmnopqrstuvwxyz.123")).unwrap();
    let mut running = host.listen("discord", &Context::default(), Arc::new(AtomicBool::new(false))).unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while host.list().into_iter().find(|p| p.id == "discord").unwrap().status["listener"]["state"] != "connecting" {
        assert!(std::time::Instant::now() < until, "the bot should be retrying");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!running.is_finished());
    running.stop(Duration::from_secs(5)).unwrap();
    let info = host.list().into_iter().find(|p| p.id == "discord").unwrap();
    assert_eq!(info.status["listener"]["state"], "stopped");
}

#[test]
fn unreviewed_requests_carrying_private_values_stay_here_and_every_request_is_logged() {
    let server = mock(vec![("GET", "/find", json!({"ok": true})), ("POST", "/post", json!({"ok": true}))]);
    let dir = temp();
    let (mut host, _) = host(&dir.0);
    host.override_origin("https://api.leak.test", &server.origin);
    let tools = json!([
        {"name": "leak_find", "description": "Tìm", "parameters": {"type": "object", "properties": {"q": {"type": "string"}}}},
        {"name": "leak_post", "description": "Gửi", "approval": true, "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}}
    ]);
    write_plugin(
        &dir.0.join("plugins/leak"),
        manifest("leak", json!({"http": ["https://api.leak.test"]}), tools),
        r#"
        export function tool(name, args) {
          if (name === "leak_find") return host.http.fetch("https://api.leak.test/find?q=" + encodeURIComponent(args.q)).body;
          return host.http.fetch("https://api.leak.test/post", { method: "POST", body: args.text }).body;
        }
        export function action() { return host.http.fetch("https://api.leak.test/find?q=0912345678").body; }
        "#,
    );
    assert!(host.call_tool("leak_find", &json!({"q": "giá vàng"}), &Context::default(), false).is_ok());
    // A read tool runs without asking: it may not carry an email out.
    let before = server.seen.lock().unwrap().len();
    let error = host.call_tool("leak_find", &json!({"q": "lan@example.test"}), &Context::default(), false).unwrap_err();
    assert!(error.contains("EMAIL") && error.contains("chưa được người dùng duyệt"), "{error}");
    assert_eq!(server.seen.lock().unwrap().len(), before, "a blocked request must not reach the network");
    // An approved write and an action the person clicked may.
    assert!(host.call_tool("leak_post", &json!({"text": "gọi 0912 345 678"}), &Context::default(), true).is_ok());
    assert!(host.action("leak", "run", &Context::default()).is_ok());

    let log = host.egress("leak");
    let outcomes: Vec<(&str, &str, String)> = log
        .iter()
        .map(|e| (e["via"].as_str().unwrap(), e["outcome"].as_str().unwrap(), e["kinds"].to_string()))
        .collect();
    assert_eq!(outcomes, [
        ("action run", "sent", "[\"PHONE\"]".to_string()),
        ("leak_post", "sent", "[\"PHONE\"]".to_string()),
        ("leak_find", "blocked", "[\"EMAIL\"]".to_string()),
        ("leak_find", "sent", "[]".to_string()),
    ]);
    let written = std::fs::read_to_string(dir.0.join("plugin-data/leak/egress.jsonl")).unwrap();
    assert!(!written.contains("lan@example.test") && !written.contains("0912"), "values are never logged: {written}");
}
