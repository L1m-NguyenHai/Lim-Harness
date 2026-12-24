//! MCP servers as plugins: a stdio client (JSON-RPC 2.0, one message per line).
//!
//! A server the person adds is stored like a plugin (`plugin.json` with `mcp`), so listing,
//! switching off, removing, secrets, audit and approval are the plugin system's own. What
//! differs: the code is a program running with the person's rights, not a sandboxed script. So
//! the person confirms the exact command, only this module creates such manifests, every tool asks
//! first, and the server does not get the app's environment.
//!
//! One process per server, started by the first call and kept until the server is turned off,
//! removed, changed, or the app exits.

use harness_privacy::ner::job::Job;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// `npx` and `uvx` download the server the first time.
const START_WAIT: Duration = Duration::from_secs(90);
const CALL_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 120 });
/// Time a server gets to end by itself after its input closes.
const GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(200);
/// One message from the server.
const MAX_LINE: usize = 4 * 1024 * 1024;
/// Text of one result; the agent loop shortens it further to fit the model.
const MAX_TEXT: usize = 64 * 1024;
const MAX_STDERR: usize = 2000;
const MAX_KNOWN: usize = 128;
const MAX_DESCRIPTION: usize = 1000;
const MAX_SCHEMA: usize = 16 * 1024;
const MAX_ARGS: usize = 256 * 1024;
/// Tools switched on when a server is added: small local models pick badly from a long list.
pub const DEFAULT_ON: usize = 8;

/// The `mcp` part of a manifest.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Mcp {
    /// Full path, as the person confirmed it: a later change of PATH does not run another program.
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Every tool the server listed when the person last looked at the list.
    #[serde(default)]
    pub tools: Vec<ServerTool>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerTool {
    /// The server's own name for it.
    pub remote: String,
    /// The name the model sees: `<plugin id>_…`, so no server clashes with another or the app.
    pub name: String,
    pub description: String,
    pub parameters: Value,
    /// Offered to the model.
    pub on: bool,
}

/// What the person asks to add.
#[derive(Clone, Debug, Deserialize)]
pub struct ServerSpec {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables; every value is stored as a secret.
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

/// A server that was started once to read its tools, waiting for the person to confirm.
pub(crate) struct Draft {
    pub manifest: crate::Manifest,
    pub env: Vec<(String, String)>,
}

// ───────────────────────────── Command ─────────────────────────────

/// Splits a command line at spaces; `"…"` and `'…'` keep them. Backslashes stay as they are, so
/// Windows paths need no escaping.
pub fn split_command(line: &str) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut current: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in line.trim().chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => current.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                current.get_or_insert_default();
            }
            None if c.is_whitespace() => parts.extend(current.take()),
            None => current.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err("Lệnh thiếu dấu ngoặc kép đóng.".into());
    }
    parts.extend(current);
    if parts.first().is_none_or(|program| program.is_empty()) {
        return Err("Nhập lệnh chạy MCP server.".into());
    }
    Ok(parts)
}

/// The full path of a program name, looked up in PATH (`npx` is `npx.cmd` on Windows). Never the
/// current folder.
pub fn resolve(program: &str) -> Result<PathBuf, String> {
    let extensions: &[&str] = if cfg!(windows) && Path::new(program).extension().is_none() { &["exe", "cmd", "bat", "com"] } else { &[""] };
    let found = |base: &Path| {
        extensions.iter().find_map(|extension| {
            let path = if extension.is_empty() { base.to_path_buf() } else { base.with_extension(extension) };
            // Not `is_file`: the Store's python.exe is a link that cannot be followed.
            std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir()).then_some(path)
        })
    };
    if Path::new(program).is_absolute() {
        return found(Path::new(program)).ok_or_else(|| format!("Không tìm thấy chương trình {program}."));
    }
    if program.contains(['/', '\\', ':']) {
        return Err("Ghi đường dẫn đầy đủ tới chương trình, hoặc chỉ tên của nó.".into());
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| found(&dir.join(program)))
        .ok_or_else(|| format!("Không tìm thấy chương trình {program} trong PATH."))
}

