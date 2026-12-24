//! One chat turn: start, continue, cancel, and generating the answer (chat or agent).
use super::*;

#[tauri::command]
pub async fn start_turn(
    state: State<'_, Arc<Runtime>>,
    chatgpt: State<'_, ChatGpt>,
    ner: State<'_, crate::ner::Ner>,
    view: Webview,
    session_id: String,
    text: String,
    model: String,
    cloud_approval_id: Option<String>,
    reasoning_effort: Option<String>,
    images: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<String, String> {
    let text = text.trim().to_string();
    let images = crate::images::from_data_urls(&images.unwrap_or_default())?;
    let model = model.trim().to_string();
    if model.is_empty() || model.len() > 200 || model.contains(['\r', '\n']) {
        return Err("Chọn model hợp lệ trước khi gửi".into());
    }
    let cloud = if let Some(slug) = model.strip_prefix(chatgpt::MODEL_PREFIX) {
        chatgpt::main_view(&view)?;
        if slug.is_empty() || !slug.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)) {
            return Err("Chọn model ChatGPT trong danh sách trước khi gửi.".into());
        }
        let approved = cloud_approval_id.as_deref().ok_or("Hãy kiểm tra nội dung trước khi gửi tới ChatGPT.")?;
        chatgpt::validate_effort(reasoning_effort.as_deref())?;
        let access = chatgpt.plan_access()?.ok_or("Kết nối lại gói ChatGPT trong Cookbook.")?;
        let outgoing = ner.approved(&state, approved, &session_id, &model, reasoning_effort.as_deref(), &text).await?;
        Some(CloudTurn { access, outgoing, reasoning_effort })
    } else {
        if cloud_approval_id.is_some() || reasoning_effort.is_some() {
            return Err("Bản xem trước và mức suy luận này chỉ áp dụng cho model ChatGPT.".into());
        }
        None
    };
    let model_guard = if cloud.is_none() { Some(state.foreground_read().await?) } else { None };
    let (context_size, settings) = state.store.session_config(&session_id)?;
    // Memory writing reads the turn again with a model; that stays on this machine.
    let memory_target = if crate::privacy::on_ollama(&model) { crate::memory_runtime::capture_target(&state)? } else { None };
    // Message size in bytes: what the window can hold (~3 bytes/token), capped at 8.000.

    let maximum = if cloud.is_some() { 8000 } else { message_limit_bytes(context_size, &settings) };
    if maximum == 0 {
        return Err(format!("Context {context_size} không còn chỗ cho tin nhắn sau khi dành {} token output và system prompt. Giảm output/system prompt hoặc tăng context.",settings.output_reserve()));
    }
    if text.is_empty() || text.len() > maximum {
        let tools = if settings.code_mode || settings.agent_mode { " (Agent/Code dành thêm chỗ cho hướng dẫn công cụ)" } else { "" };
        return Err(format!("Tin nhắn dài {} byte, vượt giới hạn {maximum} byte UTF-8 với context {context_size}{tools}. Rút gọn nội dung, đặt tài liệu dài vào thư mục làm việc để Agent/Code đọc, hoặc tăng context trong Cài đặt.", text.len()));
    }
    if !images.is_empty() {
        if cloud.is_some() {
            return Err("ChatGPT chưa nhận ảnh trong Lim. Gỡ ảnh, hoặc chọn một model Ollama đọc được ảnh.".into());
        }
        if crate::privacy::online(&model) {
            // Kept with the message for the person to see; the model gets the text read from them.
            if !crate::image_text::has_text(&text) {
                return Err(online_images_refused(&model, &models_with(&state, "vision").await));
            }
        } else if !crate::images::reads_images(model_show(&state, &model).await.as_ref()) {
            let models = models_with(&state, "vision").await;
            return Err(if models.is_empty() {
                format!("Model {model} không đọc được ảnh và máy chưa có model nào đọc được ảnh. Hãy cài một model có vision, ví dụ qwen3.5:4b, rồi chọn model đó.")
            } else {
                format!("Model {model} không đọc được ảnh. Hãy đổi sang model có vision: {}.", models.join(", "))
            });
        }
        if !crate::privacy::online(&model) {
            new_message_fits(&text, images.len(), context_size, &settings)?;
        }
    }
    let run_id = Uuid::new_v4().to_string();
    let (cancel, receiver) = watch::channel(false);
    let (user, assistant) = {
        let mut active = state.active.lock().map_err(|_| "Runtime không khả dụng")?;
        if active.contains_key(&session_id) {
            return Err("Phiên này đang có một lượt chạy".into());
        }
        let messages = state.store.begin_turn(
            &session_id,
            &run_id,
            &model,
            &text,
            memory_target.as_ref(),
            &images,
        )?;
        active.insert(
            session_id.clone(),
            ActiveRun {
                id: run_id.clone(),
                cancel,
            },
        );
        messages
    };
    let mut sequence = 0;
    if let Err(error) = emit(
        &on_event,
        &run_id,
        &session_id,
        &mut sequence,
        json!({"type":"started","message":assistant,"userMessage":user}),
    ) {
        let persisted = state
            .store
            .finish(&session_id, &assistant, "failed", Some(&error));
        state
            .active
            .lock()
            .map_err(|_| "Runtime không khả dụng")?
            .remove(&session_id);
        persisted?;
        return Err(error);
    }
    let runtime = Arc::clone(state.inner());
    let returned = run_id.clone();
    tauri::async_runtime::spawn(async move {
        run_turn(
            runtime,
            session_id,
            run_id,
            model,
            Some(text),
            context_size,
            settings,
            assistant,
            on_event,
            sequence,
            receiver,
            model_guard,
            memory_target,
            cloud,
        )
        .await;
    });
    Ok(returned)
}

/// Continues an answer that stopped at the output limit in a new run with a fresh budget.
#[tauri::command]
pub async fn continue_turn(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    message_id: String,
    model: String,
    on_event: Channel<Value>,
) -> Result<String, String> {
    let model_guard = state.foreground_read().await?;
    let memory_target = state.store.memory_turn_target(&message_id)?;
    let model = model.trim().to_string();
    if model.starts_with(chatgpt::MODEL_PREFIX) {
        return Err("Gửi một tin nhắn mới để tiếp tục với ChatGPT.".into());
    }
    if model.is_empty() || model.len() > 200 || model.contains(['\r', '\n']) {
        return Err("Chọn model Ollama hợp lệ trước khi tiếp tục".into());
    }
    let (context_size, settings) = state.store.session_config(&session_id)?;
    let run_id = Uuid::new_v4().to_string();
    let (cancel, receiver) = watch::channel(false);
    let assistant = {
        let mut active = state.active.lock().map_err(|_| "Runtime không khả dụng")?;
        if active.contains_key(&session_id) {
            return Err("Phiên này đang có một lượt chạy".into());
        }
        let assistant = state
            .store
            .begin_continue(&session_id, &run_id, &message_id, &model)?;
        active.insert(
            session_id.clone(),
            ActiveRun {
                id: run_id.clone(),
                cancel,
            },
        );
        assistant
    };
    let mut sequence = 0;
    if let Err(error) = emit(
        &on_event,
        &run_id,
        &session_id,
        &mut sequence,
        json!({"type":"started","message":assistant}),
    ) {
        let persisted = state
            .store
            .finish(&session_id, &assistant, "truncated", None);
        state
            .active
            .lock()
            .map_err(|_| "Runtime không khả dụng")?
            .remove(&session_id);
        persisted?;
        return Err(error);
    }
    let runtime = Arc::clone(state.inner());
    let returned = run_id.clone();
    tauri::async_runtime::spawn(async move {
        run_turn(
            runtime,
            session_id,
            run_id,
            model,
            None,
            context_size,
            settings,
            assistant,
            on_event,
            sequence,
            receiver,
            Some(model_guard),
            memory_target,
            None,
        )
        .await;
    });
    Ok(returned)
}

