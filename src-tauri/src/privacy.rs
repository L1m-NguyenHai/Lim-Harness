//! Desktop side of the privacy layer (`crates/harness-privacy`): one `Shield` for every
//! request to a model that does not run on this machine.
use crate::runtime::Runtime;
pub use harness_privacy::Report;
use harness_privacy::{network::{self, Purpose}, ner::Ner, Shield};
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

/// Whether `model` is one the Ollama on this machine answers for: background work (decisions,
/// memory writing, drafts) calls Ollama itself, so a server's model is not asked there either.
pub(crate) fn on_ollama(model: &str) -> bool {
    !online(model) && !crate::providers::is_provider_model(model)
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
    // A provider model (OpenRouter…) is checked and logged where its stream starts (core).
    let provider = crate::providers::is_provider_model(model);
    if !provider {
        network::allow(Purpose::Model, model, "ollama")?;
    }
    let report = runtime.privacy.shield.protect_request(session, request).await?;
    let via = model.split_once(':').filter(|_| provider).map_or("ollama", |(id, _)| id);
    runtime.store.log_privacy(via, model, &report, true)?;
    if !provider {
        sent_to_model(model, "ollama", request.to_string().len(), &report);
    }
    Ok(true)
}

/// The network log line of a masked request to an online model.
pub(crate) fn sent_to_model(model: &str, via: &str, bytes: usize, report: &harness_privacy::Report) {
    network::record(network::Entry {
        purpose: Some(Purpose::Model),
        target: model.to_string(),
        via: via.to_string(),
        bytes: bytes as u64,
        kinds: report.counts.keys().cloned().collect(),
        outcome: "sent".into(),
        ..Default::default()
    });
}

/// A non-streamed `/api/chat` call that goes through the shield when the model is online;
/// the answer's placeholders are put back before it is returned.
pub(crate) async fn post_chat(runtime: &Runtime, session: &str, mut request: Value, wait: Duration) -> Result<Value, String> {
    let model = request["model"].as_str().unwrap_or_default().to_string();
    let guarded = guard(runtime, session, &model, &mut request).await?;
    let mut body: Value = if crate::providers::is_provider_model(&model) {
        tokio::time::timeout(wait, crate::providers::complete(&request)).await.map_err(|_| "model trả lời quá lâu")??
    } else {
        runtime.ollama.chat(&request, wait).await?
    };
    if guarded {
        if let Some(text) = body["message"]["content"].as_str().map(str::to_owned) {
            body["message"]["content"] = Value::String(runtime.privacy.shield.unmask(session, &text));
        }
    }
    Ok(body)
}

/// Background work (memory writing, drafts, the turn decision) stays with Ollama on this machine.
pub(crate) fn local_only(model: &str, what: &str) -> Result<(), String> {
    if online(model) {
        return Err(format!("{what} chỉ chạy với model trên máy; model đang chọn chạy online."));
    }
    if !on_ollama(model) {
        return Err(format!("{what} chỉ chạy với model Ollama trên máy; model đang chọn thuộc một máy chủ tự nhập."));
    }
    Ok(())
}

/// Why a tool call that sends text to a website (a search, an address to open) must not run.
/// Search engines and sites need the real text, so it cannot be masked like a model request:
/// a structured value (email, phone, CCCD, card, key…) stops it, and so does a value masked
/// earlier in this chat (`known`), which an online model gets back in its tool arguments.
pub(crate) fn outbound(tool: &str, args: &Value, known: impl Fn(&str) -> Vec<harness_privacy::Kind>) -> Result<(), String> {
    use harness_privacy::egress;
    let (what, found) = match tool {
        "web_search" | "browser_search" => {
            let query = args["query"].as_str().unwrap_or_default();
            let mut found = egress::kinds(query);
            found.extend(known(query));
            ("Câu tìm", found)
        }
        "fetch_url" | "browser_open" | "tab_open" => {
            let Some(url) = args["url"].as_str().filter(|u| !u.is_empty()) else { return Ok(()) };
            let mut found = egress::url_kinds(url);
            found.extend(known(&egress::url_text(url)));
            ("Địa chỉ", found)
        }
        _ => return Ok(()),
    };
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Chưa gửi: {} có thông tin riêng tư ({}). Viết lại không kèm các thông tin đó. Nếu người dùng thật sự cần, họ tự tìm hoặc mở trong trình duyệt.",
        what.to_lowercase(),
        egress::describe(&found)
    ))
}

/// The kinds of private values a text typed into a web page carries, for its approval card.
pub(crate) fn typed_warning(text: &str, known: Vec<harness_privacy::Kind>) -> Option<String> {
    let mut found = harness_privacy::egress::kinds(text);
    found.extend(known);
    (!found.is_empty()).then(|| format!("Nội dung có thông tin riêng tư ({}) sẽ được gửi tới trang này.", harness_privacy::egress::describe(&found)))
}

#[cfg(test)]
mod outbound_tests {
    use super::*;
    use harness_privacy::Kind;
    use serde_json::json;

    #[test]
    fn searches_and_addresses_with_private_values_stay_here() {
        let none = |_: &str| Vec::new();
        assert!(outbound("web_search", &json!({"query": "giá vàng hôm nay"}), none).is_ok());
        let error = outbound("web_search", &json!({"query": "ai dùng số 0912345678"}), none).unwrap_err();
        assert!(error.contains("PHONE"), "{error}");
        assert!(outbound("browser_search", &json!({"query": "lan@example.test"}), none).is_err());
        assert!(outbound("fetch_url", &json!({"url": "https://x.test/?mail=lan%40example.test"}), none).is_err());
        assert!(outbound("browser_open", &json!({"url": "https://vnexpress.net/gia-vang-4812345.html"}), none).is_ok());
        assert!(outbound("browser_open", &json!({"index": 3}), none).is_ok());
        assert!(outbound("read_file", &json!({"path": "lan@example.test"}), none).is_ok());
        // A name the shield masked earlier in this chat comes back in the model's arguments.
        let known = |text: &str| if text.contains("Lê Văn Tám") { vec![Kind::Person] } else { Vec::new() };
        let error = outbound("fetch_url", &json!({"url": "https://x.test/s?q=L%C3%AA%20V%C4%83n%20T%C3%A1m"}), known).unwrap_err();
        assert!(error.contains("PERSON"), "{error}");
        assert!(typed_warning("Lê Văn Tám", Vec::new()).is_none());
        assert!(typed_warning("0912345678", Vec::new()).unwrap().contains("PHONE"));
    }
}