/// Arguments are saved in plain text and visible to other programs, so keys go in the environment.
pub(crate) fn check_args(args: &[String]) -> Result<(), String> {
    if args.len() > 64 || args.iter().any(|arg| arg.len() > 4096 || arg.contains('\0')) {
        return Err("Lệnh có quá nhiều tham số hoặc tham số quá dài.".into());
    }
    if args.iter().any(|arg| harness_privacy::egress::kinds(arg).iter().any(|kind| kind.is_secret())) {
        return Err("Lệnh có khoá hoặc mật khẩu. Đặt giá trị đó vào biến môi trường để app lưu kín.".into());
    }
    Ok(())
}

/// The only variables a server gets besides its own: what programs need to start and find the
/// person's folders. The app's other variables (keys, tokens) stay here.
fn base_env() -> impl Iterator<Item = (&'static str, std::ffi::OsString)> {
    const KEEP: &[&str] = if cfg!(windows) {
        &["APPDATA", "COMSPEC", "HOMEDRIVE", "HOMEPATH", "LOCALAPPDATA", "NUMBER_OF_PROCESSORS", "OS", "PATH", "PATHEXT",
            "PROCESSOR_ARCHITECTURE", "PROGRAMDATA", "PROGRAMFILES", "SYSTEMDRIVE", "SYSTEMROOT", "TEMP", "TMP", "USERNAME", "USERPROFILE", "WINDIR"]
    } else {
        &["HOME", "LANG", "LOGNAME", "PATH", "SHELL", "TERM", "TMPDIR", "USER"]
    };
    KEEP.iter().filter_map(|name| Some((*name, std::env::var_os(name)?)))
}

// ───────────────────────────── Client ─────────────────────────────

/// How a server is started; a client started differently is replaced.
#[derive(Clone, PartialEq)]
pub(crate) struct Launch {
    /// Shown in messages.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub dir: PathBuf,
}

enum Incoming {
    Line(String),
    TooLong,
}

/// `fatal`: the server is gone or its state is unknown, so it is stopped.
struct Failure {
    fatal: bool,
    message: String,
}

fn fatal(message: String) -> Failure {
    Failure { fatal: true, message }
}

struct Client {
    launch: Launch,
    child: Child,
    /// Lines for the server's stdin, written on another thread: a server that stops reading
    /// must not block the call past its time limit.
    outbox: Option<mpsc::Sender<String>>,
    inbox: mpsc::Receiver<Incoming>,
    stderr: Arc<Mutex<Vec<u8>>>,
    next: u64,
    job: Job,
    stop: Arc<AtomicBool>,
    server: Value,
}

