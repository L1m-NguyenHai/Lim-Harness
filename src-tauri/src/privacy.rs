//! Desktop side of the privacy layer (`crates/harness-privacy`): one `Shield` for every
//! request to a model that does not run on this machine.
use crate::runtime::Runtime;
pub use harness_privacy::Report;
use harness_privacy::{ner::Ner, Shield};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

const OLLAMA: &str = harness_core::ollama::BASE;

pub struct Privacy {
    pub ner: Arc<Ner>,
    pub shield: Shield,
}

impl Privacy {
    pub fn new() -> Self {
        let ner = Arc::new(Ner::new(harness_privacy::ner::default_root()));
        let shield = Shield::new(Some(ner.clone() as Arc<dyn harness_privacy::ner::Entities>));
        Self { ner, shield }
    }
}

impl Default for Privacy {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `model` runs somewhere other than this machine (Ollama cloud, ChatGPT…).
pub fn online(model: &str) -> bool {
    harness_privacy::is_online(model, OLLAMA)
}

/// The one message of a ChatGPT turn: trimmed, 1–8 000 bytes.
pub(crate) fn check_length(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 8000 {
        return Err("Tin nhắn gửi model online cần từ 1 đến 8.000 byte UTF-8.".into());
    }
    Ok(text)
}

/// Masks an Ollama request for an online model and writes the audit line. Local models pass.
pub(crate) async fn guard(runtime: &Runtime, session: &str, model: &str, request: &mut Value) -> Result<bool, String> {
    if !online(model) {
        return Ok(false);
    }
    let report = runtime.privacy.shield.protect_request(session, request).await?;
    runtime.store.log_privacy("ollama", model, &report, true)?;
    Ok(true)
}

/// A non-streamed `/api/chat` call that goes through the shield when the model is online;
/// the answer's placeholders are put back before it is returned.
pub(crate) async fn post_chat(runtime: &Runtime, session: &str, mut request: Value, wait: Duration) -> Result<Value, String> {
    let model = request["model"].as_str().unwrap_or_default().to_string();
    let guarded = guard(runtime, session, &model, &mut request).await?;
    let response = runtime.client.post(format!("{OLLAMA}/api/chat")).json(&request).timeout(wait).send().await.map_err(|_| "không kết nối được Ollama")?;
    if !response.status().is_success() {
        return Err(format!("Ollama trả HTTP {}", response.status()));
    }
    let mut body: Value = response.json().await.map_err(|_| "phản hồi không hợp lệ")?;
    if guarded {
        if let Some(text) = body["message"]["content"].as_str().map(str::to_owned) {
            body["message"]["content"] = Value::String(runtime.privacy.shield.unmask(session, &text));
        }
    }
    Ok(body)
}

/// Background work (memory writing, drafts, the turn decision) never goes to an online model.
pub(crate) fn local_only(model: &str, what: &str) -> Result<(), String> {
    if online(model) {
        return Err(format!("{what} chỉ chạy với model trên máy; model đang chọn chạy online."));
    }
    Ok(())
}
