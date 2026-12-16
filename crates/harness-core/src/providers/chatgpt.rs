//! ChatGPT through the user's own plan (Plus/Pro): OAuth with PKCE against auth.openai.com as a
//! dynamically registered agent client, a loopback callback on this machine, the plan's model
//! catalog and the Responses API. Moved from the desktop app so the CLI can use it too; the
//! desktop keeps the session in memory, the CLI keeps only the refresh token (Credential Manager).
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};
use uuid::Uuid;

pub const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
pub const RESOURCE: &str = "https://api.openai.com/v1";
pub const CALLBACK: &str = "/auth/callback";
pub const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
pub const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
pub const TEST_PROMPT: &str = "Reply with exactly: OK";
pub const MODEL_PREFIX: &str = "chatgpt:";
pub const EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

pub fn http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Không khởi tạo được kết nối HTTPS tới OpenAI.".into())
}

pub fn has_plan_permission(scope: &str) -> bool {
    [PLAN_SCOPE, "resource.invoke"]
        .iter()
        .all(|required| scope.split_ascii_whitespace().any(|granted| granted == *required))
}

/// A finished sign-in: who signed in and the tokens.
#[derive(Debug)]
pub struct Login {
    pub client_id: String,
    pub subject: String,
    pub email: Option<String>,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub scope: String,
    pub expires_in: u64,
}

/// Opens the authorization page with `open`, waits up to 3 minutes for the browser to come back
/// to a one-time loopback port, exchanges the code and verifies the ID token.
/// `client_id` is the client registered on an earlier sign-in, if any. `issued` receives a newly
/// issued client ID before the code exchange, so it is kept even when the exchange fails
/// (OpenAI: after `invalid_grant`, start again "with the issued client ID retained").
pub async fn sign_in(
    host_id: &str,
    client_id: Option<&str>,
    open: impl FnOnce(&str) -> Result<(), String>,
    issued: impl FnOnce(&str),
) -> Result<Login, String> {
    let first = client_id.is_none();
    let client_id = client_id.unwrap_or(DYNAMIC_CLIENT);
    let client = http_client()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "Không mở được cổng đăng nhập trên máy.")?;
    let port = listener.local_addr().map_err(|_| "Không đọc được cổng đăng nhập.")?.port();
    let redirect = format!("http://127.0.0.1:{port}{CALLBACK}");
    let state_nonce = Uuid::new_v4().to_string();
    let nonce = Uuid::new_v4().to_string();
    let random = ring::rand::generate::<[u8; 32]>(&ring::rand::SystemRandom::new())
        .map_err(|_| "Không tạo được mã bảo vệ đăng nhập.")?;
    let verifier = URL_SAFE_NO_PAD.encode(random.expose());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(AUTHORIZE).expect("fixed OpenAI authorization URL");
    {
        let mut query = url.query_pairs_mut();
        query.extend_pairs([
            ("client_id", client_id),
            ("ext_agent_host_id", host_id),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", SCOPES),
            ("resource", RESOURCE),
            ("state", &state_nonce),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if first {
            query.append_pair("agent_name_hint", "Open Harness");
        }
    }
    open(url.as_str())?;
    let grant = timeout(Duration::from_secs(180), await_callback(listener, &redirect, &state_nonce, client_id))
        .await
        .map_err(|_| "Đăng nhập đã hết thời gian chờ. Hãy thử lại.")??;
    if first {
        issued(&grant.client_id);
    }
    let tokens: Tokens = read_json(
        client.post(TOKEN).form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &grant.client_id),
            ("code", &grant.code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
            ("resource", RESOURCE),
        ]),
        "Đổi mã đăng nhập",
    )
    .await?;
    if !tokens.token_type.eq_ignore_ascii_case("Bearer") || tokens.access_token.is_empty() {
        return Err("OpenAI trả về thông tin xác thực không hợp lệ.".into());
    }
    let id_token = tokens.id_token.as_deref().ok_or("OpenAI không trả ID token.")?;
    let identity = verify_identity(&client, id_token, &grant.client_id, &nonce).await?;
    Ok(Login {
        client_id: grant.client_id,
        subject: identity.sub,
        email: identity.email,
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        scope: tokens.scope,
        expires_in: tokens.expires_in,
    })
}

