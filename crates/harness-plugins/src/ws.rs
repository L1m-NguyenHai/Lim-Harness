//! `host.ws`: blocking WebSocket clients for plugins, limited to the `wss://` origins a
//! manifest declares. A plugin's listener (`export function listen`) uses it to hold a
//! gateway connection such as Discord's; `recv` waits in short slices so a stop request
//! from the person is seen within a quarter second.

use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tungstenite::{
    protocol::{frame::coding::CloseCode, CloseFrame, WebSocketConfig},
    stream::MaybeTlsStream,
    Message, WebSocket,
};
use url::Url;

const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const MAX_SEND: usize = 1024 * 1024;
const MAX_OPEN: usize = 4;
pub const MAX_WAIT: u64 = 10_000;
const SLICE: Duration = Duration::from_millis(250);

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

#[derive(Default)]
pub struct Sockets {
    next: u32,
    open: HashMap<u32, Socket>,
}

/// Checks `raw` against the declared `wss://` origins. A test override may move an
/// origin to a local `ws://` server.
pub fn allowed_url(raw: &str, allowed: &[String], overrides: &HashMap<String, String>) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| format!("Địa chỉ WebSocket không hợp lệ: {raw}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Địa chỉ không được chứa thông tin đăng nhập.".into());
    }
    let origin = url.origin().ascii_serialization();
    let host = url.host_str().unwrap_or_default();
    let matches = |item: &String| {
        let item = item.trim_end_matches('/');
        // `wss://*.example.com`: any subdomain on the default port.
        match item.strip_prefix("wss://*.") {
            Some(domain) => url.port().is_none() && host.len() > domain.len() + 1 && host.ends_with(&format!(".{domain}")),
            None => item == origin,
        }
    };
    if url.scheme() != "wss" || !allowed.iter().any(matches) {
        return Err(format!("Plugin chưa khai quyền ws tới {origin}."));
    }
    match overrides.get(&origin) {
        Some(target) => {
            let target = Url::parse(target).map_err(|_| "Override không hợp lệ.")?;
            let mut moved = url.clone();
            moved.set_scheme(target.scheme()).map_err(|_| "Override không hợp lệ.")?;
            moved.set_host(target.host_str()).map_err(|_| "Override không hợp lệ.")?;
            moved.set_port(target.port()).map_err(|_| "Override không hợp lệ.")?;
            Ok(moved)
        }
        None => Ok(url),
    }
}

// ring, as reqwest uses here; aws-lc-rs (post-quantum) would need a C toolchain on Windows.
#[allow(deprecated)]
fn tls() -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

fn tcp(socket: &Socket) -> &TcpStream {
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => stream,
        MaybeTlsStream::Rustls(stream) => &stream.sock,
        _ => unreachable!("only plain and rustls streams are opened"),
    }
}

fn timed_out(error: &tungstenite::Error) -> bool {
    matches!(error, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

impl Sockets {
    pub fn connect(&mut self, url: Url) -> Result<Value, String> {
        if self.open.len() >= MAX_OPEN {
            return Err("Plugin đã mở quá nhiều kết nối WebSocket.".into());
        }
        let host = url.host_str().ok_or("Địa chỉ WebSocket thiếu máy chủ.")?.to_string();
        let port = url.port_or_known_default().ok_or("Địa chỉ WebSocket thiếu cổng.")?;
        let address = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|_| format!("Không tìm thấy máy chủ {host}."))?
            .next()
            .ok_or_else(|| format!("Không tìm thấy máy chủ {host}."))?;
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(10))
            .map_err(|_| format!("Không kết nối được {host}."))?;
        stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
        stream.set_write_timeout(Some(Duration::from_secs(15))).ok();
        let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
        let connector = (url.scheme() == "wss").then(|| tungstenite::Connector::Rustls(tls()));
        let (socket, _) = tungstenite::client_tls_with_config(url.as_str(), stream, Some(config), connector)
            .map_err(|e| format!("Bắt tay WebSocket với {host} thất bại: {}", short(&e)))?;
        self.next += 1;
        self.open.insert(self.next, socket);
        Ok(json!(self.next))
    }

    fn socket(&mut self, handle: &Value) -> Result<(u32, &mut Socket), String> {
        let id = handle.as_u64().and_then(|v| u32::try_from(v).ok()).ok_or("Mã kết nối WebSocket không hợp lệ.")?;
        let socket = self.open.get_mut(&id).ok_or("Kết nối WebSocket đã đóng.")?;
        Ok((id, socket))
    }

    pub fn send(&mut self, handle: &Value, text: &str) -> Result<Value, String> {
        if text.len() > MAX_SEND {
            return Err("Tin WebSocket quá lớn.".into());
        }
        let (id, socket) = self.socket(handle)?;
        if let Err(error) = socket.send(Message::text(text)) {
            self.open.remove(&id);
            return Err(format!("Gửi WebSocket thất bại: {}", short(&error)));
        }
        Ok(Value::Null)
    }

    /// The next text message, or `{timeout}`, `{closed, code}`, `{stop}`.
    pub fn recv(&mut self, handle: &Value, wait_ms: u64, stop: Option<&AtomicBool>) -> Result<Value, String> {
        let until = Instant::now() + Duration::from_millis(wait_ms.clamp(1, MAX_WAIT));
        let (id, socket) = self.socket(handle)?;
        loop {
            if stop.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
                return Ok(json!({"stop": true}));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(json!({"timeout": true}));
            }
            tcp(socket).set_read_timeout(Some(left.min(SLICE))).ok();
            match socket.read() {
                Ok(Message::Text(text)) => return Ok(json!({"text": text.as_str()})),
                Ok(Message::Binary(_)) => return Err("Máy chủ gửi dữ liệu nhị phân; plugin chỉ nhận văn bản.".into()),
                Ok(Message::Close(frame)) => {
                    let _ = socket.flush();
                    self.open.remove(&id);
                    let code = frame.map(|f| u16::from(f.code)).unwrap_or(1005);
                    return Ok(json!({"closed": true, "code": code}));
                }
                // Pings are answered by tungstenite on the next write or flush.
                Ok(_) => {
                    let _ = socket.flush();
                }
                Err(error) if timed_out(&error) => {}
                Err(error) => {
                    self.open.remove(&id);
                    let code = match error {
                        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => 1000,
                        _ => 1006,
                    };
                    return Ok(json!({"closed": true, "code": code}));
                }
            }
        }
    }

    pub fn close(&mut self, handle: &Value, code: u16) -> Result<Value, String> {
        let Ok((id, socket)) = self.socket(handle) else { return Ok(Value::Null) };
        let code = if (1000..5000).contains(&code) { code } else { 1000 };
        let _ = socket.close(Some(CloseFrame { code: CloseCode::from(code), reason: "".into() }));
        let _ = socket.flush();
        self.open.remove(&id);
        Ok(Value::Null)
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        for socket in self.open.values_mut() {
            let _ = socket.close(None);
            let _ = socket.flush();
        }
    }
}