#[tauri::command]
pub fn cancel_turn(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    run_id: String,
) -> Result<bool, String> {
    let active = state.active.lock().map_err(|_| "Runtime không khả dụng")?;
    if let Some(run) = active.get(&session_id) {
        if run.id == run_id {
            return Ok(run.cancel.send(true).is_ok());
        }
    }
    Ok(false)
}

pub(crate) struct CloudTurn {
    access: PlanAccess,
    outgoing: String,
    reasoning_effort: Option<String>,
}

/// Runs `fut` for at most `limit` plus the time `waited()` reports (approval waits), checked again
/// at each deadline. None when the time ran out first.
pub(crate) async fn with_turn_limit<F: std::future::Future>(limit: Duration, waited: impl Fn() -> Duration, fut: F) -> Option<F::Output> {
    let started = tokio::time::Instant::now();
    tokio::pin!(fut);
    loop {
        let deadline = started + limit + waited();
        tokio::select! {
            output = &mut fut => return Some(output),
            _ = tokio::time::sleep_until(deadline) => {
                if started + limit + waited() <= tokio::time::Instant::now() {
                    return None;
                }
            }
        }
    }
}

pub(crate) async fn run_turn(
    runtime: Arc<Runtime>,
    session: String,
    run: String,
    model: String,
    text: Option<String>,
    context_size: usize,
    settings: InferenceSettings,
    mut assistant: Message,
    channel: Channel<Value>,
    mut sequence: u64,
    mut cancelled: watch::Receiver<bool>,
    _model_guard: Option<OwnedRwLockReadGuard<()>>,
    memory_target: Option<(String, String)>,
    cloud: Option<CloudTurn>,
) {
    // A continuation starts from the saved partial answer and reasoning.
    let mut content = assistant.text.clone();
    let mut thinking = assistant.thinking.clone().unwrap_or_default();
    let mut metrics: Option<crate::storage::ChatMetrics> = assistant.metrics.clone();
    let agent = crate::agent::agents::select(&settings);
    let (context_size, settings) = agent.fit(context_size, settings);
    let waited = || runtime.waited(&run);
    let result = if *cancelled.borrow() {
        Err("__cancelled__".into())
    } else {
        tokio::select! {
            _=cancelled.changed()=>Err("__cancelled__".into()),
            result=with_turn_limit(agent.turn_limit, waited, async {
                if let Some(cloud) = &cloud {
                    let slug = model.strip_prefix(chatgpt::MODEL_PREFIX).ok_or("Model ChatGPT không hợp lệ.")?;
                    // The answer speaks in placeholders; real values are put back here, on the machine.
                    let mut restore = runtime.privacy.shield.restorer(&session);
                    let request = json!({"messages": [{"role": "user", "content": cloud.outgoing}]});
                    runtime.store.save_sent(&run, &runtime.privacy.shield.sent(&session, &request))?;
                    let mut answered = false;
                    cloud.access.respond(slug, &cloud.outgoing, cloud.reasoning_effort.as_deref(), |delta| {
                        if !std::mem::replace(&mut answered, true) {
                            runtime.store.sent_answered(&run)?;
                        }
                        let delta = restore.push_content(delta);
                        content.push_str(&delta);
                        emit(&channel, &run, &session, &mut sequence, json!({"type":"text_delta","delta":delta}))
                    }).await?;
                    let tail = restore.finish_content();
                    if !tail.is_empty() {
                        content.push_str(&tail);
                        emit(&channel, &run, &session, &mut sequence, json!({"type":"text_delta","delta":tail}))?;
                    }
                    return Ok(false);
                }
                match &text {
                    Some(text) => generate(&runtime,&session,&run,&model,text,context_size,&settings,&mut assistant,&channel,&mut sequence,&mut content,&mut thinking,&mut metrics).await,
                    None if agent.base == "code" => continue_code(&runtime,&session,&run,&model,context_size,&settings,&mut assistant,&channel,&mut sequence,&mut content,&mut thinking,&mut metrics).await,
                    None => continue_generate(&runtime,&session,&run,&model,context_size,&settings,&mut assistant,&channel,&mut sequence,&mut content,&mut thinking,&mut metrics).await,
                }
            })=>result.unwrap_or_else(||Err(format!("Lượt chạy vượt quá {} phút và đã dừng.", agent.turn_limit.as_secs() / 60))),
        }
    };
    assistant.text = content;
    assistant.thinking = if thinking.trim().is_empty() {
        None
    } else {
        Some(thinking)
    };
    assistant.metrics = metrics;
    assistant.model = Some(model.clone());
    let (status, error) = match result {
        Ok(false) => ("completed", None),
        Ok(true) => ("truncated", None),
        Err(e) if e == "__cancelled__" => ("cancelled", None),
        Err(e) => ("failed", Some(e)),
    };
    assistant.status = Some(status.into());
    if status == "completed" && cloud.is_none() {
        crate::memory_runtime::note_usage(&runtime, &assistant);
    }
    let persisted = if cloud.is_some() {
        runtime.store.finish(&session, &assistant, status, error.as_deref())
    } else { crate::memory_runtime::finish_turn(
        &runtime,
        &session,
        &assistant,
        status,
        error.as_deref(),
        &model,
        context_size,
        // Code turns are not mined for memories (commands, test output, file contents).
        memory_target.filter(|_| agent.extract_memory),
    ) };
    if let Ok(mut wait) = runtime.approval_wait.lock() {
        wait.remove(&run);
    }
    if let Ok(mut active) = runtime.active.lock() {
        if active.get(&session).is_some_and(|a| a.id == run) {
            active.remove(&session);
        }
    }
    let event = match persisted {
        Ok(()) => json!({"type":status,"message":assistant,"error":error}),
        Err(e) => {
            json!({"type":"failed","message":assistant,"error":format!("Không lưu được kết quả: {e}"),"storageError":true})
        }
    };
    let _ = emit(&channel, &run, &session, &mut sequence, event);
}

/// Messages the model should see: answered turns plus the latest question. A question whose
/// answer is missing, empty, failed or cancelled is dropped with it, so the model never gets two
/// user turns in a row (which made it reason about "which question to answer").
pub(crate) fn conversation(messages: Vec<Message>) -> Vec<Message> {
    let messages: Vec<Message> = messages
        .into_iter()
        .filter(|m| m.source != "ui_preview")
        .collect();
    let usable = |m: &Message| {
        m.role == "assistant"
            && !m.text.trim().is_empty()
            && matches!(m.status.as_deref(), Some("completed" | "truncated"))
    };
    let last_user = messages.iter().rposition(|m| m.role == "user");
    let mut kept = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        let keep = if message.role == "user" {
            Some(index) == last_user || messages.get(index + 1).is_some_and(usable)
        } else {
            usable(message) && index > 0 && messages[index - 1].role == "user"
        };
        if keep && !message.text.is_empty() {
            kept.push(message.clone());
        }
    }
    kept
}

