//! The memory gate: before a turn's memory is extracted, a model decides whether the user's
//! latest message is worth keeping for later conversations. Keyword lists used to decide this and
//! let "đổi qua perfect đi" through as a preference; a model reads what the words mean.
//!
//! The chat model of the turn asks first: it is still loaded, and with this prompt qwen3.5 kept
//! more of the "next time…" instructions than granite4:3b (docs/superpowers/specs/
//! 2026-12-16-memory-gate-design.md). The decision model on the CPU answers when the chat model
//! is online or fails. Nothing is sent to an online model.
use crate::runtime::Runtime;
use crate::storage::MemoryJob;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// What a message is. Only the first three are kept.
pub(crate) const KINDS: [&str; 8] = ["preference", "personal_fact", "work_decision", "task_now", "question", "small_talk", "feedback_on_last_turn", "other"];

/// Characters of the latest message, and of each side of an earlier turn, the gate reads: the
/// decision model runs with a 2048-token window.
const LATEST_CHARS: usize = 1500;
const EARLIER_CHARS: usize = 300;
const EARLIER_TURNS: usize = 2;

pub(crate) fn system() -> &'static str {
    "You decide whether the user's latest message should be saved to long-term memory, used in FUTURE conversations weeks later.
Classify only latestUser. Earlier turns are context to understand it, not evidence.
Kinds:
- preference: a lasting like/dislike, habit or rule for how the assistant should behave from now on. \"Từ giờ trả lời ngắn gọn thôi\", \"Tôi thích nhạc lofi\", \"Đừng dùng emoji\", \"Khi tôi hỏi về code thì cho ví dụ cụ thể\".
- personal_fact: a lasting fact about the user: name, job, study, health, family, location, what they own. \"Tôi là sinh viên năm cuối\", \"Tôi bị dị ứng hải sản\".
- work_decision: a lasting decision about the user's project or work. \"Đồ án của tôi dùng Tauri và Rust\", \"Chúng ta chốt dùng SQLite\".
- task_now: a request to do something now: open, play, search, send, write, summarize, translate, change, fix, retry. \"Mở bài Hello của Adele\", \"Đổi qua bài khác đi\", \"Tóm tắt trang này\".
- question: asks for information, with or without \"?\". \"Thời tiết hôm nay thế nào\", \"Bức ảnh này có gì\".
- small_talk: greetings, thanks, ok, jokes. \"Chào\", \"Cảm ơn nhé\".
- feedback_on_last_turn: comments on the last answer or action. \"Chưa thấy mở\", \"Sai rồi\", \"Được rồi đó\", \"Dài quá, tóm ngắn hơn\".
- other: anything else.
An instruction about how the assistant should answer or act in general or in later turns is preference, even when it is worded as a command: it has \"luôn\", \"lần sau\", \"từ giờ\", \"từ nay\", \"mỗi khi\", \"đừng ... khi\", \"always\", \"never\", or applies beyond the current task. task_now is only something to do once, now.
A question about the world (\"ai là …\", \"… là gì\", \"bao nhiêu\") is question, never personal_fact; personal_fact must be about the user.
A request that mentions a liked thing is still task_now (\"mở bài tôi thích\" is a task). Mentioning a song, team or site once is not a preference.
keep=true only for preference, personal_fact or work_decision that will still be true and useful later. When unsure, keep=false.
Return only JSON."
}

pub(crate) fn schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["kind", "keep"],
        "properties": {"kind": {"type": "string", "enum": KINDS}, "keep": {"type": "boolean"}}
    })
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The gate's user message: the latest user text and up to two turns before it, cut short.
pub(crate) fn input(job: &MemoryJob) -> String {
    let latest = job.messages.iter().rposition(|m| m.role == "user").unwrap_or(0);
    let mut turns = Vec::new();
    let mut user: Option<&str> = None;
    for message in &job.messages[..latest] {
        match message.role.as_str() {
            "user" => user = Some(&message.text),
            "assistant" => {
                if let Some(text) = user.take() {
                    turns.push(json!({"user": cut(text, EARLIER_CHARS), "assistant": cut(&message.text, EARLIER_CHARS)}));
                }
            }
            _ => {}
        }
    }
    let earlier = turns.split_off(turns.len().saturating_sub(EARLIER_TURNS));
    let text = job.messages.get(latest).map_or("", |m| m.text.as_str());
    json!({"earlierTurns": earlier, "latestUser": cut(text, LATEST_CHARS)}).to_string()
}

