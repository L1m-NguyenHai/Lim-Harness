//! Folding old messages into a summary when the context fills up.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn compact_with_events(runtime: &Runtime, session_id: &str, model: &str, context_size: usize, settings: &InferenceSettings, info: Option<&Value>, force: bool, channel: &Channel<Value>, run: &str, session: &str, sequence: &mut u64) {
    if !needs_compaction(runtime, session_id, context_size, settings, force).unwrap_or(false) {
        return;
    }
    let _ = emit(channel, run, session, sequence, json!({"type":"compacting"}));
    let event = match compact(runtime, session_id, model, context_size, settings, info, force).await {
        Ok(Some(count)) => json!({"type":"compacted","count":count}),
        Ok(None) => json!({"type":"compacted","count":0}),
        // Compaction is best effort: the turn continues with the rolling window.
        Err(error) => json!({"type":"notice","notice":format!("Không thu gọn được hội thoại ({error}); dùng các tin gần nhất vừa context.")}),
    };
    let _ = emit(channel, run, session, sequence, event);
}

/// Conversation after the summary, in the form the model sees it.
pub(crate) fn compactable(runtime: &Runtime, session: &str) -> Result<(Option<String>, Vec<Message>), String> {
    let (summary, until) = runtime.store.session_summary(session)?;
    Ok((summary, conversation(after_summary(runtime.store.messages(session)?, until.as_deref()))))
}

pub(crate) fn needs_compaction(runtime: &Runtime, session: &str, context_size: usize, settings: &InferenceSettings, force: bool) -> Result<bool, String> {
    let (summary, messages) = compactable(runtime, session)?;
    if messages.len() < 4 {
        return Ok(false);
    }
    let used = summary.as_deref().map_or(0, |s| estimate_tokens(&summary_block(s))) + messages.iter().map(|m| estimate_tokens(&m.text)).sum::<usize>();
    Ok(force || used * 100 > input_budget(context_size, settings) * COMPACT_AT_PERCENT)
}

