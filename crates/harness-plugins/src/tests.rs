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
fn seeding_removal_and_restore() {
    let dir = temp();
    let (host, secrets) = host(&dir.0);
    host.seed().unwrap();
    let ids: Vec<String> = host.list().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["discord", "gdrive", "jira", "slack"]);
    for info in host.list() {
        assert!(info.error.is_none(), "{}: {:?}", info.id, info.error);
        assert_eq!(info.status["connected"], false);
    }
    assert!(host.available().is_empty());
    assert!(host.tool_specs().len() >= 8);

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
fn disabled_plugins_offer_no_tools() {
    let dir = temp();
    let (host, _) = host(&dir.0);
    host.seed().unwrap();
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
    host.seed().unwrap();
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
    host.seed().unwrap();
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
    host.seed().unwrap();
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
    host.seed().unwrap();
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
