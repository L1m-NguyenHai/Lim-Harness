//! Who may do what: isolation, sign-in, access keys, and people who lose access.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{sync::atomic::Ordering, time::{Duration, Instant}};

#[tokio::test(flavor = "multi_thread")]
async fn people_only_see_their_own() {
    let server = Server::start().await;
    let (lan, minh) = (server.person("Lan").await, server.person("Minh").await);
    let chat = lan.chat().await;
    let run = lan.ask(&chat, "slow CANARY-LAN").await;
    let (key, _) = lan.key().await;
    let device = lan.get("/api/me").await["devices"][0]["id"].as_str().unwrap().to_string();

    assert_eq!(minh.get("/api/chats").await["chats"], json!([]));
    for (method, path, body) in [
        ("GET", format!("/api/chats/{chat}"), Value::Null),
        ("PATCH", format!("/api/chats/{chat}"), json!({"title": "mine"})),
        ("DELETE", format!("/api/chats/{chat}"), Value::Null),
        ("POST", format!("/api/chats/{chat}/messages"), json!({"text": "hi", "model": "chat:latest"})),
        ("GET", format!("/api/runs/{run}/events"), Value::Null),
        ("POST", format!("/api/runs/{run}/stop"), Value::Null),
        ("DELETE", format!("/api/keys/{key}"), Value::Null),
        ("DELETE", format!("/api/devices/{device}"), Value::Null),
    ] {
        let (status, answer) = minh.call(method, &path, body).await;
        assert_eq!((status, answer["error"]["code"].as_str()), (404, Some("not_found")), "{method} {path}: {answer}");
    }
    let me = minh.get("/api/me").await;
    assert_eq!((me["name"].as_str(), me["devices"].as_array().unwrap().len(), me["keys"].as_array().unwrap().len()), (Some("Minh"), 1, 0));
    // Minh deleting everything leaves Lan's chat, and her answer goes on.
    assert_eq!(minh.call("DELETE", "/api/me/data", json!({"password": PASSWORD})).await.0, 204);
    let mine = lan.get(&format!("/api/chats/{chat}")).await;
    assert_eq!((mine["run"].as_str(), mine["messages"].as_array().unwrap().len()), (Some(run.as_str()), 2));
    assert_eq!(mine["title"], "slow CANARY-LAN");

    // One file each, and nothing readable in any of them.
    let files: Vec<_> = std::fs::read_dir(server.data.join("people")).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(files.iter().filter(|p| p.extension().is_some_and(|e| e == "sqlite3")).count(), 2);
    for file in files {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(!bytes.windows(10).any(|w| w == b"CANARY-LAN"), "{}", file.display());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_and_keys_open_different_doors() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let response = post_json(&server.base, "/api/login", json!({"name": " LAN ", "password": PASSWORD, "device": "phone"})).send().await.unwrap();
    let cookie = response.headers()["set-cookie"].to_str().unwrap().to_string();
    for part in ["oh_session=", "HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=7776000"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    assert!(!cookie.contains("Secure"), "plain HTTP on loopback");
    assert!(response.headers().get("access-control-allow-origin").is_none());
    let (id, key) = lan.key().await;

    // Without the header nothing but reading works, signed in or not.
    for (method, path) in [("POST", "/api/chats"), ("DELETE", "/api/me/data"), ("POST", "/api/login"), ("POST", "/api/nothing")] {
        let request = client().request(method.parse().unwrap(), format!("{}{path}", server.base)).header("Cookie", &lan.cookie);
        assert_eq!(request.send().await.unwrap().status(), 403, "{method} {path}");
    }
    let bearer = |path: &str| client().get(format!("{}{path}", server.base)).header("Authorization", format!("Bearer {key}"));
    assert_eq!(bearer("/v1/models").send().await.unwrap().status(), 200);
    assert_eq!(bearer("/api/me").send().await.unwrap().status(), 401, "a key does not open the web API");
    let (status, answer) = lan.call("GET", "/v1/models", Value::Null).await;
    assert_eq!((status, answer["error"]["type"].as_str()), (401, Some("authentication_error")), "a cookie does not open /v1");
    let token = lan.cookie.split_once('=').unwrap().1;
    assert_eq!(client().get(format!("{}/v1/models", server.base)).bearer_auth(format!("oh_{token}")).send().await.unwrap().status(), 401);

    assert_eq!(client().get(format!("{}/api/me", server.base)).send().await.unwrap().status(), 401);
    assert_eq!(lan.get("/api/info").await, json!({"name": "Open Harness Server", "version": "0.1.0", "signed_in": true}));
    let keys = lan.get("/api/me").await["keys"].clone();
    assert!(keys[0]["last_used"].is_i64() && !keys.to_string().contains(&key));
    assert_eq!(lan.call("DELETE", &format!("/api/keys/{id}"), Value::Null).await.0, 204);
    assert_eq!(bearer("/v1/models").send().await.unwrap().status(), 401);

    assert_eq!(lan.call("POST", "/api/logout", Value::Null).await.0, 204);
    assert_eq!(lan.call("GET", "/api/me", Value::Null).await.0, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_password_ends_the_other_sessions() {
    let server = Server::start().await;
    let first = server.person("Lan").await;
    let login = |password: &str| post_json(&server.base, "/api/login", json!({"name": "lan", "password": password})).send();
    let second = Person::from(&server.base, &login(PASSWORD).await.unwrap());
    assert_eq!(first.get("/api/me").await["devices"].as_array().unwrap().len(), 2);
    assert_eq!(first.call("POST", "/api/password", json!({"old": "wrong password", "new": "another password"})).await.1["error"]["code"], "wrong_login");
    assert_eq!(first.call("POST", "/api/password", json!({"old": PASSWORD, "new": "short"})).await.1["error"]["code"], "bad_request");
    assert_eq!(first.call("POST", "/api/password", json!({"old": PASSWORD, "new": "another password"})).await.0, 204);
    assert_eq!(first.get("/api/me").await["devices"].as_array().unwrap().len(), 1);
    assert_eq!(second.call("GET", "/api/me", Value::Null).await.0, 401);
    assert_eq!(login(PASSWORD).await.unwrap().status(), 401);
    assert_eq!(login("another password").await.unwrap().status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn join_codes_work_once() {
    let server = Server::start().await;
    let code = server.code("add", "Hải");
    let join = |code: String, password: &str| post_json(&server.base, "/api/join", json!({"code": code, "password": password})).send();
    assert_eq!(join(code.clone(), "short").await.unwrap().status(), 400, "a bad password does not use up the code");
    // Two at the same time: one gets in.
    let typed = code.to_lowercase().replace('-', " ");
    let (a, b) = tokio::join!(join(typed.clone(), PASSWORD), join(typed, PASSWORD));
    let mut both = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    both.sort();
    assert_eq!(both, [200, 401]);
    assert_eq!(join(code, PASSWORD).await.unwrap().status(), 401);

    let again = harness_server::cli::user(&server.data, "add", "HẢI").unwrap_err();
    assert!(again.contains("Đã có"), "{again}");
    // A reset ends the old password and the first of two new codes.
    let old = server.code("reset", "hải");
    let new = server.code("reset", "hải");
    let login = post_json(&server.base, "/api/login", json!({"name": "Hải", "password": PASSWORD})).send().await.unwrap();
    assert_eq!(login.status(), 401);
    assert_eq!(join(old, PASSWORD).await.unwrap().status(), 401);
    assert_eq!(join(new, PASSWORD).await.unwrap().status(), 200);
    let list = server.user("list", "");
    assert!(list.contains("Hải") && list.contains("đang dùng"), "{list}");
    assert!(harness_server::cli::user(&server.data, "disable", "ai đó").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn guesses_are_limited_per_name() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let login = |name: &str, password: &str| post_json(&server.base, "/api/login", json!({"name": name, "password": password})).send();
    for name in ["Lan", "nobody"] {
        for _ in 0..10 {
            let response = login(name, "not the password").await.unwrap();
            assert_eq!(response.status(), 401);
            let body = response.text().await.unwrap();
            assert!(body.contains("wrong_login") && body.contains("Wrong name or password."), "{body}");
        }
        let response = login(name, PASSWORD).await.unwrap();
        assert_eq!(response.status(), 429, "even with the right password");
        assert!(response.headers()["retry-after"].to_str().unwrap().parse::<u64>().unwrap() > 60);
    }
    // The person is still signed in where they were.
    lan.get("/api/me").await;
    // 20 failures so far; ten wrong codes fill up the address.
    for n in 0..10 {
        let response = post_json(&server.base, "/api/join", json!({"code": format!("0000-{n}"), "password": PASSWORD})).send().await.unwrap();
        assert_eq!(response.status(), 401, "{n}");
    }
    assert_eq!(post_json(&server.base, "/api/join", json!({"code": "0", "password": PASSWORD})).send().await.unwrap().status(), 429);
    assert_eq!(login("someone", PASSWORD).await.unwrap().status(), 429);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_names_take_as_long_as_known_ones() {
    let server = Server::with(|c| c.behind_proxy = true).await;
    server.code("add", "Waiting");
    server.person("Lan").await;
    let mut times = Vec::new();
    for name in ["Lan", "nobody", "Waiting"] {
        let mut best = Duration::MAX;
        for n in 0..5 {
            let request = post_json(&server.base, "/api/login", json!({"name": name, "password": "not the password"})).header("X-Forwarded-For", format!("198.18.0.{n}"));
            let started = Instant::now();
            assert_eq!(request.send().await.unwrap().status(), 401);
            best = best.min(started.elapsed());
        }
        times.push(best.as_secs_f64());
    }
    // Hashing dominates: without it the others would take a small part of the first.
    assert!(times.iter().all(|t| *t > times[0] * 0.5 && *t < times[0] * 2.0), "{times:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proxys_header_counts_only_behind_a_proxy() {
    for behind in [false, true] {
        let server = Server::with(|c| c.behind_proxy = behind).await;
        let guess = |n: usize, from: String| post_json(&server.base, "/api/join", json!({"code": n.to_string(), "password": PASSWORD})).header("X-Forwarded-For", from).send();
        for n in 0..30 {
            // What a client writes itself comes first; the proxy adds the last entry.
            assert_eq!(guess(n, format!("10.0.0.{n}, 203.0.113.5")).await.unwrap().status(), 401);
        }
        assert_eq!(guess(99, "10.9.9.9, 203.0.113.5".into()).await.unwrap().status(), 429);
        assert_eq!(guess(99, "203.0.113.6".into()).await.unwrap().status(), if behind { 401 } else { 429 });
        if behind {
            let code = server.code("add", "Lan");
            let response = post_json(&server.base, "/api/join", json!({"code": code, "password": PASSWORD})).header("X-Forwarded-For", "203.0.113.7").send().await.unwrap();
            assert!(response.headers()["set-cookie"].to_str().unwrap().contains("; Secure"));
            assert!(response.headers().contains_key("strict-transport-security"));
        }
    }
}

/// `user disable` opens the database on its own, like the separate command does.
#[tokio::test(flavor = "multi_thread")]
async fn disabling_a_person_ends_everything_at_once() {
    let server = Server::start().await;
    let (lan, minh) = (server.person("Lan").await, server.person("Minh").await);
    let (_, key) = lan.key().await;
    let (one, two) = (lan.chat().await, lan.chat().await);
    let running = lan.ask(&one, "slow one").await;
    let mut events = lan.events(&running, 0).await;
    events.until("delta").await;
    let queued = lan.ask(&two, "slow two").await;
    let mut waiting = lan.events(&queued, 0).await;
    assert_eq!(waiting.until("queued").await.1["position"], 1);
    let through_v1 = tokio::spawn(client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(json!({"model": "chat", "messages": [{"role": "user", "content": "queued"}]}).to_string()).send());
    let others = minh.chat().await;
    let other = minh.ask(&others, "hello").await;

    let started = Instant::now();
    server.user("disable", "Lan");
    assert_eq!(lan.call("GET", "/api/me", Value::Null).await.0, 401);
    assert_eq!(client().get(format!("{}/v1/models", server.base)).bearer_auth(&key).send().await.unwrap().status(), 401);
    assert_eq!(events.until("done").await.1["message"]["status"], "stopped");
    let queued = waiting.until("done").await.1;
    assert_eq!((queued["message"]["status"].as_str(), queued["message"]["text"].as_str()), (Some("stopped"), Some("")));
    assert_eq!(through_v1.await.unwrap().unwrap().status(), 401);
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    minh.events(&other, 0).await.until("done").await;
    eventually("the model server is let go", || server.fake.open.load(Ordering::SeqCst) == 0).await;
    assert_eq!(server.fake.questions(), ["slow one", "hello"]);

    let login = || post_json(&server.base, "/api/login", json!({"name": "Lan", "password": PASSWORD})).send();
    assert_eq!(login().await.unwrap().status(), 401);
    server.user("enable", "Lan");
    assert_eq!(lan.call("GET", "/api/me", Value::Null).await.0, 401, "old sessions stay ended");
    let back = Person::from(&server.base, &login().await.unwrap());
    assert_eq!(back.get("/api/me").await["keys"], json!([]));
    assert_eq!(back.get("/api/chats").await["chats"].as_array().unwrap().len(), 2, "the chats are kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_and_errors_hold_no_content() {
    let server = Server::start().await;
    let lan = server.person("Lan").await;
    let chat = lan.chat().await;
    for text in ["CANARY-QUESTION", "fail CANARY-FAIL"] {
        let run = lan.ask(&chat, text).await;
        let last = lan.events(&run, 0).await.all().await.pop().unwrap().1;
        assert!(!last["error"].to_string().contains("CANARY"), "{last}");
    }
    let (_, key) = lan.key().await;
    let call = |model: &str| client().post(format!("{}/v1/chat/completions", server.base)).bearer_auth(&key).body(json!({"model": model, "messages": [{"role": "user", "content": "CANARY-V1"}]}).to_string()).send();
    let answer = call("chat").await.unwrap();
    assert!(answer.text().await.unwrap().contains("whole"));
    assert_eq!(call("CANARY-MODEL").await.unwrap().status(), 400);
    post_json(&server.base, "/api/login", json!({"name": "CANARY-NAME", "password": "CANARY-PASSWORD"})).send().await.unwrap();
    let mut log = String::new();
    eventually("the lines are written", || {
        log = harness_server::cli::activity(&server.data, 100).unwrap();
        log.lines().count() >= 4
    }).await;
    assert!(!log.contains("CANARY"), "{log}");
    let line = |kind: &str, rest: &str| assert!(log.lines().any(|l| l.contains(&format!("\tLan\t{kind}\t{rest}"))), "{kind} {rest}: {log}");
    line("join", "-\t-/-\tdone");
    line("chat", "chat:latest\t11/7\tdone");
    line("chat", "chat:latest\t-/-\tfailed");
    line("api", "chat:latest\t3/4\tdone");
}
