//! `host.http.fetch`: blocking HTTP limited to the origins a manifest declares.
//! Status handling and size limits come from the old `connectors.rs` (`response`, `collect`).

use reqwest::{blocking::Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{collections::HashMap, io::Read, time::Duration};
use url::Url;

pub const MAX_RESPONSE: usize = 512 * 1024;
const MAX_REQUEST: usize = 256 * 1024;
const UNKNOWN_WRITE: &str = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    /// Lower than [`MAX_RESPONSE`] to cap a read.
    #[serde(default)]
    pub max_bytes: Option<usize>,
    /// Keep the first `max_bytes` instead of failing on a larger body.
    #[serde(default)]
    pub truncate: bool,
    /// Turn non-2xx answers into readable errors.
    #[serde(default)]
    pub check: bool,
    /// The request changes something: never retried, unclear failures say so.
    #[serde(default)]
    pub write: bool,
}

/// Sent with every plugin request unless the plugin sets its own: some APIs (GitHub) refuse
/// requests without one.
pub const USER_AGENT: &str = concat!("OpenHarness-Plugin/", env!("CARGO_PKG_VERSION"));

pub fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| "Không khởi tạo được HTTP cho plugin.".into())
}

/// Checks `url` against the allowed origins, then applies a test override.
pub fn allowed_url(
    raw: &str,
    allowed: &[String],
    overrides: &HashMap<String, String>,
) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| format!("Địa chỉ không hợp lệ: {raw}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Địa chỉ không được chứa thông tin đăng nhập.".into());
    }
    let origin = url.origin().ascii_serialization();
    if url.scheme() != "https"
        || !allowed.iter().any(|item| item.trim_end_matches('/') == origin)
    {
        return Err(format!("Plugin chưa khai quyền gọi {origin}."));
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

fn status_error(status: StatusCode, write: bool) -> String {
    match status {
        StatusCode::UNAUTHORIZED => "Phiên xác thực hết hạn hoặc token không hợp lệ. Hãy kết nối lại.".into(),
        StatusCode::FORBIDDEN => "Tài khoản hoặc bot thiếu quyền với tài nguyên đã chọn.".into(),
        StatusCode::NOT_FOUND => "Không tìm thấy tài nguyên hoặc kết nối thiếu quyền truy cập.".into(),
        StatusCode::TOO_MANY_REQUESTS => "Nhà cung cấp đang giới hạn tần suất. Hãy thử lại sau.".into(),
        status if status.is_server_error() && write => UNKNOWN_WRITE.into(),
        status => format!("Nhà cung cấp trả về HTTP {}.", status.as_u16()),
    }
}

pub fn fetch(
    client: &Client,
    request: Request,
    allowed: &[String],
    overrides: &HashMap<String, String>,
) -> Result<Value, String> {
    let url = allowed_url(&request.url, allowed, overrides)?;
    let method = request.method.as_deref().unwrap_or("GET").to_ascii_uppercase();
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| "Phương thức HTTP không hợp lệ.")?;
    if request.body.as_ref().is_some_and(|body| body.len() > MAX_REQUEST) {
        return Err("Nội dung gửi đi quá lớn.".into());
    }
    let limit = request.max_bytes.unwrap_or(MAX_RESPONSE).min(MAX_RESPONSE);
    let write = request.write || !matches!(method, reqwest::Method::GET | reqwest::Method::HEAD);
    let build = || {
        let mut builder = client.request(method.clone(), url.clone());
        for (key, value) in &request.headers {
            builder = builder.header(key, value);
        }
        if let Some(body) = &request.body {
            builder = builder.body(body.clone());
        }
        builder
    };
    let transport = |_: reqwest::Error| {
        if write { UNKNOWN_WRITE } else { "Không kết nối được nhà cung cấp. Hãy thử lại." }.to_string()
    };
    let mut response = build().send().map_err(transport)?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS && !write {
        let wait = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| *seconds <= 3);
        if let Some(seconds) = wait {
            std::thread::sleep(Duration::from_secs(seconds));
            response = build().send().map_err(transport)?;
        }
    }
    let status = response.status();
    if request.check && !status.is_success() {
        return Err(status_error(status, write));
    }
    let mut headers = Map::new();
    for (key, value) in response.headers() {
        if let Ok(text) = value.to_str() {
            headers.insert(key.as_str().to_ascii_lowercase(), json!(text));
        }
    }
    let mut bytes = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| if write { UNKNOWN_WRITE.to_string() } else { "Phản hồi từ nhà cung cấp bị gián đoạn.".into() })?;
    if bytes.len() > limit {
        if !request.truncate {
            return Err(if write { UNKNOWN_WRITE.into() } else { "Phản hồi từ nhà cung cấp quá lớn.".into() });
        }
        bytes.truncate(limit);
    }
    Ok(json!({
        "status": status.as_u16(),
        "ok": status.is_success(),
        "headers": headers,
        "body": String::from_utf8_lossy(&bytes),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_declared_https_origins_pass() {
        let allowed = vec!["https://discord.com".to_string()];
        let none = HashMap::new();
        assert!(allowed_url("https://discord.com/api/v10/users/@me", &allowed, &none).is_ok());
        assert!(allowed_url("https://discord.com.evil.test/x", &allowed, &none).is_err());
        assert!(allowed_url("http://discord.com/x", &allowed, &none).is_err());
        assert!(allowed_url("https://user:pw@discord.com/x", &allowed, &none).is_err());
        assert!(allowed_url("https://slack.com/api", &allowed, &none).is_err());
    }

    #[test]
    fn requests_carry_a_user_agent() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let read = stream.read(&mut request).unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").unwrap();
            String::from_utf8_lossy(&request[..read]).to_ascii_lowercase()
        });
        client().unwrap().get(format!("http://{address}/")).send().unwrap();
        let request = server.join().unwrap();
        assert!(request.contains(&format!("user-agent: {}", USER_AGENT.to_ascii_lowercase())), "{request}");
    }

    #[test]
    fn overrides_move_only_the_origin() {
        let allowed = vec!["https://discord.com".to_string()];
        let overrides = HashMap::from([("https://discord.com".to_string(), "http://127.0.0.1:9000".to_string())]);
        let url = allowed_url("https://discord.com/api/v10/x?y=1", &allowed, &overrides).unwrap();
        assert_eq!(url.as_str(), "http://127.0.0.1:9000/api/v10/x?y=1");
    }
}
