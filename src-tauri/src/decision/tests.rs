use super::*;

fn runtime() -> Runtime {
    network::isolate_for_tests();
    let dir = std::env::temp_dir().join(format!("lim-slot-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap()
}

fn model(url: &str, key: Option<&str>) -> DecisionModel {
    DecisionModel { plugin: "jev".into(), name: "Jev".into(), url: url.into(), model: "jev-latest".into(), gpu: false, key: key.map(Into::into) }
}

/// Answers one request; returns what was sent.
fn serve(status: &'static str, body: Value) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (mut data, mut chunk) = (Vec::new(), [0; 4096]);
        loop {
            let n = socket.read(&mut chunk).unwrap();
            data.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&data).to_string();
            let done = text.split_once("\r\n\r\n").is_some_and(|(head, rest)| {
                let length = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                rest.len() >= length
            });
            if done || n == 0 {
                let body = body.to_string();
                write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                return text;
            }
        }
    });
    (url, thread)
}

fn answers() -> Value {
    json!({"answers": {
        "action": {"type": "choice", "choice": "find_info", "probabilities": {"find_info": 0.8}, "confidence": 0.7},
        "kind": {"type": "choice", "choice": "news", "probabilities": {}},
        "current": {"type": "noul", "noul": 0.9}}})
}

#[test]
fn a_reply_is_read_and_a_wrong_one_is_refused() {
    let read = parse(&Json::parse(&answers().to_string()).unwrap()).unwrap();
    assert_eq!((read.action.as_str(), read.kind.as_str(), read.current, read.probability), ("find_info", "news", true, Some(0.8)));
    for (name, bad) in [("action", json!({"choice": "delete_all"})), ("kind", json!({})), ("current", json!({"noul": "yes"}))] {
        let mut reply = answers();
        reply["answers"][name] = bad;
        assert!(parse(&Json::parse(&reply.to_string()).unwrap()).is_none(), "{name}");
    }
}

#[test]
fn where_a_model_runs_is_read_from_its_address() {
    assert!(online(&model("https://api.typesafe.ai/v1/systemone", None)));
    assert!(online(&model("https://127.0.0.1.example.com/v1/systemone", None)));
    let mut ollama = model("http://127.0.0.1:11434/v1/systemone", None);
    assert!(!online(&ollama) && on_ollama(&ollama));
    ollama.model = "clef:cloud".into();
    assert!(online(&ollama), "Ollama passes this one on");
    let other = model("http://localhost:11435/v1/systemone", None);
    assert!(!online(&other) && !on_ollama(&other));
}

#[test]
fn a_derived_model_is_named_after_its_source_and_device() {
    let mut kev = model("http://127.0.0.1:11434/v1/systemone", None);
    kev.model = "kev:4b-q4_K_M".into();
    assert_eq!(derived(&kev, false), "openharness-kev-4b-q4-k-m-cpu");
    kev.gpu = true;
    assert!(derived(&kev, false).ends_with("-gpu") && derived(&kev, true).ends_with("-gpu-long") && derived(&kev, true).starts_with(harness_core::ollama::DERIVED));
}

#[test]
fn a_local_server_gets_the_message_and_the_key() {
    let (url, sent) = serve("200 OK", answers());
    let read = tauri::async_runtime::block_on(ask(&runtime(), &model(&url, Some("k-123")), "s", "giá vàng hôm nay")).unwrap();
    assert_eq!(read.action, "find_info");
    let sent = sent.join().unwrap();
    assert!(sent.to_lowercase().contains("authorization: bearer k-123") && sent.contains("giá vàng hôm nay") && sent.contains("jev-latest"), "{sent}");
}

#[test]
fn errors_say_what_to_do_and_show_no_key() {
    let run = |m: &DecisionModel| tauri::async_runtime::block_on(ask(&runtime(), m, "s", "chào")).unwrap_err();
    assert!(run(&model("http://127.0.0.1:9/v1/systemone", Some(""))).contains("cần API key"));
    assert!(run(&model("http://127.0.0.1:9/v1/systemone", None)).contains("Không kết nối được"));
    for (status, says) in [("401 Unauthorized", "từ chối API key"), ("302 Found", "HTTP 302"), ("500 Oops", "HTTP 500")] {
        let (url, sent) = serve(status, json!({"error": "k-123"}));
        let error = run(&model(&url, Some("k-123")));
        assert!(error.contains(says) && !error.contains("k-123"), "{error}");
        sent.join().unwrap();
    }
}

#[test]
fn the_cases_use_only_answers_the_app_knows() {
    let cases = decision_cases().unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 80);
    for case in cases {
        assert!(crate::agent::INTENT_ACTIONS.contains(&case["action"].as_str().unwrap()), "{case}");
        assert!(case["kind"].is_null() || crate::agent::INTENT_KINDS.contains(&case["kind"].as_str().unwrap()), "{case}");
    }
}

