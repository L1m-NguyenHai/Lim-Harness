use super::*;
use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf};

/// The bridge is one per process: tests take turns and start from an empty one.
async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let guard = TURN.lock().await;
    bridge(|b| *b = Bridge::default());
    guard
}

struct Browser {
    lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
    write: WriteHalf<DuplexStream>,
}

impl Browser {
    async fn join(token: &str) -> Browser {
        let (app, host) = duplex(1 << 20);
        tauri::async_runtime::spawn(async move { serve(app, "secret").await });
        let (read, write) = tokio::io::split(host);
        let mut browser = Browser { lines: BufReader::new(read).lines(), write };
        browser.send(json!({"token": token})).await;
        browser
    }
    async fn send(&mut self, message: Value) {
        let _ = self.write.write_all(format!("{message}\n").as_bytes()).await;
    }
    async fn next(&mut self) -> Option<Value> {
        let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await.expect("a message in time");
        line.ok().flatten().map(|l| serde_json::from_str(&l).unwrap())
    }
    /// Connected, with a page shared and seen by the app.
    async fn sharing(name: &str, title: &str) -> Browser {
        let mut browser = Browser::join("secret").await;
        assert_eq!(browser.next().await.unwrap()["type"], "ready");
        browser.send(json!({"type": "hello", "browser": name})).await;
        browser.send(json!({"type": "share", "title": title, "url": "https://a.vn/bai"})).await;
        until(|| shared().is_some_and(|s| s.title == title)).await;
        browser
    }
}

/// The whole way of the model's own requests: list, read and open, and what the app refuses.
#[test]
fn the_model_asks_for_tabs_only_when_the_person_turned_it_on() {
    run(async {
        let mut browser = Browser::join("secret").await;
        assert_eq!(browser.next().await.unwrap()["type"], "ready");
        browser.send(json!({"type": "hello", "browser": "Brave"})).await;
        assert!(tabs::wish("tóm tắt tab đang mở").is_none(), "off by default");
        assert!(tabs::list().await.is_err());
        browser.send(json!({"type": "access", "on": true})).await;
        until(|| tabs::wish("tóm tắt tab đang mở").is_some()).await;

        let list = tauri::async_runtime::spawn(tabs::list());
        let ask = browser.next().await.unwrap();
        assert_eq!(ask["type"], "tabs");
        browser.send(json!({"type": "tabs", "id": ask["id"], "tabs": [
            {"tab": 41, "title": "Số dư", "url": "https://ebank.vietcombank.com.vn/", "active": false},
            {"tab": 42, "title": "Bài A", "url": "https://a.vn/bai?ma=riêng", "active": true},
        ]})).await;
        let text = list.await.unwrap().unwrap();
        assert!(text.contains("1. Bài A — a.vn/bai (đang xem)") && text.contains("Brave") && !text.contains("Số dư") && !text.contains("riêng"), "{text}");

        let mut args = tabs::target(1).unwrap();
        assert!(tabs::target(2).is_err() && tabs::target(0).is_err());
        assert_eq!((&args["page"], &args["site"], &args["target"]["tab"]), (&json!("https://a.vn/bai?ma=riêng"), &json!("a.vn"), &json!(42)));
        args["tab"] = json!(1);
        for (page, ok) in [("https://a.vn/bai-2", true), ("https://b.vn/", false)] {
            let args = args.clone();
            let read = tauri::async_runtime::spawn(async move { tabs::read(&args, 4_000, Want::Part(1)).await });
            let ask = browser.next().await.unwrap();
            assert_eq!((&ask["type"], &ask["tab"]), (&json!("read"), &json!(42)));
            browser.send(json!({"type": "page", "id": ask["id"], "page": {"again": true, "url": page, "title": "Bài A", "text": "Nội dung bài"}})).await;
            let result = read.await.unwrap();
            assert_eq!(result.is_ok_and(|text| text.contains("Tab đang ngủ") && text.contains("Nội dung bài")), ok, "{page}");
        }

        let open = tauri::async_runtime::spawn(tabs::open("https://c.vn/"));
        let ask = browser.next().await.unwrap();
        assert_eq!((&ask["type"], &ask["url"]), (&json!("open"), &json!("https://c.vn/")));
        browser.send(json!({"type": "opened", "id": ask["id"], "tab": 43, "title": "C", "url": "https://c.vn/"})).await;
        assert!(open.await.unwrap().unwrap().contains("tab=2"));

        browser.send(json!({"type": "access", "on": false})).await;
        until(|| tabs::listed().is_empty()).await;
        assert!(tabs::wish("tóm tắt tab đang mở").is_none());
    });
}

async fn until(ready: impl Fn() -> bool) {
    for _ in 0..250 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the bridge did not get there");
}

fn run(test: impl std::future::Future<Output = ()>) {
    tauri::async_runtime::block_on(async {
        let _turn = alone().await;
        test.await;
        bridge(|b| *b = Bridge::default());
    });
}