/// For an online model, a message that says what its images show needs neither the images nor
/// room for them.
pub(crate) fn words_for_images(mut messages: Vec<Message>, model: &str) -> Vec<Message> {
    if crate::privacy::online(model) {
        for message in messages.iter_mut().filter(|m| crate::image_text::has_text(&m.text)) {
            message.images = None;
        }
    }
    messages
}

pub(crate) fn bounded_history(messages: Vec<Message>, budget: usize) -> Vec<Value> {
    let mut selected = Vec::new();
    let mut remaining = budget;
    // Only the newest message with images sends them again (attach_images), so only it pays for
    // them; older ones keep their words and a note.
    let mut images_counted = false;
    for message in conversation(messages).into_iter().rev() {
        let has_images = message.images.unwrap_or(0) > 0;
        let text_only = estimate_tokens(&message.text) + 32;
        let mut send_images = has_images && !images_counted;
        let mut cost = if has_images && !send_images { text_only } else { message_tokens(&message) };
        // An earlier image that no longer fits: its words stay, so the answer about it is kept too
        // (a 4K Code turn has ~940 tokens of history, less than one image). The new message keeps
        // its images or the turn is refused.
        if send_images && cost > remaining && !selected.is_empty() {
            send_images = false;
            cost = text_only;
        }
        images_counted |= has_images;
        if cost > remaining {
            break;
        }
        remaining -= cost;
        let mut value = json!({"role":message.role,"content":message.text});
        if send_images {
            value["image_message"] = json!(message.id);
        } else if has_images {
            value["content"] = json!(format!("{}\n\n[Tin này có kèm ảnh; ảnh không được gửi lại ở lượt này.]", message.text));
        }
        selected.push(value);
    }
    selected.reverse();
    while selected.first().is_some_and(|m| m["role"] == "assistant") {
        selected.remove(0);
    }
    selected
}

/// Installed models whose `/api/show` capabilities include "tools".
pub(crate) async fn tool_models(runtime: &Runtime) -> Vec<String> {
    models_with(runtime, "tools").await
}

/// Installed models whose `/api/show` capabilities include `capability` ("tools", "vision").
pub(crate) async fn models_with(runtime: &Runtime, capability: &str) -> Vec<String> {
    let mut found = Vec::new();
    for name in runtime.ollama.model_names().await.unwrap_or_default() {
        let info = model_show(runtime, &name).await;
        if info.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == capability))) {
            found.push(name);
        }
    }
    found
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn generate(
    runtime: &Runtime,
    session: &str,
    run: &str,
    model: &str,
    text: &str,
    context_size: usize,
    settings: &InferenceSettings,
    assistant: &mut Message,
    channel: &Channel<Value>,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
) -> Result<bool, String> {
    generate_with(runtime, session, run, model, text, context_size, settings, assistant, channel, sequence, content, thinking, metrics, None).await
}

/// "Tiếp tục" on a code turn: the agent loop runs again on the last request, told what was done
/// (`agent::code_continuation`), instead of writing on in the chat without tools.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn continue_code(
    runtime: &Runtime,
    session: &str,
    run: &str,
    model: &str,
    context_size: usize,
    settings: &InferenceSettings,
    assistant: &mut Message,
    channel: &Channel<Value>,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
) -> Result<bool, String> {
    let messages = runtime.store.messages(session)?;
    let index = messages.iter().position(|m| m.id == assistant.id).ok_or("Không tìm thấy câu trả lời cần tiếp tục")?;
    let text = messages[..index].iter().rev().find(|m| m.role == "user").map(|m| m.text.clone()).ok_or("Không tìm thấy yêu cầu cần tiếp tục")?;
    let root = crate::agent::workspace_root(&settings.agent_workspace)?;
    let note = crate::agent::code_continuation(assistant.steps.as_deref().unwrap_or_default(), &root);
    // Code the model wrote into the chat is dropped: the work goes on in files.
    if crate::agent::guards::longest_block(content) >= 20 {
        content.clear();
        let _ = emit(channel, run, session, sequence, json!({"type":"text_reset","text":""}));
    }
    generate_with(runtime, session, run, model, &text, context_size, settings, assistant, channel, sequence, content, thinking, metrics, Some(note)).await
}

