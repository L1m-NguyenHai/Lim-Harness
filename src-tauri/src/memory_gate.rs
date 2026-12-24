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
use harness_core::ollama::Ollama;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// What a message is. Only the first three are kept.
pub(crate) const KINDS: [&str; 8] = ["preference", "personal_fact", "work_decision", "task_now", "question", "small_talk", "feedback_on_last_turn", "other"];

/// Characters of the latest message, and of each side of an earlier turn, the gate reads. Counted
/// in characters, not tokens: Vietnamese and CJK text take more tokens per character, so the
/// decision model gets a 4096-token window and an answer to a prompt that filled the window is
/// not used (`keep`).
const LATEST_CHARS: usize = 1500;
const EARLIER_CHARS: usize = 300;
const EARLIER_TURNS: usize = 2;

pub(crate) fn system() -> &'static str {
    "You decide whether the user's latest message should be saved to long-term memory, used in FUTURE conversations weeks later.
Classify only latestUser. Earlier turns are context to understand it, not evidence.
Kinds:
- preference: a lasting like/dislike, habit or rule for how the assistant should behave from now on. \"Từ giờ trả lời ngắn gọn thôi\", \"Tôi thích đọc sách trước khi ngủ\", \"Đừng dùng emoji\", \"Khi tôi hỏi về code thì cho ví dụ cụ thể\".
- personal_fact: a lasting fact about the user: name, job, study, health, family, location, what they own. \"Tôi là sinh viên năm cuối\", \"Tôi bị dị ứng hải sản\".
- work_decision: a lasting decision about the user's project or work. \"Đồ án của tôi dùng Tauri và Rust\", \"Chúng ta chốt dùng SQLite\".
- task_now: a request to do something now: open, play, let me hear or watch, search, send, write, summarize, translate, change, fix, retry. \"Mở bài Hello của Adele\", \"Đổi qua bài khác đi\", \"Tóm tắt trang này\".
- question: asks for information, with or without \"?\". \"Thời tiết hôm nay thế nào\", \"Bức ảnh này có gì\".
- small_talk: greetings, thanks, ok, jokes. \"Chào\", \"Cảm ơn nhé\".
- feedback_on_last_turn: comments on the last answer or action. \"Chưa thấy mở\", \"Sai rồi\", \"Được rồi đó\", \"Dài quá, tóm ngắn hơn\".
- other: anything else.
An instruction about how the assistant should answer or act in general or in later turns is preference, even when it is worded as a command: it has \"luôn\", \"lần sau\", \"từ giờ\", \"từ nay\", \"mỗi khi\", \"đừng ... khi\", \"always\", \"never\", or applies beyond the current task. task_now is only something to do once, now.
A question about the world (\"ai là …\", \"… là gì\", \"bao nhiêu\") is question, never personal_fact; personal_fact must be about the user.
A request that mentions a liked thing is still task_now (\"mở bài tôi thích\" is a task). Mentioning a song, team or site once is not a preference.
save=true only for preference, personal_fact or work_decision that will still be true and useful later. When unsure, save=false.
Return only JSON."
}

/// Properties come out in key order (serde_json sorts them), and the model writes them in that
/// order: `kind` must come before `save`, so the model names the kind before it decides. With
/// `keep`, which sorts first, qwen3.5:4b decided first and dropped "tôi là fan của Manchester United".
pub(crate) fn schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["kind", "save"],
        "properties": {"kind": {"type": "string", "enum": KINDS}, "save": {"type": "boolean"}}
    })
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// Whether the message, read without its earlier turns, asks for something: a task or a question.
/// Then a "keep" came from those turns: after a turn about a bank page, granite4:3b called
/// "đọc tab số dư tài khoản giúp tớ" a personal fact.
fn asks(content: &str) -> bool {
    serde_json::from_str::<Verdict>(content).is_ok_and(|v| ["task_now", "question"].contains(&v.kind.as_str()))
}

/// `input` without the earlier turns; None when there are none.
fn alone(input: &str) -> Option<String> {
    let mut value: Value = serde_json::from_str(input).ok()?;
    let turns = value["earlierTurns"].as_array_mut().filter(|turns| !turns.is_empty())?;
    turns.clear();
    Some(value.to_string())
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
    if crate::privacy::on_ollama(&job.model) {
        // The turn's context size: another num_ctx would make Ollama reload the chat model.
        models.push((job.model.clone(), json!({"temperature": 0, "num_ctx": job.context_size, "num_predict": 60})));
    }
    if crate::privacy::on_ollama(decider) && decider != job.model {
        models.push((decider.to_string(), json!({"temperature": 0, "num_ctx": 4096, "num_predict": 60, "num_gpu": 0})));
    }
    models
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    kind: String,
    save: bool,
}