/// Summarizes the oldest turns with the session's own model and stores the rolling summary.
/// The newest turns (about KEEP_RECENT_PERCENT of the input budget, at least the last turn)
/// stay verbatim. Returns how many messages were folded into the summary.
pub(crate) async fn compact(runtime: &Runtime, session: &str, model: &str, context_size: usize, settings: &InferenceSettings, info: Option<&Value>, force: bool) -> Result<Option<usize>, String> {
    let (summary, messages) = compactable(runtime, session)?;
    let budget = input_budget(context_size, settings);
    // Cut so the kept tail starts at a user message and holds at least one full turn.
    let mut cut = messages.len();
    let mut kept = 0;
    while cut > 0 {
        let cost = estimate_tokens(&messages[cut - 1].text);
        if messages.len() - cut >= 2 && (kept + cost) * 100 > budget * KEEP_RECENT_PERCENT {
            break;
        }
        kept += cost;
        cut -= 1;
    }
    let last_turn = messages.iter().rposition(|m| m.role == "user").unwrap_or(0);
    cut = cut.min(last_turn);
    while cut > 0 && messages[cut].role != "user" {
        cut -= 1;
    }
    // The summarizer must fit too: drop whole turns from the end of the chunk until it does.
    let transcript = |end: usize| messages[..end].iter().map(|m| format!("{}: {}", if m.role == "user" { "Người dùng" } else { "Lim" }, m.text.trim())).collect::<Vec<_>>().join("\n\n");
    let room = context_size.saturating_sub(512 + 400 + summary.as_deref().map_or(0, estimate_tokens));
    while cut >= 2 && estimate_tokens(&transcript(cut)) > room {
        cut -= 1;
        while cut > 0 && messages[cut].role != "user" {
            cut -= 1;
        }
    }
    if cut < 2 {
        return if force { Err("Chưa có đủ lượt cũ để thu gọn".into()) } else { Ok(None) };
    }
    let previous = summary.as_deref().filter(|s| !s.trim().is_empty()).map(|s| format!("Tóm tắt trước đó:\n{s}\n\n")).unwrap_or_default();
    let mut request = json!({
        "model": model,
        "stream": false,
        "messages": [
            {"role":"system","content":"Bạn tóm tắt hội thoại cho trợ lý Lim để dùng làm ngữ cảnh. Viết bằng tiếng Việt, tối đa khoảng 200 từ, dạng gạch đầu dòng ngắn. Giữ: mục tiêu và yêu cầu của người dùng, thông tin và quyết định quan trọng, tên riêng, số liệu, việc còn dang dở. Gộp với tóm tắt trước đó nếu có. Không thêm thông tin mới, không chào hỏi."},
            {"role":"user","content":format!("{previous}Phần hội thoại cần gộp vào tóm tắt:\n{}", transcript(cut))}
        ],
        "options": {"num_ctx": context_size, "num_predict": 512, "temperature": 0.3}
    });
    // Thinking adds nothing to a summary; only models that support it accept the flag.
    if info.is_some_and(|info| info["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "thinking"))) {
        request["think"] = json!(false);
    }
    let response = runtime.client.post(format!("{OLLAMA}/api/chat")).json(&request).timeout(Duration::from_secs(180)).send().await.map_err(|_| "không kết nối được Ollama")?;
    if !response.status().is_success() {
        return Err(format!("Ollama trả HTTP {}", response.status()));
    }
    let body: Value = response.json().await.map_err(|_| "phản hồi không hợp lệ")?;
    let text = body["message"]["content"].as_str().unwrap_or_default().trim().to_string();
    if text.is_empty() {
        return Err("model không trả bản tóm tắt".into());
    }
    runtime.store.set_session_summary(session, &text, &messages[cut - 1].id)?;
    Ok(Some(cut))
}

#[cfg(test)]
mod compaction_tests {
    use super::*;
    fn store_with_turns(turns: &[(&str, &str)]) -> (Runtime, String, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("lim-compact-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let session = runtime.store.create_session().unwrap().id;
        for (question, answer) in turns {
            let run = Uuid::new_v4().to_string();
            let (_, mut assistant) = runtime.store.begin(&session, &run, "qwen3.5:2b", question).unwrap();
            assistant.text = answer.to_string();
            runtime.store.finish(&session, &assistant, "completed", None).unwrap();
        }
        (runtime, session, dir)
    }
    #[test]
    fn compaction_threshold() {
        let settings = InferenceSettings::default();
        let (short, session, dir) = store_with_turns(&[("hi", "Chào bạn"), ("khỏe không", "Khỏe")]);
        assert!(!needs_compaction(&short, &session, 4096, &settings, false).unwrap());
        drop(short);
        let _ = std::fs::remove_dir_all(dir);
        // 4K window, 2.048 output: input budget ~1.700 tokens; 6 turns of ~600 bytes pass 75%.
        let long = "Nội dung khá dài về kế hoạch dự án Lim Harness. ".repeat(12);
        let turns: Vec<(&str, &str)> = (0..6).map(|_| (long.as_str(), long.as_str())).collect();
        let (runtime, session, dir) = store_with_turns(&turns);
        assert!(needs_compaction(&runtime, &session, 4096, &settings, false).unwrap());
        assert!(!needs_compaction(&runtime, &session, 131072, &settings, false).unwrap());
        drop(runtime);
        let _ = std::fs::remove_dir_all(dir);
    }
    /// Live: `cargo test --lib compacts_with_local_model -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn compacts_with_local_model() {
        let facts = [
            ("Tên dự án của tôi là Lim Harness, viết bằng Tauri.", "Đã ghi nhận: Lim Harness dùng Tauri."),
            ("Hạn nộp đồ án là ngày 20 tháng 12.", "Đã ghi nhận hạn nộp 20/12."),
            ("Tôi muốn bộ nhớ dùng Obsidian vault.", "Được, bộ nhớ sẽ đọc từ Obsidian vault."),
            ("Model chính là qwen3.5:2b qua Ollama.", "Đã ghi nhận model qwen3.5:2b."),
            ("Giao diện tối giản, màu xanh lá.", "Đã ghi nhận giao diện tối giản xanh lá."),
            ("Giờ hãy nhắc lại hạn nộp giúp tôi.", "Hạn nộp là 20/12."),
        ];
        let padded: Vec<(String, String)> = facts.iter().map(|(q, a)| (format!("{q} {}", "Ghi chú thêm. ".repeat(25)), a.to_string())).collect();
        let turns: Vec<(&str, &str)> = padded.iter().map(|(q, a)| (q.as_str(), a.as_str())).collect();
        let (runtime, session, dir) = store_with_turns(&turns);
        let settings = InferenceSettings::default();
        let info = tauri::async_runtime::block_on(model_show(&runtime, "qwen3.5:2b"));
        let folded = tauri::async_runtime::block_on(compact(&runtime, &session, "qwen3.5:2b", 4096, &settings, info.as_ref(), false)).unwrap();
        let (summary, until) = runtime.store.session_summary(&session).unwrap();
        let kept = after_summary(runtime.store.messages(&session).unwrap(), until.as_deref());
        println!("folded {folded:?} messages, kept {} verbatim\nsummary:\n{}", kept.len(), summary.clone().unwrap_or_default());
        assert!(folded.unwrap_or(0) >= 2 && summary.is_some());
        assert!(kept.len() >= 2 && kept[0].role == "user", "newest turns stay verbatim, starting at a question");
        drop(runtime);
        let _ = std::fs::remove_dir_all(dir);
    }
}