#[allow(clippy::too_many_arguments)]
async fn generate_with(
    runtime: &Runtime,
    session: &str,
    run: &str,
    model: &str,
    text: &str,
    context_size: usize,
    settings: &InferenceSettings,
    assistant: &mut Message,
    channel: &Channel<Value>,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
    continuation: Option<String>,
) -> Result<bool, String> {
    let info = model_show(runtime, model).await;
    let context_size = clamp_context(context_size, info.as_ref(), channel, run, session, sequence);
    // Auto-compaction: summarize older turns before they push the conversation out.
    if settings.auto_compact {
        compact_with_events(runtime, session, model, context_size, settings, info.as_ref(), false, channel, run, session, sequence).await;
    }
    let (summary, until) = runtime.store.session_summary(session)?;
    let mut system = system_with_summary(&settings.system_prompt, summary.as_deref());
    crate::agent::agents::check_project(settings)?;
    let agent = crate::agent::agents::select(settings);
    // An online model gets the project's rules in the system prompt. A small local one skipped
    // some of them there, behind the tools; right after the question it follows them.
    let rules = project_rules(context_size, settings);
    let online = crate::privacy::online(model);
    for part in [tool_instructions(settings), if online { rules.clone() } else { String::new() }] {
        if !part.is_empty() {
            system = format!("{system}\n\n{part}").trim().to_string();
        }
    }
    let mut history = Vec::new();
    if !system.is_empty() {
        history.push(json!({"role":"system","content":system}));
    }
    let mut history_budget = message_room(context_size, settings)
        .saturating_sub(summary.as_deref().map_or(0, |s| estimate_tokens(&summary_block(s))));
    let mut retrieved_context = None;
    // Notes get at most 4.500 bytes and never the room the new message needs.
    let memory_budget = history_budget.saturating_sub(estimate_tokens(text) + 16).saturating_mul(3).min(4_500);

    let path = crate::memory_runtime::memory_target(runtime)?;
    if !path.is_empty() {
        let config = crate::memory_runtime::settings(runtime, &path)?;
        let note_path = path.clone();
        let query = text.to_string();
        // Obsidian notes are searched only when the store is a vault; the app database has only memories.
        let result = if crate::memory::is_database(&path) {
            vault::VaultSearchResult::default()
        } else {
            tauri::async_runtime::spawn_blocking(move || vault::search_vault(&note_path, &query, 4))
                .await
                .map_err(|_| "Không đọc được bộ nhớ vault")??
        };
        let mut context_truncated = result.truncated;
        let mut hits = Vec::new();
        let mut memory_diagnostics = Vec::new();
        if config.enabled && config.use_memory {
            match crate::memory_runtime::recall_for_turn(runtime, &path, text).await {
                Ok(memories) => {
                    context_truncated |= memories.truncated || !memories.diagnostics.is_empty();
                    memory_diagnostics = memories.diagnostics;
                    let mut pinned_cost = 0usize;
                    for record in memories.records.iter().filter(|r| r.pinned) {
                        let hit = crate::memory_runtime::record_hit(record);
                        let mut next = hits.clone();
                        next.push(hit);
                        let cost = vault::memory_context(&next)
                            .len()
                            .saturating_sub(vault::memory_context(&hits).len());
                        if pinned_cost + cost <= memory_budget / 4 {
                            pinned_cost += cost;
                            hits = next;
                        } else {
                            context_truncated = true;
                        }
                    }
                    for record in memories.records.iter().filter(|r| !r.pinned).take(8) {
                        let mut next = hits.clone();
                        next.push(crate::memory_runtime::record_hit(record));
                        if vault::memory_context(&next).len() <= memory_budget {
                            hits = next;
                        } else {
                            context_truncated = true;
                        }
                    }
                }
                Err(error) => {
                    context_truncated = true;
                    memory_diagnostics.push(error);
                }
            }
        }
        for hit in &result.hits {
            let mut next = hits.clone();
            next.push(hit.clone());
            if vault::memory_context(&next).len() <= memory_budget {
                hits = next;
            } else {
                context_truncated = true;
            }
        }
        if !hits.is_empty() {
            // Keep full source records with the question in one user turn. Some
            // chat templates do not preserve two consecutive user messages.
            let context = vault::memory_context(&hits);
            history_budget = history_budget.saturating_sub(estimate_tokens(&context));
            retrieved_context = Some(context);
            assistant.sources = Some(hits.clone());
            runtime.store.save_sources(&assistant.id, &hits)?;

        }
        emit(
            channel,
            run,
            session,
            sequence,
            json!({"type":"memory_sources","sources":assistant.sources.clone().unwrap_or_default(),"truncated":context_truncated,"skippedFiles":result.skipped_files,"scannedFiles":result.scanned_files,"diagnostics":memory_diagnostics}),
        )?;
    }
    let mut transcript = bounded_history(words_for_images(after_summary(runtime.store.messages(session)?, until.as_deref()), model), history_budget);
    if !transcript
        .last()
        .is_some_and(|m| m["role"] == "user" && m["content"] == text)
    {
        return Err(format!("Tin nhắn mới không vừa context {context_size} token sau system prompt, phần dành cho câu trả lời và hướng dẫn công cụ; lượt đã dừng. Tăng context trong Cài đặt hoặc rút ngắn tin nhắn/tệp đính kèm."));
    }
    attach_images(&mut transcript, sight(model, info.as_ref()), |id| runtime.store.message_images(id))?;
    history.extend(transcript);
    if let Some(context) = retrieved_context {
        if let Some(last) = history.last_mut() {
            last["content"] = json!(format!("{context}\n\nCurrent user message:\n{text}"));
        }
    }
    if !online && !rules.is_empty() {
        if let Some(last) = history.last_mut() {
            last["content"] = json!(format!("{}\n\n{rules}", last["content"].as_str().unwrap_or_default()));
        }
    }
    let mut options = json!({"num_ctx":context_size,"temperature":settings.temperature,"top_p":settings.top_p,"top_k":settings.top_k,"repeat_penalty":settings.repeat_penalty});
    if let Some(seed) = settings.seed {
        options["seed"] = json!(seed);
    }
    // One output limit shared by thinking and answer; Ollama counts it exactly.
    options["num_predict"] = json!(settings.num_predict);
    agent.sampling(&mut options);
    let tools_capable = info.as_ref().is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "tools")));
    if agent.base == "code" && settings.agent_workspace.trim().is_empty() {
        return Err("Chế độ Code cần thư mục dự án. Chọn thư mục làm việc trong Cài đặt.".into());
    }
    if agent.base == "code" && !tools_capable {
        let models = tool_models(runtime).await;
        return Err(if models.is_empty() {
            format!("Model {model} chưa hỗ trợ gọi công cụ nên không dùng được chế độ Code. Hãy cài một model hỗ trợ gọi công cụ, ví dụ qwen3.5:4b.")
        } else {
            format!("Model {model} chưa hỗ trợ gọi công cụ nên không dùng được chế độ Code. Hãy đổi sang model hỗ trợ: {}.", models.join(", "))
        });
    }
    if agent.base == "agent" && !tools_capable {
        return Err(format!("Model {model} chưa hỗ trợ gọi công cụ. Chọn Chat để tiếp tục, hoặc chọn model hỗ trợ Agent."));
    }
    if tools_capable {
        let mut tools = agent.tools(settings.web_search, !settings.agent_workspace.is_empty(), crate::webext::shared().is_some(), crate::webext::tabs::wish(question_without_attachment(text)).is_some());
        offer_skills(settings, &mut tools);
        if let Some(note) = continuation {
            history.push(json!({"role":"assistant","content":"(Câu trả lời trước dừng vì hết giới hạn output.)"}));
            history.push(json!({"role":"user","content":note}));
        }
        return crate::agent::session::run_turn(runtime, session, run, model, history, options, tools, question_without_attachment(text), context_size, settings, info.as_ref(), assistant, channel, sequence, content, thinking, metrics, &agent).await;
    }
    let question = question_without_attachment(text);
    let shared_page = continuation.is_none() && crate::webext::wanted(question);
    if shared_page || settings.web_search && !question.is_empty() {
        let client = crate::agent::client()?;
        let (tool, args) = if shared_page { ("shared_page", json!({"question": question})) } else { crate::agent::session::chat_lookup(question) };
        let step = crate::agent::session::app_runs(&client, if shared_page { 4_000 } else { 1_500 }, tool, args, channel, run, session, sequence).await;
        if let Some(message) = history.last_mut() {
            let input = message["content"].as_str().unwrap_or_default();
            let result = step["output"].as_str().unwrap_or_default();
            message["content"] = json!(format!("[Dữ liệu tra cứu tham khảo]\n{result}\n[Kết thúc dữ liệu tra cứu]\n\n{input}"));
        }
        assistant.steps = Some(vec![step]);
    }
    let request = json!({"model":model,"messages":history,"stream":true,"options":options});
    let mut counts = Counts { thinking: 0, answer: 0, budget: settings.num_predict as u64, agent: false, tool_calls: Vec::new(), silence: Duration::from_secs(120) };
    let _ = emit(channel, run, session, sequence, counts.usage());
    let step = stream_chat(
        runtime,
        &request,
        assistant,
        channel,
        run,
        session,
        sequence,
        content,
        thinking,
        metrics,
        model,
        context_size,
        &mut counts,
    )
    .await?;
    let _ = emit(channel, run, session, sequence, counts.usage());
    crate::agent::session::outcome(step, content)
}

/// Whether the turn's model gets the images of earlier messages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sight {
    Sees,
    /// The model has no vision.
    Blind,
    /// An online model: the privacy shield cannot check an image, so none leaves the machine.
    Online,
}

pub(crate) fn sight(model: &str, info: Option<&Value>) -> Sight {
    if crate::privacy::online(model) {
        Sight::Online
    } else if crate::images::reads_images(info) {
        Sight::Sees
    } else {
        Sight::Blind
    }
}

