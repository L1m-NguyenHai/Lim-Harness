//! ChatGPT through the user's plan, for the desktop. The sign-in, the plan's model catalog and the
//! Responses stream live in `harness_core::providers::chatgpt` (shared with the CLI's `/connect`);
//! this module keeps the one verified session in native memory and the Tauri commands.
use crate::{storage::Store, vault_setup::open_external_uri};
use harness_core::providers::chatgpt as core;
use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::{State, Webview};
use tokio::sync::Mutex;
use uuid::Uuid;

pub(crate) use core::{validate_effort, PlanModel, MODEL_PREFIX};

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
            plan_enabled: core::has_plan_permission(&self.scope),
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
        Self { host_id, session: Mutex::new(None) }
    }
}

pub(crate) fn main_view(view: &Webview) -> Result<(), String> {
    if view.label() != "main" {
        return Err("Chỉ cửa sổ chính có thể kết nối ChatGPT.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn chatgpt_status(view: Webview, state: State<'_, ChatGpt>) -> Result<Option<Connection>, String> {
    main_view(&view)?;
    Ok(state.session.lock().await.as_ref().map(Session::status))
}

#[tauri::command]
pub async fn chatgpt_sign_in(view: Webview, state: State<'_, ChatGpt>) -> Result<Connection, String> {
    main_view(&view)?;
    harness_privacy::network::connect(harness_privacy::network::Purpose::SignIn, "https://auth.openai.com", "chatgpt")?;
    // ponytail: keep one verified session in native memory for the pilot.
    let mut session = state.session.try_lock().map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
    let host_id = state.host_id.as_ref().map_err(Clone::clone)?;
    let old = session.as_ref();
    let login = core::sign_in(host_id, old.map(|saved| saved.client_id.as_str()), |url| {
        open_external_uri(url).map_err(|_| "Không mở được trình duyệt hệ thống.".to_string())
    }, |_| {})
    .await?;
    if old.is_some_and(|saved| saved.subject != login.subject) {
        return Err("Tài khoản trả về khác tài khoản đang kết nối.".into());
    }
    let expires_at = Instant::now().checked_add(Duration::from_secs(login.expires_in)).ok_or("Thời hạn phiên ChatGPT không hợp lệ.")?;
    let connected = Session {
        client_id: login.client_id,
        subject: login.subject,
        email: login.email,
        access_token: login.access_token,
        refresh_token: login.refresh_token,
        scope: login.scope,
        expires_at,
    };
    let status = connected.status();
    *session = Some(connected);
    Ok(status)
}

#[tauri::command]
pub async fn chatgpt_sign_out(view: Webview, state: State<'_, ChatGpt>) -> Result<bool, String> {
    main_view(&view)?;
    let mut session = state.session.try_lock().map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
    let Some(saved) = session.take() else {
        return Ok(true);
    };
    match saved.refresh_token.as_deref() {
        Some(token) => core::revoke(&saved.client_id, token, true).await,
        None => core::revoke(&saved.client_id, &saved.access_token, false).await,
    }
}

pub(crate) struct PlanAccess {
    client: reqwest::Client,
    token: String,
}

impl ChatGpt {
    pub(crate) fn plan_access(&self) -> Result<Option<PlanAccess>, String> {
        let session = self.session.try_lock().map_err(|_| "Đang xử lý kết nối ChatGPT.")?;
        let Some(saved) = session.as_ref() else {
            return Ok(None);
        };
        let status = saved.status();
        if status.expired || !status.plan_enabled {
            return Ok(None);
        }
        Ok(Some(PlanAccess { client: core::http_client()?, token: saved.access_token.clone() }))
    }
}

impl PlanAccess {
    async fn models(&self) -> Result<Vec<PlanModel>, String> {
        core::models(&self.client, &self.token).await
    }

    pub(crate) async fn respond(&self, model: &str, input: &str, effort: Option<&str>, on_text: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
        harness_privacy::network::allow(harness_privacy::network::Purpose::Model, &format!("chatgpt:{model}"), "chatgpt")?;
        harness_privacy::network::record(harness_privacy::network::Entry {
            purpose: Some(harness_privacy::network::Purpose::Model),
            target: format!("chatgpt:{model}"),
            via: "chatgpt".into(),
            bytes: input.len() as u64,
            outcome: "sent".into(),
            ..Default::default()
        });
        core::respond(&self.client, &self.token, model, input, effort, on_text).await
    }
}

#[tauri::command]
pub async fn chatgpt_models(view: Webview, state: State<'_, ChatGpt>) -> Result<Vec<PlanModel>, String> {
    main_view(&view)?;
    harness_privacy::network::connect(harness_privacy::network::Purpose::Model, "https://chatgpt.com", "chatgpt models")?;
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
    ner.preview(&runtime, session, model, effort, &text).await
}

#[derive(Serialize)]
pub struct TestResult {
    model: String,
    text: String,
}

#[tauri::command]
pub async fn chatgpt_test(view: Webview, state: State<'_, ChatGpt>) -> Result<TestResult, String> {
    main_view(&view)?;
    let access = state.plan_access()?.ok_or("Hãy kết nối và cấp quyền dùng gói ChatGPT.")?;
    let model = access.models().await?.into_iter().next().ok_or("Không tìm thấy model khả dụng cho kết nối này.")?;
    let mut text = String::new();
    access
        .respond(&model.slug, core::TEST_PROMPT, None, |delta| {
            text.push_str(delta);
            Ok(())
        })
        .await?;
    Ok(TestResult { model: model.display_name, text })
}