/// New tokens from a refresh token (the CLI's next run). The refresh token may be rotated.
#[derive(Debug)]
pub struct Refreshed {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub scope: String,
    pub expires_in: u64,
}

pub async fn refresh(client_id: &str, refresh_token: &str) -> Result<Refreshed, String> {
    let tokens: Tokens = read_json(
        http_client()?.post(TOKEN).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("resource", RESOURCE),
        ]),
        "Gia hạn phiên ChatGPT",
    )
    .await?;
    if !tokens.token_type.eq_ignore_ascii_case("Bearer") || tokens.access_token.is_empty() {
        return Err("OpenAI trả về thông tin xác thực không hợp lệ.".into());
    }
    Ok(Refreshed { access_token: tokens.access_token, refresh_token: tokens.refresh_token, scope: tokens.scope, expires_in: tokens.expires_in })
}

/// Revokes a refresh token (preferred) or an access token. Ok(false) when OpenAI refused.
pub async fn revoke(client_id: &str, token: &str, refresh: bool) -> Result<bool, String> {
    let hint = if refresh { "refresh_token" } else { "access_token" };
    let request = http_client()?.post(REVOKE).form(&[("token", token), ("token_type_hint", hint), ("client_id", client_id)]);
    Ok(send(request, "Thu hồi phiên ChatGPT").await.is_ok())
}

pub struct Grant {
    pub client_id: String,
    pub code: String,
}

pub fn parse_callback(request: &str, redirect: &Url, state: &str, client_id: &str) -> Option<Result<Grant, &'static str>> {
    let mut fields = request.split_ascii_whitespace();
    if fields.next()? != "GET" {
        return None;
    }
    let target = fields.next()?.strip_prefix(CALLBACK)?.strip_prefix('?')?;
    let mut url = redirect.clone();
    url.set_query(Some(target));
    let query: Vec<_> = url.query_pairs().collect();
    let get = |key: &str| {
        let mut matches = query.iter().filter(|(name, _)| name == key);
        let value = &matches.next()?.1;
        (matches.next().is_none() && !value.is_empty()).then_some(value.as_ref())
    };
    if get("state") != Some(state) {
        return None;
    }
    if query.iter().any(|(name, _)| name == "error") {
        return Some(Err("OpenAI đã dừng đăng nhập hoặc quyền truy cập đã bị từ chối."));
    }
    let issued = get("client_id");
    let issued = if client_id == DYNAMIC_CLIENT {
        issued.filter(|id| *id != DYNAMIC_CLIENT)
    } else if query.iter().any(|(name, _)| name == "client_id") {
        issued.filter(|id| *id == client_id)
    } else {
        Some(client_id)
    };
    Some(match (issued, get("code")) {
        (Some(client_id), Some(code)) => Ok(Grant { client_id: client_id.into(), code: code.into() }),
        _ => Err("OpenAI trả về mã hoặc đăng ký không hợp lệ."),
    })
}