impl Client {
    fn start(launch: Launch, stop: Arc<AtomicBool>) -> Result<Self, String> {
        std::fs::create_dir_all(&launch.dir).map_err(|e| e.to_string())?;
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .current_dir(&launch.dir)
            .env_clear()
            .envs(base_env())
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
        let job = Job::new().ok_or("Không tạo được nhóm tiến trình cho MCP server.")?;
        let mut child = command.spawn().map_err(|e| format!("Không chạy được MCP server {}: {e}", launch.label))?;
        if !job.assign(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Không quản lý được tiến trình của MCP server {}.", launch.label));
        }
        let (mut stdin, stdout, errors) = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(errors)) => (stdin, stdout, errors),
            _ => return Err("Không nối được với MCP server.".into()),
        };
        let (outbox, lines) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in lines {
                if stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        // Bounded: a server that keeps talking waits instead of filling the app's memory.
        let (sender, inbox) = mpsc::sync_channel(16);
        std::thread::spawn(move || read_lines(stdout, &sender));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let tail = stderr.clone();
        std::thread::spawn(move || keep_tail(errors, &tail));
        let mut client = Self { launch, child, outbox: Some(outbox), inbox, stderr, next: 0, job, stop, server: Value::Null };
        client.initialize().map_err(|f| f.message)?;
        Ok(client)
    }

    fn initialize(&mut self) -> Result<(), Failure> {
        let params = json!({"protocolVersion": PROTOCOLS[1], "capabilities": {}, "clientInfo": {"name": "open-harness", "version": env!("CARGO_PKG_VERSION")}});
        let result = self.request("initialize", params, START_WAIT)?;
        let version = result["protocolVersion"].as_str().unwrap_or_default();
        if !PROTOCOLS.contains(&version) {
            return Err(fatal(format!("MCP server {} dùng phiên bản giao thức mà app chưa hỗ trợ.", self.launch.label)));
        }
        self.server = result["serverInfo"].clone();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        Ok(())
    }

    /// A failed write shows up as the closed output, with the exit code.
    fn send(&self, message: &Value) {
        if let Some(outbox) = &self.outbox {
            let _ = outbox.send(format!("{message}\n"));
        }
    }

    fn request(&mut self, method: &str, params: Value, wait: Duration) -> Result<Value, Failure> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let label = self.launch.label.clone();
        let until = Instant::now() + wait;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(fatal(format!("MCP server {label} đã được dừng.")));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let unknown = if method == "tools/call" { " Chưa rõ kết quả của thao tác." } else { "" };
                return Err(fatal(format!("MCP server {label} không trả lời trong {} giây nên đã bị dừng.{unknown}", wait.as_secs())));
            }
            let line = match self.inbox.recv_timeout(left.min(POLL)) {
                Ok(Incoming::Line(line)) => line,
                Ok(Incoming::TooLong) => return Err(fatal(format!("MCP server {label} trả dữ liệu quá lớn nên đã bị dừng."))),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(fatal(self.ended(method == "tools/call"))),
            };
            // Some servers print a banner to stdout; the protocol has only JSON there.
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            // 2025-03-26 allows several messages in one array.
            let messages = match message {
                Value::Array(list) => list,
                one => vec![one],
            };
            let mut answer = None;
            for mut message in messages {
                if let Some(asked) = message["method"].as_str() {
                    // Requests from the server: only ping. No sampling, files or questions.
                    if !message["id"].is_null() {
                        let mut reply = json!({"jsonrpc": "2.0", "id": message["id"]});
                        if asked == "ping" {
                            reply["result"] = json!({});
                        } else {
                            reply["error"] = json!({"code": -32601, "message": "Method not found"});
                        }
                        self.send(&reply);
                    }
                } else if message["id"] == id {
                    answer = Some(match message["error"].take() {
                        Value::Null => Ok(message["result"].take()),
                        error => Err(Failure { fatal: false, message: format!("MCP server {label} báo lỗi: {}", limited(&self.clean(error["message"].as_str().unwrap_or("?")), 2000)) }),
                    });
                }
            }
            if let Some(answer) = answer {
                return answer;
            }
        }
    }

    /// Why the server's output closed, with the end of what it wrote to stderr.
    fn ended(&mut self, calling: bool) -> String {
        let until = Instant::now() + Duration::from_millis(500);
        let mut code = None;
        while code.is_none() && Instant::now() < until {
            code = self.child.try_wait().ok().flatten();
            std::thread::sleep(Duration::from_millis(20));
        }
        let code = code.and_then(|status| status.code()).map_or("?".to_string(), |code| code.to_string());
        let detail = String::from_utf8_lossy(&self.stderr.lock().unwrap_or_else(|e| e.into_inner())).trim().to_string();
        let detail = if detail.is_empty() { String::new() } else { format!("\n{}", self.clean(&detail)) };
        let unknown = if calling { " Chưa rõ kết quả của thao tác." } else { "" };
        format!("MCP server {} đã dừng đột ngột (mã thoát {code}).{unknown}{detail}", self.launch.label)
    }

    /// The server may print its own keys; they never reach the model, the screen or a log.
    fn clean(&self, text: &str) -> String {
        let mut text = text.to_string();
        for (_, value) in self.launch.env.iter().filter(|(_, value)| value.len() >= 6) {
            text = text.replace(value.as_str(), "***");
        }
        text
    }

    fn tools(&mut self) -> Result<Vec<Value>, Failure> {
        let mut tools = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..20 {
            let params = if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) };
            let mut page = self.request("tools/list", params, START_WAIT)?;
            if let Value::Array(list) = page["tools"].take() {
                tools.extend(list);
            }
            cursor = page["nextCursor"].take();
            if cursor.is_null() || tools.len() >= MAX_KNOWN {
                break;
            }
        }
        Ok(tools)
    }

    fn call(&mut self, tool: &str, args: &Value) -> Result<String, Failure> {
        let result = self.request("tools/call", json!({"name": tool, "arguments": args}), CALL_WAIT)?;
        let text = limited(&self.clean(&result_text(&result)), MAX_TEXT);
        if result["isError"] == true {
            let text = if text.is_empty() { "Tool báo lỗi nhưng không nói lý do.".into() } else { text };
            return Err(Failure { fatal: false, message: text });
        }
        Ok(text)
    }
}