#[test]
fn an_online_model_gets_the_message_masked_and_never_a_key() {
    let (url, sent) = serve("200 OK", answers());
    let mut cloud = model(&url, None);
    cloud.model = "clef:cloud".into();
    let runtime = runtime();
    tauri::async_runtime::block_on(ask(&runtime, &cloud, "s", "gửi mail cho lan.pham@example.test giúp mình")).unwrap();
    let sent = sent.join().unwrap();
    assert!(!sent.contains("lan.pham") && sent.contains("[EMAIL_1]"), "{sent}");
    let error = tauri::async_runtime::block_on(ask(&runtime, &cloud, "s", "token là sk-ant-abcdefghijklmnopqrstuvwxyz")).unwrap_err();
    assert!(error.contains("khoá hoặc mật khẩu"), "{error}");
}

#[test]
fn a_request_of_ones_own_is_masked_everywhere_and_restored() {
    let (url, sent) = serve("200 OK", json!({"model": "clef", "answers": {"who": {"type": "choice", "choice": "[EMAIL_1]", "probabilities": {"[EMAIL_1]": 0.9, "x": 0.1}}}}));
    let mut cloud = model(&url, None);
    cloud.model = "clef:cloud".into();
    let runtime = runtime();
    let input = json!({"from": "lan.pham@example.test", "body": ["gọi 0912345678 nhé"], "phone": 84912345678u64, "n": 3});
    let questions = json!({"who": {"type": "choice", "instructions": "Có phải lan.pham@example.test?", "criteria": {"lan.pham@example.test": "đúng", "x": "không"}}});

    let preview = json(tauri::async_runtime::block_on(send(&runtime, &cloud, &request(&input, &questions), true)).unwrap());
    assert!(preview["reply"].is_null() && preview["sent"]["state"]["from"] == "[EMAIL_1]" && preview["sent"]["state"]["n"] == 3, "{preview}");

    let done = json(tauri::async_runtime::block_on(send(&runtime, &cloud, &request(&input, &questions), false)).unwrap());
    let sent = sent.join().unwrap();
    assert!(!sent.contains("lan.pham") && !sent.contains("912345678") && sent.contains("\"type\":\"choice\""), "{sent}");
    assert_eq!(done["answers"]["who"]["choice"], "lan.pham@example.test");
    assert_eq!(done["answers"]["who"]["probabilities"]["lan.pham@example.test"], 0.9);
    assert_eq!(done["reply"]["answers"]["who"]["choice"], "[EMAIL_1]", "the raw reply is shown as it came");

    let named = json!({"0912345678": {"type": "noul", "instructions": "?"}});
    let error = tauri::async_runtime::block_on(send(&runtime, &cloud, &request(&input, &named), true)).unwrap_err();
    assert!(error.contains("Tên câu hỏi"), "{error}");
}

#[test]
fn a_local_request_is_sent_as_written_and_a_refusal_is_explained() {
    let runtime = runtime();
    let ask = |url: &str, input: Value, questions: Value| tauri::async_runtime::block_on(send(&runtime, &model(url, None), &request(&input, &questions), false));
    let one = json!({"a": {"type": "score", "instructions": "?", "criteria": ["x"]}});
    let (url, sent) = serve("400 Bad Request", json!({"error": "score criteria must be an array of 2–10 levels"}));
    assert!(ask(&url, json!("0912345678"), one.clone()).unwrap_err().contains("2–10 levels"));
    assert!(sent.join().unwrap().contains("0912345678"));
    for (input, questions) in [(json!(" "), one), (json!("x"), json!({})), (json!("x"), json!({"a": 1}))] {
        assert!(ask("http://127.0.0.1:9/v1/systemone", input, questions).is_err());
    }
}

fn request(input: &Value, questions: &Value) -> String {
    json!({"state": input, "questions": questions}).to_string()
}

fn json(outcome: Outcome) -> Value {
    serde_json::to_value(outcome).unwrap()
}

#[test]
fn a_request_keeps_the_order_it_was_written_in() {
    let (url, sent) = serve("200 OK", json!({"model": "x", "answers": {}}));
    let written = r#"{"state":{"z":1.5,"a":[true,null,"ê"]},"questions":{"sau":{"type":"choice","instructions":"?","criteria":{"b":"2","a":"1"}},"dau":{"type":"noul","instructions":"?"}}}"#;
    assert_eq!(serde_json::to_string(&Json::parse(written).unwrap()).unwrap(), written);
    tauri::async_runtime::block_on(send(&runtime(), &model(&url, None), written, false)).unwrap();
    let sent = sent.join().unwrap();
    assert!(sent.contains(written.trim_start_matches('{')), "{sent}");
    assert!(tauri::async_runtime::block_on(send(&runtime(), &model(&url, None), "{", false)).unwrap_err().contains("JSON"));
}
