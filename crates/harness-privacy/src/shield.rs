//! The one checkpoint for text that leaves the machine. Every request to an online model goes
//! through `protect_request` (all messages: history, memory context, file excerpts, tool
//! results), and every streamed answer frame through `FrameRestorer` on the way back.
use crate::{
    detect::{normalize, structured, Kind, Span},
    mask::{Masker, Restorer},
    ner::Entities,
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

const CACHE_LIMIT: usize = 2048;

#[derive(Default)]
struct Session {
    masker: Masker,
    /// Spans per text, so a long history is not run through NER again on every turn.
    cache: HashMap<[u8; 32], Vec<Span>>,
}

/// What one request had masked, by kind. Values are never kept here.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub counts: BTreeMap<String, usize>,
    pub ner: bool,
}

impl Report {
    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }
    /// "2 EMAIL, 1 PERSON", or "không có" when nothing was masked.
    pub fn summary(&self) -> String {
        if self.counts.is_empty() {
            return "không có".into();
        }
        self.counts.iter().map(|(kind, n)| format!("{n} {kind}")).collect::<Vec<_>>().join(", ")
    }
}

pub struct Shield {
    entities: Option<Arc<dyn Entities>>,
    sessions: Mutex<HashMap<String, Session>>,
}

/// The pieces NER also reads one at a time, with their byte offsets: lines, and each quoted JSON
/// value. Memories and attached files reach the model as JSON next to English instructions,
/// and in one long line the model missed an address it finds in the same sentence alone
/// (canary evaluation, docs/leak-eval.md). Literal `\n` escapes split too.
fn pieces<'a>(text: &'a str) -> Vec<(usize, &'a str)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let cut = |from: usize, to: usize, out: &mut Vec<(usize, &'a str)>| {
        if text[from..to].chars().any(char::is_alphanumeric) {
            out.push((from, &text[from..to]));
        }
    };
    while i < bytes.len() {
        let width = match bytes[i] {
            b'\n' | b'"' => 1,
            b'\\' if matches!(bytes.get(i + 1), Some(b'n' | b'r' | b't')) => 2,
            _ => 0,
        };
        if width > 0 {
            cut(start, i, &mut out);
            i += width;
            start = i;
        } else {
            i += 1;
        }
    }
    cut(start, bytes.len(), &mut out);
    out
}

impl Shield {
    /// `entities` is the NER backend; detection by regex is always on.
    pub fn new(entities: Option<Arc<dyn Entities>>) -> Self {
        Self { entities, sessions: Mutex::new(HashMap::new()) }
    }

    pub fn ner_enabled(&self) -> bool {
        self.entities.as_ref().is_some_and(|e| e.enabled())
    }

    fn with<T>(&self, session: &str, f: impl FnOnce(&mut Session) -> T) -> T {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        f(sessions.entry(session.to_string()).or_default())
    }

    /// All findings in NFC `text`. With NER on, a NER failure is an error: nothing is sent.
    pub async fn spans(&self, session: &str, text: &str) -> Result<Vec<Span>, String> {
        let ner = self.entities.as_ref().filter(|e| e.enabled());
        let key: [u8; 32] = {
            let mut hash = Sha256::new();
            hash.update([ner.is_some() as u8]);
            // Another model or threshold may find more: old findings are not used again.
            hash.update(ner.map(|e| e.settings()).unwrap_or_default());
            hash.update([0]);
            hash.update(text.as_bytes());
            hash.finalize().into()
        };
        if let Some(found) = self.with(session, |s| s.cache.get(&key).cloned()) {
            return Ok(found);
        }
        let mut spans = structured(text);
        if let Some(ner) = ner {
            // The whole text and each piece: some entities need the context, others its absence.
            spans.extend(ner.find(text).await.map_err(|e| format!("Chưa gửi gì tới model online: {e}"))?);
            for (offset, piece) in pieces(text).into_iter().filter(|(_, piece)| piece.len() < text.len()) {
                let found = ner.find(piece).await.map_err(|e| format!("Chưa gửi gì tới model online: {e}"))?;
                spans.extend(found.into_iter().map(|s| Span { start: s.start + offset, end: s.end + offset, ..s }));
            }
        }
        self.with(session, |s| {
            if s.cache.len() >= CACHE_LIMIT {
                s.cache.clear();
            }
            s.cache.insert(key, spans.clone());
        });
        Ok(spans)
    }

