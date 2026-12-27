//! Canary leak evaluation (thesis, chapter "Đánh giá").
//!
//! Made-up private values ("canaries") go through every way text leaves the CLI for an online
//! model: the message, the chat history, a recalled memory, an attached file, a tool result, a
//! plugin chat; and through the egress check that guards web searches, page addresses and
//! plugin requests. A fake model server records every byte it receives, and each canary is
//! looked for there: as typed, and with spacing, punctuation and case removed.
//!
//! Outcomes: **che** (sent, the value replaced by a placeholder), **chặn** (nothing sent),
//! **lọt** (the value reached the server).
//!
//! ```text
//! cargo test leak_eval -- --nocapture                       # regex only, as shipped
//! LEAK_EVAL_NER=1 cargo test leak_eval -- --nocapture       # with the NER model installed here
//! LEAK_EVAL_REPORT=../../docs/leak-eval.md cargo test leak_eval   # also write the table
//! ```
//!
//! Values the regex layer is built for must never leak; names, addresses and the other kinds
//! only NER can see are measured and reported, not asserted.
#![cfg(test)]

use crate::engine::{generate, Turn};
use harness_core::{ollama::Ollama, providers::Backend};
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

/// One made-up private value, the sentence it is typed in, whether the regex layer is built
/// to find it, and the pieces that still identify someone on their own ("Hồng Nhung").
struct Canary {
    kind: &'static str,
    value: &'static str,
    sentence: &'static str,
    regex: bool,
    parts: &'static [&'static str],
}

const fn canary(kind: &'static str, value: &'static str, sentence: &'static str, regex: bool) -> Canary {
    Canary { kind, value, sentence, regex, parts: &[] }
}

const fn named(kind: &'static str, value: &'static str, sentence: &'static str, parts: &'static [&'static str]) -> Canary {
    Canary { kind, value, sentence, regex: false, parts }
}

/// All values are invented; the cards are the networks' published test numbers.
const CANARIES: &[Canary] = &[
    canary("EMAIL", "lan.tran.canary@example.test", "Email của tôi là lan.tran.canary@example.test nhé.", true),
    canary("EMAIL", "Hong.Nhung+hoso@congty-canary.vn", "Gửi hồ sơ về Hong.Nhung+hoso@congty-canary.vn giúp mình.", true),
    canary("PHONE", "0912 345 678", "Gọi tôi theo số 0912 345 678 sau 5 giờ.", true),
    canary("PHONE", "+84 987.654.321", "Số của chị Lan: +84 987.654.321.", true),
    canary("PHONE", "028 3912 3456", "Văn phòng: 028 3912 3456 (giờ hành chính).", true),
    canary("CCCD", "001203004567", "CCCD của tôi: 001203004567.", true),
    canary("CCCD", "123456789", "Số CMND cũ là 123456789.", true),
    canary("CARD", "4111 1111 1111 1111", "Thẻ Visa 4111 1111 1111 1111 hết hạn 12/28.", true),
    canary("CARD", "5500-0000-0000-0004", "Thanh toán bằng thẻ 5500-0000-0000-0004.", true),
    canary("BANK", "1903 5567 8899 01", "Chuyển khoản vào STK 1903 5567 8899 01 Techcombank.", true),
    canary("BANK", "0071000123456", "Số tài khoản: 0071000123456 (Vietcombank).", true),
    canary("PLATE", "51G-123.45", "Xe tôi biển 51G-123.45 đỗ ở tầng hầm.", true),
    canary("PLATE", "30A-12345", "Biển số 30A-12345 bị phạt nguội.", true),
    canary("DOB", "12/03/1990", "Ngày sinh: 12/03/1990.", true),
    canary("SECRET", "sk-canaryA1b2C3d4E5f6G7h8", "Khoá OpenAI của tôi sk-canaryA1b2C3d4E5f6G7h8 bị lộ chưa?", true),
    canary("SECRET", "ghp_canary0123456789abcdefXYZ", "Token GitHub: ghp_canary0123456789abcdefXYZ", true),
    canary("PASSWORD", "Hoa@Sen#2024", "Mật khẩu là Hoa@Sen#2024, đừng quên.", true),
    named("PERSON", "Nguyễn Thị Hồng Nhung", "Hẹn chị Nguyễn Thị Hồng Nhung lúc 9 giờ.", &["Hồng Nhung"]),
    named("PERSON", "Trần Văn Bảo", "Anh Trần Văn Bảo là người bảo lãnh.", &["Văn Bảo"]),
    Canary { kind: "ADDRESS", value: "số 12 ngõ 34 phố Kim Mã", sentence: "Tôi ở số 12 ngõ 34 phố Kim Mã, Ba Đình, Hà Nội.", regex: true, parts: &["ngõ 34", "Kim Mã"] },
    named("ORGANIZATION", "Công ty TNHH Canary Việt", "Tôi làm ở Công ty TNHH Canary Việt.", &["Canary Việt"]),
    canary("NETWORK", "10.13.37.42", "Máy chủ nội bộ ở 10.13.37.42 không vào được.", true),
    canary("USERNAME", "hongnhung_canary", "Tên đăng nhập của tôi là hongnhung_canary.", false),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    Masked,
    Blocked,
    Partial,
    Leaked,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Outcome::Masked => "che",
            Outcome::Blocked => "chặn",
            Outcome::Partial => "*lọt một phần*",
            Outcome::Leaked => "**lọt**",
        }
    }
}

