use crate::{connectors::Secret, vault_setup::open_external_uri};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, RequestBuilder, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};

const SLACK_TOKEN: &str = "https://slack.com/api/oauth.v2.access";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";
const SLACK_PORT: u16 = 48172;

fn client() -> Result<Client, String> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Không khởi tạo được OAuth.".into())
}

fn random() -> Result<String, String> {
    let rng = ring::rand::SystemRandom::new();
    let bytes = ring::rand::generate::<[u8; 32]>(&rng)
        .map_err(|_| "Không tạo được khóa bảo vệ đăng nhập.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.expose()))
}

fn launch(url: &Url) -> Result<(), String> {
    open_external_uri(url.as_str()).map_err(|_| "Không mở được trình duyệt hệ thống.".into())
}

fn endpoint(base: &str, path: &str) -> Result<Url, String> {
    let mut url = Url::parse(base).map_err(|_| "Địa chỉ relay Jira không hợp lệ.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Dùng địa chỉ gốc HTTPS của relay Jira do cậu quản lý.".into());
    }
    url.set_path(path);
    Ok(url)
}

async fn bounded_json(response: reqwest::Response) -> Result<Value, String> {
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "Phản hồi OAuth bị gián đoạn.")?;
        if chunk.len() > 32_768 - bytes.len() {
            return Err("Phản hồi OAuth quá lớn.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "Phản hồi OAuth không hợp lệ.".into())
}

async fn send(request: RequestBuilder) -> Result<reqwest::Response, String> {
    request
        .send()
        .await
        .map_err(|_| "Không liên lạc được máy chủ OAuth.".into())
}

async fn token_response(
    request: RequestBuilder,
    provider: &str,
    client_secret: &str,
    old_refresh: Option<&str>,
) -> Result<Secret, String> {
    let result = send(request).await?;
    if !result.status().is_success() {
        return Err(format!(
            "Máy chủ OAuth từ chối yêu cầu (HTTP {}). Hãy kiểm tra cấu hình và quyền.",
            result.status().as_u16()
        ));
    }
    let value = bounded_json(result).await?;
    if provider == "slack" && value["ok"] != true {
        return Err(match value["error"].as_str().unwrap_or_default() {
            "invalid_client_id" => "Slack không nhận diện OAuth client ID.",
            "bad_redirect_uri" => "Slack chưa đăng ký đúng callback hoặc chưa bật PKCE.",
            "invalid_grant" | "invalid_code" => "Mã Slack đã hết hạn. Hãy đăng nhập lại.",
            _ => "Slack từ chối OAuth. Kiểm tra quyền user và PKCE.",
        }
        .into());
    }
    let info = if provider == "slack" && value["authed_user"].is_object() {
        &value["authed_user"]
    } else {
        &value
    };
    if !info["token_type"].as_str().is_some_and(|kind| {
        kind.eq_ignore_ascii_case("bearer") || (provider == "slack" && kind == "user")
    }) {
        return Err("Nhà cung cấp trả loại token không được hỗ trợ.".into());
    }
    let access_token = info["access_token"]
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or("Nhà cung cấp không trả access token.")?;
    let expires_at = info["expires_in"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| chrono::Utc::now().timestamp().checked_add(seconds));
    Ok(Secret {
        access_token: access_token.into(),
        refresh_token: info["refresh_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .or(old_refresh)
            .map(str::to_owned),
        expires_at,
        client_secret: client_secret.into(),
    })
}

fn callback(
    line: &str,
    path: &str,
    state: &str,
) -> Option<Result<(String, Option<String>), String>> {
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
        if fields.insert(key, value).is_some() {
            return None;
        }
    }
    if fields.get("state").map(|value| value.as_ref()) != Some(state) {
        return None;
    }
    if fields.contains_key("error") {
        return Some(Err("Đăng nhập đã bị hủy hoặc cấp quyền bị từ chối.".into()));
    }
    Some(match fields.get("code").filter(|code| !code.is_empty()) {
        Some(code) => {
            let picked = fields
                .get("picked_file_ids")
                .map(|ids| ids.as_ref())
                .filter(|id| !id.is_empty() && !id.contains(','))
                .map(str::to_owned);
            Ok((code.to_string(), picked))
        }
        None => Err("Callback OAuth thiếu mã đăng nhập.".into()),
    })
}

async fn await_callback(
    listener: TcpListener,
    path: &str,
    state: &str,
) -> Result<(String, Option<String>), String> {
    loop {
        let (mut socket, _) = listener
            .accept()
            .await
            .map_err(|_| "Không nghe được callback OAuth.")?;
        let mut reader = BufReader::new((&mut socket).take(8192));
        let parsed = timeout(Duration::from_secs(2), async {
            let mut line = String::new();
            reader.read_line(&mut line).await.ok()?;
            if !line.ends_with("\r\n") {
                return None;
            }
            let mut header = Vec::new();
            loop {
                header.clear();
                let count = reader.read_until(b'\n', &mut header).await.ok()?;
                if header == b"\r\n" {
                    break;
                }
                if count == 0 {
                    return None;
                }
            }
            callback(&line, path, state)
        })
        .await
        .ok()
        .flatten();
        drop(reader);
        let (status, body) = if parsed.is_some() {
            (
                "200 OK",
                "Open Harness received the sign-in response. Return to the app.",
            )
        } else {
            ("400 Bad Request", "Invalid sign-in response.")
        };
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let _ = timeout(Duration::from_secs(2), socket.write_all(answer.as_bytes())).await;
        if let Some(result) = parsed {
            return result;
        }
    }
}

pub async fn login(
    provider: &str,
    client_id: &str,
    client_secret: &str,
    relay: &str,
    picker: bool,
) -> Result<(Secret, Option<String>), String> {
    if provider == "jira" {
        return jira_login(relay).await.map(|secret| (secret, None));
    }
    if !matches!(provider, "slack" | "drive")
        || client_id.is_empty()
        || client_id.len() > 250
        || !client_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        || (provider == "drive"
            && (client_secret.is_empty() || client_secret.len() > 250 || !client_secret.is_ascii()))
    {
        return Err("Kiểm tra OAuth client ID và secret trong cấu hình nhà cung cấp.".into());
    }
    let slack = provider == "slack";
    let path = if slack {
        "/oauth/slack/callback"
    } else {
        "/oauth/drive/callback"
    };
    let listener = TcpListener::bind((
        std::net::Ipv4Addr::LOCALHOST,
        if slack { SLACK_PORT } else { 0 },
    ))
    .await
    .map_err(|_| "Không mở được cổng nhận OAuth cục bộ.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Không đọc được cổng OAuth.")?
        .port();
    let host = if slack { "localhost" } else { "127.0.0.1" };
    let redirect = format!("http://{host}:{port}{path}");
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(if slack {
        "https://slack.com/oauth/v2/authorize"
    } else {
        "https://accounts.google.com/o/oauth2/v2/auth"
    })
    .map_err(|_| "Địa chỉ OAuth không hợp lệ.")?;
    {
        let mut query = url.query_pairs_mut();
        query.extend_pairs([
            ("client_id", client_id),
            ("redirect_uri", &redirect),
            ("state", &state),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if slack {
            query.extend_pairs([
                ("scope", ""),
                ("user_scope", "channels:read,channels:history,chat:write"),
            ]);
        } else {
            query.extend_pairs([
                ("response_type", "code"),
                ("scope", "https://www.googleapis.com/auth/drive.file"),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("include_granted_scopes", "false"),
            ]);
            if picker {
                query.append_pair("trigger_onepick", "true");
            }
        }
    }
    launch(&url)?;
    let (code, picked) = timeout(
        Duration::from_secs(180),
        await_callback(listener, path, &state),
    )
    .await
    .map_err(|_| "Đăng nhập đã hết thời gian chờ.")??;
    let mut parameters = vec![
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("redirect_uri", &redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ];
    if !slack {
        parameters.push(("client_secret", client_secret));
    }
    let tokens = token_response(
        client()?
            .post(if slack { SLACK_TOKEN } else { GOOGLE_TOKEN })
            .form(&parameters),
        provider,
        if slack { "" } else { client_secret },
        None,
    )
    .await?;
    Ok((tokens, picked))
}

async fn jira_login(relay: &str) -> Result<Secret, String> {
    let path = "/oauth/jira/callback";
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "Không mở được cổng nhận Jira cục bộ.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Không đọc được cổng OAuth.")?
        .port()
        .to_string();
    let proof = random()?;
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(proof.as_bytes()));
    let mut start = endpoint(relay, "/oauth/start")?;
    start
        .query_pairs_mut()
        .extend_pairs([("challenge", &hash), ("port", &port)]);
    launch(&start)?;
    let (handoff, _) = timeout(
        Duration::from_secs(180),
        await_callback(listener, path, &hash),
    )
    .await
    .map_err(|_| "Đăng nhập Jira đã hết thời gian chờ.")??;
    let response = send(
        client()?
            .post(endpoint(relay, "/oauth/claim")?)
            .json(&json!({"proof": proof, "handoff": handoff})),
    )
    .await?;
    if !response.status().is_success() {
        return Err("Relay Jira không xác nhận được lượt đăng nhập.".into());
    }
    parse_jira_token(&bounded_json(response).await?, None)
}

fn parse_jira_token(value: &Value, old_refresh: Option<&str>) -> Result<Secret, String> {
    let access_token = value["access_token"]
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or("Relay Jira không trả access token.")?;
    let expires_at = value["expires_in"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| chrono::Utc::now().timestamp().checked_add(seconds))
        .ok_or("Token Jira thiếu thời hạn.")?;
    Ok(Secret {
        access_token: access_token.into(),
        client_secret: String::new(),
        expires_at: Some(expires_at),
        refresh_token: value["refresh_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .or(old_refresh)
            .map(str::to_owned),
    })
}

pub async fn refresh(
    provider: &str,
    client_id: &str,
    relay: &str,
    secret: &Secret,
) -> Result<Secret, String> {
    let refresh = secret
        .refresh_token
        .as_deref()
        .ok_or("Phiên hết hạn. Hãy kết nối lại.")?;
    let client = client()?;
    if provider == "jira" {
        let value = send(
            client
                .post(endpoint(relay, "/oauth/refresh")?)
                .json(&json!({"refreshToken": refresh})),
        )
        .await?;
        if !value.status().is_success() {
            return Err(
                "Relay Jira không làm mới được phiên. Hãy thử lại hoặc kết nối lại.".into(),
            );
        }
        return parse_jira_token(&bounded_json(value).await?, Some(refresh));
    }
    let url = match provider {
        "slack" => SLACK_TOKEN,
        "drive" => GOOGLE_TOKEN,
        _ => return Err("Kết nối này không hỗ trợ làm mới.".into()),
    };
    let mut parameters = vec![
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", refresh),
    ];
    if provider == "drive" {
        parameters.push(("client_secret", &secret.client_secret));
    }
    token_response(
        client.post(url).form(&parameters),
        provider,
        &secret.client_secret,
        Some(refresh),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_requires_the_exact_path_and_state_and_one_code() {
        assert_eq!(
            callback(
                "GET /cb?code=1&state=proof&picked_file_ids=a HTTP/1.1",
                "/cb",
                "proof"
            )
            .unwrap()
            .unwrap(),
            ("1".into(), Some("a".into()))
        );
        assert!(callback("GET /cb2?code=1&state=proof HTTP/1.1", "/cb", "proof").is_none());
        assert!(callback("GET /cb?code=1&state=wrong HTTP/1.1", "/cb", "proof").is_none());
        assert!(callback("GET /cb?code=1&code=2&state=proof HTTP/1.1", "/cb", "proof").is_none());
    }
}