pub async fn await_callback(listener: TcpListener, redirect: &str, state: &str, client_id: &str) -> Result<Grant, String> {
    let redirect = Url::parse(redirect).map_err(|_| "Địa chỉ đăng nhập cục bộ không hợp lệ.")?;
    loop {
        let (mut socket, _) = listener.accept().await.map_err(|_| "Mất kết nối callback.")?;
        let mut line = String::new();
        let mut reader = BufReader::new((&mut socket).take(8192));
        if !matches!(timeout(Duration::from_secs(2), reader.read_line(&mut line)).await, Ok(Ok(_))) || !line.ends_with("\r\n") {
            continue;
        }
        // Consume bounded headers before closing so the browser receives our response.
        let mut headers = Vec::new();
        let _ = timeout(Duration::from_secs(2), async {
            loop {
                headers.clear();
                if reader.read_until(b'\n', &mut headers).await? == 0 || headers == b"\r\n" {
                    return Ok::<_, std::io::Error>(());
                }
            }
        })
        .await;
        drop(reader);
        let result = parse_callback(&line, &redirect, state, client_id);
        let (status, body) = if result.is_some() {
            ("200 OK", "Open Harness received the sign-in response. Return to the app.")
        } else {
            ("400 Bad Request", "Invalid sign-in request.")
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = timeout(Duration::from_secs(2), socket.write_all(response.as_bytes())).await;
        if let Some(result) = result {
            return result.map_err(str::to_owned);
        }
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    token_type: String,
    expires_in: u64,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    kid: String,
}

#[derive(Deserialize)]
pub struct KeySet {
    keys: Vec<RsaKey>,
}

#[derive(Deserialize)]
struct RsaKey {
    kty: String,
    kid: String,
    n: Option<String>,
    e: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
pub struct Identity {
    iss: String,
    pub sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: i64,
    nonce: String,
    pub email: Option<String>,
}

async fn verify_identity(client: &Client, token: &str, client_id: &str, nonce: &str) -> Result<Identity, String> {
    let keys: KeySet = read_json(client.get(JWKS), "Tải khóa xác minh OpenAI").await?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    verify_token(token, client_id, nonce, &keys, now)
}

pub fn verify_token(token: &str, client_id: &str, nonce: &str, keys: &KeySet, now: i64) -> Result<Identity, String> {
    const INVALID: &str = "Không xác minh được danh tính ChatGPT.";
    let (signed, signature) = token.rsplit_once('.').ok_or(INVALID)?;
    let (header, claims) = signed.split_once('.').ok_or(INVALID)?;
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| INVALID);
    let header: JwtHeader = serde_json::from_slice(&decode(header)?).map_err(|_| INVALID)?;
    if header.alg != "RS256" {
        return Err(INVALID.into());
    }
    let key = keys.keys.iter().find(|key| key.kty == "RSA" && key.kid == header.kid).ok_or(INVALID)?;
    RsaPublicKeyComponents { n: decode(key.n.as_deref().ok_or(INVALID)?)?, e: decode(key.e.as_deref().ok_or(INVALID)?)? }
        .verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &decode(signature)?)
        .map_err(|_| INVALID)?;
    let identity: Identity = serde_json::from_slice(&decode(claims)?).map_err(|_| INVALID)?;
    let valid_audience = match &identity.aud {
        Audience::One(audience) => audience == client_id,
        Audience::Many(audiences) => {
            audiences.iter().any(|audience| audience == client_id) && (audiences.len() == 1 || identity.azp.as_deref() == Some(client_id))
        }
    };
    if !valid_audience
        || identity.azp.as_deref().is_some_and(|azp| azp != client_id)
        || identity.iss != ISSUER
        || identity.nonce != nonce
        || identity.sub.is_empty()
        || identity.exp <= now
    {
        return Err(INVALID.into());
    }
    Ok(identity)
}

pub async fn send(request: reqwest::RequestBuilder, operation: &str) -> Result<reqwest::Response, String> {
    let response = request.send().await.map_err(|_| format!("{operation} thất bại. Kiểm tra kết nối mạng."))?;
    let status = response.status();
    if !status.is_success() {
        let reason = response.bytes().await.ok().and_then(|body| error_reason(&body)).map(|r| format!(": {r}")).unwrap_or_default();
        return Err(format!("{operation} thất bại (HTTP {}{reason}).", status.as_u16()));
    }
    Ok(response)
}

/// OpenAI's own error code and message, so a refusal says why. Both OAuth
/// (`error`, `error_description`) and API (`error.code`, `error.message`) shapes; capped.
pub fn error_reason(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    fn text(v: Option<&Value>) -> Option<&str> {
        v.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
    }
    let (code, message) = match value.get("error") {
        Some(Value::Object(_)) => {
            let error = &value["error"];
            (text(error.get("code")).or(text(error.get("type"))), text(error.get("message")))
        }
        other => (text(other), text(value.get("error_description"))),
    };
    let reason = match (code, message) {
        (Some(code), Some(message)) => format!("{code} — {message}"),
        (Some(one), None) | (None, Some(one)) => one.to_owned(),
        (None, None) => return None,
    };
    Some(reason.chars().filter(|c| !c.is_control()).take(240).collect())
}

pub async fn read_json<T: DeserializeOwned>(request: reqwest::RequestBuilder, operation: &str) -> Result<T, String> {
    send(request, operation).await?.json().await.map_err(|_| format!("{operation}: phản hồi không hợp lệ."))
}

#[derive(Deserialize)]
struct ModelList {
    models: Vec<PlanModel>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PlanModel {
    pub slug: String,
    pub display_name: String,
    pub visibility: String,
    #[serde(skip_serializing)]
    supported_reasoning_levels: Option<Vec<ReasoningLevel>>,
    #[serde(skip_deserializing)]
    pub reasoning_efforts: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReasoningLevel {
    effort: String,
}

impl PlanModel {
    pub fn with_reasoning_efforts(mut self) -> Self {
        self.reasoning_efforts = match self.supported_reasoning_levels.take() {
            Some(levels) => EFFORTS.iter().copied().filter(|effort| levels.iter().any(|level| level.effort == *effort)).map(str::to_owned).collect(),
            None => documented_efforts(&self.slug).iter().map(|value| (*value).to_owned()).collect(),
        };
        self
    }
}

// The public catalog can omit effort metadata. Fall back only for exact documented model IDs.
pub fn documented_efforts(model: &str) -> &[&str] {
    match model {
        "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.1-sol" | "gpt-6-astra" => &EFFORTS[2..],
        "gpt-6.1-terra" | "gpt-6-luna" | "gpt-6-sol" | "gpt-5.6" | "gpt-5.6-sol" | "gpt-5.6-luna" => &["none", "low", "medium", "high", "xhigh", "max"],
        "gpt-5.5" => &["none", "low", "medium", "high", "xhigh"],
        _ => &[],
    }
}

pub fn validate_effort(effort: Option<&str>) -> Result<(), String> {
    if effort.is_some_and(|value| !EFFORTS.contains(&value)) {
        return Err("Mức suy luận ChatGPT không hợp lệ.".into());
    }
    Ok(())
}

pub fn responses_payload(model: &str, input: &str, effort: Option<&str>) -> Value {
    let mut payload = json!({
        "model": model,
        "input": [{"role": "user", "content": input}],
        "store": false,
        "stream": true
    });
    if let Some(effort) = effort {
        payload["reasoning"] = json!({ "effort": effort });
    }
    payload
}

/// The plan's models that are listed for use.
pub async fn models(client: &Client, token: &str) -> Result<Vec<PlanModel>, String> {
    let catalog: ModelList = read_json(client.get(format!("{RESOURCE}/models")).bearer_auth(token), "Tải model của gói ChatGPT").await?;
    Ok(catalog.models.into_iter().filter(|model| model.visibility == "list").map(PlanModel::with_reasoning_efforts).collect())
}

/// One plain-text answer (the desktop's reviewed single message), streamed to `on_text`.
pub async fn respond(client: &Client, token: &str, model: &str, input: &str, effort: Option<&str>, mut on_text: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    let mut response = send(
        client.post(format!("{RESOURCE}/responses")).timeout(Duration::from_secs(295)).bearer_auth(token).json(&responses_payload(model, input, effort)),
        "Gửi tin tới ChatGPT",
    )
    .await?;
    let mut pending = Vec::new();
    let mut has_text = false;
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| "Kết nối ChatGPT bị gián đoạn.")? {
        received += chunk.len();
        if received > 4 * 1024 * 1024 {
            return Err("Phản hồi ChatGPT vượt giới hạn.".into());
        }
        pending.extend_from_slice(&chunk);
        let mut lines = pending.split_inclusive(|byte| *byte == b'\n');
        let mut consumed = 0;
        for line in lines.by_ref().take_while(|line| line.ends_with(b"\n")) {
            consumed += line.len();
            let Some(data) = line.strip_prefix(b"data:") else { continue };
            let Ok(event) = serde_json::from_slice::<Value>(data) else { continue };
            match event.get("type").and_then(Value::as_str) {
                Some("response.output_text.delta") => {
                    if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                        has_text |= !delta.trim().is_empty();
                        on_text(delta)?;
                    }
                }
                Some("response.completed") if has_text => return Ok(()),
                Some("error" | "response.failed" | "response.incomplete" | "response.completed") => {
                    return Err("ChatGPT không hoàn tất câu trả lời. Kiểm tra hạn mức trong Cookbook.".into());
                }
                _ => {}
            }
        }
        pending.drain(..consumed);
    }
    Err("Luồng ChatGPT kết thúc trước khi trả lời xong.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[test]
    fn refusals_carry_openai_reason() {
        assert_eq!(error_reason(br#"{"error":"invalid_grant","error_description":"Code expired"}"#).unwrap(), "invalid_grant — Code expired");
        assert_eq!(
            error_reason(br#"{"error":{"message":"Invalid authorize request","type":"invalid_request_error","code":"invalid_authorize_request"}}"#).unwrap(),
            "invalid_authorize_request — Invalid authorize request"
        );
        assert_eq!(error_reason(br#"{"error":"access_denied"}"#).unwrap(), "access_denied");
        assert!(error_reason(b"<html>").is_none());
    }

    #[test]
    fn effort_options_follow_catalog_and_only_explicit_effort_is_sent() {
        let model = json!({"slug":"gpt-6.2-sol","display_name":"Sol","visibility":"list"});
        let fallback: PlanModel = serde_json::from_value(model.clone()).unwrap();
        let fallback = fallback.with_reasoning_efforts();
        assert_eq!(fallback.reasoning_efforts, ["low", "medium", "high", "xhigh", "max"]);
        let mut advertised = model;
        advertised["supported_reasoning_levels"] = json!([{"effort": "high"}, {"effort": "low"}, {"effort": "ultra"}, {"effort": "high"}]);
        let catalog_model: PlanModel = serde_json::from_value(advertised).unwrap();
        assert_eq!(catalog_model.with_reasoning_efforts().reasoning_efforts, ["low", "high"]);
        assert!(documented_efforts("unknown-model").is_empty());
        assert!(validate_effort(Some("ultra")).is_err());
        assert!(responses_payload("model", "approved", None).get("reasoning").is_none());
        let payload = responses_payload("model", "approved", Some("high"));
        assert_eq!(payload["reasoning"]["effort"], "high");
        assert_eq!(payload["input"], json!([{"role": "user", "content": "approved"}]));
        assert_eq!(payload["store"], false);
    }

    #[test]
    fn oauth_callback_requires_matching_state_and_registration() {
        let redirect = Url::parse("http://127.0.0.1:1455/auth/callback").unwrap();
        let parse = |request, client| parse_callback(request, &redirect, "request-state", client);
        let valid = "GET /auth/callback?state=request-state&client_id=oaiapp_example&code=a%2Bb HTTP/1.1";
        let grant = parse(valid, DYNAMIC_CLIENT).unwrap().unwrap();
        assert_eq!(grant.code, "a+b");
        assert_eq!(grant.client_id, "oaiapp_example");
        assert!(parse(valid, "other-client").unwrap().is_err());
        assert!(parse("GET /auth/callback?state=wrong&error=access_denied HTTP/1.1", DYNAMIC_CLIENT).is_none());
        assert!(parse("GET /auth/callback?state=request-state&state=wrong&code=a HTTP/1.1", DYNAMIC_CLIENT).is_none());
        assert!(parse("GET /auth/callback?state=request-state&code=a HTTP/1.1", DYNAMIC_CLIENT).unwrap().is_err());
        assert!(!has_plan_permission("openid resource.invoke"));
        assert!(has_plan_permission(SCOPES));
    }

    #[tokio::test]
    async fn loopback_waits_for_the_matching_browser_callback() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let redirect = format!("http://{address}{CALLBACK}");
        let browser = async {
            for (state, expected_status) in [("wrong", "400"), ("expected", "200")] {
                let mut socket = TcpStream::connect(address).await.unwrap();
                let request = format!("GET {CALLBACK}?state={state}&code=sample&client_id=oaiapp_example HTTP/1.1\r\nHost: {address}\r\n\r\n");
                socket.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                socket.read_to_string(&mut response).await.unwrap();
                assert!(response.starts_with(&format!("HTTP/1.1 {expected_status}")));
                assert!(!response.contains("code=sample"));
            }
        };
        let (grant, ()) = timeout(Duration::from_secs(5), async { tokio::join!(await_callback(listener, &redirect, "expected", DYNAMIC_CLIENT), browser) }).await.unwrap();
        assert_eq!(grant.unwrap().code, "sample");
    }
}