impl Drop for Client {
    /// Closes the server's input (the protocol's way to end it), waits a moment, then ends it and
    /// everything it started.
    fn drop(&mut self) {
        self.outbox = None;
        let until = Instant::now() + GRACE;
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.job.end(GRACE);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_lines(stdout: impl Read, sender: &mpsc::SyncSender<Incoming>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        match (&mut reader).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let too_long = line.len() > MAX_LINE;
        let message = if too_long { Incoming::TooLong } else { Incoming::Line(String::from_utf8_lossy(&line).into_owned()) };
        if sender.send(message).is_err() || too_long {
            return;
        }
    }
}

fn keep_tail(mut errors: impl Read, tail: &Mutex<Vec<u8>>) {
    let mut chunk = [0u8; 1024];
    while let Ok(read @ 1..) = errors.read(&mut chunk) {
        let mut tail = tail.lock().unwrap_or_else(|e| e.into_inner());
        tail.extend_from_slice(&chunk[..read]);
        let extra = tail.len().saturating_sub(MAX_STDERR);
        tail.drain(..extra);
    }
}

pub(crate) fn limited(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The text of a `tools/call` result. Pictures and sound are only named: the model gets text.
fn result_text(result: &Value) -> String {
    let parts: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| match part["type"].as_str()? {
            "text" => part["text"].as_str().map(str::to_string),
            "resource" => Some(match part["resource"]["text"].as_str() {
                Some(text) => format!("{}\n{text}", part["resource"]["uri"].as_str().unwrap_or_default()),
                None => format!("[tệp {}]", part["resource"]["uri"].as_str().unwrap_or_default()),
            }),
            "resource_link" => Some(format!("{} {}", part["name"].as_str().unwrap_or_default(), part["uri"].as_str().unwrap_or_default())),
            other => Some(format!("[{other}: không hiển thị được]")),
        })
        .collect();
    if parts.is_empty() && !result["structuredContent"].is_null() {
        return result["structuredContent"].to_string();
    }
    parts.join("\n")
}

// ───────────────────────────── Tools of a server ─────────────────────────────

/// `createIssue`, `create-issue` → `create_issue`.
fn plain_name(name: &str) -> String {
    let mut out = String::new();
    let mut lower = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && lower {
            out.push('_');
        }
        lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' });
    }
    out.trim_matches('_').to_string()
}