    /// Masks one text. `block_secrets`: a key or password here stops the whole request.
    pub async fn protect_text(&self, session: &str, text: &str, block_secrets: bool, report: &mut Report) -> Result<String, String> {
        if text.is_empty() {
            return Ok(String::new());
        }
        let text = normalize(text);
        let spans = self.spans(session, &text).await?;
        if block_secrets && spans.iter().any(|s| s.kind.is_secret()) {
            return Err("Tin nhắn có khoá hoặc mật khẩu. Xoá thông tin này trước khi gửi tới model online.".into());
        }
        report.ner |= self.ner_enabled();
        for span in crate::detect::merged(spans.clone()) {
            *report.counts.entry(span.kind.label().to_string()).or_default() += 1;
        }
        Ok(self.with(session, |s| s.masker.mask(&text, spans)))
    }

    /// Masks every text in an Ollama `/api/chat` or `/api/generate` request in place.
    /// Images cannot be checked, so a request with images is refused.
    pub async fn protect_request(&self, session: &str, request: &mut Value) -> Result<Report, String> {
        let mut report = Report::default();
        if let Some(messages) = request.get_mut("messages").and_then(Value::as_array_mut) {
            if messages.iter().any(|m| m.get("images").and_then(Value::as_array).is_some_and(|i| !i.is_empty())) {
                return Err("Ảnh không gửi được tới model online: bộ lọc riêng tư không đọc được ảnh.".into());
            }
            let last_user = messages.iter().rposition(|m| m["role"] == "user");
            for (index, message) in messages.iter_mut().enumerate() {
                for field in ["content", "thinking"] {
                    if let Some(text) = message.get(field).and_then(Value::as_str).map(str::to_owned) {
                        let block = field == "content" && Some(index) == last_user;
                        message[field] = Value::String(self.protect_text(session, &text, block, &mut report).await?);
                    }
                }
                if let Some(calls) = message.get_mut("tool_calls") {
                    self.protect_value(session, calls, &mut report).await?;
                }
            }
        }
        if request.get("images").and_then(Value::as_array).is_some_and(|i| !i.is_empty()) {
            return Err("Ảnh không gửi được tới model online: bộ lọc riêng tư không đọc được ảnh.".into());
        }
        for field in ["prompt", "system"] {
            if let Some(text) = request.get(field).and_then(Value::as_str).map(str::to_owned) {
                request[field] = Value::String(self.protect_text(session, &text, false, &mut report).await?);
            }
        }
        Ok(report)
    }

