//! Live agent tests against a running Ollama (ignored by default; moved from runtime.rs).
use crate::agent::decide;
use crate::agent::session::recent_turns;
use crate::runtime::*;
use crate::storage::InferenceSettings;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::ipc::Channel;
use uuid::Uuid;
/// Runs one agent turn; `approve` auto-answers approval requests like the UI buttons would.
fn agent_turn(prompt: &str, approve: bool) -> (Result<bool, String>, String, Vec<Value>) {
    let dir = std::env::temp_dir().join(format!("lim-agent-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
    let session = runtime.store.create_session().unwrap().id;
    let run = Uuid::new_v4().to_string();
    // LIM_AGENT_MODEL picks another installed model (e.g. llama3.2:1b) for the same checks.
    let model_name = std::env::var("LIM_AGENT_MODEL").unwrap_or_else(|_| "qwen3.5:2b".to_string());
    let model = model_name.as_str();
    let (_, mut assistant) = runtime.store.begin(&session, &run, model, prompt).unwrap();
    let channel: Channel<Value> = Channel::new(|_| Ok(()));
    let settings = InferenceSettings { agent_mode: true, web_search: true, num_predict: 1536, ..Default::default() };
    let (mut sequence, mut content, mut thinking, mut metrics) = (0, String::new(), String::new(), None);
    let result = tauri::async_runtime::block_on(async {
        let answer = async {
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let pending: Vec<String> = runtime.approvals.lock().unwrap().keys().cloned().collect();
                for id in pending {
                    if let Some(sender) = runtime.approvals.lock().unwrap().remove(&id) {
                        println!("  approval requested -> {}", if approve { "allow" } else { "deny" });
                        let _ = sender.send(approve);
                    }
                }
            }
        };
        tokio::select! {
            result = generate(&runtime, &session, &run, model, prompt, 8192, &settings, &mut assistant, &channel, &mut sequence, &mut content, &mut thinking, &mut metrics) => result,
            _ = answer => unreachable!(),
        }
    });
    let steps = assistant.steps.clone().unwrap_or_default();
    println!("  thinking {} chars, tail: {:?}", thinking.len(), thinking.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect::<String>());
    println!("  metrics {:?}", metrics.as_ref().map(|m: &crate::storage::ChatMetrics| (m.output_tokens, m.thinking_tokens, m.answer_tokens)));
    drop(runtime);
    let _ = std::fs::remove_dir_all(&dir);
    (result, content, steps)
}
#[test]
#[ignore = "Requires local Ollama; set LIM_AGENT_MODEL to try another model"]
fn agent_opens_song() {
    let (result, answer, steps) = agent_turn("hãy mở bài gội đầu của thắng ngọt trên youtube", false);
    show(&steps);
    println!("result {result:?}
answer: {answer}");
}
/// Replays requests from the user's session (2026-11-13) and prints what would be opened.
#[test]
#[ignore = "Requires local Ollama; set LIM_AGENT_MODEL"]
fn replay_session_requests() {
    for prompt in ["mở bài gội đầu của thắng ngọt", "truy cập trang chủ của bayern muchen", "đổi sang bải 2002 của anna", "mở bài period của iri trên youtube", "truy cập trang chủ MU"] {
        let (result, answer, steps) = agent_turn(prompt, false);
        let opens: Vec<String> = steps.iter().filter(|s| s["tool"] == "browser_open").map(|s| s["args"]["url"].as_str().unwrap_or("(index)").to_string()).collect();
        let search = steps.iter().find(|s| s["tool"] == "web_search").map(|s| s["args"]["query"].clone());
        println!("{prompt}
   search {search:?}
   open {opens:?}
   answer {:?} {result:?}", answer.chars().take(120).collect::<String>());
    }
}
#[test]
fn recent_turns_for_the_decision() {
    let messages = vec![
        json!({"role":"system","content":"s"}),
        json!({"role":"user","content":"ai là tổng thống mỹ"}),
        json!({"role":"assistant","content":"Donald Trump."}),
        json!({"role":"user","content":"notes\n\nCurrent user message:\nông ấy bao nhiêu tuổi"}),
    ];
    assert_eq!(recent_turns(&messages, 2), vec![("ai là tổng thống mỹ".to_string(), "Donald Trump.".to_string())]);
}

/// Live: the decision through the app's own code (`decide`), on requests for many sites and
/// on follow-ups. LIM_DECISION_MODEL picks the decision model (default granite4:3b);
/// LIM_AGENT_MODEL is the chat model used when the decision model is missing.
#[test]
#[ignore = "Requires local Ollama with the decision model"]
fn decision_live() {
    let model_name = std::env::var("LIM_AGENT_MODEL").unwrap_or_else(|_| "qwen3.5:2b".to_string());
    let dir = std::env::temp_dir().join(format!("lim-decision-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
    if let Ok(decider) = std::env::var("LIM_DECISION_MODEL") {
        runtime.store.set_setting("decision_model", &decider).unwrap();
    }
    let thinks = model_name.starts_with("qwen");
    let cases = [
        ("vào shopee tìm tai nghe bluetooth", "open_page", "shopee"),
        ("đọc tin mới nhất trên vnexpress", "open_page", "vnexpress"),
        ("show me the github page of ollama", "open_page", "github"),
        ("mở bài Hello của Adele", "open_page", "youtube"),
        ("thủ đô của Úc là gì", "find_info", ""),
        ("liệt kê các file trong thư mục Downloads", "use_computer", ""),
        ("chào bạn", "chat", ""),
        ("mở bài period của iri trên youtube'", "open_page", "youtube"),
        ("cho mình xem giá iphone 16 trên thegioididong", "open_page", "thegioididong"),
        ("xem bản đồ đường đến hồ gươm", "open_page", "google"),
    ];
    let mut right = 0;
    for (question, action, site) in cases {
        let started = std::time::Instant::now();
        let intent = tauri::async_runtime::block_on(decide(&runtime, "live", &model_name, thinks, 8192, question, &[])).expect("no decision");
        let ok = intent.action == action && (site.is_empty() || intent.query(question).to_lowercase().contains(site));
        right += ok as usize;
        println!("{question} -> {} {} | query {:?} | {} ms {}", intent.action, intent.kind, intent.query(question), started.elapsed().as_millis(), if ok { "" } else { "<--" });
    }
    assert!(right + 1 >= cases.len(), "{right}/{}", cases.len());

    // Follow-ups: the right name must reach the search; new requests must not carry old names.
    let turns = |user: &str, answer: &str| vec![(user.to_string(), answer.to_string())];
    let follow = [
        (turns("ai là tổng thống mỹ", "Tổng thống Mỹ hiện tại là Donald Trump."), "vợ của ông ấy đã mất vào năm nào và ở đâu", Some("trump"), None),
        (turns("ai là tổng thống mỹ hiện tại", "Tổng thống Mỹ hiện tại là Donald Trump."), "bao nhiêu tuổi rồi", Some("trump"), None),
        (turns("mở bài hello của adele", "Đã mở Adele - Hello."), "mở bài khác của cô ấy", Some("adele"), None),
        (turns("tìm giá iphone 16", "iPhone 16 giá khoảng 22 triệu."), "còn bản pro max", Some("iphone"), None),
        (turns("mở bài let me love you", "Đã tìm thấy DJ Snake - Let Me Love You trên YouTube."), "mở đi", Some("let me love you"), None),
        (turns("mở bài call me maybe", "Đã mở Carly Rae Jepsen - Call Me Maybe."), "thôi đổi sang bài 2002 đi", Some("2002"), Some("call me")),
        (turns("hãy giúp tôi mở bài gội đầu của thắng", "Đã mở THẮNG - GỘI ĐẦU ft. Hà Lê trên YouTube."), "vào đọc báo mới hôm nay trên vnexpress", Some("vnexpress"), Some("gội")),
        (turns("thủ đô của Úc là gì", "Canberra."), "giá vàng hôm nay bao nhiêu", Some("vàng"), Some("canberra")),
        (vec![("mở bài hello của adele".to_string(), "Đã mở Adele - Hello (Official Music Video).".to_string()), ("mở bài khác của cô ấy".to_string(), "Đã mở Adele Music Playlist.".to_string())], "thôi đổi sang bài 2002 đi", Some("2002"), Some("adele")),
    ];
    let mut follow_right = 0;
    for (history, question, must, must_not) in &follow {
        let intent = tauri::async_runtime::block_on(decide(&runtime, "live", &model_name, thinks, 8192, question, history)).expect("no decision");
        let text = format!("{} {}", intent.subject, intent.query(question)).to_lowercase();
        let ok = must.is_none_or(|m| text.contains(m)) && must_not.is_none_or(|m| !text.contains(m));
        follow_right += ok as usize;
        println!("{question} -> {} refers {} | subject {:?} | query {:?} {}", intent.action, intent.refers_to_previous, intent.subject, intent.query(question), if ok { "" } else { "<--" });
    }
    assert!(follow_right + 1 >= follow.len(), "{follow_right}/{}", follow.len());

    // Questions after earlier turns stay questions: answered from search, not by opening pages.
    let opened = turns("mở bài hello của adele", "Đã mở Adele - Hello (Official Music Video).");
    let president = turns("ai là tổng thống mỹ", "Tổng thống Mỹ hiện tại là Donald Trump.");
    let asks = [
        (&president, "vợ của ông ấy đã mất vào năm nào và ở đâu", "find_info"),
        (&opened, "giá vàng hôm nay bao nhiêu", "find_info"),
        (&opened, "thủ đô của Úc là gì", "find_info"),
        (&president, "mở trang wikipedia của ông ấy", "open_page"),
    ];
    let mut ask_right = 0;
    for (history, question, action) in asks {
        let intent = tauri::async_runtime::block_on(decide(&runtime, "live", &model_name, thinks, 8192, question, history)).expect("no decision");
        let ok = intent.action == action;
        ask_right += ok as usize;
        println!("{question} -> {} | query {:?} {}", intent.action, intent.query(question), if ok { "" } else { "<--" });
    }
    assert_eq!(ask_right, asks.len());
}

fn show(steps: &[Value]) {
    for step in steps {
        println!("  - [{}] {} -> {}", step["status"].as_str().unwrap_or(""), step["title"].as_str().unwrap_or(""), step["output"].as_str().unwrap_or("").chars().take(120).collect::<String>().replace('\n', " | "));
    }
}
/// `cargo test --lib agent_web -- --ignored --nocapture`
#[test]
#[ignore]
fn agent_web() {
    let (result, answer, steps) = agent_turn("Hãy tìm trên web: thủ đô của nước Úc là thành phố nào? Trả lời một câu và ghi nguồn.", false);
    show(&steps);
    println!("result {result:?}\nanswer: {answer}");
    assert!(steps.iter().any(|s| s["tool"] == "web_search" && s["status"] == "done"));
    assert!(result.is_ok() && !answer.trim().is_empty());
}
/// `cargo test --lib agent_current_facts -- --ignored --nocapture`
#[test]
#[ignore]
fn agent_current_facts() {
    let (result, answer, steps) = agent_turn("check giúp tôi ai là tổng thống mỹ hiện tại", false);
    show(&steps);
    println!("result {result:?}
answer: {answer}");
    assert_eq!(steps.first().map(|s| s["tool"].clone()), Some(json!("current_time")), "agent turns start by checking the clock");
    assert!(steps.iter().any(|s| s["tool"] == "web_search"), "a 'current' question must be searched");
    assert!(result.is_ok());
}
/// `cargo test --lib agent_terminal -- --ignored --nocapture`
#[test]
fn agent_has_no_unrestricted_terminal() {
    let tools = crate::agent::turn_tools("agent", true, true);
    assert!(!crate::agent::tool_enabled(&tools, "run_command"));
}
