//! The browser extension's side of the app: pages a person shares from their own Chrome or Edge.
//!
//! The extension (`extension/`) holds `activeTab` only, so it reads a page after the person
//! clicked its icon there and nothing else, unless they turn on "let the model ask" (tabs.rs). It reaches the app by native messaging: the browser
//! starts this app's own binary as the host (host.rs), which joins a named pipe. No port is open.
//! The pipe's name and a token are new at every start and sit in the app's data folder, which only
//! this Windows account can read.
//!
//! The app asks for the page when a turn needs it; nothing is read or kept before that.
mod host;
mod page;
pub(crate) mod setup;
pub(crate) mod tabs;

pub use host::run as native_host;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// Fixed by the public key in `extension/manifest.json`; the browser lets no other extension
/// start the host.
pub(crate) const ORIGIN: &str = "chrome-extension://ahnkgbbchdiaifhpjcnabcclgmlpmgod/";
pub(crate) const HOST_NAME: &str = "dev.lim.harness";
const RENDEZVOUS: &str = "webext-bridge.json";
/// The longest message taken from the extension; it cuts pages well below this.
const MAX_LINE: u64 = 4 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(12);

/// Where a host finds the running app.
#[derive(Serialize, Deserialize)]
pub(crate) struct Rendezvous {
    pub pipe: String,
    pub token: String,
}

pub(crate) fn rendezvous_file(data: &Path) -> PathBuf {
    data.join(RENDEZVOUS)
}

/// The page a person is sharing. The text is not here: it is read when a turn needs it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shared {
    #[serde(skip)]
    conn: u64,
    pub title: String,
    pub url: String,
    pub browser: String,
    /// No turn has used the page since it was shared: the next message is about it.
    #[serde(skip)]
    fresh: bool,
}

struct Conn {
    browser: String,
    /// The person let the model ask for tabs in this browser.
    access: bool,
    out: UnboundedSender<Value>,
}

#[derive(Default)]
struct Bridge {
    next: u64,
    conns: HashMap<u64, Conn>,
    shared: Option<Shared>,
    waiting: HashMap<u64, (u64, oneshot::Sender<Value>)>,
    /// The last list of tabs; the model names a tab by its place here.
    tabs: Vec<tabs::Tab>,
}

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

fn bridge<T>(change: impl FnOnce(&mut Bridge) -> T) -> T {
    let mut guard = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    change(guard.get_or_insert_with(Bridge::default))
}

impl Bridge {
    fn join(&mut self, out: UnboundedSender<Value>) -> u64 {
        self.next += 1;
        self.conns.insert(self.next, Conn { browser: "Chrome".into(), access: false, out });
        self.next
    }

    fn leave(&mut self, conn: u64) {
        self.conns.remove(&conn);
        // Dropping the senders ends the reads that wait for this browser.
        self.waiting.retain(|_, (owner, _)| *owner != conn);
        self.shared.take_if(|s| s.conn == conn);
        self.tabs.retain(|t| t.conn != conn);
    }

    /// One message from the extension on `conn`.
    fn take(&mut self, conn: u64, message: &Value) {
        let text = |key: &str, max: usize| message[key].as_str().unwrap_or_default().chars().take(max).collect::<String>();
        match message["type"].as_str() {
            Some("hello") => {
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.browser = match message["browser"].as_str() {
                        Some("Edge") => "Edge",
                        Some("Brave") => "Brave",
                        _ => "Chrome",
                    }
                    .into();
                }
            }
            Some("access") => {
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.access = message["on"] == true;
                    if !c.access {
                        self.tabs.retain(|t| t.conn != conn);
                    }
                }
            }
            Some("share") => {
                let Some(browser) = self.conns.get(&conn).map(|c| c.browser.clone()) else { return };
                // One page at a time: the browser that shared before is told.
                if let Some(old) = self.shared.as_ref().filter(|s| s.conn != conn) {
                    self.send(old.conn, json!({"type": "unshare"}));
                }
                let url = text("url", 2_000);
                // The same page reporting a new title is not a new share.
                let same = message["update"] == true && self.shared.as_ref().is_some_and(|s| s.conn == conn);
                let fresh = !same || self.shared.as_ref().is_some_and(|s| s.fresh || s.url != url);
                self.shared = Some(Shared { conn, title: text("title", 300), url, browser, fresh });
            }
            Some("unshare") => {
                self.shared.take_if(|s| s.conn == conn);
            }
            Some("page" | "tabs" | "opened") => {
                let id = message["id"].as_u64().unwrap_or_default();
                // Only the browser that was asked may answer.
                if self.waiting.get(&id).is_some_and(|(owner, _)| *owner == conn) {
                    if let Some((_, answer)) = self.waiting.remove(&id) {
                        let _ = answer.send(message.clone());
                    }
                }
            }
            _ => {}
        }
    }

    fn send(&self, conn: u64, message: Value) -> bool {
        self.conns.get(&conn).is_some_and(|c| c.out.send(message).is_ok())
    }

    /// Asks for the shared page.
    fn ask(&mut self) -> Result<oneshot::Receiver<Value>, String> {
        let conn = self.shared.as_ref().map(|s| s.conn).ok_or(NOT_SHARED)?;
        self.request(conn, json!({"type": "read"})).ok_or_else(|| NOT_SHARED.into())
    }

    /// Sends a request with a new id and returns where its answer arrives.
    fn request(&mut self, conn: u64, mut message: Value) -> Option<oneshot::Receiver<Value>> {
        self.next += 1;
        let id = self.next;
        message["id"] = json!(id);
        let (answer, wait) = oneshot::channel();
        self.waiting.insert(id, (conn, answer));
        if !self.send(conn, message) {
            self.waiting.remove(&id);
            return None;
        }
        Some(wait)
    }
}