    /// Every string inside a JSON value (tool-call arguments).
    fn protect_value<'a>(&'a self, session: &'a str, value: &'a mut Value, report: &'a mut Report) -> crate::ner::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            match value {
                Value::String(text) => *text = self.protect_text(session, text, false, report).await?,
                Value::Array(items) => {
                    for item in items {
                        self.protect_value(session, item, report).await?;
                    }
                }
                Value::Object(map) => {
                    for (_, item) in map.iter_mut() {
                        self.protect_value(session, item, report).await?;
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// What a masked request says, for showing it to the user later: `parts` in the order sent,
    /// `values` behind the placeholders (empty for a key or password) and the number of tools
    /// described to the model.
    pub fn sent(&self, session: &str, request: &Value) -> Value {
        let mut parts: Vec<(String, String)> = Vec::new();
        for field in ["system", "prompt"] {
            if let Some(text) = request[field].as_str() {
                parts.push((field.into(), text.into()));
            }
        }
        for message in request["messages"].as_array().into_iter().flatten() {
            let role = message["role"].as_str().unwrap_or("user");
            parts.push(("thinking".into(), message["thinking"].as_str().unwrap_or_default().into()));
            parts.push((role.into(), message["content"].as_str().unwrap_or_default().into()));
            if let Some(calls) = message["tool_calls"].as_array().filter(|calls| !calls.is_empty()) {
                parts.push(("tool_calls".into(), Value::from(calls.clone()).to_string()));
            }
        }
        parts.retain(|(_, text)| !text.is_empty());
        let values: BTreeMap<String, String> =
            self.with(session, |s| parts.iter().flat_map(|(_, text)| s.masker.values_in(text)).collect());
        let parts: Vec<Value> = parts.into_iter().map(|(role, text)| serde_json::json!({"role": role, "text": text})).collect();
        serde_json::json!({"parts": parts, "values": values, "tools": request["tools"].as_array().map_or(0, Vec::len)})
    }

    /// Restores answers for this session (a snapshot of the table after `protect_request`).
    pub fn restorer(&self, session: &str) -> FrameRestorer {
        FrameRestorer { masker: self.with(session, |s| s.masker.clone()), content: Restorer::default(), thinking: Restorer::default() }
    }

    /// Puts real values back into a whole (non-streamed) answer.
    pub fn unmask(&self, session: &str, text: &str) -> String {
        self.with(session, |s| s.masker.unmask(text))
    }

    /// Drops the session's table, e.g. when the session is deleted.
    /// Kinds of the values masked earlier in `session` that `text` contains: a model that saw
    /// `[PERSON_1]` gets the real name back in its tool arguments, so a search or address built
    /// from them would carry it out.
    pub fn known(&self, session: &str, text: &str) -> Vec<Kind> {
        let text = normalize(text);
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.get(session).map(|s| s.masker.found_in(&text)).unwrap_or_default()
    }

    pub fn forget(&self, session: &str) {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session);
    }
}

/// Restores streamed Ollama chat frames: content, thinking, and tool-call arguments.
pub struct FrameRestorer {
    masker: Masker,
    content: Restorer,
    thinking: Restorer,
}

impl FrameRestorer {
    pub fn frame(&mut self, frame: &mut Value) {
        let message = &mut frame["message"];
        if let Some(text) = message.get("content").and_then(Value::as_str).map(str::to_owned) {
            message["content"] = Value::String(self.content.push(&self.masker, &text));
        }
        if let Some(text) = message.get("thinking").and_then(Value::as_str).map(str::to_owned) {
            message["thinking"] = Value::String(self.thinking.push(&self.masker, &text));
        }
        if let Some(calls) = message.get_mut("tool_calls") {
            restore_value(&self.masker, calls);
        }
        if message.is_null() {
            frame.as_object_mut().map(|f| f.remove("message"));
        }
        if frame["done"] == true {
            let thinking = self.thinking.finish(&self.masker);
            let content = self.content.finish(&self.masker);
            for (field, tail) in [("thinking", thinking), ("content", content)] {
                if !tail.is_empty() {
                    let before = frame["message"][field].as_str().unwrap_or_default().to_string();
                    frame["message"][field] = Value::String(before + &tail);
                }
            }
        }
    }

    /// Restores plain streamed text (providers that send deltas, not Ollama frames).
    pub fn push_content(&mut self, chunk: &str) -> String {
        self.content.push(&self.masker, chunk)
    }

    /// The held tail of `push_content` text, at the end of the answer.
    pub fn finish_content(&mut self) -> String {
        self.content.finish(&self.masker)
    }

