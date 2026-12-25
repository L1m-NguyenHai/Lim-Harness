//! A server that answers like vLLM v0.35.0 (its source: `entrypoints/openai/chat_completion`,
//! `renderers/online_renderer.py`, `renderers/params.py`, `multimodal/processing/context.py`),
//! under the phone chats, `/v1` and `check`.
mod common;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use common::*;
use serde_json::{json, Value};
use std::{
    process::Output,
    sync::{Arc, Mutex},
};

const KEY: &str = "vllm-secret-key";
const MODEL: &str = "Qwen/Qwen3.5-4B";

#[derive(Clone, Copy)]
struct Setup {
    /// `--enable-auto-tool-choice --tool-call-parser …`
    tools: bool,
    vision: bool,
    /// The field of the reasoning parser; None: no `--reasoning-parser`.
    reasoning: Option<&'static str>,
    window: u64,
    healthy: bool,
    chats: bool,
}

const FULL: Setup = Setup { tools: true, vision: true, reasoning: Some("reasoning"), window: 16384, healthy: true, chats: true };

struct Vllm {
    setup: Setup,
    asked: Mutex<Vec<Value>>,
}

fn refused(status: u16, kind: &str, message: &str, param: Value) -> Response {
    let body = json!({"error": {"message": message, "type": kind, "param": param, "code": status}});
    (StatusCode::from_u16(status).unwrap(), [("content-type", "application/json")], body.to_string()).into_response()
}