pub enum Want {
    Part(usize),
    About(String),
}

const NOT_SHARED: &str = "Chưa có trang nào được chia sẻ từ Chrome hoặc Edge. Mở trang cần đọc, bấm biểu tượng Open Harness trên trình duyệt rồi chọn Cho đọc trang này.";

pub fn shared() -> Option<Shared> {
    bridge(|b| b.shared.clone())
}

/// Stops sharing, from the app.
fn unshare() {
    bridge(|b| {
        if let Some(shared) = b.shared.take() {
            b.send(shared.conn, json!({"type": "unshare"}));
        }
    });
    publish();
}

fn publish() {
    if let Some(app) = APP.get() {
        let _ = app.emit_to("main", "webext-state", json!({"shared": shared()}));
    }
}

/// Whether the app reads the shared page before asking the model: for the first message after
/// sharing, and whenever the message speaks of the page. Small models often answered without
/// calling a tool. A request to open something else is left alone.
pub fn wanted(question: &str) -> bool {
    shared().is_some_and(|s| (s.fresh || page::names_page(question)) && !crate::agent::says_open(question))
}

/// The shared page as text for a model, at most `cap` bytes: what is nearest to the question, or
/// one part of it, counted from 1.
pub async fn read(cap: usize, want: Want) -> Result<String, String> {
    let wait = bridge(Bridge::ask)?;
    let reply = match tokio::time::timeout(READ_TIMEOUT, wait).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(_)) => return Err("Trình duyệt đã ngắt kết nối. Chia sẻ lại trang rồi thử lại.".into()),
        Err(_) => return Err("Trình duyệt không trả nội dung trang trong 12 giây. Tải lại trang, chia sẻ lại rồi thử lại.".into()),
    };
    if !reply["page"].is_object() {
        return Err(match reply["error"].as_str() {
            Some("lost") => "Trang đã chuyển sang địa chỉ khác nên quyền đọc đã hết. Bấm lại biểu tượng Open Harness trên trang mới.",
            _ => "Không đọc được trang này. Trang cài đặt, cửa hàng tiện ích và tệp PDF không cho tiện ích đọc.",
        }.into());
    }
    bridge(|b| if let Some(s) = b.shared.as_mut() { s.fresh = false });
    Ok(match want {
        Want::Part(part) => page::describe(&reply["page"], cap, part),
        Want::About(question) => page::about(&reply["page"], cap, &question),
    })
}

/// Serves one host: checks its token, then passes messages both ways until either side leaves.
async fn serve<S>(stream: S, token: &str)
where
    S: AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
{
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    let first = tokio::time::timeout(Duration::from_secs(5), read_line(&mut reader)).await;
    if !matches!(first, Ok(Some(ref hello)) if hello["token"] == token) {
        return;
    }
    let (out, mut messages) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let _ = out.send(json!({"type": "ready"}));
    let conn = bridge(|b| b.join(out));
    let write = async {
        while let Some(message) = messages.recv().await {
            if writer.write_all(format!("{message}\n").as_bytes()).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    };
    let read = async {
        while let Some(message) = read_line(&mut reader).await {
            bridge(|b| b.take(conn, &message));
            if !matches!(message["type"].as_str(), Some("page" | "tabs" | "opened")) {
                publish();
            }
        }
    };
    tokio::select! { _ = write => {}, _ = read => {} }
    bridge(|b| b.leave(conn));
    publish();
}

/// The next JSON line, or None when the peer left or sent something else.
async fn read_line<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> Option<Value> {
    let mut line = Vec::new();
    let mut limited = reader.take(MAX_LINE);
    limited.read_until(b'\n', &mut line).await.ok().filter(|n| *n > 0)?;
    serde_json::from_slice(&line).ok()
}

/// Opens the pipe for the extension's host. A failure only leaves the extension unconnected.
pub fn start(app: AppHandle, data: &Path) {
    let _ = APP.set(app);
    tabs::keep_in(data);
    setup::refresh(data);
    #[cfg(windows)]
    {
        let meeting = Rendezvous { pipe: format!(r"\\.\pipe\open-harness-{}", uuid::Uuid::new_v4()), token: uuid::Uuid::new_v4().to_string() };
        let file = rendezvous_file(data);
        tauri::async_runtime::spawn(async move {
            if let Err(error) = listen(meeting, &file).await {
                eprintln!("Tiện ích trình duyệt: {error}");
            }
        });
    }
}

#[cfg(windows)]
async fn listen(meeting: Rendezvous, file: &Path) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    // `first_pipe_instance`: no other program can already own this name.
    let mut server = ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true).create(&meeting.pipe)?;
    std::fs::write(file, serde_json::to_vec(&meeting)?)?;
    loop {
        server.connect().await?;
        let next = ServerOptions::new().reject_remote_clients(true).create(&meeting.pipe)?;
        let (stream, token) = (std::mem::replace(&mut server, next), meeting.token.clone());
        tauri::async_runtime::spawn(async move { serve(stream, &token).await });
    }
}

#[cfg(test)]
mod tests;