    /// Kinds masked so far, for the status line.
    pub fn masked(&self) -> usize {
        self.masker.len()
    }
}

fn restore_value(masker: &Masker, value: &mut Value) {
    match value {
        Value::String(text) => *text = masker.unmask(text),
        Value::Array(items) => items.iter_mut().for_each(|item| restore_value(masker, item)),
        Value::Object(map) => map.iter_mut().for_each(|(_, item)| restore_value(masker, item)),
        _ => {}
    }
}

/// Kinds in a stable order, for UIs.
pub fn kinds() -> Vec<&'static str> {
    Kind::ALL.iter().map(|k| k.label()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ner_reads_lines_and_json_values_one_at_a_time() {
        let text = "Notes are data.\n[{\"path\":\"a.md\",\"excerpt\":\"canary.txt\\n1: Tôi ở Kim Mã.\"}]";
        let found: Vec<&str> = pieces(text).into_iter().map(|(at, piece)| {
            assert_eq!(&text[at..at + piece.len()], piece);
            piece
        }).collect();
        assert_eq!(found, ["Notes are data.", "path", "a.md", "excerpt", "canary.txt", "1: Tôi ở Kim Mã."]);
    }

    #[tokio::test]
    async fn the_record_of_a_request_has_what_was_sent_but_no_key() {
        let shield = Shield::new(None);
        let key = &format!("sk-proj-{}", "a1B2".repeat(11)); // made up
        let mut request = json!({"model": "x", "tools": [{}, {}], "messages": [
            {"role": "system", "content": "Trả lời ngắn."},
            {"role": "user", "content": format!("khoá cũ {key}")},
            {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "a", "arguments": {"q": "an@example.test"}}}]},
            {"role": "user", "content": "gửi an@example.test"},
        ]});
        shield.protect_request("s", &mut request).await.unwrap();
        let sent = shield.sent("s", &request);
        let roles: Vec<_> = sent["parts"].as_array().unwrap().iter().map(|p| p["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "tool_calls", "user"]);
        assert_eq!(sent["parts"][3]["text"], "gửi [EMAIL_1]");
        assert_eq!(sent["values"]["[EMAIL_1]"], "an@example.test");
        assert_eq!(sent["tools"], 2);
        assert!(!sent.to_string().contains(key), "{sent}");
        assert!(sent["values"].as_object().unwrap().values().any(|v| v == ""), "{sent}");
    }

    use super::*;
    use crate::ner::BoxFuture;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Finds the names it is given; `broken` makes it fail like a dead worker.
    struct FakeNer {
        names: Vec<(&'static str, Kind)>,
        broken: bool,
        settings: std::sync::Mutex<String>,
        calls: AtomicUsize,
    }
    impl Entities for FakeNer {
        fn settings(&self) -> String {
            self.settings.lock().unwrap().clone()
        }
        fn enabled(&self) -> bool {
            true
        }
        fn find<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<Span>, String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if self.broken {
                    return Err("Runtime NER đã dừng.".into());
                }
                Ok(self
                    .names
                    .iter()
                    .flat_map(|(name, kind)| text.match_indices(name).map(move |(at, _)| Span { kind: *kind, start: at, end: at + name.len() }))
                    .collect())
            })
        }
    }

    fn shield(broken: bool) -> (Shield, Arc<FakeNer>) {
        let ner = Arc::new(FakeNer { names: vec![("Nguyễn Văn An", Kind::Person), ("Hà Nội", Kind::Location)], broken, settings: Default::default(), calls: AtomicUsize::new(0) });
        (Shield::new(Some(ner.clone() as Arc<dyn Entities>)), ner)
    }

    /// A better NER model or a lower threshold is asked again about text already checked.
    #[tokio::test]
    async fn new_ner_settings_check_old_text_again() {
        let (shield, ner) = shield(false);
        let check = || shield.spans("chat", "Nguyễn Văn An");
        check().await.unwrap();
        let first = ner.calls.load(Ordering::SeqCst);
        check().await.unwrap();
        assert_eq!(ner.calls.load(Ordering::SeqCst), first, "cached");
        *ner.settings.lock().unwrap() = "threshold 0.2".into();
        check().await.unwrap();
        assert!(ner.calls.load(Ordering::SeqCst) > first);
    }

    #[tokio::test]
    async fn values_masked_in_a_chat_are_known_there_only() {
        let (shield, _) = shield(false);
        let mut report = Report::default();
        shield.protect_text("chat", "Nguyễn Văn An ở Hà Nội", false, &mut report).await.unwrap();
        assert_eq!(shield.known("chat", "tìm nguyễn văn an trên facebook"), [Kind::Person]);
        assert_eq!(shield.known("chat", "thời tiết Hà Nội và Nguyễn Văn An"), [Kind::Person, Kind::Location]);
        assert!(shield.known("chat", "giá vàng hôm nay").is_empty());
        assert!(shield.known("other", "Nguyễn Văn An").is_empty());
        shield.forget("chat");
        assert!(shield.known("chat", "Nguyễn Văn An").is_empty());
    }

    #[tokio::test]
    async fn whole_request_is_masked_and_answers_are_restored() {
        let (shield, ner) = shield(false);
        let mut request = json!({"model": "gpt-oss:120b-cloud", "messages": [
            {"role": "system", "content": "Ghi nhớ: Nguyễn Văn An sống ở Hà Nội, CCCD 012345678901."},
            {"role": "user", "content": "Email của Nguyễn Văn An?"},
            {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "read", "arguments": {"path": "notes/Hà Nội.md"}}}]},
            {"role": "tool", "content": "an@example.test, gọi 0912 345 678, token sk-ant-abcdefghijklmnopqrstuvwxyz"},
            {"role": "user", "content": "Gửi lịch cho Nguyễn Văn An"}
        ]});
        let report = shield.protect_request("s1", &mut request).await.unwrap();
        let sent = request.to_string();
        for raw in ["Nguyễn Văn An", "Hà Nội", "012345678901", "an@example.test", "0912 345 678", "sk-ant-"] {
            assert!(!sent.contains(raw), "{raw} leaked: {sent}");
        }
        assert!(sent.contains("[PERSON_1]") && sent.contains("[EMAIL_1]") && sent.contains("[SECRET_1]"), "{sent}");
        assert_eq!(report.counts["PERSON"], 3);
        assert!(report.ner);

        let mut restorer = shield.restorer("s1");
        let mut answer = String::new();
        for (i, chunk) in ["Đã gửi cho [PERS", "ON_1] ở [LOCATION_1] qua [EMA"].iter().enumerate() {
            let mut frame = json!({"message": {"role": "assistant", "content": chunk}, "done": false});
            restorer.frame(&mut frame);
            answer.push_str(frame["message"]["content"].as_str().unwrap());
            assert!(i > 0 || !answer.contains('['));
        }
        let mut done = json!({"message": {"content": "IL_1]."}, "done": true});
        restorer.frame(&mut done);
        answer.push_str(done["message"]["content"].as_str().unwrap());
        assert_eq!(answer, "Đã gửi cho Nguyễn Văn An ở Hà Nội qua an@example.test.");

        let mut call = json!({"message": {"tool_calls": [{"function": {"name": "send", "arguments": {"to": "[EMAIL_1]"}}}]}, "done": false});
        restorer.frame(&mut call);
        assert_eq!(call["message"]["tool_calls"][0]["function"]["arguments"]["to"], "an@example.test");

        // The same history again is not sent through NER a second time.
        let before = ner.calls.load(Ordering::SeqCst);
        let mut again = json!({"messages": [{"role": "system", "content": "Ghi nhớ: Nguyễn Văn An sống ở Hà Nội, CCCD 012345678901."}]});
        shield.protect_request("s1", &mut again).await.unwrap();
        assert_eq!(ner.calls.load(Ordering::SeqCst), before);
        assert!(again.to_string().contains("[PERSON_1]"));
    }

    #[tokio::test]
    async fn secrets_in_the_new_message_images_and_a_dead_ner_stop_the_request() {
        let (shield, _) = shield(false);
        let mut secret = json!({"messages": [{"role": "user", "content": "mật khẩu: hunter2-secret"}]});
        assert!(shield.protect_request("s", &mut secret).await.is_err());
        let mut image = json!({"messages": [{"role": "user", "content": "xem ảnh", "images": ["aGk="]}]});
        assert!(shield.protect_request("s", &mut image).await.is_err());
        let (broken, _) = shield_broken();
        let mut plain = json!({"messages": [{"role": "user", "content": "Chào Nguyễn Văn An"}]});
        let error = broken.protect_request("s", &mut plain).await.unwrap_err();
        assert!(error.contains("Chưa gửi gì"), "{error}");
        // Without NER, regex still masks.
        let regex_only = Shield::new(None);
        let mut plain = json!({"prompt": "mail an@example.test"});
        regex_only.protect_request("s", &mut plain).await.unwrap();
        assert_eq!(plain["prompt"], "mail [EMAIL_1]");
    }

    fn shield_broken() -> (Shield, Arc<FakeNer>) {
        shield(true)
    }
}