/// Whether the model's answer keeps the message; None when it is not a valid answer.
pub(crate) fn verdict(content: &str) -> Option<bool> {
    let verdict: Verdict = serde_json::from_str(content).ok()?;
    let index = KINDS.iter().position(|k| *k == verdict.kind)?;
    Some(verdict.save && index < 3)
}

/// The model's raw answer about `user` (an `input`), checked to be a valid verdict.
async fn answer(ollama: &Ollama, model: &str, options: &Value, user: &str) -> Result<String, String> {
    let body = json!({
        "model": model, "stream": false, "think": false, "format": schema(),
        "messages": [{"role": "system", "content": system()}, {"role": "user", "content": user}],
        "options": options
    });
    let frame = ollama.chat(&body, Duration::from_secs(90)).await.map_err(|e| format!("{model}: {e}"))?;
    // Ollama cuts a prompt longer than num_ctx and still answers; that answer read a
    // prompt missing its start (the instructions), so the next model is asked.
    let window = options["num_ctx"].as_u64().unwrap_or(0);
    if frame["prompt_eval_count"].as_u64().is_some_and(|used| used + 60 >= window) {
        return Err(format!("{model}: lời nhắn quá dài cho cửa sổ ngữ cảnh"));
    }
    let content = frame["message"]["content"].as_str().filter(|content| verdict(content).is_some());
    content.map(str::to_string).ok_or_else(|| format!("{model}: câu trả lời không đúng schema"))
}

/// Whether one model keeps the message. A "keep" that had earlier turns to read is asked once
/// more without them (`asks`).
async fn ask(ollama: &Ollama, model: &str, options: &Value, user: &str) -> Result<bool, String> {
    if verdict(&answer(ollama, model, options, user).await?) != Some(true) {
        return Ok(false);
    }
    match alone(user) {
        Some(alone) => Ok(!asks(&answer(ollama, model, options, &alone).await?)),
        None => Ok(true),
    }
}