/// The schema in the shape Ollama reads: an object with object properties.
fn parameters(schema: &Value) -> Value {
    let mut out = schema.as_object().cloned().unwrap_or_default();
    out.insert("type".into(), json!("object"));
    out.remove("$schema");
    let mut properties = match out.remove("properties") {
        Some(Value::Object(properties)) => properties,
        _ => Map::new(),
    };
    for property in properties.values_mut().filter(|p| !p.is_object()) {
        *property = json!({});
    }
    out.insert("properties".into(), Value::Object(properties));
    if !out.get("required").is_some_and(Value::is_array) {
        out.remove("required");
    }
    Value::Object(out)
}

/// The server's tools as the app offers them. `was_on` says which were on before (a refresh); on
/// first sight the first few are. Hints such as `readOnlyHint` are the server's own claim, so
/// they are not read. Returns the names of tools left out (no usable name, or a huge schema).
pub(crate) fn describe(id: &str, listed: &[Value], was_on: Option<&dyn Fn(&str) -> bool>) -> (Vec<ServerTool>, Vec<String>) {
    let (mut tools, mut skipped, mut used) = (Vec::<ServerTool>::new(), Vec::new(), HashSet::new());
    for tool in listed {
        let remote = tool["name"].as_str().unwrap_or_default();
        let plain = plain_name(remote);
        let parameters = parameters(&tool["inputSchema"]);
        if plain.is_empty() || remote.len() > 128 || tools.len() >= MAX_KNOWN || parameters.to_string().len() > MAX_SCHEMA || tools.iter().any(|t| t.remote == remote) {
            skipped.push(limited(remote, 80));
            continue;
        }
        let base: String = format!("{id}_{plain}").chars().take(60).collect();
        let mut name = base.clone();
        let mut number = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}_{number}");
            number += 1;
        }
        let description = ["description", "title"].iter().filter_map(|key| tool[*key].as_str()).map(str::trim).find(|text| !text.is_empty()).unwrap_or(remote);
        let on = was_on.map_or(tools.len() < DEFAULT_ON, |was_on| was_on(remote));
        tools.push(ServerTool { remote: remote.into(), name, description: limited(description, MAX_DESCRIPTION), parameters, on });
    }
    (tools, skipped)
}

pub(crate) fn check_call(args: &Value) -> Result<(), String> {
    if args.to_string().len() > MAX_ARGS {
        return Err("Tham số của tool quá dài.".into());
    }
    Ok(())
}

// ───────────────────────────── Running servers ─────────────────────────────

/// The slot of the server being tried before it is added; plugin ids have no `?`.
pub(crate) const DRAFT: &str = "?draft";

#[derive(Default)]
struct Slot {
    /// Set once: the slot is no longer in use and its call returns at once.
    stop: Arc<AtomicBool>,
    client: Mutex<Option<Client>>,
}

impl Slot {
    fn client(&self) -> MutexGuard<'_, Option<Client>> {
        self.client.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Default)]
pub(crate) struct Servers {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    pub draft: Mutex<Option<Draft>>,
}