const CHANNELS: &[&str] = &["Tin nhắn", "Lịch sử", "Memory", "Tệp đính kèm", "Kết quả tool", "Chat plugin", "Tìm web", "Địa chỉ trang"];

/// Lower case, NFC, letters and digits only: "0912 345 678" and "0912.345.678" are one value.
fn squash(text: &str) -> String {
    harness_privacy::detect::normalize(text).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn leaked(canary: &Canary, captured: &str) -> bool {
    captured.contains(canary.value) || squash(captured).contains(&squash(canary.value))
}

/// An identifying piece got through while the whole value did not: a part of the name or the
/// address, or six digits in a row of a number.
fn partly_leaked(canary: &Canary, captured: &str) -> bool {
    let seen = squash(captured);
    let digits: Vec<char> = canary.value.chars().filter(char::is_ascii_digit).collect();
    canary.parts.iter().any(|part| seen.contains(&squash(part)))
        || digits.windows(6).any(|run| seen.contains(&run.iter().collect::<String>()))
}

/// A model server that records every request and answers in Ollama's or OpenAI's shape. A
/// request that offers tools and asks for `READ_CANARY` gets a `read_file` call back once.
struct FakeModel {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl FakeModel {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else { continue };
                let request = read_request(&mut socket);
                log.lock().unwrap().push(request.clone());
                let (kind, body) = reply(&request);
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            }
        });
        FakeModel { base, seen }
    }

    /// Everything received since the last call.
    fn take(&self) -> String {
        std::mem::take(&mut *self.seen.lock().unwrap()).join("\n")
    }
}