#[test]
fn a_shared_page_is_read_when_asked() {
    run(async {
        assert!(!wanted("tóm tắt trang này"));
        assert!(read(2_000, Want::Part(1)).await.unwrap_err().contains("bấm biểu tượng"));
        let mut edge = Browser::sharing("Edge", "Bài một").await;
        assert_eq!(shared().unwrap().browser, "Edge");
        let reading = tokio::spawn(read(2_000, Want::Part(1)));
        let ask = edge.next().await.unwrap();
        assert_eq!(ask["type"], "read");
        edge.send(json!({"type": "page", "id": ask["id"], "page": {"title": "Bài một", "url": "https://a.vn/bai", "text": "Giá vé 120.000 đồng.", "items": []}})).await;
        let text = reading.await.unwrap().unwrap();
        assert!(text.contains("Giá vé 120.000 đồng.") && text.contains("https://a.vn/bai"), "{text}");
    });
}

#[test]
fn the_first_message_uses_the_page_and_later_ones_when_they_speak_of_it() {
    run(async {
        let mut edge = Browser::sharing("Edge", "Bài").await;
        assert!(wanted("ai là tác giả?") && !wanted("mở youtube.com"));
        let reading = tokio::spawn(read(2_000, Want::Part(1)));
        let ask = edge.next().await.unwrap();
        edge.send(json!({"type": "page", "id": ask["id"], "page": {"title": "Bài", "url": "https://a.vn/bai", "text": "x"}})).await;
        reading.await.unwrap().unwrap();
        assert!(!wanted("mấy giờ rồi") && wanted("trang này viết khi nào"));
        // The page reloads: nothing new. It goes to another article: new again.
        edge.send(json!({"type": "share", "update": true, "title": "Bài (2)", "url": "https://a.vn/bai"})).await;
        until(|| shared().unwrap().title == "Bài (2)").await;
        assert!(!wanted("mấy giờ rồi"));
        edge.send(json!({"type": "share", "update": true, "title": "Khác", "url": "https://a.vn/khac"})).await;
        until(|| shared().unwrap().title == "Khác").await;
        assert!(wanted("ai là tác giả?"));
    });
}

#[test]
fn a_wrong_token_gets_nothing() {
    run(async {
        let mut stranger = Browser::join("guess").await;
        stranger.send(json!({"type": "share", "title": "Giả", "url": "https://x.vn"})).await;
        assert!(stranger.next().await.is_none());
        assert!(shared().is_none());
    });
}

#[test]
fn sharing_ends_with_the_browser_the_person_or_another_page() {
    run(async {
        let mut edge = Browser::sharing("Edge", "Một").await;
        let mut chrome = Browser::sharing("Chrome", "Hai").await;
        assert_eq!(edge.next().await.unwrap()["type"], "unshare", "one page at a time");
        // The one that no longer shares cannot end or answer for the other.
        edge.send(json!({"type": "unshare"})).await;
        let reading = tokio::spawn(read(2_000, Want::Part(1)));
        let ask = chrome.next().await.unwrap();
        edge.send(json!({"type": "page", "id": ask["id"], "page": {"title": "Giả", "url": "https://x.vn", "text": "giả"}})).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!reading.is_finished() && shared().unwrap().title == "Hai");
        drop(chrome);
        assert!(reading.await.unwrap().unwrap_err().contains("ngắt kết nối"));
        until(|| shared().is_none()).await;

        let mut edge = Browser::sharing("Edge", "Ba").await;
        unshare();
        assert!(shared().is_none());
        assert_eq!(edge.next().await.unwrap()["type"], "unshare");
    });
}

#[test]
fn a_page_that_cannot_be_read_says_what_to_do() {
    run(async {
        let mut edge = Browser::sharing("Edge", "Bài").await;
        for (code, says) in [("lost", "Bấm lại biểu tượng"), ("failed", "PDF")] {
            let reading = tokio::spawn(read(2_000, Want::Part(1)));
            let ask = edge.next().await.unwrap();
            edge.send(json!({"type": "page", "id": ask["id"], "error": code})).await;
            let error = reading.await.unwrap().unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    });
}

#[test]
fn frames_follow_native_messaging() {
    let mut bytes = Vec::new();
    host::write_frame(&mut bytes, &json!({"type": "ready", "chữ": "có dấu"})).unwrap();
    assert_eq!(u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as usize, bytes.len() - 4);
    let mut input = bytes.as_slice();
    assert_eq!(host::read_frame(&mut input).unwrap()["chữ"], "có dấu");
    assert!(host::read_frame(&mut input).is_none(), "end of input");
    assert!(host::read_frame(&mut [255u8, 255, 255, 255, 1].as_slice()).is_none(), "a length no message has");
    assert!(host::write_frame(&mut Vec::new(), &json!("x".repeat(1024 * 1024))).is_err());
}
