//! `host.oauth`: PKCE with a loopback callback, and the relay flow used by Jira.
//! Moved from the old `connector_oauth.rs` and made provider-neutral: the plugin
//! supplies the endpoints and parses the token response itself.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener},
    time::{Duration, Instant},
};
use url::Url;

const WAIT: Duration = Duration::from_secs(180);
const MAX_TOKEN_BODY: u64 = 32 * 1024;

pub fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(crate::http::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Không khởi tạo được OAuth.".into())
}

fn bounded_json(response: reqwest::blocking::Response) -> Result<Value, String> {
    let mut bytes = Vec::new();
    response
        .take(MAX_TOKEN_BODY + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Phản hồi OAuth bị gián đoạn.")?;
    if bytes.len() as u64 > MAX_TOKEN_BODY {
        return Err("Phản hồi OAuth quá lớn.".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "Phản hồi OAuth không hợp lệ.".into())
}

/// Parses one callback request line; `None` means "not ours, keep waiting".
pub(crate) fn callback(
    line: &str,
    path: &str,
    state: &str,
    keep: &[String],
) -> Option<Result<(String, HashMap<String, String>), String>> {
    let mut parts = line.split_ascii_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let (actual_path, query) = parts.next()?.split_once('?')?;
    if actual_path != path {
        return None;
    }
    let mut fields = HashMap::new();
    let mut url = Url::parse("http://localhost").ok()?;
    url.set_query(Some(query));
    for (key, value) in url.query_pairs() {
        if fields.insert(key.to_string(), value.to_string()).is_some() {
            return None;
        }
    }
    if fields.get("state").map(String::as_str) != Some(state) {
        return None;
    }
    if fields.contains_key("error") {
        return Some(Err("Đăng nhập đã bị hủy hoặc cấp quyền bị từ chối.".into()));
    }
    Some(match fields.get("code").filter(|code| !code.is_empty()) {
        Some(code) => {
            let extras = keep
                .iter()
                .filter_map(|key| fields.get(key).map(|value| (key.clone(), value.clone())))
                .collect();
            Ok((code.clone(), extras))
        }
        None => Err("Callback OAuth thiếu mã đăng nhập.".into()),
    })
}

fn await_callback(
    listener: TcpListener,
    path: &str,
    state: &str,
    keep: &[String],
) -> Result<(String, HashMap<String, String>), String> {
    listener.set_nonblocking(true).map_err(|_| "Không nghe được callback OAuth.")?;
    let deadline = Instant::now() + WAIT;
    loop {
        if Instant::now() > deadline {
            return Err("Đăng nhập đã hết thời gian chờ.".into());
        }
        let mut socket = match listener.accept() {
            Ok((socket, _)) => socket,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(_) => return Err("Không nghe được callback OAuth.".into()),
        };
        let _ = socket.set_nonblocking(false);
        let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
        let parsed = (|| {
            let mut reader = BufReader::new((&socket).take(8192));
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            if !line.ends_with("\r\n") {
                return None;
            }
            let mut header = Vec::new();
            loop {
                header.clear();
                let count = reader.read_until(b'\n', &mut header).ok()?;
                if header == b"\r\n" {
                    break;
                }
                if count == 0 {
                    return None;
                }
            }
            callback(&line, path, state, keep)
        })();
        let (status, body) = if parsed.is_some() {
            ("200 OK", "Open Harness received the sign-in response. Return to the app.")
        } else {
            ("400 Bad Request", "Invalid sign-in response.")
        };
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let _ = socket.write_all(answer.as_bytes());
        if let Some(result) = parsed {
            return result;
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pkce {
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
    /// Extra query parameters for the authorize URL (scope, prompt...).
    #[serde(default)]
    pub params: HashMap<String, String>,
    /// `localhost` or `127.0.0.1`.
    #[serde(default)]
    pub redirect_host: Option<String>,
    /// 0 picks a free port; providers that need a registered port give it here.
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub path: Option<String>,
    /// Callback query fields to return, e.g. `picked_file_ids`.
    #[serde(default)]
    pub keep: Vec<String>,
}

fn safe_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b| b.is_ascii_graphic())
}

pub fn pkce(
    plugin: &str,
    options: Pkce,
    check_url: &dyn Fn(&str) -> Result<Url, String>,
    open: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Value, String> {
    if !safe_text(&options.client_id, 250)
        || (!options.client_secret.is_empty() && !safe_text(&options.client_secret, 250))
    {
        return Err("Kiểm tra OAuth client ID và secret trong cài đặt plugin.".into());
    }
    let authorize = check_url(&options.authorize_url)?;
    let token = check_url(&options.token_url)?;
    let host = match options.redirect_host.as_deref() {
        None | Some("127.0.0.1") => "127.0.0.1",
        Some("localhost") => "localhost",
        Some(_) => return Err("redirectHost chỉ nhận localhost hoặc 127.0.0.1.".into()),
    };
    let path = options.path.clone().unwrap_or_else(|| format!("/oauth/{plugin}/callback"));
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b)) {
        return Err("Đường dẫn callback OAuth không hợp lệ.".into());
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, options.port))
        .map_err(|_| "Không mở được cổng nhận OAuth cục bộ.")?;
    let port = listener.local_addr().map_err(|_| "Không đọc được cổng OAuth.")?.port();
    let redirect = format!("http://{host}:{port}{path}");
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = authorize;
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in &options.params {
            if !matches!(key.as_str(), "client_id" | "redirect_uri" | "state" | "code_challenge" | "code_challenge_method") {
                query.append_pair(key, value);
            }
        }
        query.extend_pairs([
            ("client_id", options.client_id.as_str()),
            ("redirect_uri", &redirect),
            ("state", &state),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
    }
    open(url.as_str())?;
    let (code, extras) = await_callback(listener, &path, &state, &options.keep)?;
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("client_id", options.client_id.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("code", code.as_str()),
        ("code_verifier", verifier.as_str()),
    ];
    if !options.client_secret.is_empty() {
        form.push(("client_secret", options.client_secret.as_str()));
    }
    let response = client()?
        .post(token)
        .form(&form)
        .send()
        .map_err(|_| "Không liên lạc được máy chủ OAuth.")?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Err(format!(
            "Máy chủ OAuth từ chối yêu cầu (HTTP {status}). Hãy kiểm tra cấu hình và quyền."
        ));
    }
    Ok(json!({"status": status, "tokens": bounded_json(response)?, "extras": extras}))
}

/// A relay is a server the person runs; only an HTTPS root URL is accepted.
pub fn relay_endpoint(base: &str, path: &str) -> Result<Url, String> {
    let mut url = Url::parse(base).map_err(|_| "Địa chỉ relay không hợp lệ.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Dùng địa chỉ gốc HTTPS của relay do cậu quản lý.".into());
    }
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b)) {
        return Err("Đường dẫn relay không hợp lệ.".into());
    }
    url.set_path(path);
    Ok(url)
}