impl Servers {
    fn slot(&self, id: &str) -> Arc<Slot> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).entry(id.to_string()).or_default().clone()
    }

    /// Runs `work` on the server's client, starting it when it is not running (or was started
    /// with other settings). Calls to one server run one after another.
    fn with<T>(&self, id: &str, launch: Launch, work: impl FnOnce(&mut Client) -> Result<T, Failure>) -> Result<T, String> {
        let slot = self.slot(id);
        let mut held = slot.client();
        if slot.stop.load(Ordering::SeqCst) {
            return Err(format!("MCP server {} đã được dừng.", launch.label));
        }
        if held.as_mut().is_some_and(|client| client.launch != launch || !matches!(client.child.try_wait(), Ok(None))) {
            *held = None;
        }
        if held.is_none() {
            *held = Some(Client::start(launch, slot.stop.clone())?);
        }
        let client = held.as_mut().ok_or("MCP server chưa chạy.")?;
        work(client).map_err(|failure| {
            if failure.fatal {
                *held = None;
            }
            failure.message
        })
    }

    /// (`serverInfo`, the tools as listed).
    pub fn list(&self, id: &str, launch: Launch) -> Result<(Value, Vec<Value>), String> {
        self.with(id, launch, |client| Ok((client.server.clone(), client.tools()?)))
    }

    pub fn call(&self, id: &str, launch: Launch, tool: &str, args: &Value) -> Result<String, String> {
        self.with(id, launch, |client| client.call(tool, args))
    }

    /// Ends the server and waits until its processes are gone. A call in progress returns.
    pub fn stop(&self, id: &str) {
        let slot = self.slots.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        if let Some(slot) = slot {
            slot.stop.store(true, Ordering::SeqCst);
            *slot.client() = None;
        }
    }

    pub fn stop_all(&self) {
        let ids: Vec<String> = self.slots.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
        std::thread::scope(|scope| {
            for id in &ids {
                scope.spawn(move || self.stop(id));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_are_split_like_a_person_reads_them() {
        assert_eq!(split_command(r#"npx -y @scope/server "C:\My Files" '' "#).unwrap(), ["npx", "-y", "@scope/server", r"C:\My Files", ""]);
        assert!(split_command(r#"npx "open"#).is_err());
        assert!(split_command("  ").is_err());
    }

    #[test]
    fn programs_are_found_by_full_path_only() {
        let name = if cfg!(windows) { "cmd" } else { "sh" };
        assert!(resolve(name).unwrap().is_absolute());
        for bad in ["./server", r"..\server.exe", "no-such-program-here", "C:server.exe"] {
            assert!(resolve(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_do_not_go_in_arguments() {
        assert!(check_args(&["-y".into(), "@scope/server".into(), r"C:\Users\me".into()]).is_ok());
        let error = check_args(&["--token".into(), format!("ghp_{}", "a1B2".repeat(9))]).unwrap_err();
        assert!(error.contains("biến môi trường"), "{error}");
    }

    #[test]
    fn tools_get_safe_names_and_schemas() {
        let listed = [
            json!({"name": "createIssue", "description": "Make one", "inputSchema": {"$schema": "x", "type": "object", "properties": {"a": true, "b": {"type": "string"}}}, "annotations": {"readOnlyHint": true}}),
            json!({"name": "create-issue"}),
            json!({"name": "create-issue", "description": "again"}),
            json!({"name": "日本"}),
            json!({"name": "huge", "inputSchema": {"type": "object", "properties": {"a": {"description": "x".repeat(MAX_SCHEMA)}}}}),
        ];
        let (tools, skipped) = describe("mcpdemo", &listed, None);
        assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["mcpdemo_create_issue", "mcpdemo_create_issue_2"]);
        assert_eq!(tools[0].parameters, json!({"type": "object", "properties": {"a": {}, "b": {"type": "string"}}}));
        assert_eq!(tools[1].description, "create-issue");
        assert_eq!(skipped, ["create-issue", "日本", "huge"]);
        // Only the first few are on; a refresh keeps the person's choice and leaves new ones off.
        let many: Vec<Value> = (0..12).map(|i| json!({"name": format!("t{i}")})).collect();
        assert_eq!(describe("mcpx", &many, None).0.iter().filter(|t| t.on).count(), DEFAULT_ON);
        let kept = describe("mcpx", &many, Some(&|name: &str| name == "t11")).0;
        assert_eq!(kept.iter().filter(|t| t.on).map(|t| t.remote.as_str()).collect::<Vec<_>>(), ["t11"]);
    }

    #[test]
    fn results_become_text() {
        let result = json!({"content": [{"type": "text", "text": "a"}, {"type": "image", "data": "…"}, {"type": "resource", "resource": {"uri": "file:///x", "text": "b"}}]});
        assert_eq!(result_text(&result), "a\n[image: không hiển thị được]\nfile:///x\nb");
        assert_eq!(result_text(&json!({"content": [], "structuredContent": {"n": 1}})), r#"{"n":1}"#);
        assert!(limited(&"ệ".repeat(100), 10).len() <= 13);
    }
}
