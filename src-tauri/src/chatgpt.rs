use crate::{storage::Store, vault_setup::open_external_uri};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tauri::{State, Webview};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::Mutex,
    time::timeout,
};
use uuid::Uuid;

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const RESOURCE: &str = "https://api.openai.com/v1";
const CALLBACK: &str = "/auth/callback";
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const TEST_PROMPT: &str = "Reply with exactly: OK";
pub(crate) const MODEL_PREFIX: &str = "chatgpt:";
const EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

pub struct ChatGpt {
    host_id: Result<String, String>,
    session: Mutex<Option<Session>>,
}

struct Session {
    client_id: String,
    subject: String,
    email: Option<String>,
    access_token: String,
    refresh_token: Option<String>,
    scope: String,
    expires_at: Instant,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    email: Option<String>,
    plan_enabled: bool,
    expired: bool,
}

impl Session {
    fn status(&self) -> Connection {
        Connection {
            email: self.email.clone(),
            plan_enabled: has_plan_permission(&self.scope),
            expired: Instant::now() >= self.expires_at,
        }
    }
}

impl ChatGpt {
    pub fn new(store: &Store) -> Self {
        let host_id = (|| {
            let saved = store.setting("chatgpt_host_id")?;
            if !saved.is_empty() {
                return Ok(saved);
            }
            let id = Uuid::new_v4().urn().to_string();
            store.set_setting("chatgpt_host_id", &id)?;
            Ok(id)
        })()
        .map_err(|_: String| "Không lưu được mã định danh của bản cài Open Harness.".into());
        Self {
            host_id,
            session: Mutex::new(None),
        }
    }
}

pub(crate) fn main_view(view: &Webview) -> Result<(), String> {
    if view.label() != "main" {
        return Err("Chỉ cửa sổ chính có thể kết nối ChatGPT.".into());
    }
    Ok(())
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Không khởi tạo được kết nối HTTPS tới OpenAI.".into())
}

fn has_plan_permission(scope: &str) -> bool {
    [PLAN_SCOPE, "resource.invoke"].iter().all(|required| {
        scope
            .split_ascii_whitespace()
            .any(|granted| granted == *required)
    })
}

#[tauri::command]
pub async fn chatgpt_status(
    view: Webview,
    state: State<'_, ChatGpt>,
) -> Result<Option<Connection>, String> {
    main_view(&view)?;
    Ok(state.session.lock().await.as_ref().map(Session::status))
}

#[tauri::command]
pub async fn chatgpt_sign_in(
    view: Webview,
    state: State<'_, ChatGpt>,
) -> Result<Connection, String> {
    main_view(&view)?;
    // ponytail: keep one verified session in native memory for the pilot.
    let mut session = state
        .session
        .try_lock()
        .map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
    let old = session.as_ref();
    let client_id = old.map_or(DYNAMIC_CLIENT, |saved| saved.client_id.as_str());
    let host_id = state.host_id.as_ref().map_err(Clone::clone)?;
    let client = http_client()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "Không mở được cổng đăng nhập trên máy.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Không đọc được cổng đăng nhập.")?
        .port();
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
            ("ext_agent_host_id", host_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", SCOPES),
            ("resource", RESOURCE),
            ("state", &state_nonce),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if old.is_none() {
            query.append_pair("agent_name_hint", "Open Harness");
        }
    }
    open_external_uri(url.as_str()).map_err(|_| "Không mở được trình duyệt hệ thống.")?;
    let grant = timeout(
        Duration::from_secs(180),
        await_callback(listener, &redirect, &state_nonce, client_id),
    )
    .await
    .map_err(|_| "Đăng nhập đã hết thời gian chờ. Hãy thử lại.")??;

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
    let identity = verify_identity(&client, &tokens.id_token, &grant.client_id, &nonce).await?;
    if old.is_some_and(|saved| saved.subject != identity.sub) {
        return Err("Tài khoản trả về khác tài khoản đang kết nối.".into());
    }
    let expires_at = Instant::now()
        .checked_add(Duration::from_secs(tokens.expires_in))
        .ok_or("Thời hạn phiên ChatGPT không hợp lệ.")?;
    let connected = Session {
        client_id: grant.client_id,
        subject: identity.sub,
        email: identity.email,
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        scope: tokens.scope,
        expires_at,
    };
    let status = connected.status();
    *session = Some(connected);
    Ok(status)
}