fn short(error: &impl std::fmt::Display) -> String {
    error.to_string().chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_declared_wss_origins_pass() {
        let allowed = vec!["wss://gateway.discord.gg".to_string()];
        let none = HashMap::new();
        assert!(allowed_url("wss://gateway.discord.gg/?v=10&encoding=json", &allowed, &none).is_ok());
        assert!(allowed_url("ws://gateway.discord.gg/", &allowed, &none).is_err());
        assert!(allowed_url("wss://gateway.discord.gg.evil.test/", &allowed, &none).is_err());
        assert!(allowed_url("wss://u:p@gateway.discord.gg/", &allowed, &none).is_err());
        let wild = vec!["wss://*.discord.gg".to_string()];
        assert!(allowed_url("wss://gateway-us-east1-b.discord.gg/?v=10", &wild, &none).is_ok());
        assert!(allowed_url("wss://discord.gg/", &wild, &none).is_err());
        assert!(allowed_url("wss://x.discord.gg:444/", &wild, &none).is_err());
        assert!(allowed_url("wss://evildiscord.gg/", &wild, &none).is_err());
        let moved = HashMap::from([("wss://gateway.discord.gg".to_string(), "ws://127.0.0.1:9001".to_string())]);
        assert_eq!(allowed_url("wss://gateway.discord.gg/?v=10", &allowed, &moved).unwrap().as_str(), "ws://127.0.0.1:9001/?v=10");
    }

    #[test]
    fn talks_to_a_local_server_and_sees_stop_and_close() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket.send(Message::text("hello")).unwrap();
            let echo = socket.read().unwrap();
            socket.send(echo).unwrap();
            // Quiet long enough for a timeout and a stop, then close.
            std::thread::sleep(Duration::from_millis(900));
            socket.close(Some(CloseFrame { code: CloseCode::from(4014), reason: "".into() })).unwrap();
            let _ = socket.flush();
            while socket.read().is_ok() {}
        });
        let mut sockets = Sockets::default();
        let handle = sockets.connect(Url::parse(&format!("ws://{address}/")).unwrap()).unwrap();
        assert_eq!(sockets.recv(&handle, 2000, None).unwrap(), json!({"text": "hello"}));
        sockets.send(&handle, "xin chào").unwrap();
        assert_eq!(sockets.recv(&handle, 2000, None).unwrap(), json!({"text": "xin chào"}));
        assert_eq!(sockets.recv(&handle, 300, None).unwrap(), json!({"timeout": true}));
        let stop = AtomicBool::new(true);
        assert_eq!(sockets.recv(&handle, 2000, Some(&stop)).unwrap(), json!({"stop": true}));
        assert_eq!(sockets.recv(&handle, 3000, None).unwrap(), json!({"closed": true, "code": 4014}));
        assert!(sockets.send(&handle, "x").is_err());
        server.join().unwrap();
    }
}