fn unauthorized(headers: &HeaderMap) -> Option<Response> {
    let right = headers.get("authorization").is_some_and(|v| v == &format!("Bearer {KEY}"));
    (!right).then(|| (StatusCode::UNAUTHORIZED, [("content-type", "application/json")], r#"{"error":"Unauthorized"}"#).into_response())
}

async fn models(State(vllm): State<Arc<Vllm>>, headers: HeaderMap) -> Response {
    if let Some(no) = unauthorized(&headers) {
        return no;
    }
    let card = |id: &str, parent: Value, window: Value| json!({"id": id, "object": "model", "created": 1766000000, "owned_by": "vllm", "root": id, "parent": parent, "max_model_len": window,
        "permission": [{"id": "modelperm-1", "object": "model_permission"}]});
    json!({"object": "list", "data": [card(MODEL, Value::Null, json!(vllm.setup.window)), card("company-style", json!(MODEL), Value::Null)]}).to_string().into_response()
}

async fn chat(State(vllm): State<Arc<Vllm>>, headers: HeaderMap, body: String) -> Response {
    if let Some(no) = unauthorized(&headers) {
        return no;
    }
    let request: Value = serde_json::from_str(&body).unwrap();
    vllm.asked.lock().unwrap().push(request.clone());
    let setup = vllm.setup;
    if !setup.chats {
        return refused(400, "BadRequestError", "As of transformers v4.44, default chat template is no longer allowed, so you must provide a chat template if the tokenizer does not define one.", Value::Null);
    }
    if request["tools"].is_array() && !setup.tools {
        return refused(400, "BadRequestError", "\"auto\" tool choice requires --enable-auto-tool-choice and --tool-call-parser to be set", Value::Null);
    }
    let (mut prompt, mut words) = (10, String::new());
    for message in request["messages"].as_array().unwrap() {
        match &message["content"] {
            Value::String(text) => words = text.clone(),
            Value::Array(parts) => for part in parts {
                if part["type"] == "image_url" {
                    if !setup.vision {
                        return refused(400, "BadRequestError", &format!("{MODEL} is not a multimodal model"), Value::Null);
                    }
                    assert!(part["image_url"]["url"].as_str().unwrap().starts_with("data:image/"));
                    prompt += 66;
                } else {
                    words = part["text"].as_str().unwrap().into();
                }
            },
            _ => {}
        }
        prompt += words.len() as u64 / 4;
    }
    if words == "too long" {
        let message = format!("This model's maximum context length is {} tokens. However, your prompt contains at least {} input tokens, which exceeds this limit even without any output tokens. Please reduce the length of the input prompt.", setup.window, setup.window + 1);
        return refused(400, "BadRequestError", &message, json!("input_tokens"));
    }
    let usage = json!({"prompt_tokens": prompt, "total_tokens": prompt + 7, "completion_tokens": 7, "prompt_tokens_details": null, "completion_tokens_details": {"reasoning_tokens": 3}});
    if request["stream"] != true {
        let message = json!({"role": "assistant", "content": "OK", "refusal": null, "audio": null, "function_call": null, "reasoning": null});
        let body = json!({"id": "chatcmpl-1", "object": "chat.completion", "created": 1, "model": request["model"], "choices": [{"index": 0, "message": message, "logprobs": null, "finish_reason": "length", "stop_reason": null}], "usage": usage});
        return ([("content-type", "application/json")], body.to_string()).into_response();
    }
    let chunk = |choices: Value| json!({"id": "chatcmpl-1", "object": "chat.completion.chunk", "created": 1, "model": request["model"], "choices": choices});
    let delta = |delta: Value, end: Value| chunk(json!([{"index": 0, "delta": delta, "logprobs": null, "finish_reason": end}]));
    let mut chunks = vec![delta(json!({"role": "assistant", "content": ""}), Value::Null)];
    match setup.reasoning {
        Some(field) => chunks.push(delta(json!({field: "SECRET-REASONING"}), Value::Null)),
        None => chunks.extend([delta(json!({"content": "<think>\nSECRET-"}), Value::Null), delta(json!({"content": "REASONING\n</think>\n\n"}), Value::Null)]),
    }
    chunks.push(delta(json!({"content": "O"}), Value::Null));
    chunks.push(delta(json!({"content": "K"}), json!("stop")));
    if request["stream_options"]["include_usage"] == true {
        let mut last = chunk(json!([]));
        last["usage"] = usage;
        chunks.push(last);
    }
    let text: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    ([("content-type", "text/event-stream; charset=utf-8")], text + "data: [DONE]\n\n").into_response()
}

async fn vllm(setup: Setup) -> (String, Arc<Vllm>) {
    let vllm = Arc::new(Vllm { setup, asked: Default::default() });
    // As in vLLM, the key guards /v1 only.
    let router = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/version", get(|| async { r#"{"version":"0.35.0"}"# }))
        .route("/health", get(|State(v): State<Arc<Vllm>>| async move { if v.setup.healthy { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE } }))
        .with_state(vllm.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (address, vllm)
}

async fn server(setup: Setup) -> (Server, Arc<Vllm>) {
    let (address, vllm) = vllm(setup).await;
    let server = Server::with(|c| (c.upstream, c.upstream_key) = (address, Some(KEY.into()))).await;
    (server, vllm)
}

async fn send(person: &Person, chat: &str, message: Value) -> Vec<(usize, Value)> {
    let (status, sent) = person.call("POST", &format!("/api/chats/{chat}/messages"), message).await;
    assert_eq!(status, 202, "{sent}");
    person.events(sent["run"].as_str().unwrap(), 0).await.all().await
}

const PNG: &str = "iVBORw0KGgpyZXN0";

#[tokio::test(flavor = "multi_thread")]
async fn phones_send_pictures_to_a_model_that_sees() {
    let (server, vllm) = server(FULL).await;
    let lan = server.person("Lan").await;
    let list = lan.get("/api/models").await;
    assert_eq!(list["models"], json!([{"id": MODEL, "name": MODEL, "vision": true}, {"id": "company-style", "name": "company-style", "vision": true}]));
    let asked = vllm.asked.lock().unwrap().len();
    lan.get("/api/models").await;
    assert_eq!(vllm.asked.lock().unwrap().len(), asked, "asked once per model");
    assert!(vllm.asked.lock().unwrap().iter().all(|r| r["max_tokens"] == 1));

    let chat = lan.chat().await;
    let events = send(&lan, &chat, json!({"text": "what is this", "model": MODEL, "images": [{"type": "image/png", "data": PNG}]})).await;
    assert_eq!(text(&events), "OK");
    let sent = vllm.asked.lock().unwrap().last().unwrap().clone();
    assert_eq!(sent["messages"][1]["content"], json!([{"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG}")}}, {"type": "text", "text": "what is this"}]));
    // The usage chunk after the finish reason reaches the activity log.
    let log = harness_server::cli::activity(&server.data, 1).unwrap();
    assert!(log.contains("/7\tdone") && !log.contains("-/"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_model_is_not_offered_pictures() {
    let (server, _) = server(Setup { vision: false, ..FULL }).await;
    let lan = server.person("Lan").await;
    assert_eq!(lan.get("/api/models").await["models"][0]["vision"], false);
    let chat = lan.chat().await;
    let (status, _) = lan.call("POST", &format!("/api/chats/{chat}/messages"), json!({"text": "x", "model": MODEL, "images": [{"type": "image/png", "data": PNG}]})).await;
    assert_eq!(status, 400);
    assert_eq!(text(&send(&lan, &chat, json!({"text": "x", "model": MODEL})).await), "OK");
}

#[tokio::test(flavor = "multi_thread")]
async fn reasoning_is_kept_apart_under_every_name() {
    for reasoning in [Some("reasoning"), Some("reasoning_content"), None] {
        let (server, _) = server(Setup { reasoning, ..FULL }).await;
        let lan = server.person("Lan").await;
        let chat = lan.chat().await;
        let events = send(&lan, &chat, json!({"text": "hi", "model": MODEL})).await;
        assert!(kinds(&events).contains(&"thinking".to_string()), "{reasoning:?}");
        assert!(!format!("{events:?}").contains("SECRET"), "{events:?}");
        assert_eq!(text(&events), "OK");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_vllm_was_started_with_is_kept_to() {
    let (server, vllm) = server(Setup { window: 4096, ..FULL }).await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    for model in [MODEL, "company-style"] {
        send(&lan, &chat, json!({"text": "hi", "model": model})).await;
        let sent = vllm.asked.lock().unwrap().last().unwrap().clone();
        assert!(sent["max_tokens"].as_u64().unwrap() < 4096, "{model}: {}", sent["max_tokens"]);
    }
    // What the estimate let through but vLLM refuses is explained.
    let events = send(&lan, &chat, json!({"text": "too long", "model": MODEL})).await;
    assert_eq!(events.last().unwrap().1["error"]["code"], "too_large", "{events:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_are_offered_only_where_vllm_takes_them() {
    for tools in [true, false] {
        let (server, vllm) = server(Setup { tools, ..FULL }).await;
        let lan = server.person("Lan").await;
        let chat = lan.chat().await;
        let events = send(&lan, &chat, json!({"text": "gold price today", "model": MODEL, "web": true})).await;
        assert_eq!(text(&events), "OK");
        assert_eq!(vllm.asked.lock().unwrap().last().unwrap()["tools"].is_array(), tools);
        assert_eq!(kinds(&events).contains(&"step".to_string()), !tools, "without tools the question is searched once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn v1_does_not_let_clients_name_addresses_to_fetch() {
    let (server, vllm) = server(FULL).await;
    let (_, key) = server.person("Lan").await.key().await;
    let post = |url: &str| {
        let body = json!({"model": MODEL, "messages": [{"role": "user", "content": [{"type": "text", "text": "see http://a.example"}, {"type": "image_url", "image_url": {"url": url}}]}]});
        client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(body.to_string()).send()
    };
    for url in ["http://169.254.169.254/latest/meta-data", "https://a.example/x.png", "file:///etc/passwd"] {
        let response = post(url).await.unwrap();
        assert_eq!(response.status(), 400, "{url}");
        let error: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        assert!(error["error"]["type"] == "invalid_request_error" && error["error"]["message"].as_str().unwrap().contains("data:"), "{error}");
    }
    assert!(vllm.asked.lock().unwrap().is_empty(), "nothing reached vLLM");
    assert_eq!(post(&format!("data:image/png;base64,{PNG}")).await.unwrap().status(), 200);
}

/// The real program, as an administrator runs it.
async fn check(upstream: &str, key: &str, more: &[&str]) -> (bool, String) {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_open-harness-server"));
    command.args(["check", "--data", "unused", "--upstream", upstream]).args(more).env("OPEN_HARNESS_UPSTREAM_KEY", key);
    let Output { status, stdout, stderr } = tokio::task::spawn_blocking(move || command.output().unwrap()).await.unwrap();
    let text = String::from_utf8(stdout).unwrap() + &String::from_utf8(stderr).unwrap();
    assert!(!text.contains(key), "the key is never printed: {text}");
    (status.success(), text)
}

#[tokio::test(flavor = "multi_thread")]
async fn check_says_what_works_and_what_to_change() {
    let (address, _) = vllm(FULL).await;
    let (works, text) = check(&address, KEY, &[]).await;
    assert!(works, "{text}");
    for part in ["vLLM 0.35.0", "Model Qwen/Qwen3.5-4B: cửa sổ 16384 token, công cụ: có, ảnh: có", "Model company-style: cửa sổ 16384", "\"OK\"", "giây", "Chat dùng được."] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains('→') && !text.contains("SECRET"), "nothing to fix: {text}");

    let (address, _) = vllm(Setup { tools: false, vision: false, reasoning: None, window: 4096, ..FULL }).await;
    let (works, text) = check(&address, KEY, &["--model", "company-style"]).await;
    assert!(works, "{text}");
    for part in ["công cụ: không, ảnh: không", "--enable-auto-tool-choice --tool-call-parser", "--reasoning-parser", "--max-model-len", "--language-model-only", "Trả lời thử (company-style): \"OK\""] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn check_fails_when_chat_does_not_work() {
    let (address, _) = vllm(FULL).await;
    let (dead, _) = vllm(Setup { healthy: false, ..FULL }).await;
    let (template, _) = vllm(Setup { chats: false, ..FULL }).await;
    for (upstream, key, more, part) in [
        (address.as_str(), "wrong-key", &[][..], "OPEN_HARNESS_UPSTREAM_KEY"),
        (&address, KEY, &["--model", "missing"][..], "company-style"),
        (&dead, KEY, &[][..], "/health"),
        (&template, KEY, &[][..], "--chat-template"),
        ("http://127.0.0.1:9", KEY, &[][..], "Không kết nối được"),
    ] {
        let (works, text) = check(upstream, key, more).await;
        assert!(!works && text.contains(part) && text.contains("LỖI") && text.contains('→'), "{part}: {text}");
    }
    // Ollama says by itself what its models can do; only the test answer is asked for.
    let ollama = Server::start().await;
    let (works, text) = check(&ollama.upstream(), KEY, &[]).await;
    assert!(works && text.contains("Ollama 0.30.0") && text.contains("Model eyes:latest: cửa sổ theo --context, công cụ: không, ảnh: có"), "{text}");
    assert_eq!(ollama.fake.questions(), ["Reply with exactly: OK"]);
}