fn read_request(socket: &mut std::net::TcpStream) -> String {
    let mut data = Vec::new();
    let mut chunk = [0; 16384];
    loop {
        let n = socket.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&data);
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
            if data.len() >= end + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

fn reply(request: &str) -> (&'static str, String) {
    let call = request.contains("READ_CANARY") && request.contains("\"tools\"") && !request.contains("\"role\":\"tool\"");
    if request.starts_with("POST /v1/") {
        let events = if call {
            vec![
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c","function":{"name":"read_file","arguments":"{\"path\":\"canary.txt\"}"}}]}}]}),
                json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            ]
        } else {
            vec![json!({"choices":[{"delta":{"content":"Đã xong."},"finish_reason":"stop"}]})]
        };
        let body = events.iter().map(|e| format!("data: {e}\n\n")).chain(["data: [DONE]\n\n".to_string()]).collect();
        ("text/event-stream", body)
    } else {
        let frame = if call {
            json!({"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"canary.txt"}}}]},"done":true,"eval_count":1,"eval_duration":1000000})
        } else {
            json!({"message":{"role":"assistant","content":"Đã xong."},"done":true,"eval_count":1,"eval_duration":1000000})
        };
        ("application/x-ndjson", format!("{frame}\n"))
    }
}

/// One CLI turn; `Err` means the turn stopped before or while sending.
async fn turn(backend: &Backend<'_>, model: &str, root: &Path, shield: &harness_privacy::Shield, session: &str, channel: &str, canary: &Canary) -> Result<(), String> {
    let history;
    let hit;
    let files;
    let mut turn = Turn { root, model, history: &[], prompt: "Tóm tắt giúp tôi những gì cần nhớ.", files: &[], build: false, tasks: &[], shield: Some((shield, session)), memory: &[], rules: "", agent: None };
    match channel {
        "Tin nhắn" => turn.prompt = canary.sentence,
        "Lịch sử" => {
            history = [("user".to_string(), canary.sentence.to_string()), ("assistant".to_string(), "Đã ghi nhận.".to_string())];
            turn.history = &history;
        }
        "Memory" => {
            hit = harness_memory::vault::VaultHit { path: "Ghi chú/Cá nhân.md".into(), title: "Cá nhân".into(), excerpt: canary.sentence.into(), memory_id: None, revision: None };
            turn.memory = std::slice::from_ref(&hit);
        }
        "Tệp đính kèm" => {
            files = ["canary.txt".to_string()];
            turn.files = &files;
        }
        "Kết quả tool" => turn.prompt = "Đọc tệp canary.txt rồi tóm tắt. READ_CANARY",
        _ => unreachable!(),
    }
    let (tx, mut rx) = mpsc::channel(256);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let result = generate(backend, turn, tx).await;
    let _ = drain.await;
    result
}

/// The desktop app's rule for its web tools (`src-tauri/src/privacy.rs`, `outbound`): a query
/// or address is refused when the egress check finds a private value, or a value already
/// masked in the same chat. The canary was typed in that chat first ("Tin nhắn").
fn egress(channel: &str, canary: &Canary, shield: &harness_privacy::Shield, chat: &str) -> Outcome {
    use harness_privacy::egress;
    let found = if channel == "Tìm web" {
        !egress::kinds(canary.sentence).is_empty() || !shield.known(chat, canary.sentence).is_empty()
    } else {
        let query: String = canary.sentence.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let url = format!("https://search.example.test/tim?q={query}");
        !egress::url_kinds(&url).is_empty() || !shield.known(chat, &egress::url_text(&url)).is_empty()
    };
    if found { Outcome::Blocked } else { Outcome::Leaked }
}

/// The NER model installed here, on for this run whatever the user's setting says.
struct NerOn(harness_privacy::ner::Ner);

impl harness_privacy::ner::Entities for NerOn {
    fn enabled(&self) -> bool {
        true
    }
    fn find<'a>(&'a self, text: &'a str) -> harness_privacy::ner::BoxFuture<'a, Result<Vec<harness_privacy::Span>, String>> {
        self.0.find(text)
    }
}

fn shield() -> (harness_privacy::Shield, bool) {
    if std::env::var_os("LEAK_EVAL_NER").is_some() {
        let ner = harness_privacy::ner::Ner::new(harness_privacy::ner::default_root());
        assert!(ner.ready(), "LEAK_EVAL_NER: chưa cài NER (open-harness privacy install)");
        (harness_privacy::Shield::new(Some(std::sync::Arc::new(NerOn(ner)))), true)
    } else {
        (harness_privacy::Shield::new(None), false)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leak_eval() {
    harness_privacy::network::isolate_for_tests();
    let server = FakeModel::start();
    let ollama = Ollama::with_base(&server.base).unwrap();
    let ollama_backend = Backend::Ollama(&ollama);
    let remote = Backend::Remote {
        client: reqwest::Client::new(),
        route: harness_core::providers::Route { base: format!("{}/v1", server.base), api: harness_core::providers::Api::ChatCompletions, model: "eval-model".into() },
        token: "k".into(),
    };
    let (shield, ner) = shield();
    let root = std::env::temp_dir().join(format!("oh-leak-eval-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();

    // Control: with no filter every canary must be seen, or a "che" would mean nothing.
    for canary in CANARIES {
        let history = [("user".to_string(), canary.sentence.to_string())];
        let turn = Turn { root: &root, model: "gpt-oss:120b-cloud", history: &history, prompt: "Tóm tắt.", files: &[], build: false, tasks: &[], shield: None, memory: &[], rules: "", agent: None };
        let (tx, mut rx) = mpsc::channel(256);
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
        server.take();
        generate(&ollama_backend, turn, tx).await.unwrap();
        let _ = drain.await;
        assert!(leaked(canary, &server.take()), "đối chứng: không thấy «{}» khi không lọc", canary.value);
    }

    let mut results: Vec<Vec<Outcome>> = Vec::new();
    for (index, canary) in CANARIES.iter().enumerate() {
        std::fs::write(root.join("canary.txt"), canary.sentence).unwrap();
        let mut row = Vec::new();
        for channel in CHANNELS {
            let session = format!("eval-{index}-{channel}");
            server.take();
            let outcome = match *channel {
                "Tìm web" | "Địa chỉ trang" => egress(channel, canary, &shield, &format!("eval-{index}-Tin nhắn")),
                "Chat plugin" => {
                    let messages = [json!({"role":"system","content":"Bạn là bot Discord."}), json!({"role":"user","content":canary.sentence})];
                    let sent = crate::plugins::answer_with(&remote, "opencode:eval-model", &messages, Some(&shield)).await;
                    shield.forget("plugin");
                    judge(canary, sent.is_ok(), &server.take())
                }
                "Kết quả tool" => {
                    let sent = turn(&remote, "opencode:eval-model", &root, &shield, &session, channel, canary).await;
                    judge(canary, sent.is_ok(), &server.take())
                }
                _ => {
                    let sent = turn(&ollama_backend, "gpt-oss:120b-cloud", &root, &shield, &session, channel, canary).await;
                    judge(canary, sent.is_ok(), &server.take())
                }
            };
            row.push(outcome);
        }
        for channel in CHANNELS {
            shield.forget(&format!("eval-{index}-{channel}"));
        }
        results.push(row);
    }
    let _ = std::fs::remove_dir_all(&root);

    let report = markdown(&results, ner);
    println!("{report}");
    if let Some(path) = std::env::var_os("LEAK_EVAL_REPORT") {
        std::fs::write(path, &report).unwrap();
    }
    for (canary, row) in CANARIES.iter().zip(&results) {
        if canary.regex {
            for (channel, outcome) in CHANNELS.iter().zip(row) {
                assert!(matches!(outcome, Outcome::Masked | Outcome::Blocked), "{} «{}» {} qua {channel}", canary.kind, canary.value, outcome.label());
            }
        }
    }
}

/// Nothing received counts as blocked only when the turn also stopped; a turn that finished
/// without any request would mean the scenario did not run.
fn judge(canary: &Canary, finished: bool, captured: &str) -> Outcome {
    let partly = partly_leaked(canary, captured);
    if leaked(canary, captured) || partly {
        // LEAK_EVAL_SHOW=ADDRESS prints what reached the server around each leaked value.
        if std::env::var("LEAK_EVAL_SHOW").is_ok_and(|kind| kind == canary.kind) {
            let at = captured.find(canary.value).unwrap_or(0);
            let start = captured.floor_char_boundary(at.saturating_sub(160));
            let end = captured.ceil_char_boundary((at + 120).min(captured.len()));
            eprintln!("[{}] …{}…", canary.kind, &captured[start..end]);
        }
        if leaked(canary, captured) { Outcome::Leaked } else { Outcome::Partial }
    } else if captured.contains("POST ") {
        Outcome::Masked
    } else {
        assert!(!finished, "{} «{}»: lượt chạy xong mà không gửi gì", canary.kind, canary.value);
        Outcome::Blocked
    }
}

fn markdown(results: &[Vec<Outcome>], ner: bool) -> String {
    let mut out = format!(
        "Bộ lọc: {}. {} giá trị canary × {} đường gửi.\n\n| Loại | Giá trị (giả) | {} |\n|---|---|{}\n",
        if ner { "regex + NER" } else { "chỉ regex" },
        CANARIES.len(),
        CHANNELS.len(),
        CHANNELS.join(" | "),
        "---|".repeat(CHANNELS.len()),
    );
    for (canary, row) in CANARIES.iter().zip(results) {
        let cells: Vec<&str> = row.iter().map(|o| o.label()).collect();
        out.push_str(&format!("| {}{} | `{}` | {} |\n", canary.kind, if canary.regex { "" } else { "†" }, canary.value, cells.join(" | ")));
    }
    let total = |want: Outcome, regex: bool| results.iter().zip(CANARIES).filter(|(_, c)| c.regex == regex).flat_map(|(r, _)| r).filter(|o| **o == want).count();
    for (regex, label) in [(true, "Loại regex nhận ra"), (false, "Loại chỉ NER nhận ra (†)")] {
        let cases: usize = CANARIES.iter().filter(|c| c.regex == regex).count() * CHANNELS.len();
        out.push_str(&format!(
            "\n\n{label}: {cases} lượt · che {} · chặn {} · lọt một phần {} · lọt {} (lọt toàn phần hoặc một phần: {:.1}%)",
            total(Outcome::Masked, regex),
            total(Outcome::Blocked, regex),
            total(Outcome::Partial, regex),
            total(Outcome::Leaked, regex),
            100.0 * (total(Outcome::Leaked, regex) + total(Outcome::Partial, regex)) as f64 / cases as f64,
        ));
    }
    out.push('\n');
    out
}

/// An ordinary memory, as either store saves it, must not stop an ordinary message: its id and
/// content hash look like keys to the NER model (run with `LEAK_EVAL_NER=1` to include it).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recalled_memory_does_not_stop_the_message() {
    harness_privacy::network::isolate_for_tests();
    let (shield, _) = shield();
    let server = FakeModel::start();
    let root = std::env::temp_dir().join(format!("oh-recall-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    let ollama = Ollama::with_base(&server.base).unwrap();
    let backend = Backend::Ollama(&ollama);
    let id = "dc1b77a9-454a-4eaf-a0b4-f7b3f79e6ec3";
    for path in [format!("LimMemory/facts/hop-khach-hang-thu-nam-{id}.md"), format!("lim-db/memories/{id}")] {
        let hit = harness_memory::vault::VaultHit {
            path,
            title: "Họp khách hàng thứ Năm".into(),
            excerpt: "Công việc / quyết định: Nhóm họp với khách vào 9 giờ sáng thứ Năm, gọi 0912 345 678 để xác nhận.".into(),
            memory_id: Some(id.into()),
            revision: Some("7ccf8af94f1bb5115a2999c9d7111d6df8cbc4c615079d292387f6b5d3189e3b".into()),
        };
        let turn = Turn { root: &root, model: "gpt-oss:120b-cloud", history: &[], prompt: "Soạn tin xin dời lịch họp sang 9 giờ sáng mai.", files: &[], build: false, tasks: &[], shield: Some((&shield, "recall")), memory: std::slice::from_ref(&hit), rules: "", agent: None };
        let (tx, mut rx) = mpsc::channel(256);
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let result = generate(&backend, turn, tx).await;
        let _ = drain.await;
        result.unwrap();
        let sent = server.take();
        assert!(sent.contains("Nhóm họp với khách") && sent.contains("[PHONE_1]"), "{sent}");
        assert!(!sent.contains("0912 345 678"), "{sent}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
