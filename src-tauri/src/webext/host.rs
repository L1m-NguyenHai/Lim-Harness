//! The native-messaging host: the browser starts this same binary with the extension's origin as
//! its first argument and talks to it over stdin/stdout (a 4-byte length, then JSON). It passes
//! messages to the running app's pipe and back, and reads none of them. It never starts the app.
use super::{rendezvous_file, Rendezvous, ORIGIN};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;

/// The browser refuses a longer message from a host.
const MAX_TO_BROWSER: usize = 1024 * 1024;
const MAX_FROM_BROWSER: usize = 4 * 1024 * 1024;

/// Runs as the host when a browser started this process; false for a normal start of the app.
pub fn run() -> bool {
    let Some(origin) = std::env::args().nth(1).filter(|a| a.starts_with("chrome-extension://")) else { return false };
    // The browser checked this against the manifest already; anything else is refused here too.
    if origin == ORIGIN {
        #[cfg(windows)]
        tauri::async_runtime::block_on(relay());
    }
    true
}

/// The app's data folder, where the running app left its pipe name (`dev.lim.harness`: the
/// identifier in tauri.conf.json).
fn data_dir() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("LIM_HARNESS_TEST_DATA") {
        return Some(path.into());
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("dev.lim.harness"))
}

/// One message from the browser; None at the end of input or when it is not a valid message.
pub(super) fn read_frame(input: &mut impl Read) -> Option<Value> {
    let mut head = [0u8; 4];
    input.read_exact(&mut head).ok()?;
    let length = u32::from_ne_bytes(head) as usize;
    if length > MAX_FROM_BROWSER {
        return None;
    }
    let mut body = vec![0u8; length];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

pub(super) fn write_frame(output: &mut impl Write, message: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(message)?;
    if body.len() > MAX_TO_BROWSER {
        return Err(std::io::Error::other("message too long for the browser"));
    }
    output.write_all(&(body.len() as u32).to_ne_bytes())?;
    output.write_all(&body)?;
    output.flush()
}

#[cfg(windows)]
async fn relay() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut stdout = std::io::stdout();
    let meeting = data_dir()
        .and_then(|dir| std::fs::read(rendezvous_file(&dir)).ok())
        .and_then(|bytes| serde_json::from_slice::<Rendezvous>(&bytes).ok());
    let pipe = match &meeting {
        Some(m) => connect(&m.pipe).await,
        None => None,
    };
    let (Some(meeting), Some(pipe)) = (meeting, pipe) else {
        let _ = write_frame(&mut stdout, &json!({"type": "app_closed"}));
        return;
    };
    let (reader, mut writer) = tokio::io::split(pipe);
    if writer.write_all(format!("{}\n", json!({"token": meeting.token})).as_bytes()).await.is_err() {
        let _ = write_frame(&mut stdout, &json!({"type": "app_closed"}));
        return;
    }
    // Reading stdin blocks, so it has a thread of its own; it ends when the browser closes it.
    let (send, mut from_browser) = tokio::sync::mpsc::channel::<Value>(16);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        while let Some(message) = read_frame(&mut stdin) {
            if send.blocking_send(message).is_err() {
                break;
            }
        }
    });
    let up = async {
        while let Some(message) = from_browser.recv().await {
            if writer.write_all(format!("{message}\n").as_bytes()).await.is_err() || writer.flush().await.is_err() {
                return true;
            }
        }
        false
    };
    let down = async {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if write_frame(&mut stdout, &message).is_err() {
                return false;
            }
        }
        true
    };
    let app_left = tokio::select! { left = up => left, left = down => left };
    if app_left {
        let _ = write_frame(&mut std::io::stdout(), &json!({"type": "app_closed"}));
    }
}

/// The app's pipe. It is busy for a moment while the app takes another browser.
#[cfg(windows)]
async fn connect(pipe: &str) -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    const ERROR_PIPE_BUSY: i32 = 231;
    for _ in 0..20 {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe) {
            Ok(client) => return Some(client),
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
            Err(_) => return None,
        }
    }
    None
}
