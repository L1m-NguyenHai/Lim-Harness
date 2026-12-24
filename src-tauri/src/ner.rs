//! ChatGPT approval flow and the privacy-filter settings commands. Detection, masking and
//! the NER worker live in `crates/harness-privacy`; this file keeps what is desktop-only.
use crate::{chatgpt, privacy::Report, runtime::Runtime};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tauri::{State, Webview};
use tokio::{sync::Mutex, time::Instant};

#[derive(Default)]
pub struct Ner {
    approvals: Mutex<HashMap<String, Pending>>,
}

struct Pending {
    session: String,
    model: String,
    effort: Option<String>,
    raw: [u8; 32],
    text: String,
    report: Report,
    expires: Instant,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudReview {
    approval_id: String,
    text: String,
    /// Kinds and counts masked, e.g. {"EMAIL": 1}.
    masked: std::collections::BTreeMap<String, usize>,
}

impl Ner {
    pub async fn preview(
        &self,
        runtime: &Runtime,
        session: String,
        model: String,
        effort: Option<String>,
        raw: &str,
    ) -> Result<CloudReview, String> {
        if !model.starts_with(chatgpt::MODEL_PREFIX) || model.len() > 200 || !runtime.store.session_exists(&session)? {
            return Err("Chọn phiên và model ChatGPT trước khi xem trước.".into());
        }
        chatgpt::validate_effort(effort.as_deref())?;
        let text = crate::privacy::check_length(raw)?;
        let mut report = Report::default();
        // Same session, same placeholders: the answer is restored with this session's table.
        let text = runtime.privacy.shield.protect_text(&session, text, true, &mut report).await?;
        let approval_id = uuid::Uuid::new_v4().to_string();
        let mut approvals = self.approvals.lock().await;
        approvals.retain(|_, item| item.session != session && item.expires > Instant::now());
        if approvals.len() >= 24 {
            return Err("Có quá nhiều lượt đang chờ duyệt.".into());
        }
        let masked = report.counts.clone();
        approvals.insert(
            approval_id.clone(),
            Pending {
                session,
                model,
                effort,
                raw: Sha256::digest(raw.trim().as_bytes()).into(),
                text: text.clone(),
                report,
                expires: Instant::now() + Duration::from_secs(300),
            },
        );
        Ok(CloudReview { approval_id, text, masked })
    }

    pub async fn approved(
        &self,
        runtime: &Runtime,
        id: &str,
        session: &str,
        model: &str,
        effort: Option<&str>,
        raw: &str,
    ) -> Result<String, String> {
        let mut approvals = self.approvals.lock().await;
        let digest: [u8; 32] = Sha256::digest(raw.trim().as_bytes()).into();
        if !approvals.get(id).is_some_and(|pending| {
            pending.session == session
                && pending.model == model
                && pending.effort.as_deref() == effort
                && pending.raw == digest
                && pending.expires > Instant::now()
        }) {
            return Err("Bản duyệt đã thay đổi, hết hạn hoặc đã được dùng. Hãy xem trước lại.".into());
        }
        let pending = approvals.remove(id).ok_or("Không tìm thấy bản duyệt.")?;
        runtime.store.log_privacy("chatgpt", model, &pending.report, true)?;
        Ok(pending.text)
    }
}

fn status(runtime: &Runtime) -> Value {
    let ner = &runtime.privacy.ner;
    let config = ner.config();
    json!({
        "enabled": config.enabled, "installed": ner.ready(), "supported": cfg!(windows),
        "engine": config.engine.name(), "onnxDir": ner.onnx_dir().display().to_string(),
        "model": config.model, "revision": config.revision, "threshold": config.threshold,
        "defaultModel": harness_privacy::ner::DEFAULT_MODEL, "root": ner.root().display().to_string()
    })
}

#[tauri::command]
pub fn ner_status(view: Webview, runtime: State<'_, Arc<Runtime>>) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    Ok(status(&runtime))
}

#[tauri::command]
pub async fn ner_set_enabled(view: Webview, runtime: State<'_, Arc<Runtime>>, ner: State<'_, Ner>, enabled: bool) -> Result<(), String> {
    chatgpt::main_view(&view)?;
    let mut config = runtime.privacy.ner.config();
    config.enabled = enabled;
    runtime.privacy.ner.set_config(&config).await?;
    ner.approvals.lock().await.clear();
    Ok(())
}

/// Swaps the NER model (Hugging Face repo, revision) or its confidence threshold.
/// A new model must be installed before it can be enabled.
#[tauri::command]
pub async fn ner_configure(view: Webview, runtime: State<'_, Arc<Runtime>>, model: String, revision: String, threshold: f32) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    let ner = &runtime.privacy.ner;
    let mut config = ner.config();
    let changed = config.model != model.trim() || config.revision != revision.trim();
    config.model = model.trim().to_string();
    config.revision = revision.trim().to_string();
    config.threshold = threshold;
    if changed {
        config.enabled = false;
    }
    ner.set_config(&config).await?;
    Ok(status(&runtime))
}

/// Chooses the NER engine: `onnx` (the paper's PII model, in-process) or `python` (worker).
/// Switching turns NER off until the new engine is installed and enabled again.
#[tauri::command]
pub async fn ner_set_engine(view: Webview, runtime: State<'_, Arc<Runtime>>, ner: State<'_, Ner>, engine: String) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    let engine = match engine.as_str() {
        "onnx" => harness_privacy::ner::Engine::Onnx,
        "python" => harness_privacy::ner::Engine::Python,
        _ => return Err("Engine NER không hợp lệ.".into()),
    };
    let mut config = runtime.privacy.ner.config();
    if config.engine != engine {
        config.engine = engine;
        config.enabled = false;
        runtime.privacy.ner.set_config(&config).await?;
        ner.approvals.lock().await.clear();
    }
    Ok(status(&runtime))
}