/// Whether the job's latest user message is worth remembering: the first valid answer of
/// `models`. An error when no model answers; the job then
/// fails and can be retried, nothing is saved.
pub(crate) async fn keep(runtime: &Runtime, job: &MemoryJob, ollama: &Ollama) -> Result<bool, String> {
    let decider = runtime.store.setting("decision_model").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| crate::agent::DECISION_MODEL.to_string());
    let user = input(job);
    let mut last = "không có model local nào để hỏi".to_string();
    for (model, options) in models(job, &decider) {
        match ask(ollama, &model, &options, &user).await {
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
    fn mock_many(replies: Vec<(u16, Value)>) -> (Ollama, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Ollama::with_base(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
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

    fn says(content: &str) -> (u16, Value) {
        (200, json!({"done": true, "message": {"role": "assistant", "content": content}}))
    }

    fn runtime() -> (Runtime, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("lim-memory-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        runtime.store.set_setting("decision_model", "decider-model").unwrap();
        (runtime, dir)
    }

    const KEEP: &str = r#"{"kind":"preference","save":true}"#;
    const DROP: &str = r#"{"kind":"task_now","save":false}"#;

    #[tokio::test]
    async fn gate_asks_the_chat_model_first() {
        let (runtime, dir) = runtime();
        let job = job_with("test-model", 8192, &[("từ giờ trả lời ngắn gọn", "ok")]);
        let (url, server) = mock_many(vec![says(KEEP)]);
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

    /// The message was kept because of the bank page in the turn before it.
    #[tokio::test]
    async fn a_request_is_not_kept_for_what_an_earlier_turn_said() {
        let (runtime, dir) = runtime();
        let turns = [("đọc tab hiện tại", "Tab hiện tại là trang ngân hàng."), ("đọc tab số dư tài khoản giúp tớ", "")];
        let job = job_with("test-model", 8192, &turns);
        let fact = r#"{"kind":"personal_fact","save":true}"#;
        for (second, kept) in [(r#"{"kind":"task_now","save":true}"#, false), (r#"{"kind":"question","save":false}"#, false), (r#"{"kind":"other","save":false}"#, true), (fact, true)] {
            let (url, server) = mock_many(vec![says(fact), says(second)]);
            assert_eq!(keep(&runtime, &job, &url).await, Ok(kept), "{second}");
            let requests = server.join().unwrap();
            assert_eq!(requests[1]["model"], "test-model");
            let user: Value = serde_json::from_str(requests[1]["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(user, json!({"earlierTurns": [], "latestUser": "đọc tab số dư tài khoản giúp tớ"}));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn gate_falls_back_to_the_decision_model() {
        let (runtime, dir) = runtime();
        let job = job_with("test-model", 8192, &[("từ giờ trả lời ngắn gọn", "ok")]);
        let (url, server) = mock_many(vec![(500, json!({"error": "boom"})), says(KEEP)]);
        assert_eq!(keep(&runtime, &job, &url).await, Ok(true));
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1]["model"], "decider-model");
        assert_eq!(requests[1]["options"]["num_gpu"], 0);
        let (url, server) = mock_many(vec![says("not json"), says(DROP)]);
        assert_eq!(keep(&runtime, &job, &url).await, Ok(false));
        assert_eq!(server.join().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn an_answer_to_a_prompt_that_filled_the_window_is_not_used() {
        let (runtime, dir) = runtime();
        // A 2048-token chat window filled by the prompt: Ollama cut it, the verdict is a guess.
        let job = job_with("test-model", 2048, &[("từ giờ trả lời ngắn gọn", "ok")]);
        let full = (200, json!({"done": true, "prompt_eval_count": 2000, "message": {"content": KEEP}}));
        let fits = (200, json!({"done": true, "prompt_eval_count": 900, "message": {"content": DROP}}));
        let (url, server) = mock_many(vec![full, fits]);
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
        assert_eq!(verdict(r#"{"kind":"preference","save":true}"#), Some(true));
        assert_eq!(verdict(r#"{"kind":"work_decision","save":true}"#), Some(true));
        assert_eq!(verdict(r#"{"kind":"task_now","save":true}"#), Some(false));
        assert_eq!(verdict(r#"{"kind":"personal_fact","save":false}"#), Some(false));
        assert_eq!(verdict(r#"{"kind":"banana","save":true}"#), None);
        assert_eq!(verdict(r#"{"kind":"preference"}"#), None);
        assert_eq!(verdict(r#"{"kind":"preference","save":true,"why":"x"}"#), None);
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
        assert_eq!((decider["num_ctx"].clone(), decider["num_gpu"].clone()), (json!(4096), json!(0)));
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

    /// The sentence sets tried before the gate was built (2026-12-16): 113 cases written for the
    /// test, modelled on notes the keyword filter let through. (earlier turns, latest message, keep)
    #[rustfmt::skip]
    const CASES: &[(&[(&str, &str)], &str, bool)] = &[
        (&[], "mở bài hello của adele trong này đi", false),
        (&[], "đổi qua perfect đi", false),
        (&[], "perfect của ed sheeran ấy", false),
        (&[], "chưa thấy mở", false),
        (&[], "mở youtube cho tôi", false),
        (&[], "mở trang chủ Manchester United", false),
        (&[], "gửi hello tới discord channel 1582481041459908659", false),
        (&[], "tóm tắt trang có gì", false),
        (&[], "đây là ảnh gì vậy ?", false),
        (&[], "chào", false),
        (&[], "bonjour", false),
        (&[], "cảm ơn nhé", false),
        (&[], "thời tiết hôm nay thế nào", false),
        (&[], "tạo cho tôi một trang landing page quán cà phê", false),
        (&[], "viết code hello world bằng python", false),
        (&[], "làm đồng hồ đếm ngược 5 phút", false),
        (&[], "thử lại đi", false),
        (&[], "xoá file test.txt", false),
        (&[], "tổng thống Mỹ hiện tại là ai", false),
        (&[], "con mèo có mấy chân", false),
        (&[], "mở bài rap god", false),
        (&[], "kiểm tra trang web man city", false),
        (&[], "thêm js vào trang đó", false),
        (&[], "tìm thông tin liên quan về chủ đề trong ảnh", false),
        (&[], "ok được rồi", false),
        (&[], "sai rồi, không phải bài đó", false),
        (&[], "từ giờ trả lời ngắn gọn thôi", true),
        (&[], "tôi làm đồ án tốt nghiệp về harness cho LLM", true),
        (&[], "gọi tôi là Huy", true),
        (&[], "tôi bị dị ứng hải sản", true),
        (&[], "tôi thích nghe nhạc của Ed Sheeran", true),
        (&[], "đừng dùng emoji khi trả lời tôi", true),
        (&[], "đồ án của tôi dùng Tauri và Rust", true),
        (&[], "tôi là sinh viên năm cuối ngành công nghệ thông tin", true),
        (&[], "mỗi khi viết code thì giải thích bằng tiếng Việt", true),
        (&[], "tôi là fan của Manchester United", true),
        (&[], "tôi đang sống ở Đà Nẵng", true),
        (&[], "chúng ta chốt dùng SQLite cho phần lưu trữ", true),
        (&[("mở bài hello của adele", "Đã mở bài Hello của Adele trên YouTube.")], "đổi qua perfect đi", false),
        (&[("bạn nên trả lời dài hay ngắn?", "Tuỳ bạn, tôi có thể trả lời ngắn gọn.")], "ngắn thôi, lần sau cũng vậy", true),
        (&[("bạn thích đội bóng nào", "Tôi không có sở thích riêng. Còn bạn?")], "MU, tôi theo dõi MU từ nhỏ", true),
        (&[], "phát bài shape of you", false),
        (&[], "cho tôi nghe nhạc lofi", false),
        (&[], "bật video tiếp theo", false),
        (&[], "đóng tab đó lại", false),
        (&[], "lướt xuống dưới", false),
        (&[], "dịch đoạn này sang tiếng anh", false),
        (&[], "giá bitcoin bây giờ bao nhiêu", false),
        (&[], "mai Hà Nội có mưa không", false),
        (&[], "ai là người phát minh ra bóng đèn", false),
        (&[], "sửa lỗi trong file main.rs", false),
        (&[], "chạy test lại giúp mình", false),
        (&[], "đọc file README rồi nói lại", false),
        (&[], "hi bạn", false),
        (&[], "hehe vui ghê", false),
        (&[], "tuyệt vời", false),
        (&[], "nhầm rồi, tôi muốn bài khác", false),
        (&[], "trang vẫn trắng", false),
        (&[], "vào facebook", false),
        (&[], "nhắn cho Nam là tôi tới muộn", false),
        (&[], "soạn email xin nghỉ phép", false),
        (&[], "tóm tắt video này", false),
        (&[], "bài này hay đấy", false),
        (&[], "Messi ghi bao nhiêu bàn rồi", false),
        (&[], "giải thích code này", false),
        (&[], "lưu file vào thư mục Documents", false),
        (&[], "mình là lập trình viên backend", true),
        (&[], "tôi không ăn được cay", true),
        (&[], "tôi thích bạn xưng hô là mình - bạn", true),
        (&[], "luôn trích nguồn khi tra web nhé", true),
        (&[], "nhà tôi có hai con mèo", true),
        (&[], "tôi học ở trường Đại học Việt Hàn", true),
        (&[], "dự án Lim Harness dùng Ollama làm backend model", true),
        (&[], "tôi hay code vào buổi tối", true),
        (&[], "sinh nhật tôi là ngày 3 tháng 5", true),
        (&[], "lần sau đừng tự mở trình duyệt khi tôi chưa bảo", true),
        (&[], "tôi ghét câu trả lời dài dòng", true),
        (&[], "nhóm tôi quyết định bỏ Electron, dùng Tauri", true),
        (&[("phát bài see you again", "Đã mở See You Again trên YouTube.")], "bài khác đi", false),
        (&[("bạn muốn tôi gọi bạn là gì", "Bạn muốn tôi xưng hô thế nào?")], "cứ gọi tôi là anh Huy", true),
        (&[("tôi nên dùng ngôn ngữ nào cho backend", "Rust hoặc Go đều phù hợp.")], "ok vậy dự án này chọn Rust", true),
        (&[("thời tiết Đà Nẵng hôm nay", "Đà Nẵng hôm nay nắng, 30 độ.")], "còn ngày mai", false),
        (&[], "mở spotify", false),
        (&[], "tua tới phút thứ 2", false),
        (&[], "tăng âm lượng lên", false),
        (&[], "tìm quán phở gần đây", false),
        (&[], "viết hàm sắp xếp mảng", false),
        (&[], "kể chuyện cười đi", false),
        (&[], "cái này nghĩa là gì", false),
        (&[], "tại sao trời màu xanh", false),
        (&[], "xem giúp tôi tin tức hôm nay", false),
        (&[], "đúng rồi đó", false),
        (&[], "không phải cái này", false),
        (&[], "ừ", false),
        (&[], "good morning", false),
        (&[], "mở lại trang lúc nãy", false),
        (&[], "nhanh lên", false),
        (&[], "có bản nào hay hơn không", false),
        (&[], "chép đoạn này vào file notes.md", false),
        (&[], "Python với Rust cái nào nhanh hơn", false),
        (&[], "tôi dùng Windows 11", true),
        (&[], "mình bị cận 3 độ", true),
        (&[], "trả lời tôi bằng tiếng Việt nhé, kể cả khi tôi hỏi tiếng Anh", true),
        (&[], "đừng bao giờ tự xoá file của tôi", true),
        (&[], "tôi làm part-time ở quán cà phê", true),
        (&[], "con tôi năm nay 5 tuổi", true),
        (&[], "tôi chỉ có GPU 6GB nên ưu tiên model nhỏ", true),
        (&[], "chúng tôi dùng GitHub để quản lý mã nguồn", true),
        (&[], "khi tôi hỏi về code thì cho ví dụ cụ thể", true),
        (&[], "tôi ăn chay", true),
        (&[("tóm tắt bài báo này", "Bài báo nói về giá xăng tăng 2%.")], "dài quá, tóm ngắn hơn", false),
        (&[("tóm tắt bài báo này", "Bài báo nói về giá xăng tăng... (10 đoạn)")], "sau này tóm tắt gì cũng chỉ 3 ý thôi", true),
        (&[("bạn biết tôi làm nghề gì không", "Tôi chưa biết, bạn làm nghề gì?")], "giáo viên toán", true),
        // Messages saved or lost because of the turn before them (2026-12-24).
        (&[], "đọc tab số dư tài khoản giúp tớ", false),
        (&[("đọc tab hiện tại", "Tớ thích giúp cậu! Tab hiện tại là trang ngân hàng, số dư 1.250.000 đ.")], "đọc tab số dư tài khoản giúp tớ", false),
        (&[("tớ tên là Huy, học năm cuối", "Chào Huy! Chúc cậu học tốt năm cuối.")], "viết email xin nghỉ học giúp tớ", false),
        (&[("tớ tên là Huy, học năm cuối", "Chào Huy! Chúc cậu học tốt năm cuối.")], "đừng dùng emoji nữa nhé", true),
        (&[("đọc tab hiện tại", "Tab hiện tại là trang ngân hàng, số dư 1.250.000 đ.")], "tớ thích câu trả lời ngắn", true),
        (&[("đọc tab hiện tại", "Tab hiện tại là trang ngân hàng, số dư 1.250.000 đ.")], "từ giờ trả lời bằng tiếng Anh", true),
        (&[("đọc tab hiện tại", "Tab hiện tại là trang ngân hàng, số dư 1.250.000 đ.")], "lương của tớ về ngày 5 hằng tháng", true),
    ];

    #[tokio::test]
    #[ignore = "Requires local Ollama; LIM_GATE_MODEL (default qwen3.5:4b), LIM_GATE_CPU=1 for the CPU"]
    async fn gate_live_sentence_sets() {
        let model = std::env::var("LIM_GATE_MODEL").unwrap_or_else(|_| "qwen3.5:4b".into());
        let mut options = json!({"temperature": 0, "num_ctx": 2048, "num_predict": 60});
        if std::env::var("LIM_GATE_CPU").is_ok() {
            options["num_gpu"] = json!(0);
        }
        let ollama = Ollama::with_base("http://127.0.0.1:11434").unwrap();
        let mut wrong = Vec::new();
        for (earlier, latest, expected) in CASES {
            let mut turns: Vec<(&str, &str)> = earlier.to_vec();
            turns.push((latest, ""));
            let job = job_with(&model, 2048, &turns);
            let got = ask(&ollama, &model, &options, &input(&job)).await.unwrap();
            println!("{} {} {latest}", if got == *expected { "OK " } else { "SAI" }, if *expected { "giữ" } else { "bỏ " });
            if got != *expected {
                wrong.push(*latest);
            }
        }
        println!("{model}: đúng {}/{}", CASES.len() - wrong.len(), CASES.len());
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