/// Images sent to an online model: refused before the message is saved, so the session is not
/// left with an image that every later turn would carry.
pub(crate) fn online_images_refused(model: &str, vision_models: &[String]) -> String {
    let local: Vec<&str> = vision_models.iter().map(String::as_str).filter(|m| !crate::privacy::online(m)).collect();
    let choice = if local.is_empty() {
        "Hãy cài một model chạy trên máy có vision, ví dụ qwen3.5:4b, rồi chọn model đó.".to_string()
    } else {
        format!("Hãy chọn model chạy trên máy có vision: {}.", local.join(", "))
    };
    format!("Model online {model} không nhận ảnh: bộ lọc riêng tư không kiểm tra được nội dung ảnh nên ảnh không được gửi ra ngoài máy. {choice}")
}

/// Fills in the images of the message `bounded_history` marked `image_message`: the newest one
/// with images, when they fit. A model that does not get images has a note in the text instead.
pub(crate) fn attach_images(history: &mut [Value], reader: Sight, load: impl Fn(&str) -> Result<Vec<crate::images::Image>, String>) -> Result<(), String> {
    for message in history.iter_mut() {
        let Some(id) = message.as_object_mut().and_then(|m| m.remove("image_message")) else { continue };
        let note = if reader == Sight::Blind {
            "[Tin này có kèm ảnh, nhưng model hiện tại không đọc được ảnh nên ảnh không được gửi.]"
        } else if reader == Sight::Online {
            "[Tin này có kèm ảnh, nhưng ảnh không được gửi tới model online.]"
        } else {
            message["images"] = json!(load(id.as_str().unwrap_or_default())?.iter().map(|image| image.base64()).collect::<Vec<_>>());
            continue;
        };
        let text = message["content"].as_str().unwrap_or_default();
        message["content"] = json!(format!("{text}\n\n{note}"));
    }
    Ok(())
}

/// Refuses a new message (text plus images) that the turn could not keep whole.
pub(crate) fn new_message_fits(text: &str, images: usize, context_size: usize, settings: &InferenceSettings) -> Result<(), String> {
    let needed = estimate_tokens(text) + images * crate::images::IMAGE_TOKENS + 16;
    let room = message_room(context_size, settings);
    if needed <= room {
        return Ok(());
    }
    let tools = if settings.code_mode || settings.agent_mode { " (Agent/Code dành thêm chỗ cho hướng dẫn công cụ)" } else { "" };
    Err(format!("Tin nhắn kèm {images} ảnh cần khoảng {needed} token, nhưng context {context_size} chỉ còn {room} token cho tin nhắn{tools}. Tăng context trong Cài đặt (nên từ 8K) hoặc bớt ảnh."))
}

/// A new session's title: the question, or the attached file's name when there is no question.
pub(crate) fn session_title(text: &str) -> String {
    let question = question_without_attachment(text);
    let title = if !question.is_empty() {
        question
    } else {
        text.split_once("Tệp: ").and_then(|(_, rest)| rest.lines().next()).unwrap_or(text).trim()
    };
    title.chars().take(48).collect()
}

pub(crate) fn question_without_attachment(text: &str) -> &str {
    if text.starts_with("Tệp: ") { return ""; }
    text.split("\n\nTệp: ").next().unwrap_or_default().trim()
}