/// Installs the ONNX engine from a folder with `model.int8.onnx`, `tokenizer.json`,
/// `config.json` and `onnxruntime.dll`, and checks that it runs.
#[tauri::command]
pub async fn ner_install_onnx(view: Webview, runtime: State<'_, Arc<Runtime>>, ner: State<'_, Ner>, folder: String) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    let folder = std::path::PathBuf::from(folder.trim().trim_matches('"'));
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("Nhập đường dẫn đầy đủ tới thư mục model ONNX.".into());
    }
    ner.approvals.lock().await.clear();
    runtime.privacy.ner.install_onnx(&folder).await?;
    Ok(status(&runtime))
}

#[tauri::command]
pub async fn ner_install(view: Webview, runtime: State<'_, Arc<Runtime>>, ner: State<'_, Ner>) -> Result<(), String> {
    chatgpt::main_view(&view)?;
    ner.approvals.lock().await.clear();
    harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://huggingface.co", "ner")?;
    runtime.privacy.ner.install().await
}

#[tauri::command]
pub async fn ner_benchmark(view: Webview, runtime: State<'_, Arc<Runtime>>) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    runtime.privacy.ner.benchmark().await
}

/// Recent requests to online models: what kinds were masked, never the values.
/// What the turn `run_id` sent to its online model, or null when it is no longer kept.
#[tauri::command]
pub fn sent_request(view: Webview, runtime: State<'_, Arc<Runtime>>, run_id: String) -> Result<Option<Value>, String> {
    chatgpt::main_view(&view)?;
    runtime.store.sent_request(&run_id)
}

#[tauri::command]
pub fn privacy_log(view: Webview, runtime: State<'_, Arc<Runtime>>, limit: Option<usize>) -> Result<Vec<Value>, String> {
    chatgpt::main_view(&view)?;
    runtime.store.privacy_log(limit.unwrap_or(50).min(500))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    fn runtime() -> Runtime {
        let mut runtime = Runtime::new(Store::open(std::path::Path::new(":memory:")).unwrap()).unwrap();
        runtime.privacy.shield = harness_privacy::Shield::new(None);
        runtime
    }

    #[tokio::test]
    async fn exact_cloud_approval_cannot_be_replayed_or_used_for_another_model() {
        let runtime = runtime();
        let session = runtime.store.create_session().unwrap().id;
        let ner = Ner::default();
        let input = "Gửi tới an@example.test";
        let preview = ner.preview(&runtime, session.clone(), "chatgpt:model-a".into(), None, input).await.unwrap();
        assert_eq!(preview.text, "Gửi tới [EMAIL_1]");
        assert_eq!(preview.masked["EMAIL"], 1);
        assert!(ner.approved(&runtime, &preview.approval_id, &session, "chatgpt:model-b", None, input).await.is_err());
        assert!(ner.approved(&runtime, &preview.approval_id, &session, "chatgpt:model-a", None, "Tin đã đổi").await.is_err());
        assert_eq!(ner.approved(&runtime, &preview.approval_id, &session, "chatgpt:model-a", None, input).await.unwrap(), preview.text);
        assert!(ner.approved(&runtime, &preview.approval_id, &session, "chatgpt:model-a", None, input).await.is_err());
        // The approval is logged without the address itself.
        let log = runtime.store.privacy_log(5).unwrap();
        assert_eq!(log[0]["provider"], "chatgpt");
        assert_eq!(log[0]["counts"]["EMAIL"], 1);
        assert!(!serde_json::to_string(&log).unwrap().contains("example.test"));
        // The answer comes back with the real address.
        let mut restore = runtime.privacy.shield.restorer(&session);
        let answer = restore.push_content("Đã ghi [EMAIL_1]") + &restore.finish_content();
        assert_eq!(answer, "Đã ghi an@example.test");
        // Keys are never sent, not even masked.
        assert!(ner.preview(&runtime, session, "chatgpt:model-a".into(), None, "mật khẩu: fictional-pass").await.is_err());
    }
}

/// Whether nothing may leave this machine (shared with the CLI), and the latest connections.
#[tauri::command]
pub async fn network_state(view: Webview, limit: Option<usize>) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    let log = harness_privacy::network::recent(limit.unwrap_or(100).min(1000));
    Ok(serde_json::json!({"localOnly": harness_privacy::network::local_only(), "log": log}))
}

/// Turns local-only mode on or off; on closes the browser's tabs, whose pages would keep loading,
/// and MCP servers, which connect on their own.
#[tauri::command]
pub async fn set_local_only(view: Webview, on: bool) -> Result<(), String> {
    chatgpt::main_view(&view)?;
    harness_privacy::network::set_local_only(on)?;
    if on {
        crate::browser::close_all();
        tokio::task::spawn_blocking(crate::plugins::stop_servers).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}