struct Grant {
    client_id: String,
    code: String,
}

fn parse_callback(
    request: &str,
    redirect: &Url,
    state: &str,
    client_id: &str,
) -> Option<Result<Grant, &'static str>> {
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
        return Some(Err(
            "OpenAI đã dừng đăng nhập hoặc quyền truy cập đã bị từ chối.",
        ));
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
        (Some(client_id), Some(code)) => Ok(Grant {
            client_id: client_id.into(),
            code: code.into(),
        }),
        _ => Err("OpenAI trả về mã hoặc đăng ký không hợp lệ."),
    })
}

async fn await_callback(
    listener: TcpListener,
    redirect: &str,
    state: &str,
    client_id: &str,
) -> Result<Grant, String> {
    let redirect = Url::parse(redirect).map_err(|_| "Địa chỉ đăng nhập cục bộ không hợp lệ.")?;
    loop {
        let (mut socket, _) = listener
            .accept()
            .await
            .map_err(|_| "Mất kết nối callback.")?;
        let mut line = String::new();
        let mut reader = BufReader::new((&mut socket).take(8192));
        if !matches!(
            timeout(Duration::from_secs(2), reader.read_line(&mut line)).await,
            Ok(Ok(_))
        ) || !line.ends_with("\r\n")
        {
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
            (
                "200 OK",
                "Open Harness received the sign-in response. Return to the app.",
            )
        } else {
            ("400 Bad Request", "Invalid sign-in request.")
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = timeout(
            Duration::from_secs(2),
            socket.write_all(response.as_bytes()),
        )
        .await;
        if let Some(result) = result {
            return result.map_err(str::to_owned);
        }
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    id_token: String,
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
struct KeySet {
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
struct Identity {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: i64,
    nonce: String,
    email: Option<String>,
}

async fn verify_identity(
    client: &Client,
    token: &str,
    client_id: &str,
    nonce: &str,
) -> Result<Identity, String> {
    let keys: KeySet = read_json(client.get(JWKS), "Tải khóa xác minh OpenAI").await?;
    verify_token(
        token,
        client_id,
        nonce,
        &keys,
        chrono::Utc::now().timestamp(),
    )
}

fn verify_token(
    token: &str,
    client_id: &str,
    nonce: &str,
    keys: &KeySet,
    now: i64,
) -> Result<Identity, String> {
    const INVALID: &str = "Không xác minh được danh tính ChatGPT.";
    let (signed, signature) = token.rsplit_once('.').ok_or(INVALID)?;
    let (header, claims) = signed.split_once('.').ok_or(INVALID)?;
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| INVALID);
    let header: JwtHeader = serde_json::from_slice(&decode(header)?).map_err(|_| INVALID)?;
    if header.alg != "RS256" {
        return Err(INVALID.into());
    }
    let key = keys
        .keys
        .iter()
        .find(|key| key.kty == "RSA" && key.kid == header.kid)
        .ok_or(INVALID)?;
    RsaPublicKeyComponents {
        n: decode(key.n.as_deref().ok_or(INVALID)?)?,
        e: decode(key.e.as_deref().ok_or(INVALID)?)?,
    }
    .verify(
        &RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(signature)?,
    )
    .map_err(|_| INVALID)?;
    let identity: Identity = serde_json::from_slice(&decode(claims)?).map_err(|_| INVALID)?;
    let valid_audience = match &identity.aud {
        Audience::One(audience) => audience == client_id,
        Audience::Many(audiences) => {
            audiences.iter().any(|audience| audience == client_id)
                && (audiences.len() == 1 || identity.azp.as_deref() == Some(client_id))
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

async fn send(
    request: reqwest::RequestBuilder,
    operation: &str,
) -> Result<reqwest::Response, String> {
    let response = request
        .send()
        .await
        .map_err(|_| format!("{operation} thất bại. Kiểm tra kết nối mạng."))?;
    if !response.status().is_success() {
        return Err(format!(
            "{operation} thất bại (HTTP {}).",
            response.status().as_u16()
        ));
    }
    Ok(response)
}

async fn read_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
    operation: &str,
) -> Result<T, String> {
    send(request, operation)
        .await?
        .json()
        .await
        .map_err(|_| format!("{operation}: phản hồi không hợp lệ."))
}

#[tauri::command]
pub async fn chatgpt_sign_out(view: Webview, state: State<'_, ChatGpt>) -> Result<bool, String> {
    main_view(&view)?;
    let mut session = state
        .session
        .try_lock()
        .map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
    let Some(saved) = session.take() else {
        return Ok(true);
    };
    let (token, hint) = match saved.refresh_token.as_deref() {
        Some(token) => (token, "refresh_token"),
        None => (saved.access_token.as_str(), "access_token"),
    };
    let request = http_client()?.post(REVOKE).form(&[
        ("token", token),
        ("token_type_hint", hint),
        ("client_id", &saved.client_id),
    ]);
    Ok(send(request, "Thu hồi phiên ChatGPT").await.is_ok())
}

#[derive(Deserialize)]
struct ModelList {
    models: Vec<PlanModel>,
}

#[derive(Deserialize, Serialize)]
pub struct PlanModel {
    slug: String,
    display_name: String,
    visibility: String,
    #[serde(skip_serializing)]
    supported_reasoning_levels: Option<Vec<ReasoningLevel>>,
    #[serde(skip_deserializing)]
    reasoning_efforts: Vec<String>,
}

#[derive(Deserialize)]
struct ReasoningLevel {
    effort: String,
}

impl PlanModel {
    fn with_reasoning_efforts(mut self) -> Self {
        self.reasoning_efforts = match self.supported_reasoning_levels.take() {
            Some(levels) => EFFORTS
                .iter()
                .copied()
                .filter(|effort| levels.iter().any(|level| level.effort == *effort))
                .map(str::to_owned)
                .collect(),
            None => documented_efforts(&self.slug)
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
        };
        self
    }
}

// The public catalog can omit effort metadata. Fall back only for exact documented model IDs.
fn documented_efforts(model: &str) -> &[&str] {
    match model {
        "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.1-sol" | "gpt-6-astra" => &EFFORTS[2..],
        "gpt-6.1-terra" | "gpt-6-luna" | "gpt-6-sol" | "gpt-5.6" | "gpt-5.6-sol"
        | "gpt-5.6-luna" => &["none", "low", "medium", "high", "xhigh", "max"],
        "gpt-5.5" => &["none", "low", "medium", "high", "xhigh"],
        _ => &[],
    }
}

pub(crate) fn validate_effort(effort: Option<&str>) -> Result<(), String> {
    if effort.is_some_and(|value| !EFFORTS.contains(&value)) {
        return Err("Mức suy luận ChatGPT không hợp lệ.".into());
    }
    Ok(())
}

fn responses_payload(model: &str, input: &str, effort: Option<&str>) -> Value {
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

pub(crate) struct PlanAccess {
    client: Client,
    token: String,
}

impl ChatGpt {
    pub(crate) fn plan_access(&self) -> Result<Option<PlanAccess>, String> {
        let session = self
            .session
            .try_lock()
            .map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
        let Some(saved) = session.as_ref() else {
            return Ok(None);
        };
        let status = saved.status();
        if status.expired || !status.plan_enabled {
            return Ok(None);
        }
        Ok(Some(PlanAccess {
            client: http_client()?,
            token: saved.access_token.clone(),
        }))
    }
}

#[tauri::command]
pub async fn chatgpt_models(
    view: Webview,
    state: State<'_, ChatGpt>,
) -> Result<Vec<PlanModel>, String> {
    main_view(&view)?;
    match state.plan_access()? {
        Some(access) => access.models().await,
        None => Ok(Vec::new()),
    }
}

#[tauri::command]
pub async fn chatgpt_preview(
    view: Webview, runtime: State<'_, std::sync::Arc<crate::runtime::Runtime>>,
    ner: State<'_, crate::ner::Ner>, session: String, model: String, effort: Option<String>, text: String,
) -> Result<crate::ner::CloudReview, String> {
    main_view(&view)?;
    ner.preview(&runtime.store, session, model, effort, &text).await
}

#[derive(Serialize)]
pub struct TestResult {
    model: String,
    text: String,
}

#[tauri::command]
pub async fn chatgpt_test(view: Webview, state: State<'_, ChatGpt>) -> Result<TestResult, String> {
    main_view(&view)?;
    let access = state
        .plan_access()?
        .ok_or("Hãy kết nối và cấp quyền dùng gói ChatGPT.")?;
    let model = access
        .models()
        .await?
        .into_iter()
        .next()
        .ok_or("Không tìm thấy model khả dụng cho kết nối này.")?;
    let mut text = String::new();
    access
        .respond(&model.slug, TEST_PROMPT, None, |delta| {
            text.push_str(delta);
            Ok(())
        })
        .await?;
    Ok(TestResult {
        model: model.display_name,
        text,
    })
}

impl PlanAccess {
    async fn models(&self) -> Result<Vec<PlanModel>, String> {
        let catalog: ModelList = read_json(
            self.client
                .get(format!("{RESOURCE}/models"))
                .bearer_auth(&self.token),
            "Tải model của gói ChatGPT",
        )
        .await?;
        Ok(catalog
            .models
            .into_iter()
            .filter(|model| model.visibility == "list")
            .map(PlanModel::with_reasoning_efforts)
            .collect())
    }

    pub(crate) async fn respond(
        &self,
        model: &str,
        input: &str,
        effort: Option<&str>,
        mut on_text: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut response = send(
            self.client
                .post(format!("{RESOURCE}/responses"))
                .timeout(Duration::from_secs(295))
                .bearer_auth(&self.token)
                .json(&responses_payload(model, input, effort)),
            "Gửi tin tới ChatGPT",
        )
        .await?;
        let mut pending = Vec::new();
        let mut has_text = false;
        let mut received = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Kết nối ChatGPT bị gián đoạn.")?
        {
            received += chunk.len();
            if received > 4 * 1024 * 1024 {
                return Err("Phản hồi ChatGPT vượt giới hạn.".into());
            }
            pending.extend_from_slice(&chunk);
            let mut lines = pending.split_inclusive(|byte| *byte == b'\n');
            let mut consumed = 0;
            for line in lines.by_ref().take_while(|line| line.ends_with(b"\n")) {
                consumed += line.len();
                let Some(data) = line.strip_prefix(b"data:") else {
                    continue;
                };
                let Ok(event) = serde_json::from_slice::<Value>(data) else {
                    continue;
                };
                match event.get("type").and_then(Value::as_str) {
                    Some("response.output_text.delta") => {
                        if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                            has_text |= !delta.trim().is_empty();
                            on_text(delta)?;
                        }
                    }
                    Some("response.completed") if has_text => return Ok(()),
                    Some(
                        "error" | "response.failed" | "response.incomplete" | "response.completed",
                    ) => {
                        return Err(
                            "ChatGPT không hoàn tất câu trả lời. Kiểm tra hạn mức trong Cookbook."
                                .into(),
                        );
                    }
                    _ => {}
                }
            }
            pending.drain(..consumed);
        }
        Err("Luồng ChatGPT kết thúc trước khi trả lời xong.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[test]
    fn effort_options_follow_catalog_and_only_explicit_effort_is_sent() {
        let model = json!({"slug":"gpt-6.2-sol","display_name":"Sol","visibility":"list"});
        let fallback: PlanModel = serde_json::from_value(model.clone()).unwrap();
        let fallback = fallback.with_reasoning_efforts();
        assert_eq!(
            fallback.reasoning_efforts,
            ["low", "medium", "high", "xhigh", "max"]
        );
        let mut advertised = model;
        advertised["supported_reasoning_levels"] = json!([
            {"effort": "high"}, {"effort": "low"}, {"effort": "ultra"}, {"effort": "high"}
        ]);
        let catalog_model: PlanModel = serde_json::from_value(advertised).unwrap();
        assert_eq!(
            catalog_model.with_reasoning_efforts().reasoning_efforts,
            ["low", "high"]
        );
        assert!(documented_efforts("unknown-model").is_empty());
        assert!(validate_effort(Some("ultra")).is_err());
        assert!(responses_payload("model", "approved", None)
            .get("reasoning")
            .is_none());
        let payload = responses_payload("model", "approved", Some("high"));
        assert_eq!(payload["reasoning"]["effort"], "high");
        assert_eq!(
            payload["input"],
            json!([{"role": "user", "content": "approved"}])
        );
        assert_eq!(payload["store"], false);
    }

    #[test]
    fn oauth_callback_requires_matching_state_and_registration() {
        let redirect = Url::parse("http://127.0.0.1:1455/auth/callback").unwrap();
        let parse = |request, client| parse_callback(request, &redirect, "request-state", client);
        let valid =
            "GET /auth/callback?state=request-state&client_id=oaiapp_example&code=a%2Bb HTTP/1.1";
        let grant = parse(valid, DYNAMIC_CLIENT).unwrap().unwrap();
        assert_eq!(grant.code, "a+b");
        assert_eq!(grant.client_id, "oaiapp_example");
        assert!(parse(valid, "other-client").unwrap().is_err());
        assert!(parse(
            "GET /auth/callback?state=wrong&error=access_denied HTTP/1.1",
            DYNAMIC_CLIENT
        )
        .is_none());
        assert!(parse(
            "GET /auth/callback?state=request-state&state=wrong&code=a HTTP/1.1",
            DYNAMIC_CLIENT
        )
        .is_none());
        assert!(parse(
            "GET /auth/callback?state=request-state&code=a HTTP/1.1",
            DYNAMIC_CLIENT
        )
        .unwrap()
        .is_err());
        assert!(!has_plan_permission("openid resource.invoke"));
        assert!(has_plan_permission(SCOPES));
    }

    #[tokio::test]
    async fn loopback_waits_for_the_matching_browser_callback() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let redirect = format!("http://{address}{CALLBACK}");
        let browser = async {
            for (state, expected_status) in [("wrong", "400"), ("expected", "200")] {
                let mut socket = TcpStream::connect(address).await.unwrap();
                let request = format!(
                    "GET {CALLBACK}?state={state}&code=sample&client_id=oaiapp_example HTTP/1.1\r\nHost: {address}\r\n\r\n"
                );
                socket.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                socket.read_to_string(&mut response).await.unwrap();
                assert!(response.starts_with(&format!("HTTP/1.1 {expected_status}")));
                assert!(!response.contains("code=sample"));
            }
        };
        let (grant, ()) = timeout(Duration::from_secs(5), async {
            tokio::join!(
                await_callback(listener, &redirect, "expected", DYNAMIC_CLIENT),
                browser
            )
        })
        .await
        .unwrap();
        assert_eq!(grant.unwrap().code, "sample");
    }
}