/// Continues an answer that stopped at the output limit, with a fresh output budget.
/// The reasoning so far is passed as a note; an answer already started is prefilled so
/// Ollama writes on from its last word.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn continue_generate(
    runtime: &Runtime,
    session: &str,
    run: &str,
    model: &str,
    context_size: usize,
    settings: &InferenceSettings,
    assistant: &mut Message,
    channel: &Channel<Value>,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
) -> Result<bool, String> {
    let info = model_show(runtime, model).await;
    let context_size = clamp_context(context_size, info.as_ref(), channel, run, session, sequence);
    let (summary, until) = runtime.store.session_summary(session)?;
    crate::memory_runtime::check_continuation_sources(runtime, assistant)?;
    let all = after_summary(runtime.store.messages(session)?, until.as_deref());
    let index = all.iter().position(|m| m.id == assistant.id).ok_or("Không tìm thấy câu trả lời cần tiếp tục")?;

    let prior: Vec<Message> = all.into_iter().take(index).collect();
    // Token budget: what is already written plus the conversation, the rest is new output.
    let capacity = context_size;
    // Qwen-style models (ChatML with <think>) can resume the reasoning itself: the prompt is
    // built raw and ends inside the open <think> block (or after it, inside the answer).
    let resume_thinking = info.as_ref().is_some_and(chatml_thinking);
    let mut system = system_with_summary(&settings.system_prompt, summary.as_deref());
    let carried_thinking = if resume_thinking {
        estimate_tokens(thinking)
    } else {
        // Other models: thinking off, the newest part of the draft passed as a note.
        let mut draft = thinking.trim();
        let limit = capacity; // bytes: about a third of the window in tokens
        if draft.len() > limit {
            let mut cut = draft.len() - limit;
            while !draft.is_char_boundary(cut) {
                cut += 1;
            }
            draft = &draft[cut..];
        }
        if !draft.is_empty() {
            let note = if content.trim().is_empty() {
                format!("Ghi chú suy nghĩ nháp của trợ lý cho câu hỏi cuối (đã dừng vì hết token). Dùng nếu hữu ích, rồi trả lời trực tiếp:
{draft}")
            } else {
                format!(
                    "Ghi chú suy nghĩ của trợ lý cho câu hỏi cuối:
{draft}"
                )
            };
            system = if system.is_empty() {
                note
            } else {
                format!(
                    "{system}

{note}"
                )
            };
        }
        0
    };
    let mut history = Vec::new();
    if !system.is_empty() {
        history.push(json!({"role":"system","content":system}));
    }
    let mut carried = estimate_tokens(&system) + carried_thinking + estimate_tokens(content) + 256;
    let mut retrieved_context = None;
    if let Some(hits) = assistant.sources.as_ref().filter(|hits| !hits.is_empty()) {
        let context = vault::memory_context(hits);
        carried += estimate_tokens(&context);
        retrieved_context = Some(context);

    }
    // Keep room for a useful amount of output, then give the continuation whatever is left.
    let wanted_output = settings.num_predict.min(512);
    let mut transcript = bounded_history(words_for_images(prior, model), capacity.saturating_sub(carried + wanted_output));
    if !transcript.last().is_some_and(|m| m["role"] == "user") {
        return Err("Không đủ context để tiếp tục câu trả lời này. Tăng Context window (ví dụ 8K) rồi bấm Tiếp tục.".into());
    }
    // The raw prompt used to resume thinking has no place for images.
    let reader = if resume_thinking { Sight::Blind } else { sight(model, info.as_ref()) };
    attach_images(&mut transcript, reader, |id| runtime.store.message_images(id))?;
    let transcript_tokens: usize = transcript.iter()
        .map(|m| estimate_tokens(m["content"].as_str().unwrap_or_default()) + m["images"].as_array().map_or(0, Vec::len) * crate::images::IMAGE_TOKENS)
        .sum();
    let room = capacity.saturating_sub(carried + transcript_tokens);

    let num_predict = settings.num_predict.min(room);
    if num_predict < 64 {
        return Err(format!("Phần đã viết gần chiếm hết context {context_size} token nên không còn chỗ để tiếp tục. Tăng Context window rồi bấm Tiếp tục."));
    }
    history.extend(transcript);
    if let Some(context) = retrieved_context {
        if let Some(last) = history.last_mut() {
            let question = last["content"].as_str().unwrap_or_default();
            last["content"] = json!(format!("{context}\n\nCurrent user message:\n{question}"));
        }
    }
    let mut options = json!({"num_ctx":context_size,"num_predict":num_predict,"temperature":settings.temperature,"top_p":settings.top_p,"top_k":settings.top_k,"repeat_penalty":settings.repeat_penalty});
    if let Some(seed) = settings.seed {
        options["seed"] = json!(seed);
    }
    let (path, request, mut split) = if resume_thinking {
        let mut prompt = String::new();
        for message in &history {
            prompt.push_str(&format!(
                "<|im_start|>{}\n{}<|im_end|>\n",
                message["role"].as_str().unwrap_or("user"),
                message["content"].as_str().unwrap_or_default()
            ));
        }
        prompt.push_str("<|im_start|>assistant\n<think>\n");
        prompt.push_str(thinking);
        let answering = !content.trim().is_empty();
        if answering {
            prompt.push_str("\n</think>\n\n");
            prompt.push_str(content);
        }
        (
            "/api/generate",
            json!({"model":model,"prompt":prompt,"raw":true,"stream":true,"options":options}),
            Some(ThinkSplit::new(!answering)),
        )
    } else {
        if !content.trim().is_empty() {
            history.push(json!({"role":"assistant","content":content.clone()}));
        }
        (
            "/api/chat",
            json!({"model":model,"messages":history,"stream":true,"think":false,"options":options}),
            None,
        )
    };
    let previous = assistant.metrics.clone();
    // The answer's limit grows by this run's limit: 1.047 → 2.094 → 3.141 …
    let granted_before = previous
        .as_ref()
        .and_then(|m| m.output_limit.or(m.output_tokens))
        .unwrap_or(settings.num_predict as u64);
    let mut counts = Counts {
        thinking: previous
            .as_ref()
            .and_then(|m| m.thinking_tokens)
            .unwrap_or(0),
        answer: previous.as_ref().and_then(|m| m.answer_tokens).unwrap_or(0),
        budget: granted_before + num_predict as u64,
        agent: false,
        tool_calls: Vec::new(),
        silence: Duration::from_secs(120),
    };
    let _ = emit(channel, run, session, sequence, counts.usage());
    let step = stream_from(
        runtime,
        path,
        &request,
        split.as_mut(),
        assistant,
        channel,
        run,
        session,
        sequence,
        content,
        thinking,
        metrics,
        model,
        context_size,
        &mut counts,
    )
    .await?;
    // Report the whole answer, not only this continuation request.
    if let (Some(m), Some(before)) = (metrics.as_mut(), previous.and_then(|p| p.output_tokens)) {
        m.output_tokens = Some(m.output_tokens.unwrap_or(0) + before);
        if let Ok(raw) = serde_json::to_value(&*m) {
            let _ = emit(
                channel,
                run,
                session,
                sequence,
                json!({"type":"metrics","metrics":raw}),
            );
        }
    }
    let _ = emit(channel, run, session, sequence, counts.usage());
    crate::agent::session::outcome(step, content)
}

pub(crate) fn completed(content: &str) -> Result<(), String> {
    if content.trim().is_empty() {
        Err("Model không trả nội dung văn bản.".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use crate::images::{Image, IMAGE_TOKENS};

    fn user(text: &str, images: Option<usize>) -> Message {
        serde_json::from_value(json!({"id": format!("u-{text}"), "role": "user", "text": text, "source": "user", "status": "completed", "images": images})).unwrap()
    }
    fn answer(text: &str) -> Message {
        serde_json::from_value(json!({"id": format!("a-{text}"), "role": "assistant", "text": text, "source": "model", "status": "completed"})).unwrap()
    }

    #[test]
    fn history_counts_images_and_marks_their_message() {
        let messages = vec![user("Ảnh này là gì?", Some(1)), answer("Một con mèo."), user("Màu gì?", None)];
        let full = bounded_history(messages.clone(), 2000);
        assert_eq!(full[0], json!({"role":"user","content":"Ảnh này là gì?","image_message":"u-Ảnh này là gì?"}));
        assert_eq!(full[2], json!({"role":"user","content":"Màu gì?"}));
        // Not enough room for the image: its words stay, with a note, and so does the answer.
        let short = bounded_history(messages, IMAGE_TOKENS / 2);
        assert_eq!(short.len(), 3);
        assert!(short[0].get("image_message").is_none());
        assert!(short[0]["content"].as_str().unwrap().starts_with("Ảnh này là gì?\n\n[Tin này có kèm ảnh"), "{}", short[0]);
    }

    #[test]
    fn only_the_newest_images_are_sent_again() {
        let photo = Image { mime: "image/jpeg".into(), data: crate::images::tests::jpeg() };
        let messages = vec![user("Ảnh 1?", Some(1)), answer("Mèo."), user("Ảnh 2?", Some(1)), answer("Chó."), user("So sánh?", None)];
        // The older image takes no room: one image plus the text fits the whole conversation.
        let mut history = bounded_history(messages, IMAGE_TOKENS + 100);
        assert_eq!(history.len(), 5);
        attach_images(&mut history, Sight::Sees, |id| { assert_eq!(id, "u-Ảnh 2?"); Ok(vec![photo.clone()]) }).unwrap();
        assert!(history[0].get("images").is_none() && history[0].get("image_message").is_none());
        assert!(history[0]["content"].as_str().unwrap().contains("không được gửi lại"), "{}", history[0]);
        assert_eq!(history[2]["images"], json!([photo.base64()]));
    }

    /// What generate_with sends to an online vision model, run through the privacy shield.
    fn online_request(history: Vec<Value>) -> Result<harness_privacy::shield::Report, String> {
        let mut request = json!({"model": "qwen3-vl:235b-cloud", "messages": history});
        tauri::async_runtime::block_on(harness_privacy::shield::Shield::new(None).protect_request("s", &mut request))
    }

    #[test]
    fn an_old_image_does_not_block_text_turns_with_an_online_model() {
        let vision = json!({"capabilities":["completion","vision"]});
        let messages = vec![user("Ảnh này là gì?", Some(1)), answer("Mèo."), user("Chào bạn", None)];
        let mut history = bounded_history(messages, 4000);
        attach_images(&mut history, sight("qwen3-vl:235b-cloud", Some(&vision)), |_| panic!("not loaded")).unwrap();
        assert!(history[0]["content"].as_str().unwrap().contains("không được gửi tới model online"), "{}", history[0]);
        let sent = online_request(history);
        assert!(sent.is_ok(), "tin chỉ có chữ bị chặn: {sent:?}");
    }

    #[test]
    fn sight_follows_where_the_model_runs_and_its_vision() {
        let vision = json!({"capabilities":["completion","vision"]});
        assert_eq!(sight("qwen3.5:4b", Some(&vision)), Sight::Sees);
        assert_eq!(sight("qwen3.5:4b", Some(&json!({"capabilities":["completion"]}))), Sight::Blind);
        assert_eq!(sight("qwen3-vl:235b-cloud", Some(&vision)), Sight::Online);
        assert_eq!(sight("gpt-oss:120b-cloud", None), Sight::Online);
    }

    #[test]
    fn images_for_an_online_model_name_the_local_vision_models() {
        let said = online_images_refused("qwen3-vl:235b-cloud", &["qwen3.5:4b".into(), "qwen3-vl:235b-cloud".into()]);
        assert!(said.contains("không nhận ảnh") && said.ends_with("vision: qwen3.5:4b."), "{said}");
        assert!(online_images_refused("x:cloud", &[]).contains("Hãy cài một model"));
    }

    #[test]
    fn a_follow_up_keeps_the_answer_about_an_image_that_no_longer_fits() {
        // The session of 11/12: Code mode, 4K, "ảnh này có gì ?" then "mở web liên quan tới nội dung trên".
        let settings = InferenceSettings { code_mode: true, web_search: true, agent_workspace: "D:\\coding test".into(), num_predict: 2048, ..InferenceSettings::default() };
        let room = message_room(4096, &settings);
        let messages = vec![user("ảnh này có gì ?", Some(1)), answer("Ảnh này chụp một chú mèo đốm (Tabby cat)."), user("mở web liên quan tới nội dung trên", None)];
        // Memory notes took part of the room in that turn.
        let history = bounded_history(messages, room.saturating_sub(150));
        assert_eq!(history.len(), 3, "room {room}: {history:?}");
        assert!(history[1]["content"].as_str().unwrap().contains("mèo đốm"));
        assert!(history[0].get("image_message").is_none(), "{}", history[0]);
        assert!(history[0]["content"].as_str().unwrap().contains("ảnh"), "{}", history[0]);
    }

    #[test]
    fn an_online_model_gets_the_words_read_from_an_image() {
        let read = format!("Tổng?\n\n{}Tổng: 5", crate::image_text::MARK);
        let history = |model| bounded_history(words_for_images(vec![user(&read, Some(4))], model), 200);
        let online = history("gpt-oss:120b-cloud");
        assert_eq!(online[0]["content"], read);
        assert!(online[0].get("image_message").is_none());
        // Without the words, the images still count and stay marked as not sent.
        assert!(bounded_history(words_for_images(vec![user("Ảnh này?", Some(1))], "gpt-oss:120b-cloud"), 5000)[0].get("image_message").is_some());
        assert!(bounded_history(words_for_images(vec![user(&read, Some(1))], "qwen3.5:4b"), 5000)[0].get("image_message").is_some());
    }

    #[test]
    fn vision_models_get_the_images() {
        let photo = Image { mime: "image/jpeg".into(), data: crate::images::tests::jpeg() };
        let mut history = vec![json!({"role":"user","content":"Ảnh có gì?","image_message":"u1"})];
        attach_images(&mut history, Sight::Sees, |id| { assert_eq!(id, "u1"); Ok(vec![photo.clone()]) }).unwrap();
        assert_eq!(history[0], json!({"role":"user","content":"Ảnh có gì?","images":[photo.base64()]}));
    }

    #[test]
    fn other_models_are_told_an_image_was_left_out() {
        let mut history = vec![json!({"role":"user","content":"Ảnh có gì?","image_message":"u1"})];
        attach_images(&mut history, Sight::Blind, |_| panic!("not loaded")).unwrap();
        assert!(history[0].get("images").is_none() && history[0].get("image_message").is_none());
        assert!(history[0]["content"].as_str().unwrap().contains("không đọc được ảnh"));
    }

    #[test]
    fn a_new_message_with_images_must_fit_the_context() {
        let chat = InferenceSettings::default();
        let agent = InferenceSettings { agent_mode: true, agent_workspace: "D:/du-an".into(), ..InferenceSettings::default() };
        assert!(new_message_fits("Ảnh có gì?", 1, 4096, &chat).is_ok());
        let error = new_message_fits("Ảnh có gì?", 1, 4096, &agent).unwrap_err();
        assert!(error.contains("1 ảnh") && error.contains("context"), "{error}");
        assert!(new_message_fits("Ảnh có gì?", 4, 4096, &chat).is_err());
        assert!(new_message_fits("Ảnh có gì?", 4, 16384, &agent).is_ok());
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::*;

    #[test]
    fn titles_leave_the_attached_file_out() {
        assert_eq!(session_title("nội dung trong này có gì\n\nTệp: coffee-menu.docx\nTHỰC ĐƠN"), "nội dung trong này có gì");
        assert_eq!(session_title("Tệp: coffee-menu.docx\nTHỰC ĐƠN"), "coffee-menu.docx");
        assert_eq!(session_title("chào"), "chào");
        assert_eq!(session_title(&"a".repeat(60)).chars().count(), 48);
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    fn agent(code: bool) -> InferenceSettings {
        InferenceSettings { agent_mode: true, code_mode: code, agent_workspace: "D:/du-an".into(), ..InferenceSettings::default() }
    }

    #[test]
    fn agent_messages_leave_room_for_tool_instructions() {
        let settings = agent(false);
        let instructions = tool_instructions(&settings);
        assert!(!instructions.is_empty());
        assert_eq!(message_room(8192, &settings), input_budget(8192, &settings) - estimate_tokens(&instructions) - 600);
        assert_eq!(message_room(8192, &InferenceSettings::default()), input_budget(8192, &InferenceSettings::default()));
    }

    #[test]
    fn code_messages_leave_half_the_window_for_writing() {
        let settings = agent(true);
        let (_, fitted) = crate::agent::agents::select(&settings).fit(16384, settings.clone());
        assert_eq!(message_room(16384, &settings), input_budget(16384, &fitted) - estimate_tokens(&tool_instructions(&settings)) - 600);
    }

    #[test]
    fn a_long_attachment_in_agent_mode_at_4k_is_refused_up_front() {
        // 3.913 bytes: the coffee-menu.docx message that stopped a 4K Agent turn (11/12).
        assert!(message_limit_bytes(4096, &agent(false)) < 3913);
        assert_eq!(message_limit_bytes(32768, &agent(false)), 8000);
    }

    #[test]
    fn a_message_at_the_limit_still_fits() {
        for (context, settings) in [(4096, agent(false)), (8192, agent(true)), (4096, InferenceSettings::default())] {
            let limit = message_limit_bytes(context, &settings);
            assert!(estimate_tokens(&"a".repeat(limit)) <= message_room(context, &settings));
        }
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore]
    fn truncate_then_continue() {
        let dir = std::env::temp_dir().join(format!("lim-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime =
            Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let session = runtime.store.create_session().unwrap().id;
        let model = "qwen3.5:2b";
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let settings = InferenceSettings {
            num_predict: 48,
            ..Default::default()
        };
        // A question the 2B model can finish; long essays make qwen3.5:2b think for 3.500+ tokens.
        let prompt = "Thủ đô của Pháp là gì? Trả lời một câu.";
        // 1) A tiny output limit stops the answer: status must be "truncated", not failed.
        let run = Uuid::new_v4().to_string();
        let (_, mut assistant) = runtime.store.begin(&session, &run, model, prompt).unwrap();
        let (mut sequence, mut content, mut thinking, mut metrics) =
            (0, String::new(), String::new(), None);
        let first = tauri::async_runtime::block_on(generate(
            &runtime,
            &session,
            &run,
            model,
            prompt,
            4096,
            &settings,
            &mut assistant,
            &channel,
            &mut sequence,
            &mut content,
            &mut thinking,
            &mut metrics,
        ));
        println!(
            "first: {first:?} | thinking {} chars | answer {:?}",
            thinking.len(),
            content.chars().take(120).collect::<String>()
        );
        assert_eq!(first, Ok(true));
        assistant.text = content.clone();
        assistant.thinking = Some(thinking.clone()).filter(|t| !t.is_empty());
        assistant.metrics = metrics.clone();
        runtime
            .store
            .finish(&session, &assistant, "truncated", None)
            .unwrap();
        // 2) Continue with a fresh budget until the answer finishes (at most 15 rounds).
        let mut finished = false;
        for round in 1..=15 {
            let run = Uuid::new_v4().to_string();
            let mut assistant = runtime
                .store
                .begin_continue(&session, &run, &assistant.id, model)
                .unwrap();
            let before = assistant.text.clone();
            let (mut content, mut thinking, mut metrics) = (
                assistant.text.clone(),
                assistant.thinking.clone().unwrap_or_default(),
                assistant.metrics.clone(),
            );
            let more = InferenceSettings {
                num_predict: 400,
                ..Default::default()
            };
            let result = tauri::async_runtime::block_on(continue_generate(
                &runtime,
                &session,
                &run,
                model,
                4096,
                &more,
                &mut assistant,
                &channel,
                &mut sequence,
                &mut content,
                &mut thinking,
                &mut metrics,
            ));
            println!(
                "round {round}: {result:?} | +{} chars | tail {:?}",
                content.len() - before.len(),
                content
                    .chars()
                    .rev()
                    .take(80)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            );
            assert!(
                content.starts_with(&before),
                "continuation must keep the earlier text"
            );
            let thinking_before = assistant.thinking.clone().unwrap_or_default();
            if round == 1 && before.is_empty() {
                assert!(
                    thinking.len() > thinking_before.len(),
                    "Qwen continuation should resume the reasoning"
                );
                println!(
                    "    thinking resumed: +{} chars, seam {:?}",
                    thinking.len() - thinking_before.len(),
                    format!(
                        "{}⟦+⟧{}",
                        thinking_before
                            .chars()
                            .rev()
                            .take(30)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>(),
                        thinking[thinking_before.len()..]
                            .chars()
                            .take(40)
                            .collect::<String>()
                    )
                );
            }
            let seam: String = before
                .chars()
                .rev()
                .take(40)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .chain(
                    [
                        "⟦+⟧".chars().collect::<Vec<_>>(),
                        content[before.len()..].chars().take(50).collect(),
                    ]
                    .concat(),
                )
                .collect();
            println!("    seam: {seam:?}");
            let limit = metrics.as_ref().and_then(|m| m.output_limit);
            println!(
                "    output limit {limit:?} · output tokens {:?}",
                metrics.as_ref().and_then(|m| m.output_tokens)
            );
            if round == 1 {
                assert_eq!(limit, Some(48 + 400), "each continue adds its run's limit");
            }
            let truncated = result.clone().unwrap();
            assistant.text = content;
            assistant.thinking = Some(thinking).filter(|t| !t.is_empty());
            assistant.metrics = metrics;
            runtime
                .store
                .finish(
                    &session,
                    &assistant,
                    if truncated { "truncated" } else { "completed" },
                    None,
                )
                .unwrap();
            if !truncated {
                finished = true;
                break;
            }
        }
        assert!(finished, "answer should finish after continuing");
        drop(runtime);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn turn_limit_does_not_count_waiting() {
        let slow = tauri::async_runtime::block_on(async { with_turn_limit(Duration::from_millis(50), || Duration::ZERO, tokio::time::sleep(Duration::from_millis(300))).await });
        assert!(slow.is_none());
        // 400 ms spent waiting for approval: the 150 ms of work fits in 50 ms + 400 ms.
        let waited = tauri::async_runtime::block_on(async { with_turn_limit(Duration::from_millis(50), || Duration::from_millis(400), tokio::time::sleep(Duration::from_millis(150))).await });
        assert!(waited.is_some());
    }
    fn msg(role: &str, text: &str, status: &str) -> Message {
        Message {
            id: Uuid::new_v4().to_string(),
            role: role.into(),
            text: text.into(),
            source: if role == "user" {
                "user".into()
            } else {
                "model".into()
            },
            run_id: None,
            status: Some(status.into()),
            sources: None,
            model: None,
            thinking: None,
            metrics: None,
            error: None,
            steps: None,
            images: None,
            sent: false,
        }
    }
    #[test]
    fn drops_unanswered_questions() {
        // Pháp answered, con bò stopped while thinking (empty), then "chào" with its running reply.
        let history = vec![
            msg("user", "viết về nước Pháp", "completed"),
            msg("assistant", "Nước Pháp là…", "completed"),
            msg("user", "viết về con bò", "completed"),
            msg("assistant", "", "truncated"),
            msg("user", "chào", "completed"),
            msg("assistant", "", "running"),
        ];
        let roles: Vec<String> = bounded_history(history, 10_000)
            .iter()
            .map(|m| {
                format!(
                    "{}:{}",
                    m["role"].as_str().unwrap(),
                    m["content"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            roles,
            [
                "user:viết về nước Pháp",
                "assistant:Nước Pháp là…",
                "user:chào"
            ]
        );
        // A cut answer that already has text stays, with its question.
        let partial = vec![
            msg("user", "kể chuyện", "completed"),
            msg("assistant", "Ngày xưa", "truncated"),
            msg("user", "tiếp đi", "completed"),
        ];
        assert_eq!(bounded_history(partial, 10_000).len(), 3);
    }
}

#[cfg(test)]
mod chat_live_tests {
    use super::*;
    /// `cargo test --lib chat_greeting_is_short -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn chat_greeting_is_short() {
        let mut outputs = Vec::new();
        for _ in 0..3 {
            let dir = std::env::temp_dir().join(format!("lim-chat-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
            let session = runtime.store.create_session().unwrap().id;
            let run = Uuid::new_v4().to_string();
            let (_, mut assistant) = runtime.store.begin(&session, &run, "qwen3.5:2b", "chào cậu").unwrap();
            let channel: Channel<Value> = Channel::new(|_| Ok(()));
            let settings = InferenceSettings::default();
            let (mut sequence, mut content, mut thinking, mut metrics) = (0, String::new(), String::new(), None);
            let result = tauri::async_runtime::block_on(generate(&runtime, &session, &run, "qwen3.5:2b", "chào cậu", 4096, &settings, &mut assistant, &channel, &mut sequence, &mut content, &mut thinking, &mut metrics));
            let out = metrics.as_ref().and_then(|m: &crate::storage::ChatMetrics| m.output_tokens).unwrap_or(0);
            println!("result {result:?} · output {out} · steps {} · answer {:?}", assistant.steps.as_ref().map_or(0, Vec::len), content.chars().take(60).collect::<String>());
            assert_eq!(result, Ok(false));
            outputs.push(out);
            drop(runtime);
            let _ = std::fs::remove_dir_all(&dir);
        }
        outputs.sort();
        assert!(outputs[1] < 600, "median output should stay small, got {outputs:?}");
    }
}
