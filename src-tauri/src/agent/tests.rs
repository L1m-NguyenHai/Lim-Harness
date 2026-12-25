    use super::*;

    fn message(steps: Value) -> crate::storage::Message {
        serde_json::from_value(json!({"id": "a", "role": "assistant", "text": "", "steps": steps})).unwrap()
    }

    #[test]
    fn open_and_summarize_requests_want_an_answer() {
        assert!(asks_for_info("mở trang thời tiết đà nẵng và thống kê cho tôi"));
        assert!(asks_for_info("mở vnexpress rồi tóm tắt tin chính"));
        assert!(!asks_for_info("mở bài gội đầu của thắng ngọt"));
        assert!(!asks_for_info("truy cập trang chủ MU"));
    }

    #[test]
    fn coder_models_calls_are_understood() {
        // qwen2.5-coder:3b on 10/12: the call as text, the value nested in a schema-like object.
        let calls = calls_from_text(r#"{"name": "read_file", "arguments": {"path": {"type": "string", "value": "calc.py"}}}"#);
        assert_eq!(calls.len(), 1);
        assert_eq!(lenient_args(arguments(&calls[0])), json!({"path": "calc.py"}));
        let renamed = lenient_args(json!({"file_path": "a.py", "old_text": "x", "new_text": "y", "limit": "20"}));
        assert_eq!(renamed, json!({"path": "a.py", "old_string": "x", "new_string": "y", "limit": 20}));
        assert_eq!(lenient_args(json!({"path": "a.py", "file_path": "b.py"}))["path"], "a.py");
        assert_eq!(lenient_args(json!({"cmd": "cargo test"})), json!({"command": "cargo test"}));
        assert!(calls_from_text("```json
{\"name\": \"no_such_tool\", \"arguments\": {}}
```").is_empty());
        assert_eq!(calls_from_text("<tool_call>{\"name\": \"read_file\", \"arguments\": {\"path\": \"a\"}}</tool_call>").len(), 1);
    }

    #[test]
    fn tool_permissions_follow_mode_and_workspace() {
        for mode in [false, true] {
            for web in [false, true] {
                for workspace in [false, true] {
                    let tools = turn_tools(if mode { "agent" } else { "chat" }, web, workspace);
                    assert_eq!(tool_enabled(&tools, "web_search"), web);
                    assert_eq!(tool_enabled(&tools, "fetch_url"), web);
                    assert_eq!(tool_enabled(&tools, "browser_search"), mode && web);
                    assert_eq!(tool_enabled(&tools, "browser_open"), mode);
                    assert_eq!(tool_enabled(&tools, "read_file"), mode && workspace);
                    assert_eq!(tool_enabled(&tools, "delete_file"), mode && workspace);
                    assert!(!tool_enabled(&tools, "run_command"));
                }
            }
        }
    }

    #[test]
    fn file_scope_checks_target_and_rejects_escape() {
        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(workspace_path(&root, "list_dir", "").unwrap(), root);
        assert_eq!(workspace_path(&root, "read_file", "Cargo.toml").unwrap(), root.join("Cargo.toml"));
        assert!(workspace_path(&root, "write_file", "not-created-by-this-test.txt").is_ok());
        for path in ["../README.md", "Cargo.toml:alternate", "src/../Cargo.toml", "Cargo.toml.", ""] {
            assert!(workspace_path(&root, "write_file", path).is_err(), "{path}");
        }
        assert!(workspace_path(&root, "delete_file", "src").is_err());
        assert!(workspace_path(&root, "read_file", &root.parent().unwrap().join("package.json").to_string_lossy()).is_err());
    }

    #[test]
    fn repeated_searches_and_unverified_urls_are_distinguished() {
        let failed = json!({"tool":"web_search","status":"error","args":{"query":"Tìm cái  này"}});
        assert!(same_search(&failed, "web_search", &json!({"query":" tìm CÁI này "})));
        assert!(!same_search(&failed, "web_search", &json!({"query":"tìm cái khác"})));
        assert!(exact_url_seen("https://example.com", "Mở https://example.com."));
        assert!(!exact_url_seen("https://example.com/search?q=other", "Mở https://example.com."));
        for address in ["127.0.0.1", "10.0.0.1", "169.254.169.254", "::1", "::ffff:127.0.0.1", "fd00::1"] {
            assert!(!public_ip(address.parse().unwrap()), "{address}");
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn html_becomes_readable_text() {
        let text = html_to_text("<html><head><title>x</title></head><body><script>var a=1</script><h1>Giá vàng</h1><p>SJC: 85&nbsp;triệu</p><p>SJC: 85&nbsp;triệu</p></body></html>");
        assert_eq!(text, "Giá vàng\nSJC: 85 triệu");
        assert_eq!(truncate("xin chào", 4), "xin \n…[đã cắt bớt 5 byte]");
    }

    #[test]
    fn filters_unrelated_results() {
        let hits = vec![
            ("TikTok - Make Your Day".to_string(), "https://www.tiktok.com/".to_string(), String::new()),
            ("Canberra – Wikipedia tiếng Việt".to_string(), "https://vi.wikipedia.org/wiki/Canberra".to_string(), "Canberra là thủ đô của nước Úc".to_string()),
        ];
        let kept = relevant("thủ đô nước Úc là thành phố nào", hits);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].1.contains("Canberra"));
    }

    #[test]
    fn browser_tools_only_to_open_a_page() {
        let names = |tools: Value| tools.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let question = Intent { action: "find_info".into(), ..Default::default() };
        let only_search = names(tools_for(&question, &tool_specs()));
        assert!(only_search.contains(&"web_search".to_string()) && only_search.contains(&"fetch_url".to_string()));
        assert!(!only_search.iter().any(|n| n.starts_with("browser_")), "{only_search:?}");
        let open = Intent { action: "open_page".into(), ..Default::default() };
        assert!(names(tools_for(&open, &tool_specs())).contains(&"browser_open".to_string()));
        assert!(names(tools_for(&Intent::none(), &tool_specs())).contains(&"browser_open".to_string()), "no decision: everything");
    }

    #[test]
    fn string_arguments_are_parsed() {
        // Which tools ask first is tested with the rules in permission.rs.
        assert_eq!(arguments(&json!({"function":{"arguments":"{\"query\":\"a\"}"}}))["query"], "a");
    }

    /// Any site, any wording: the intent decides; the app only checks what the model wrote.
    #[test]
    fn site_must_be_a_host_and_bot_checks_are_not_done() {
        // granite wrote a club name as the site: not a host label, so no site is preferred.
        let bayern = Intent { action: "open_page".into(), kind: "homepage".into(), site: "Bayern Munich".into(), ..Default::default() };
        assert_eq!(bayern.site_label("mở trang chủ Bayern Munich"), "");
        let shop = Intent { action: "open_page".into(), kind: "product".into(), site: "shopee.vn".into(), ..Default::default() };
        assert_eq!(shop.site_label("vào shopee tìm tai nghe"), "shopee");
        let page = |url: &str, title: &str| json!({"tool": "browser_open", "status": "done", "output": format!("Trang: {title}\nURL: {url}\n")});
        let opened = [page("https://fcbayern.com/en", "FC Bayern Munich - Official Website")];
        assert_eq!(opened_page(&opened, &bayern.site_label("mở trang chủ Bayern Munich")).map(|p| p.1).as_deref(), Some("https://fcbayern.com/en"));
        let blocked = [page("https://shopee.vn/verify/traffic/error?next=x", "Shopee Việt Nam")];
        assert!(opened_page(&blocked, "shopee").is_none(), "a bot check is not the page asked for");
        assert!(blocked_open(&blocked).is_some() && fallback_answer(&blocked).contains("xác minh"));
        assert!(!blocked_page("https://vnexpress.net/", "Báo VnExpress"));
        let hello = [page("https://www.youtube.com/watch?v=YQHsXMglC9A", "Adele - Hello")];
        assert!(opened_new_page(&hello, "youtube", &["https://www.youtube.com/watch?v=YQHsXMglC9A".to_string()]).is_none(), "reopening the page already open is not a new page");
        assert!(opened_new_page(&hello, "youtube", &[]).is_some());
    }

    #[test]
    fn intent_drives_search_and_site() {
        let raw = r#"{"refers_to_previous":false,"action":"open_page","needs_current_info":false,"subject":"giá iPhone 16","site":"https://www.thegioididong.com/dtdd","search_query":"giá iPhone 16","kind":"product"}"#;
        let shop = parse_decision(raw).unwrap();
        let asked = "cho mình xem giá iphone 16 trên thegioididong";
        assert!(shop.opens() && shop.looks_up());
        assert_eq!((shop.site_label(asked), shop.query(asked)), ("thegioididong".to_string(), "giá iPhone 16 thegioididong".to_string()));
        assert!(parse_decision(r#"{"action":"dance"}"#).is_none() && parse_decision("không phải JSON").is_none());
        let mut follow = parse_decision(r#"{"refers_to_previous":true,"action":"find_info","needs_current_info":false,"subject":"vợ Donald Trump","site":"","kind":"other","search_query":"vợ Donald Trump mất năm nào"}"#).unwrap();
        follow.earlier = "Tổng thống Mỹ hiện tại là Donald Trump.".into();
        // Follow-ups are rewritten to stand alone; new requests and plain rephrasings are not.
        let earlier = "ai là tổng thống mỹ\nTổng thống Mỹ hiện tại là Donald Trump.";
        assert_eq!(standalone("vợ của ông ấy đã mất vào năm nào", "Vợ của Donald Trump đã mất vào năm nào?", earlier).as_deref(), Some("Vợ của Donald Trump đã mất vào năm nào?"));
        let iphone = "tìm giá iphone 16\niPhone 16 giá khoảng 22 triệu.";
        assert!(standalone("còn bản pro max", "Còn bản Pro Max của iPhone 16 có giá bao nhiêu?", iphone).is_some());
        assert_eq!(standalone("thủ đô của Úc là gì", "Thủ đô của Úc là nào?", "mở bài hello của adele\nĐã mở Adele - Hello."), None);
        assert_eq!(standalone("thôi đổi sang bài 2002 đi", "thôi đổi sang bài 2002 đi", "mở bài call me maybe"), None);
        // Plain words from the earlier turn are not a follow-up (only names and numbers are).
        let bayern = "mở trang chủ Bayern Munich
Đã mở FC Bayern Munich - Official Website trong trình duyệt bên cạnh";
        assert_eq!(standalone("vào shopee tìm tai nghe bluetooth", "vào trang shopee tìm tai nghe bluetooth", bayern), None);
        assert!(standalone("mở trang chủ của họ", "mở trang chủ của Bayern Munich", bayern).is_some());
        assert_eq!(standalone("vợ của ông ấy", "vợ của ông ấy là ca sĩ nổi tiếng người Pháp", earlier), None, "invented words");
        assert!(follow.refers_to_previous && follow.query("vợ của ông ấy đã mất vào năm nào") == "vợ Donald Trump mất năm nào");

        let maps = Intent { action: "open_page".into(), kind: "map".into(), search_query: "đường đến hồ gươm".into(), ..Default::default() };
        let note = maps.note("xem bản đồ đường đến hồ gươm");
        assert!(note.contains("mở trang") && note.contains("trang web: google") && note.contains("gợi ý tìm: \"đường đến hồ gươm google\""), "{note}");

        let invented = Intent { action: "open_page".into(), kind: "video_or_music".into(), site: "thangngoc.vn".into(), search_query: "gội đầu thắng ngọt".into(), ..Default::default() };
        assert_eq!(invented.query("mở bài gội đầu của thắng ngọt"), "gội đầu thắng ngọt youtube", "an invented domain is ignored");
        let home = Intent { action: "open_page".into(), kind: "homepage".into(), search_query: "bayern munich".into(), ..Default::default() };
        assert_eq!(home.query("truy cập trang chủ của bayern munich"), "bayern munich official website");

        // Garbled queries (llama3.2:3b) give way to the user's own words; follow-ups may differ.
        let garbled = Intent { action: "open_page".into(), kind: "video_or_music".into(), search_query: "tờnƹm ęi trên youtube".into(), ..Default::default() };
        assert_eq!(garbled.query("mở bài period của iri trên youtube"), "mở bài period của iri trên youtube");
        let garbled = Intent { action: "find_info".into(), search_query: "thố đô cƹi Íc".into(), ..Default::default() };
        assert_eq!(garbled.query("thủ đô của Úc là gì?"), "thủ đô của úc là gì");
        let earlier = "ai là tổng thống mỹ\nTổng thống Mỹ hiện tại là Donald Trump.";
        let resolved = Intent { action: "find_info".into(), refers_to_previous: true, search_query: "Donald Trump tuổi".into(), earlier: earlier.into(), ..Default::default() };
        assert_eq!(resolved.query("bao nhiêu tuổi rồi"), "Donald Trump tuổi", "a follow-up may use names from the earlier turns");
        let alone = Intent { action: "find_info".into(), search_query: "Donald Trump tuổi".into(), ..Default::default() };
        assert_eq!(alone.query("bao nhiêu tuổi rồi"), "bao nhiêu tuổi rồi", "names from nowhere are not");
        // A new request keeps no words that only the earlier turns have (granite4:3b, 2026-11-13).
        let adele = "mở bài hello của adele\nĐã mở Adele - Hello (Official Music Video).";
        let switch = Intent { action: "open_page".into(), kind: "video_or_music".into(), subject: "bài 2002 của Adele".into(), search_query: "Adele 2002 youtube".into(), earlier: adele.into(), ..Default::default() };
        assert_eq!(switch.query("thôi đổi sang bài 2002 đi"), "2002 youtube");
        assert!(switch.note("thôi đổi sang bài 2002 đi").contains("cần: bài 2002;"), "{}", switch.note("thôi đổi sang bài 2002 đi"));
        let files = Intent { action: "use_computer".into(), site: "c:\\".into(), ..Default::default() };
        assert!(!files.note("liệt kê Downloads").contains("trang web"));

        assert!(decision_user("mở đi", &[("mở bài X".into(), "Đã tìm X".into())]).starts_with("Các lượt trước:"));
        assert_eq!(decision_user("mở bài Y", &[]), "Tin nhắn mới nhất: mở bài Y");
    }

    #[test]
    fn searches_run_before_the_model() {
        let year = { use chrono::Datelike; chrono::Local::now().year().to_string() };
        let president = Intent { action: "find_info".into(), needs_current_info: true, search_query: "tổng thống Mỹ hiện tại".into(), ..Default::default() };
        assert_eq!(president.pre_search("ai là tổng thống Mỹ hiện tại", true), Some(format!("tổng thống Mỹ hiện tại {year}")), "the present is searched for every model");
        let home = Intent { action: "open_page".into(), needs_current_info: true, kind: "homepage".into(), search_query: "trang chủ MU".into(), ..Default::default() };
        assert_eq!(home.pre_search("truy cập trang chủ MU", true), None, "opening a page is not dated");
        let song = Intent { action: "open_page".into(), kind: "video_or_music".into(), search_query: "Gội Đầu Thắng Ngọt".into(), ..Default::default() };
        assert_eq!(song.pre_search("mở bài gội đầu của thắng ngọt", false).as_deref(), Some("Gội Đầu Thắng Ngọt youtube"));
        assert_eq!(song.pre_search("mở bài gội đầu của thắng ngọt", true), None, "reasoning models search themselves");
        assert_eq!(Intent { action: "chat".into(), ..Default::default() }.pre_search("hi", false), None);
        let again = Intent { action: "open_page".into(), refers_to_previous: true, ..Default::default() };
        assert_eq!(again.pre_search("mở đi", false), None, "reopening what was found needs no search");
        // No decision: a plain agent turn, history kept, nothing searched or opened by the app.
        let none = Intent::none();
        assert!(none.refers_to_previous && !none.looks_up() && none.pre_search("mở bài x", false).is_none());
    }

    /// "mở bài call me maybe" then "thôi mở bài 2002 đi" (new) or "mở bài đó đi" (follow-up).
    #[test]
    fn turn_context_follows_the_intent() {
        let answer = message(json!([
            {"tool": "recent_context", "status": "done", "output": "* tab 1: YouTube — https://www.youtube.com/"},
            {"tool": "browser_open", "status": "done", "output": "Trang: YouTube\nURL: https://www.youtube.com/\n--- Nội dung ---\nHome\n--- Phần tử tương tác ---\n[2] link \"Shorts\" -> https://www.youtube.com/shorts/"},
            {"tool": "browser_search", "status": "done", "output": "Trang: call me maybe - Tìm trên Google\nURL: https://www.google.com/search?q=call+me+maybe"},
            {"tool": "web_search", "status": "done", "output": "1. Carly Rae Jepsen - Call Me Maybe - YouTube\n   https://www.youtube.com/watch?v=fWNaR-rxAic\n   Get it on iTunes: http://smarturl.it/E-MO-TION"},
            {"tool": "fetch_url", "status": "error", "output": "Lỗi: URL https://www.youtube.com/watch?v=VQq6gJ70X5k …"}
        ]));
        let tabs = "* tab 1: Carly Rae Jepsen - Call Me Maybe - YouTube — https://www.youtube.com/watch?v=fWNaR-rxAic";

        let fresh = recent_context(std::slice::from_ref(&answer), tabs, "thôi mở bài 2002 đi", false);
        assert!(fresh.starts_with("Trình duyệt trong app đang mở 1 tab (youtube.com)."), "{fresh}");
        assert!(!fresh.contains("Liên kết thật") && !fresh.contains("Call Me Maybe"), "{fresh}");
        assert!(fresh.ends_with("Đây là yêu cầu mới: chỉ tìm đúng tên người dùng vừa nói, không ghép với bài/trang trước."), "{fresh}");

        let again = recent_context(&[answer], tabs, "mở bài đó đi", true);
        assert!(again.contains("* tab 1: Carly Rae Jepsen") && again.contains("- Carly Rae Jepsen - Call Me Maybe - YouTube — https://www.youtube.com/watch?v=fWNaR-rxAic"), "{again}");
        assert!(again.contains("- YouTube — https://www.youtube.com/"), "{again}");
        for junk in ["shorts", "smarturl", "google.com/search", "VQq6gJ70X5k"] {
            assert!(!again.contains(junk), "{junk} leaked: {again}");
        }

        let history = vec![json!({"role":"system","content":"s"}), json!({"role":"user","content":"mở bài call me maybe"}), json!({"role":"assistant","content":"Đã mở Call Me Maybe"}), json!({"role":"user","content":"thôi mở bài 2002 đi"})];
        let roles = |m: Vec<Value>| m.iter().map(|x| x["role"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        assert_eq!(roles(focus_messages(history.clone(), false)), ["system", "user"]);
        assert_eq!(roles(focus_messages(history, true)), ["system", "user", "assistant", "user"]);
    }

    /// Calls and answers as llama3.2 actually produced them (recorded 2026-11-13).
    #[test]
    fn weak_model_output_is_repaired() {
        let query = "gội đầu thắng ngọt youtube";
        let schema = json!({"required": ["query"], "properties": {"query": {"type": "string"}}, "type": "object"});
        let (tool, args, note) = repair_call("browser_search", schema, query);
        assert_eq!((tool.as_str(), args["query"].as_str(), note.is_some()), ("browser_search", Some(query), true));
        let (tool, args, _) = repair_call("browser_open", json!({"properties": {"url": {"type": "string"}}, "type": "object"}), query);
        assert_eq!((tool.as_str(), args["query"].as_str()), ("browser_search", Some(query)));
        let (tool, _, _) = repair_call("browser_open", json!({"url": "web_search"}), query);
        assert_eq!(tool, "browser_search", "a tool name is no URL");
        let (_, args, _) = repair_call("web_search", json!({"query": "chế độ Agent: bạn có công cụ"}), query);
        assert_eq!(args["query"], query, "the prompt copied as a query is replaced");
        let (tool, args, note) = repair_call("browser_open", json!({"index": 3}), query);
        assert_eq!((tool.as_str(), args["index"].as_i64(), note), ("browser_open", Some(3), None));
        let (_, args, note) = repair_call("web_search", json!({"query": "thắng ngọt gội đầu"}), query);
        assert_eq!((args["query"].as_str(), note), (Some("thắng ngọt gội đầu"), None));

        let calls = calls_from_text(r#"{"type":"function","function":{"name":"browser_open","parameters":{"index":1,"new_tab":False,"url":"https://fcbayern.com"}}}"#);
        assert_eq!((calls[0]["function"]["name"].as_str(), calls[0]["function"]["arguments"]["new_tab"].as_bool()), (Some("browser_open"), Some(false)));
        assert_eq!(calls_from_text(r#"Gọi {"name": "web_search", "arguments": {"query": "a"}} nhé"#)[0]["function"]["arguments"]["query"], "a");
        assert!(calls_from_text("Canberra {không phải JSON}").is_empty() && calls_from_text(r#"{"name": "rm_rf", "arguments": {}}"#).is_empty());

        assert!(looks_like_call_text(r#"{"type":"function","function":{"name":"browser_open"}}"#) && !looks_like_call_text("Thủ đô của Úc là Canberra."));
        assert!(echoes_tool_output("Trang: Period - YouTube URL: https://x") && echoes_tool_output("--- Nội dung --- …") && !echoes_tool_output("Canberra."));

        let opened = vec![json!({"tool": "browser_open", "status": "done", "output": "Trang: YouTube\nURL: https://www.youtube.com/"})];
        assert_eq!(fallback_answer(&opened), "Đã mở **YouTube** trong trình duyệt bên cạnh: https://www.youtube.com/");
        assert!(fallback_answer(&[json!({"tool": "web_search", "status": "done", "output": "…"})]).starts_with("Mình đã chạy các bước"));
        assert!(fallback_answer(&[json!({"tool": "current_time", "status": "done", "output": "…"})]).starts_with("Model chưa làm được việc này"));

        let results = vec![json!({"tool": "web_search", "status": "done", "output": "1. Gội Đầu (Lyrics)\n   https://lyrics.vn/goi-dau\n2. Gội Đầu - YouTube\n   https://www.youtube.com/watch?v=d411rY1RrB0"})];
        assert_eq!(first_result_url(&results, "youtube").as_deref(), Some("https://www.youtube.com/watch?v=d411rY1RrB0"));
        assert_eq!(first_result_url(&results, "shopee"), None, "no link of that site: none (the caller searches again)");
        assert_eq!(first_result_url(&results, "").as_deref(), Some("https://lyrics.vn/goi-dau"), "no preferred site: top result");
        let earlier = vec![json!({"tool": "recent_context", "status": "done", "output": "Liên kết thật…:\n- Jack | Hoa Hải Đường — https://www.youtube.com/watch?v=Bhg-Gw953b0"})];
        assert_eq!(first_result_url(&earlier, "").as_deref(), Some("https://www.youtube.com/watch?v=Bhg-Gw953b0"));
        assert_eq!(first_result_url(&[], ""), None);
    }

    /// The qwen3.5:2b session of 2026-11-13: an 8-word request with its own subject, and an open
    /// request that was already done after the first page.
    #[test]
    fn long_requests_stand_alone_and_open_requests_finish() {
        let steps = vec![
            json!({"tool": "browser_search", "status": "done", "output": "Trang: báo mới - Tìm trên Google\nURL: https://www.google.com/search?q=bao+moi"}),
            json!({"tool": "browser_open", "status": "done", "output": "Trang: THẮNG - GỘI ĐẦU ft. Hà Lê | Lyrics Video - YouTube\nURL: https://www.youtube.com/watch?v=dYoRNbIHK_s\n--- Nội dung ---"}),
            json!({"tool": "browser_open", "status": "error", "output": "Lỗi: URL https://vnexpress.net/bao-moi/x.html không có…"}),
        ];
        assert_eq!(opened_page(&steps, "").map(|p| p.1).as_deref(), Some("https://www.youtube.com/watch?v=dYoRNbIHK_s"));
        assert_eq!(opened_page(&steps, "youtube").map(|p| p.0).as_deref(), Some("THẮNG - GỘI ĐẦU ft. Hà Lê | Lyrics Video - YouTube"));
        assert_eq!(opened_page(&steps, "vnexpress"), None, "a page of another site does not finish a vnexpress request");
        assert_eq!(opened_page(&steps[..1], ""), None, "a search page is not the page asked for");
    }

    #[test]
    fn rejects_invented_urls() {
        let seen = "1. Jack | Hoa Hải Đường | Official Music Video - YouTube\n   https://www.youtube.com/watch?v=Bhg-Gw953b0\nmở youtube.com/@J97 giúp tôi\n* tab 1: Baby — https://www.youtube.com/watch?v=kffacxfA7G4";
        assert!(grounded_url("https://www.youtube.com/watch?v=Bhg-Gw953b0", seen));
        assert!(grounded_url("youtube.com", seen), "home pages are fine");
        assert!(!grounded_url("https://www.manchester", seen), "not a domain");
        assert!(!grounded_url("https://www.youtube.com/watch?v=ZsH7Yz9vK6M", seen), "made-up video id");
        assert!(!grounded_url("https://www.youtube.com/@J97officialmusic/videos?si=x", seen), "made-up channel path");
        assert!(grounded_url("https://www.youtube.com/@J97", seen), "path the user typed");
        assert!(grounded_url("https://www.youtube.com/results?search_query=baby", ""), "a site's search page");
        assert!(grounded_url("https://vi.wikipedia.org/wiki/Đà_Nẵng", "https://vi.wikipedia.org/wiki/%C4%90%C3%A0_N%E1%BA%B5ng"), "percent-encoded in results");

        let refusal = ungrounded("browser_open", &json!({"url":"https://www.youtube.com/watch?v=ZsH7Yz9vK6M"}), seen).unwrap();
        assert!(refusal.contains("- https://www.youtube.com/watch?v=Bhg-Gw953b0"), "the real link of the same site is offered: {refusal}");
        assert!(!refusal.contains("kffacxfA7G4"), "not the song already playing: {refusal}");
        assert!(ungrounded("browser_open", &json!({"index": 3}), seen).is_none() && ungrounded("web_search", &json!({"query":"x"}), seen).is_none());

        assert_eq!(unverified_links("Link: https://www.youtube.com/watch?v=ZsH7Yz9vK6M.", seen), vec!["https://www.youtube.com/watch?v=ZsH7Yz9vK6M"]);
        assert!(unverified_links("Xem tại https://www.youtube.com/watch?v=Bhg-Gw953b0", seen).is_empty());
    }

    // ───── Live tests: a local Ollama with qwen3.5:2b (and SearXNG where noted) ─────

    /// One model round with the tools the app offers Agent (web on, no folder): (tool calls, text).
    async fn ask(messages: &[Value], temperature: f64) -> (Vec<Value>, String) {
        // LIM_AGENT_MODEL tries another model, like the other live tests.
        let model = std::env::var("LIM_AGENT_MODEL").unwrap_or_else(|_| "qwen3.5:4b".into());
        let body = json!({"model":model,"stream":false,"tools":crate::agent::turn_tools("agent", true, false),"messages":messages,"options":{"temperature":temperature,"num_ctx":8192,"num_predict":2048}});
        let reply: Value = reqwest::Client::new().post("http://127.0.0.1:11434/api/chat").json(&body).send().await.unwrap().json().await.unwrap();
        (reply["message"]["tool_calls"].as_array().cloned().unwrap_or_default(), reply["message"]["content"].as_str().unwrap_or_default().to_string())
    }

    /// A small agent loop like agent_loop: refuses invented URLs, reminds once when the model
    /// stops without opening, runs web_search for real, and returns the first page it opens.
    async fn open_something(mut messages: Vec<Value>, mut seen: String, temperature: f64) -> (Option<String>, String) {
        let web = client().unwrap();
        let mut reminded = false;
        for _ in 0..6 {
            let (calls, text) = ask(&messages, temperature).await;
            if calls.is_empty() {
                if reminded {
                    break;
                }
                reminded = true;
                messages.push(json!({"role":"assistant","content":text}));
                messages.push(json!({"role":"user","content":OPEN_REMINDER}));
                continue;
            }
            messages.push(json!({"role":"assistant","content":text,"tool_calls":calls}));
            for call in calls {
                let (tool, args) = (call["function"]["name"].as_str().unwrap_or_default().to_string(), arguments(&call));
                let result = match ungrounded(&tool, &args, &seen) {
                    Some(refusal) => format!("Lỗi: {refusal}"),
                    None if tool == "browser_open" && !arg(&args, "url").is_empty() => return (Some(arg(&args, "url").to_string()), seen),
                    None if tool == "web_search" => run(&web, &tool, &args, 3_000, None, "agent").await.unwrap_or_else(|e| format!("Lỗi: {e}")),
                    None => "Trang chưa đọc được; hãy dùng web_search để lấy link.".to_string(),
                };
                println!("  {tool} {args} -> {}", result.chars().take(90).collect::<String>().replace('\n', " | "));
                if !result.starts_with("Lỗi") {
                    seen.push('\n');
                    seen.push_str(&result);
                }
                messages.push(json!({"role":"tool","tool_name":tool,"content":result}));
            }
        }
        (None, seen)
    }

    fn turn(history: &[(&str, &str)], prompt: &str, recent: &str, refers: bool) -> Vec<Value> {
        let mut messages = vec![json!({"role":"system","content":format!("You are a helpful assistant.\n\n{}", instructions(true, ""))})];
        for (user, answer) in history {
            messages.push(json!({"role":"user","content":user}));
            messages.push(json!({"role":"assistant","content":answer}));
        }
        messages.push(json!({"role":"user","content":prompt}));
        let mut messages = focus_messages(messages, refers);
        messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"recent_context","arguments":{}}}]}));
        messages.push(json!({"role":"tool","tool_name":"recent_context","content":recent}));
        messages
    }

    #[tokio::test]
    #[ignore = "Requires a running local Ollama; LIM_AGENT_MODEL (default qwen3.5:4b)"]
    async fn picks_browser_tools() {
        for (prompt, expected) in [("Mở trang vnexpress.net trên trình duyệt giúp tôi", "browser_open"), ("Mở trình duyệt và tìm kiếm giá vàng hôm nay", "browser_search"), ("Mở tab mới vào trang wikipedia.org", "browser_open")] {
            let (calls, text) = ask(&[json!({"role":"system","content":instructions(true, "")}), json!({"role":"user","content":prompt})], 0.0).await;
            let names: Vec<String> = calls.iter().map(|c| format!("{}({})", c["function"]["name"].as_str().unwrap_or(""), arguments(c))).collect();
            println!("{prompt} -> {names:?}");
            assert!(calls.iter().any(|c| c["function"]["name"] == expected), "{prompt}: {names:?} {text}");
        }
    }

    /// A song used to open with a made-up video id; it must come from the search results.
    #[tokio::test]
    #[ignore = "Requires local Ollama and SearXNG; LIM_AGENT_MODEL (default qwen3.5:4b)"]
    async fn opens_song_from_search_results() {
        for prompt in ["mở bài hoa hải đường của j97 trên youtube đi", "hãy mở bài gội đầu của thắng ngọt trên youtube"] {
            let (opened, seen) = open_something(turn(&[], prompt, "", false), prompt.to_string(), 0.0).await;
            println!("{prompt} => {opened:?}");
            let url = opened.expect("model never opened a page");
            assert!(url.contains("youtube.com/watch") || url.contains("youtube.com/results"), "{url}");
            assert!(grounded_url(&url, &seen), "{url}");
        }
    }

    /// The "Baby" session: the previous turn found a song, the user says "hãy mở cho tôi đi".
    #[tokio::test]
    #[ignore = "Requires a running local Ollama; LIM_AGENT_MODEL (default qwen3.5:4b)"]
    async fn follow_up_opens_the_next_song() {
        let previous = message(json!([{"tool": "web_search", "status": "done", "output": "1. DJ Snake ft. Justin Bieber - Let Me Love You (Official Video)\n   https://www.youtube.com/watch?v=_yW-L4jynsM\n2. DJ Snake - Let Me Love You ft. Justin Bieber (Lyrics)\n   https://www.youtube.com/watch?v=SMs0GnYze34"}]));
        let history = [("hãy mở let me love you trên youtube đi", "Video **Let Me Love You** của **DJ Snake**: https://www.youtube.com/watch?v=VQq6gJ70X5k")];
        for prompt in ["hãy mở cho tôi đi", "mở bài đó đi"] {
            let recent = recent_context(std::slice::from_ref(&previous), "* tab 1: Justin Bieber - Baby ft. Ludacris - YouTube — https://www.youtube.com/watch?v=kffacxfA7G4", prompt, true);
            let (opened, _) = open_something(turn(&history, prompt, &recent, true), format!("{prompt}\n{recent}"), 0.0).await;
            println!("{prompt} => {opened:?}");
            let url = opened.unwrap_or_default();
            assert!(url.contains("_yW-L4jynsM") || url.contains("SMs0GnYze34"), "{prompt}: {url}");
        }
    }

    /// "đổi sang bài call me maybe đi" while Ghost plays: a real, different video (3 tries).
    #[tokio::test]
    #[ignore = "Requires local Ollama and SearXNG; LIM_AGENT_MODEL (default qwen3.5:4b)"]
    async fn switches_to_another_song() {
        let prompt = "đổi sang bài call me maybe đi";
        let recent = recent_context(&[], "* tab 3: Justin Bieber - Ghost (Official Video) - YouTube — https://www.youtube.com/watch?v=ygtD4MmCWZA", prompt, false);
        let history = [("mở bài ghost của justin trên youtube", "Đã mở **Justin Bieber - Ghost (Official Video)** trong trình duyệt bên cạnh.")];
        let mut passed = 0;
        for attempt in 0..3 {
            let (opened, seen) = open_something(turn(&history, prompt, &recent, false), format!("{prompt}\n{recent}"), 0.7).await;
            let url = opened.unwrap_or_default();
            let ok = (url.contains("youtube.com/watch") || url.contains("youtube.com/results")) && grounded_url(&url, &seen) && !url.contains("ygtD4MmCWZA");
            println!("attempt {attempt}: {url:?} ok={ok}");
            passed += ok as usize;
        }
        assert!(passed >= 2, "only {passed}/3 attempts opened another real song");
    }

    /// "thôi mở bài 2002 đi" right after Call Me Maybe: the first call must not mix them (8 tries).
    #[tokio::test]
    #[ignore = "Requires a running local Ollama; LIM_AGENT_MODEL (default qwen3.5:4b)"]
    async fn new_song_is_not_mixed_with_the_previous_one() {
        let prompt = "thôi mở bài 2002 đi";
        let previous = message(json!([{"tool": "web_search", "status": "done", "output": "1. Carly Rae Jepsen - Call Me Maybe - YouTube\n   https://www.youtube.com/watch?v=fWNaR-rxAic"}]));
        let recent = recent_context(&[previous], "* tab 1: Carly Rae Jepsen - Call Me Maybe - YouTube — https://www.youtube.com/watch?v=fWNaR-rxAic", prompt, false);
        let history = [("mở bài call me maybe trên youtube đi", "Đã mở **Carly Rae Jepsen - Call Me Maybe** trong trình duyệt bên cạnh.")];
        let mut mixed = 0;
        for attempt in 0..8 {
            let mut messages = turn(&history, prompt, &recent, false);
            let (mut calls, _) = ask(&messages, 0.7).await;
            if calls.is_empty() {
                messages.push(json!({"role":"user","content":ACT_REMINDER}));
                calls = ask(&messages, 0.7).await.0;
            }
            let first = calls.first().map(|c| format!("{} {}", c["function"]["name"].as_str().unwrap_or(""), arguments(c))).unwrap_or_default();
            let is_mixed = ["call me", "carly", "jepsen", "fwnar-rxaic"].iter().any(|old| first.to_lowercase().contains(old));
            mixed += is_mixed as usize;
            println!("attempt {attempt}: {first} (mixed: {is_mixed})");
        }
        assert!(mixed <= 1, "{mixed}/8 attempts mixed the new song with Call Me Maybe");
    }