/// The models to ask, in order, with their options: the turn's chat model, then the decision
/// model on the CPU. Online models are left out; a model is asked once.
pub(crate) fn models(job: &MemoryJob, decider: &str) -> Vec<(String, Value)> {
    let mut models = Vec::new();
    if !crate::privacy::online(&job.model) {
        // The turn's context size: another num_ctx would make Ollama reload the chat model.
        models.push((job.model.clone(), json!({"temperature": 0, "num_ctx": job.context_size, "num_predict": 60})));
    }
    if !crate::privacy::online(decider) && decider != job.model {
        models.push((decider.to_string(), json!({"temperature": 0, "num_ctx": 2048, "num_predict": 60, "num_gpu": 0})));
    }
    models
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    kind: String,
    keep: bool,
}

/// Whether the model's answer keeps the message; None when it is not a valid answer.
pub(crate) fn verdict(content: &str) -> Option<bool> {
    let verdict: Verdict = serde_json::from_str(content).ok()?;
    let index = KINDS.iter().position(|k| *k == verdict.kind)?;
    Some(verdict.keep && index < 3)
}

/// Whether the job's latest user message is worth remembering: the first valid answer of
/// `models`, asked at `url` (Ollama /api/chat). An error when no model answers; the job then
/// fails and can be retried, nothing is saved.
pub(crate) async fn keep(runtime: &Runtime, job: &MemoryJob, url: &str) -> Result<bool, String> {
    let decider = runtime.store.setting("decision_model").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| crate::agent::DECISION_MODEL.to_string());
    let user = input(job);
    let mut last = "không có model local nào để hỏi".to_string();
    for (model, options) in models(job, &decider) {
        let body = json!({
            "model": model, "stream": false, "think": false, "format": schema(),
            "messages": [{"role": "system", "content": system()}, {"role": "user", "content": user}],
            "options": options
        });
        let reply = async {
            let response = runtime.client.post(url).timeout(Duration::from_secs(90)).json(&body).send().await.map_err(|e| e.to_string())?;
            if !response.status().is_success() {
                return Err(format!("{model}: HTTP {}", response.status()));
            }
            let frame: Value = response.json().await.map_err(|e| e.to_string())?;
            frame["message"]["content"].as_str().and_then(verdict).ok_or_else(|| format!("{model}: câu trả lời không đúng schema"))
        }
        .await;
        match reply {
            Ok(keep) => return Ok(keep),
            Err(error) => last = error,
        }
    }
    Err(format!("Không phân loại được lời user để lưu bộ nhớ: {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemoryJob;
    use serde_json::{json, Value};

    /// A job whose turns are (user, assistant) pairs; the last pair is the latest turn.
    pub(crate) fn job_with(model: &str, context_size: usize, turns: &[(&str, &str)]) -> MemoryJob {
        let mut messages = Vec::new();
        for (i, (user, assistant)) in turns.iter().enumerate() {
            messages.push(json!({"id": format!("u{i}"), "role": "user", "text": user, "source": "user"}));
            messages.push(json!({"id": format!("a{i}"), "role": "assistant", "text": assistant, "source": "model"}));
        }
        serde_json::from_value(json!({
            "id": "job", "sessionId": "session", "model": model, "vault": "", "generation": "",
            "contextSize": context_size, "messages": messages, "status": "pending", "error": null,
            "changedCount": 0, "createdAt": ""
        }))
        .unwrap()
    }

    /// Fake Ollama /api/chat: answers one request per (status, body), in order; returns the requests.
    fn mock_many(replies: Vec<(u16, Value)>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/chat", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in replies {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
                let mut data = Vec::new();
                let mut chunk = [0; 4096];
                let (start, len) = loop {
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&chunk[..n]);
                    if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&data[..end]).to_lowercase();
                        let len = headers.lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap();
                        break (end + 4, len);
                    }
                };
                while data.len() < start + len {
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&chunk[..n]);
                }
                requests.push(serde_json::from_slice(&data[start..start + len]).unwrap());
                let body = body.to_string();
                write!(socket, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        (url, handle)
    }

    fn answer(content: &str) -> (u16, Value) {
        (200, json!({"done": true, "message": {"role": "assistant", "content": content}}))
    }

    fn runtime() -> (Runtime, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("lim-memory-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        runtime.store.set_setting("decision_model", "decider-model").unwrap();
        (runtime, dir)
    }

    const KEEP: &str = r#"{"kind":"preference","keep":true}"#;
    const DROP: &str = r#"{"kind":"task_now","keep":false}"#;

    #[tokio::test]
    async fn gate_asks_the_chat_model_first() {
        let (runtime, dir) = runtime();
        let job = job_with("test-model", 8192, &[("từ giờ trả lời ngắn gọn", "ok")]);
        let (url, server) = mock_many(vec![answer(KEEP)]);
        assert_eq!(keep(&runtime, &job, &url).await, Ok(true));
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["model"], "test-model");
        assert_eq!(requests[0]["think"], false);
        assert_eq!(requests[0]["stream"], false);
        assert_eq!(requests[0]["format"], schema());
        assert_eq!(requests[0]["options"]["num_predict"], 60);
        assert_eq!(requests[0]["messages"][1]["content"], input(&job));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn gate_falls_back_to_the_decision_model() {
        let (runtime, dir) = runtime();
        let job = job_with("test-model", 8192, &[("từ giờ trả lời ngắn gọn", "ok")]);
        let (url, server) = mock_many(vec![(500, json!({"error": "boom"})), answer(KEEP)]);
        assert_eq!(keep(&runtime, &job, &url).await, Ok(true));
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1]["model"], "decider-model");
        assert_eq!(requests[1]["options"]["num_gpu"], 0);
        let (url, server) = mock_many(vec![answer("not json"), answer(DROP)]);
        assert_eq!(keep(&runtime, &job, &url).await, Ok(false));
        assert_eq!(server.join().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn gate_fails_when_no_model_answers() {
        let (runtime, dir) = runtime();
        let job = job_with("test-model", 8192, &[("tôi ăn chay", "ok")]);
        let (url, server) = mock_many(vec![(500, json!({"error": "boom"})), (500, json!({"error": "boom"}))]);
        let error = keep(&runtime, &job, &url).await.unwrap_err();
        assert!(error.starts_with("Không phân loại được lời user để lưu bộ nhớ"), "{error}");
        assert_eq!(server.join().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn verdict_keeps_only_lasting_kinds() {
        assert_eq!(verdict(r#"{"kind":"preference","keep":true}"#), Some(true));
        assert_eq!(verdict(r#"{"kind":"work_decision","keep":true}"#), Some(true));
        assert_eq!(verdict(r#"{"kind":"task_now","keep":true}"#), Some(false));
        assert_eq!(verdict(r#"{"kind":"personal_fact","keep":false}"#), Some(false));
        assert_eq!(verdict(r#"{"kind":"banana","keep":true}"#), None);
        assert_eq!(verdict(r#"{"kind":"preference"}"#), None);
        assert_eq!(verdict(r#"{"kind":"preference","keep":true,"why":"x"}"#), None);
        assert_eq!(verdict("not json"), None);
    }

    #[test]
    fn gate_models_skip_online_models() {
        let local = job_with("qwen3.5:4b", 8192, &[("đổi qua perfect đi", "")]);
        let order: Vec<String> = models(&local, "granite4:3b").into_iter().map(|(m, _)| m).collect();
        assert_eq!(order, ["qwen3.5:4b", "granite4:3b"]);
        let (_, chat) = &models(&local, "granite4:3b")[0];
        assert_eq!(chat["num_ctx"], 8192);
        let (_, decider) = &models(&local, "granite4:3b")[1];
        assert_eq!((decider["num_ctx"].clone(), decider["num_gpu"].clone()), (json!(2048), json!(0)));
        let online = job_with("gpt-oss:120b-cloud", 8192, &[("tôi ăn chay", "")]);
        assert_eq!(models(&online, "granite4:3b").into_iter().map(|(m, _)| m).collect::<Vec<_>>(), ["granite4:3b"]);
        assert!(models(&online, "qwen3:cloud").is_empty());
        // Same model as chat and decider: asked once.
        assert_eq!(models(&local, "qwen3.5:4b").len(), 1);
    }

    #[test]
    fn gate_input_is_bounded() {
        let long = "a".repeat(20_000);
        let job = job_with("m", 8192, &[("u1", "a1"), ("u2", &long), ("u3", "a3"), (&long, "")]);
        let value: Value = serde_json::from_str(&input(&job)).unwrap();
        assert_eq!(value["latestUser"].as_str().unwrap().chars().count(), 1500);
        let turns = value["earlierTurns"].as_array().unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["user"], "u2");
        assert_eq!(turns[0]["assistant"].as_str().unwrap().chars().count(), 300);
        assert_eq!(turns[1]["user"], "u3");
    }
}