/// Relay sign-in: the app proves possession of `proof` when claiming the tokens,
/// so a leaked handoff code is useless.
pub fn relay_login(
    relay: &str,
    callback_path: &str,
    open: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Value, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| "Không mở được cổng nhận OAuth cục bộ.")?;
    let port = listener.local_addr().map_err(|_| "Không đọc được cổng OAuth.")?.port().to_string();
    let proof = random()?;
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(proof.as_bytes()));
    let mut start = relay_endpoint(relay, "/oauth/start")?;
    start.query_pairs_mut().extend_pairs([("challenge", &hash), ("port", &port)]);
    open(start.as_str())?;
    let (handoff, _) = await_callback(listener, callback_path, &hash, &[])?;
    relay_post(relay, "/oauth/claim", &json!({"proof": proof, "handoff": handoff}))
}

pub fn relay_post(relay: &str, path: &str, body: &Value) -> Result<Value, String> {
    let response = client()?
        .post(relay_endpoint(relay, path)?)
        .json(body)
        .send()
        .map_err(|_| "Không liên lạc được relay.")?;
    if !response.status().is_success() {
        return Err(format!("Relay từ chối yêu cầu (HTTP {}).", response.status().as_u16()));
    }
    bounded_json(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_requires_the_exact_path_and_state_and_one_code() {
        let keep = vec!["picked_file_ids".to_string()];
        let (code, extras) = callback("GET /cb?code=1&state=proof&picked_file_ids=a HTTP/1.1", "/cb", "proof", &keep)
            .unwrap()
            .unwrap();
        assert_eq!(code, "1");
        assert_eq!(extras["picked_file_ids"], "a");
        assert!(callback("GET /cb2?code=1&state=proof HTTP/1.1", "/cb", "proof", &keep).is_none());
        assert!(callback("GET /cb?code=1&state=wrong HTTP/1.1", "/cb", "proof", &keep).is_none());
        assert!(callback("GET /cb?code=1&code=2&state=proof HTTP/1.1", "/cb", "proof", &keep).is_none());
    }

    #[test]
    fn relay_must_be_an_https_root() {
        assert!(relay_endpoint("https://relay.example.com/", "/oauth/claim").is_ok());
        assert!(relay_endpoint("http://relay.example.com/", "/oauth/claim").is_err());
        assert!(relay_endpoint("https://relay.example.com/sub", "/oauth/claim").is_err());
        assert!(relay_endpoint("https://relay.example.com/", "/../x?y").is_err());
    }
}
