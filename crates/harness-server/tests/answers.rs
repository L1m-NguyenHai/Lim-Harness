//! Answers, their events, the queue, `/v1` and the files.
mod common;
use common::*;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_is_streamed_and_kept() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let models = lan.get("/api/models").await;
    assert_eq!(models["models"].as_array().unwrap().iter().map(|m| (m["id"].as_str().unwrap(), m["vision"] == true)).collect::<Vec<_>>(), [("chat:latest", false), ("eyes:latest", true)], "no embedding or hosted models");
    assert_eq!(models["default"], "chat:latest");
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "Xin chào").await;
    let events = lan.events(&run, 0).await.all().await;
    assert_eq!(kinds(&events), ["started", "delta", "delta", "done"]);
    assert_eq!(events.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [0, 1, 2, 3]);
    let message = &events[3].1["message"];
    assert_eq!((message["text"].as_str(), message["status"].as_str(), message["model"].as_str(), message["role"].as_str()), (Some("Hello there."), Some("done"), Some("chat:latest"), Some("assistant")));
    // Read again after the end, whole or in part.
    assert_eq!(lan.events(&run, 0).await.all().await, events);
    assert_eq!(lan.events(&run, 2).await.all().await, events[2..]);
    let again = lan.request("GET", &format!("/api/runs/{run}/events")).header("Last-Event-ID", "2").send().await.unwrap().text().await.unwrap();
    assert!(again.starts_with("id: 3\n"), "{again}");

    let kept = lan.get(&format!("/api/chats/{chat}")).await;
    assert_eq!((kept["title"].as_str(), &kept["run"], &kept["messages"][1]), (Some("Xin chào"), &Value::Null, message));
    // The next question carries the chat, the window and the language rule.
    let run = lan.ask(&chat, "again").await;
    lan.events(&run, 0).await.until("done").await;
    let sent = server.fake.last();
    assert_eq!(sent["messages"].as_array().unwrap().iter().skip(1).map(|m| m["content"].as_str().unwrap()).collect::<Vec<_>>(), ["Xin chào", "Hello there.", "again"]);
    assert!(sent["messages"][0]["content"].as_str().unwrap().contains("language of the person's last message"));
    assert_eq!(sent["options"]["num_ctx"], 8192);
    assert!(sent.get("tools").is_none(), "no web unless asked");

    assert_eq!(lan.call("PATCH", &format!("/api/chats/{chat}"), json!({"title": " A  title "})).await.0, 204);
    let list = lan.get("/api/chats").await;
    assert_eq!((list["chats"][0]["title"].as_str(), list["chats"][0]["running"].as_bool()), (Some("A title"), Some(false)));
    assert_eq!(lan.call("DELETE", &format!("/api/chats/{chat}"), Value::Null).await.0, 204);
    assert_eq!(lan.call("GET", &format!("/api/runs/{run}/events"), Value::Null).await.0, 404, "its events go with the chat");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_leaves_can_come_back_and_stop() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "slow").await;
    let mut events = lan.events(&run, 0).await;
    events.until("delta").await;
    let (last, _) = events.until("delta").await;
    drop(events);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(server.fake.open.load(Ordering::SeqCst), 1, "the answer goes on alone");
    let open = lan.get(&format!("/api/chats/{chat}")).await;
    assert_eq!((open["run"].as_str(), open["messages"][1]["status"].as_str(), open["messages"][1]["text"].as_str()), (Some(run.as_str()), Some("running"), Some("")));
    let (status, busy) = lan.call("POST", &format!("/api/chats/{chat}/messages"), json!({"text": "more", "model": "chat"})).await;
    assert_eq!((status, busy["error"]["code"].as_str()), (409, Some("busy")));

    let mut events = lan.events(&run, last + 1).await;
    let (next, event) = events.next().await.unwrap();
    assert_eq!((next, event["text"].as_str()), (last + 1, Some("w2 ")));
    assert_eq!(lan.call("POST", &format!("/api/runs/{run}/stop"), Value::Null).await.0, 204);
    let done = events.until("done").await.1;
    let text = done["message"]["text"].as_str().unwrap();
    assert!(done["message"]["status"] == "stopped" && text.starts_with("w0 w1 w2"), "{done}");
    eventually("the model server is let go", || server.fake.open.load(Ordering::SeqCst) == 0).await;
    assert_eq!(lan.get(&format!("/api/chats/{chat}")).await["messages"][1]["text"], text);
    let run = lan.ask(&chat, "next").await;
    lan.events(&run, 0).await.until("done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_signed_out_hears_no_more() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let login = post_json(&server.base, "/api/login", json!({"name": "Lan", "password": PASSWORD})).send().await.unwrap();
    let lost = Person::from(&server.base, &login);
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "slow").await;
    let (mut here, mut there) = (lan.events(&run, 0).await, lost.events(&run, 0).await);
    there.until("delta").await;
    lost.call("POST", "/api/logout", Value::Null).await;
    let heard = there.all().await;
    assert!(!kinds(&heard).contains(&"done".to_string()) && heard.len() < 300, "{}", heard.len());
    here.until("done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_fails_what_was_running() {
    let mut server = Server::start().await;
    let mut lan = server.person("Lan").await;
    let chat = lan.chat().await;
    for gently in [false, true] {
        let run = lan.ask(&chat, "slow").await;
        let mut events = lan.events(&run, 0).await;
        while events.until("delta").await.0 < 80 {}
        drop(events);
        server.restart(gently).await;
        lan.base = server.base.clone();
        let kept = lan.get(&format!("/api/chats/{chat}")).await;
        let message = kept["messages"].as_array().unwrap().last().unwrap().clone();
        assert_eq!((message["status"].as_str(), &kept["run"]), (Some("failed"), &Value::Null), "{message}");
        assert!(message["error"]["message"].as_str().unwrap().contains("restarted"));
        assert!(message["text"].as_str().unwrap().starts_with("w0 w1"), "what was written is kept: {message}");
        assert_eq!(lan.call("GET", &format!("/api/runs/{run}/events"), Value::Null).await.0, 404);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn people_take_turns_in_the_queue() {
    let server = Server::start().await;
    let (lan, minh) = (server.person("Lan").await, server.person("Minh").await);
    let first = lan.chat().await;
    let running = lan.ask(&first, "slow first").await;
    lan.events(&running, 0).await.until("delta").await;
    let mut waiting = Vec::new();
    for n in 1..=4 {
        let chat = lan.chat().await;
        waiting.push((chat.clone(), lan.ask(&chat, &format!("lan{n}")).await));
    }
    let extra = lan.chat().await;
    let (status, full) = lan.call("POST", &format!("/api/chats/{extra}/messages"), json!({"text": "lan5", "model": "chat"})).await;
    assert_eq!((status, full["error"]["code"].as_str()), (429, Some("too_many")));
    assert_eq!(lan.get(&format!("/api/chats/{extra}")).await["messages"], json!([]), "a refused message is not kept");
    let mut lan1 = lan.events(&waiting[0].1, 0).await;
    assert_eq!(lan1.next().await.unwrap().1, json!({"type": "queued", "position": 1}));
    let chat = minh.chat().await;
    let minhs = minh.ask(&chat, "minh1").await;
    assert_eq!(minh.events(&minhs, 0).await.next().await.unwrap().1["position"], 1);
    assert_eq!(lan1.next().await.unwrap().1, json!({"type": "queued", "position": 2}), "told when it changes");
    // One is given up while it waits.
    assert_eq!(lan.call("POST", &format!("/api/runs/{}/stop", waiting[1].1), Value::Null).await.0, 204);
    assert_eq!(kinds(&lan.events(&waiting[1].1, 0).await.all().await).last().unwrap(), "done");
    lan.call("POST", &format!("/api/runs/{running}/stop"), Value::Null).await;
    lan.events(&waiting[3].1, 0).await.until("done").await;
    assert_eq!(server.fake.questions(), ["slow first", "minh1", "lan1", "lan3", "lan4"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_model_server_does_not_hold_the_queue() {
    let server = Server::with(|c| (c.idle, c.v1_idle) = (Duration::from_millis(600), Duration::from_millis(600))).await;
    let lan = server.person("Lan").await;
    let (a, b) = (lan.chat().await, lan.chat().await);
    let stuck = lan.ask(&a, "stuck").await;
    let next = lan.ask(&b, "hello").await;
    let failed = lan.events(&stuck, 0).await.until("failed").await.1;
    assert_eq!(failed["error"]["code"], "upstream");
    let kept = lan.get(&format!("/api/chats/{a}")).await["messages"][1].clone();
    assert_eq!((kept["status"].as_str(), kept["text"].as_str(), kept["error"]["code"].as_str()), (Some("failed"), Some("begun"), Some("upstream")));
    lan.events(&next, 0).await.until("done").await;

    let (_, key) = lan.key().await;
    let request = |text: &str| client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(json!({"model": "chat", "stream": true, "messages": [{"role": "user", "content": text}]}).to_string()).send();
    assert!(request("stuck").await.unwrap().text().await.is_err(), "half an answer does not look whole");
    assert!(request("hello").await.unwrap().text().await.unwrap().ends_with("[DONE]\n\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn v1_passes_requests_and_answers_on_unchanged() {
    let server = Server::start().await;
    let (_, key) = server.person("Lan").await.key().await;
    let send = |body: String| client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(body).send();
    let body = r#"{ "tools":[{"type":"function","function":{"name":"f","parameters":{"z":1,"a":2}}}],  "stream":true,"model":"chat", "messages":[{"role":"user","content":"xin chào"}]}"#;
    let response = send(body.into()).await.unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let answer = response.text().await.unwrap();
    assert!(answer.contains("tool_calls") && answer.contains(": odd  spacing kept\n\n") && answer.ends_with("data: [DONE]\n\n"), "{answer}");
    assert_eq!(server.fake.raw.lock().unwrap()[0], body.as_bytes());
    let whole: Value = serde_json::from_str(&send(r#"{"model":"chat:latest","messages":[{"role":"user","content":"hi"}]}"#.into()).await.unwrap().text().await.unwrap()).unwrap();
    assert_eq!(whole["choices"][0]["message"]["content"], "whole");

    // Hosted models are neither listed nor reached, whatever the field is called.
    let models = client().get(format!("{}/v1/models", server.base)).bearer_auth(&key).send().await.unwrap().text().await.unwrap();
    assert!(models.contains("chat:latest") && !models.contains("cloud") && !models.contains("alias"), "{models}");
    for bad in [r#"{"model":"big-cloud","messages":[]}"#, r#"{"model":"alias","messages":[]}"#, r#"{"model":"chat","Model":"big-cloud","messages":[]}"#, "{}", "no"] {
        let response = send(bad.into()).await.unwrap();
        assert_eq!(response.status(), 400, "{bad}");
        let error: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        assert_eq!(error["error"]["type"], "invalid_request_error");
    }
    assert_eq!(server.fake.asked.lock().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_v1_connection_gives_its_turn_back() {
    let server = Server::start().await;
    let (_, key) = server.person("Lan").await.key().await;
    let send = |text: &str, stream: bool| client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(json!({"model": "chat", "stream": stream, "messages": [{"role": "user", "content": text}]}).to_string()).send();
    let mut running = send("slow", true).await.unwrap().bytes_stream();
    running.next().await.unwrap().unwrap();
    // One that waits is dropped too.
    let waiting = tokio::spawn(send("never", false));
    tokio::time::sleep(Duration::from_millis(300)).await;
    waiting.abort();
    let next = tokio::spawn(send("next", false));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!next.is_finished(), "one at a time");
    drop(running);
    let answer = tokio::time::timeout(Duration::from_secs(5), next).await.unwrap().unwrap().unwrap();
    assert_eq!(answer.status(), 200);
    assert_eq!(server.fake.questions(), ["slow", "next"]);
    assert_eq!(server.fake.open.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn reasoning_is_announced_but_not_shown() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "think").await;
    let events = lan.events(&run, 0).await.all().await;
    assert_eq!(kinds(&events), ["started", "thinking", "delta", "done"]);
    assert!(!format!("{events:?}").contains("SECRET"), "{events:?}");
    assert_eq!(text(&events), "The answer.");
    assert_eq!(server.fake.last()["think"], false, "a shared queue: no thinking unless asked for");

    let server = Server::with(|config| config.think = true).await;
    let lan = server.person("Lan").await;
    let run = lan.ask(&lan.chat().await, "think").await;
    lan.events(&run, 0).await.all().await;
    assert!(server.fake.last().get("think").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_web_is_used_within_limits() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let (_, sent) = lan.call("POST", &format!("/api/chats/{chat}/messages"), json!({"text": "tool please", "model": "chat", "web": true})).await;
    let events = lan.events(sent["run"].as_str().unwrap(), 0).await.all().await;
    let steps: Vec<_> = events.iter().filter(|(_, e)| e["type"] == "step").map(|(_, e)| (e["kind"].as_str().unwrap(), e["text"].as_str().unwrap())).collect();
    // The phone number and the made-up address never left; the known address is tried, but it
    // is this machine and so not opened.
    assert_eq!(steps, [("search", "gold price today"), ("read", "http://127.0.0.1:1/known")]);
    let last = server.fake.last();
    let results: Vec<_> = last["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
    assert_eq!(results.len(), 4, "four rounds, then an answer without tools");
    assert!(results[0].contains("private details") && results[1].contains("Gold price") && results[2].starts_with("Not opened") && results[3].contains("could not be read"), "{results:?}");
    assert!(last.get("tools").is_none());
    let done = &events.last().unwrap().1["message"];
    assert_eq!(done["sources"], json!([{"title": "Gold price today", "url": "http://127.0.0.1:1/known"}]), "no script addresses");

    // A model without tools gets the results of one search.
    let (_, sent) = lan.call("POST", &format!("/api/chats/{chat}/messages"), json!({"text": "gold price today", "model": "eyes", "web": true})).await;
    let events = lan.events(sent["run"].as_str().unwrap(), 0).await.all().await;
    assert_eq!(kinds(&events), ["started", "step", "sources", "delta", "delta", "done"]);
    assert!(server.fake.last()["messages"][0]["content"].as_str().unwrap().contains("Gold price today"));
}

#[tokio::test(flavor = "multi_thread")]
async fn images_go_to_models_that_see() {
    use base64::Engine;
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let png = encode(b"\x89PNG\r\n\x1a\nrest");
    let send = |model: &'static str, kind: &'static str, data: String, count: usize| {
        let (lan, path) = (lan.clone(), format!("/api/chats/{chat}/messages"));
        async move { lan.call("POST", &path, json!({"text": "what is this", "model": model, "images": vec![json!({"type": kind, "data": data}); count]})).await }
    };
    for (model, kind, data, count, status) in [
        ("chat", "image/png", png.clone(), 1, 400),
        ("eyes", "image/svg+xml", encode(b"<svg/>"), 1, 400),
        ("eyes", "image/jpeg", png.clone(), 1, 400),
        ("eyes", "image/png", "!".into(), 1, 400),
        ("eyes", "image/png", png.clone(), 5, 413),
        ("eyes", "image/png", encode(&[b"\x89PNG\r\n\x1a\n".to_vec(), vec![0; 5 * 1024 * 1024]].concat()), 1, 413),
    ] {
        assert_eq!(send(model, kind, data, count).await.0, status, "{model} {kind} {count}");
    }
    assert_eq!(lan.get(&format!("/api/chats/{chat}")).await["messages"], json!([]));
    let (_, sent) = send("eyes", "image/png", png.clone(), 2).await;
    lan.events(sent["run"].as_str().unwrap(), 0).await.until("done").await;
    assert_eq!(server.fake.last()["messages"][1]["images"], json!([png, png]));
    assert_eq!(lan.get(&format!("/api/chats/{chat}")).await["messages"][0]["images"], 2);
    // A model that cannot see goes on in the same chat without them.
    let run = lan.ask(&chat, "and now").await;
    lan.events(&run, 0).await.until("done").await;
    let first = server.fake.last()["messages"][1].clone();
    assert!(first.get("images").is_none() && first["content"].as_str().unwrap().contains("2 image(s) not shown"), "{first}");
}

#[tokio::test(flavor = "multi_thread")]
async fn bodies_are_limited() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let path = format!("/api/chats/{chat}/messages");
    let (status, answer) = lan.call("POST", &path, json!({"text": "x".repeat(33 * 1024), "model": "chat"})).await;
    assert_eq!((status, answer["error"]["code"].as_str()), (413, Some("too_large")));
    let (status, answer) = lan.call("POST", &path, json!({"text": "x".repeat(30 * 1024), "model": "chat"})).await;
    assert_eq!((status, answer["error"]["message"].as_str()), (413, Some("This message is too long for the model.")));
    assert_eq!(lan.call("POST", &path, json!({"text": "  "})).await.0, 400);
    assert_eq!(lan.call("POST", &path, json!({"text": "hi", "model": "embed"})).await.0, 400);
    // The server may close before all of it is sent; it must not take it.
    let huge = lan.request("POST", "/api/keys").body(json!({"label": "x".repeat(200 * 1024)}).to_string()).send().await;
    assert!(huge.is_err() || huge.unwrap().status() == 413);
    let huge = lan.request("POST", &path).body("x".repeat(29 * 1024 * 1024)).send().await;
    assert!(huge.is_err() || huge.unwrap().status() == 413);
    assert!(server.fake.questions().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_ends_answers_and_takes_the_password() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let (one, two) = (lan.chat().await, lan.chat().await);
    lan.ask(&one, "slow").await;
    eventually("it runs", || server.fake.open.load(Ordering::SeqCst) == 1).await;
    assert_eq!(lan.call("DELETE", &format!("/api/chats/{one}"), Value::Null).await.0, 204);
    eventually("it ended", || server.fake.open.load(Ordering::SeqCst) == 0).await;
    lan.ask(&two, "slow").await;
    eventually("it runs", || server.fake.open.load(Ordering::SeqCst) == 1).await;
    assert_eq!(lan.call("DELETE", "/api/me/data", json!({"password": "wrong password"})).await.0, 401);
    assert_eq!(lan.call("DELETE", "/api/me/data", json!({"password": PASSWORD})).await.0, 204);
    eventually("it ended", || server.fake.open.load(Ordering::SeqCst) == 0).await;
    assert_eq!(lan.get("/api/chats").await["chats"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_served_and_nothing_else() {
    let server = Server::with(|c| {
        for (name, text) in [("index.html", "<!doctype html>app"), ("sw.js", "self"), ("manifest.webmanifest", "{}"), ("assets/a-1.js", "js"), ("assets/a-1.js.map", "map"), (".env", "secret"), ("icon.svg", "<svg/>")] {
            let file = c.web.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        std::fs::write(c.data.join("outside.txt"), "outside").unwrap();
    }).await;
    let get = |path: &str| client().get(format!("{}{path}", server.base)).send();
    for (path, kind, cache) in [
        ("/", "text/html; charset=utf-8", "no-cache"), ("/chat/123", "text/html; charset=utf-8", "no-cache"), ("/sw.js", "text/javascript; charset=utf-8", "no-cache"),
        ("/manifest.webmanifest", "application/manifest+json; charset=utf-8", "no-cache"), ("/assets/a-1.js", "text/javascript; charset=utf-8", "public, max-age=31536000, immutable"), ("/icon.svg", "image/svg+xml", "no-cache"),
    ] {
        let response = get(path).await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        let header = |name: &str| response.headers()[name].to_str().unwrap().to_string();
        assert_eq!((header("content-type").as_str(), header("cache-control").as_str()), (kind, cache), "{path}");
        assert!(header("content-security-policy").contains("script-src 'self';") && header("content-security-policy").contains("frame-ancestors 'none'"));
        assert_eq!((header("x-content-type-options").as_str(), header("referrer-policy").as_str(), header("x-frame-options").as_str()), ("nosniff", "no-referrer", "DENY"));
    }
    let tag = get("/sw.js").await.unwrap().headers()["etag"].clone();
    assert_eq!(client().get(format!("{}/sw.js", server.base)).header("If-None-Match", tag).send().await.unwrap().status(), 304);
    for path in ["/missing.js", "/.env", "/assets/a-1.js.map"] {
        assert_eq!(get(path).await.unwrap().status(), 404, "{path}");
    }
    // As written, not tidied by a URL library.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for path in ["/../outside.txt", "/..%2foutside.txt", "/%2e%2e/outside.txt", "/..\\outside.txt", "/assets/../../outside.txt", "//outside.txt", "/C:/Windows/win.ini"] {
        let mut socket = tokio::net::TcpStream::connect(server.base.trim_start_matches("http://")).await.unwrap();
        socket.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        assert!(!answer.contains("outside") && !answer.contains("[fonts]"), "{path}: {answer}");
        assert!(answer.starts_with("HTTP/1.1 4"), "{path}: {answer}");
    }
    let api = get("/api/unknown").await.unwrap();
    assert_eq!((api.status().as_u16(), api.headers()["cache-control"].to_str().unwrap()), (404, "no-store"));
    assert!(api.text().await.unwrap().contains("not_found"));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_starts_without_a_model_server() {
    let server = Server::with(|c| c.upstream = "http://127.0.0.1:9".into()).await;
    let info = client().get(format!("{}/api/info", server.base)).send().await.unwrap().text().await.unwrap();
    assert!(info.contains("\"version\":\"0.1.0\""), "{info}");
    let lan = server.person("Lan").await;
    let (status, answer) = lan.call("GET", "/api/models", Value::Null).await;
    assert_eq!((status, answer["error"]["code"].as_str()), (502, Some("upstream")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_openai_server_answers_chats_too() {
    let server = Server::on(false, |c| c.upstream_key = Some("upstream-key".into())).await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "slow").await;
    let mut events = lan.events(&run, 0).await;
    events.until("delta").await;
    // Several at once by default.
    let other = lan.chat().await;
    let second = lan.ask(&other, "slow").await;
    lan.events(&second, 0).await.until("delta").await;
    lan.call("POST", &format!("/api/runs/{run}/stop"), Value::Null).await;
    assert!(events.until("done").await.1["message"]["text"].as_str().unwrap().starts_with("w0 "));
    assert_eq!(server.fake.last()["model"], "chat:latest");
}

#[test]
fn it_only_listens_beyond_this_machine_with_https() {
    use harness_server::cli::{parse, Command};
    let read = |text: &str| parse(text.split(' ').map(String::from));
    for refused in ["serve --listen 0.0.0.0:8740", "serve --listen 192.168.1.5:8740", "serve --listen [::]:8740", "serve --cert a", "serve --listen 0.0.0.0:1 --cert a --key b --behind-proxy", "serve --port 1", "user add", "user add x --listen 127.0.0.1:1"] {
        assert!(read(refused).is_err(), "{refused}");
    }
    for fine in ["serve", "serve --listen localhost:9000", "serve --listen [::1]:8740", "serve --listen 0.0.0.0:8740 --behind-proxy", "serve --listen 0.0.0.0:8740 --cert a --key b"] {
        assert!(matches!(read(&format!("{fine} --data x")), Ok(Command::Serve(_))), "{fine}");
    }
    assert!(matches!(read("user add Nguyễn Văn An --data x"), Ok(Command::User { name, .. }) if name == "Nguyễn Văn An"));
}

#[tokio::test(flavor = "multi_thread")]
async fn tls_works() {
    let dir = std::env::temp_dir().join(format!("oh-tls-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert, made.cert.pem()).unwrap();
    std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
    let mut config = harness_server::Config::new(dir.join("data"));
    config.tls = Some((cert.clone(), key.clone()));
    let app = harness_server::App::start(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(harness_server::net::accept(app, listener, Some(harness_server::net::tls(&cert, &key).unwrap())));
    let root = reqwest::Certificate::from_pem(made.cert.pem().as_bytes()).unwrap();
    let client = reqwest::Client::builder().no_proxy().add_root_certificate(root).resolve("localhost", ([127, 0, 0, 1], port).into()).build().unwrap();
    let response = client.get(format!("https://localhost:{port}/api/info")).send().await.unwrap();
    assert!(response.headers().contains_key("strict-transport-security"));
    assert!(response.text().await.unwrap().contains("Open Harness Server"));
    assert!(client.get(format!("http://localhost:{port}/api/info")).send().await.is_err());
    task.abort();
}
