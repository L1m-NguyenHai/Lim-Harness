//! Streaming from Ollama: thinking/answer split, frames, context clamp.
use super::*;

/// Splits raw ChatML output into thinking and answer at `</think>`, even when the tag is
/// cut across stream chunks.
pub(crate) struct ThinkSplit {
    thinking: bool,
    pending: String,
    trim_answer: bool,
}

impl ThinkSplit {
    pub(crate) fn new(thinking: bool) -> Self {
        Self {
            thinking,
            pending: String::new(),
            trim_answer: false,
        }
    }
    fn answer(&mut self, text: &str) -> String {
        let mut text = text.replace("<|im_end|>", "");
        if self.trim_answer {
            text = text.trim_start().to_string();
            self.trim_answer = text.is_empty();
        }
        text
    }
    /// Returns (thinking delta, answer delta).
    fn push(&mut self, chunk: &str, done: bool) -> (String, String) {
        if !self.thinking {
            return (String::new(), self.answer(chunk));
        }
        self.pending.push_str(chunk);
        const TAG: &str = "</think>";
        if let Some(index) = self.pending.find(TAG) {
            let thought = self.pending[..index].to_string();
            let rest = self.pending[index + TAG.len()..].to_string();
            self.pending.clear();
            self.thinking = false;
            self.trim_answer = true;
            return (thought, self.answer(&rest));
        }
        if done {
            return (std::mem::take(&mut self.pending), String::new());
        }
        // Hold back a tail that could be the start of the tag.
        let keep = (1..TAG.len())
            .rev()
            .find(|k| self.pending.ends_with(&TAG[..*k]))
            .unwrap_or(0);
        let ready = self.pending.len() - keep;
        let thought = self.pending[..ready].to_string();
        self.pending.drain(..ready);
        (thought, String::new())
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn stream_chat(
    runtime: &Runtime,
    request: &Value,
    assistant: &mut Message,
    channel: &Channel<Value>,
    run: &str,
    session: &str,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
    model: &str,
    context_size: usize,
    counts: &mut Counts,
) -> Result<Step, String> {
    stream_from(
        runtime,
        "/api/chat",
        request,
        None,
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
        counts,
    )
    .await
}

/// Streams from Ollama. With a splitter, raw `/api/generate` frames are turned into chat-style
/// frames (message.thinking / message.content) so `consume` handles both endpoints.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn stream_from(
    runtime: &Runtime,
    path: &str,
    request: &Value,
    mut split: Option<&mut ThinkSplit>,
    assistant: &mut Message,
    channel: &Channel<Value>,
    run: &str,
    session: &str,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
    model: &str,
    context_size: usize,
    counts: &mut Counts,
) -> Result<Step, String> {
    // Online models get a masked copy of the whole request; answers are restored frame by frame.
    let mut masked = request.clone();
    let online = crate::privacy::guard(runtime, session, model, &mut masked).await?;
    let mut restore = online.then(|| runtime.privacy.shield.restorer(session));
    if online {
        runtime.store.save_sent(run, &runtime.privacy.shield.sent(session, &masked))?;
    }
    let mut unanswered = online;
    let frames: harness_core::providers::Frames = if crate::providers::is_provider_model(model) {
        if path != "/api/chat" {
            return Err("Model của nhà cung cấp chỉ nhận hội thoại dạng chat.".into());
        }
        crate::providers::backend(model).await?.stream(&masked).await?
    } else {
        Box::pin(runtime.ollama.stream_idle(path, if online { &masked } else { request }, counts.silence).await?)
    };
    pin_mut!(frames);
    let start = content.len();
    while let Some(frame) = frames.next().await {
        let mut frame = frame?;
        if std::mem::take(&mut unanswered) {
            runtime.store.sent_answered(run)?;
        }
        if let Some(split) = split.as_deref_mut() {
            raw_frame(&mut frame, split);
        }
        if let Some(restore) = restore.as_mut() {
            restore.frame(&mut frame);
        }
        match consume(
            &frame,
            runtime,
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
            counts,
        )? {
            Step::Continue => {}
            step => return Ok(step),
        }
        // Leaving here closes the stream, which stops the model.
        if let Some(end) = content.get(start..).and_then(looping) {
            content.truncate(start + end);
            content.push_str("\n\n> ⚠️ Đã dừng vì model lặp lại một đoạn nhiều lần.");
            let _ = emit(channel, run, session, sequence, json!({"type":"text_reset","text":content.clone()}));
            return Ok(Step::Done);
        }
    }
    Err("Ollama đóng stream trước tín hiệu hoàn tất.".into())
}

/// Where to cut an answer that has become one passage over and over (its first copy is kept).
/// qwen3-vl:8b, in an agent without `write_file`, wrote "Tôi sẽ sử dụng công cụ write_file…" until
/// the context was full. Short units (table rules, spaces) and fewer copies are left alone.
fn looping(text: &str) -> Option<usize> {
    const COPIES: usize = 25;
    let bytes = text.as_bytes();
    let end = &bytes[bytes.len().checked_sub(16)?..];
    let from = bytes.len().saturating_sub(600);
    let unit = (1..=bytes.len() - 16 - from).find(|back| &bytes[bytes.len() - 16 - back..bytes.len() - back] == end)?;
    let whole = unit * COPIES;
    let repeats = unit >= 8 && bytes.len() >= whole && (bytes.len() - whole + unit..bytes.len()).all(|i| bytes[i] == bytes[i - unit]);
    // The cut is a whole number of units before the end, so it falls between characters too.
    repeats.then(|| bytes.len() - whole + unit)
}

pub(crate) fn raw_frame(frame: &mut Value, split: &mut ThinkSplit) {
    let done = frame.get("done").and_then(Value::as_bool) == Some(true);
    let (thought, answer) = split.push(frame["response"].as_str().unwrap_or_default(), done);
    frame["message"] = json!({"role":"assistant","thinking":thought,"content":answer});
}

/// True for models whose chat format is ChatML with a <think> block (Qwen3 family, including
/// Qwen GGUFs from Hugging Face), which lets a continuation resume the reasoning itself.
pub(crate) fn chatml_thinking(info: &Value) -> bool {

    let modelfile = info["modelfile"].as_str().unwrap_or_default();
    let template = info["template"].as_str().unwrap_or_default();
    modelfile
        .lines()
        .any(|line| line.trim().to_lowercase().starts_with("renderer qwen3"))
        || (template.contains("<|im_start|>") && template.contains("<think>"))
}

/// Uses at most the model's trained context; tells the UI when the session asks for more.
pub(crate) fn clamp_context(context_size: usize, info: Option<&Value>, channel: &Channel<Value>, run: &str, session: &str, sequence: &mut u64) -> usize {
    match info.and_then(context_limit) {
        Some(limit) if limit < context_size => {
            let _ = emit(channel, run, session, sequence, json!({"type":"notice","notice":format!("Model chỉ hỗ trợ context {limit} token; lượt này dùng {limit}.")}));
            limit
        }
        _ => context_size,
    }
}

pub(crate) fn consume(
    frame: &Value,
    runtime: &Runtime,
    assistant: &Message,
    channel: &Channel<Value>,
    run: &str,
    session: &str,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<crate::storage::ChatMetrics>,
    model: &str,
    context_size: usize,
    counts: &mut Counts,
) -> Result<Step, String> {
    if let Some(calls) = frame["message"]["tool_calls"].as_array().filter(|a| !a.is_empty()) {
        if !counts.agent {
            return Err("Model yêu cầu dùng công cụ; bật chế độ Agent để cho phép.".into());
        }
        counts.tool_calls.extend(calls.iter().cloned());
    }
    // Reasoning streams: Ollama thinking models expose `message.thinking`
    // (some builds use `message.reasoning` or top-level `thinking`).
    let mut thought = frame["message"]["thinking"]
        .as_str()
        .unwrap_or("")
        .to_string();
    if thought.is_empty() {
        thought = frame["message"]["reasoning"]
            .as_str()
            .unwrap_or("")
            .to_string();
    }
    if thought.is_empty() {
        thought = frame
            .get("thinking")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    if !thought.is_empty() {
        if thinking.len() + thought.len() > 200_000 {
            return Err("Phần reasoning vượt giới hạn lưu 200 KB.".into());
        }
        thinking.push_str(&thought);
        let _ = runtime.store.checkpoint(&assistant.id, content, thinking);
        emit(
            channel,
            run,
            session,
            sequence,
            json!({"type":"thinking_delta","delta":thought}),
        )?;
        counts.thinking += 1;
        if counts.thinking.is_multiple_of(16) {
            let _ = emit(channel, run, session, sequence, counts.usage());
        }
    }
    if let Some(delta) = frame["message"]["content"].as_str() {
        if !delta.is_empty() {
            if content.len() + delta.len() > 200_000 {
                return Err("Phản hồi vượt giới hạn lưu 200 KB.".into());
            }
            content.push_str(delta);
            let _ = runtime.store.checkpoint(&assistant.id, content, thinking);
            emit(
                channel,
                run,
                session,
                sequence,
                json!({"type":"text_delta","delta":delta}),
            )?;
            counts.answer += 1;
            if counts.answer.is_multiple_of(16) {
                let _ = emit(channel, run, session, sequence, counts.usage());
            }
        }
    }
    let done = frame.get("done").and_then(Value::as_bool) == Some(true);
    let length = done && frame.get("done_reason").and_then(Value::as_str) == Some("length");
    if done {
        let eval_count = frame["eval_count"].as_u64();
        let eval_duration = frame["eval_duration"].as_u64();
        let prompt_count = frame["prompt_eval_count"].as_u64();
        let total_duration = frame["total_duration"].as_u64();
        let speed = match (eval_count, eval_duration) {
            (Some(tokens), Some(duration)) if tokens > 0 && duration > 0 => {
                Some(tokens as f64 * 1e9 / duration as f64)
            }
            _ => None,
        };
        if eval_count.is_some() || speed.is_some() {
            *metrics = Some(crate::storage::ChatMetrics {
                thinking_tokens: Some(counts.thinking),
                answer_tokens: Some(counts.answer),
                output_limit: Some(counts.budget),
                output_tokens: eval_count,
                prompt_tokens: prompt_count,
                eval_duration_ms: eval_duration.map(|d| d / 1_000_000),
                total_duration_ms: total_duration.map(|d| d / 1_000_000),
                tokens_per_second: speed,
            });
            if let (Some(tokens), Some(duration)) = (eval_count, eval_duration) {
                if tokens > 0 && duration > 0 {
                    let mut observations: Value = runtime
                        .store
                        .setting("model_observations")
                        .ok()
                        .and_then(|raw| serde_json::from_str(&raw).ok())
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                    observations[model] = json!({ "model": model, "contextSize": context_size, "tokensPerSecond": tokens as f64 * 1e9 / duration as f64, "outputTokens": tokens, "measuredAt": crate::storage::now() });
                    // Optional observation must not turn a successfully saved answer into a failure.
                    let _ = runtime
                        .store
                        .set_setting("model_observations", &observations.to_string());
                }
            }
            if let Some(m) = metrics.as_ref() {
                if let Ok(raw) = serde_json::to_value(m) {
                    let _ = emit(
                        channel,
                        run,
                        session,
                        sequence,
                        json!({"type":"metrics","metrics":raw}),
                    );
                }
            }
        }
    }
    Ok(if length {
        Step::Length
    } else if done {
        Step::Done
    } else {
        Step::Continue
    })
}

#[cfg(test)]
mod split_tests {
    use super::ThinkSplit;
    #[test]
    fn splits_at_close_tag_across_chunks() {
        let mut split = ThinkSplit::new(true);
        let mut thought = String::new();
        let mut answer = String::new();
        for chunk in [" 3. Mía", "...</th", "ink>\n\nĐáp", " án<|im_end|>"] {
            let (t, a) = split.push(chunk, false);
            thought.push_str(&t);
            answer.push_str(&a);
        }
        assert_eq!(thought, " 3. Mía...");
        assert_eq!(answer, "Đáp án");
        // Still thinking at the end of the stream: everything held back is thinking.
        let mut open = ThinkSplit::new(true);
        let (t1, _) = open.push("chưa xong </", false);
        let (t2, a) = open.push("", true);
        assert_eq!(
            (format!("{t1}{t2}"), a),
            ("chưa xong </".to_string(), String::new())
        );
        // Answer already started: output is answer only.
        let (t, a) = ThinkSplit::new(false).push(" tiếp", false);
        assert_eq!((t, a), (String::new(), " tiếp".to_string()));
    }
}

#[cfg(test)]
mod loop_tests {
    use super::looping;

    #[test]
    fn an_endless_answer_is_cut_and_ordinary_ones_are_not() {
        let line = "Tôi sẽ sử dụng công cụ write_file để ghi tệp mới.\n\n";
        let text = format!("Đã đọc tệp.\n\n{}", line.repeat(25));
        let end = looping(&text).expect("cut");
        assert_eq!(&text[..end], format!("Đã đọc tệp.\n\n{line}"));
        // Cut in the middle of a copy: still whole characters.
        let mut partial = text.clone();
        partial.push_str("Tôi sẽ sử dụng");
        assert!(looping(&partial).is_some_and(|end| partial.is_char_boundary(end)));
        assert!(looping(&line.repeat(20)).is_none());
        assert!(looping(&"-".repeat(3000)).is_none() && looping(&" ".repeat(3000)).is_none() && looping("ngắn").is_none());
        let rows: String = (0..200).map(|i| format!("| dòng {i} | giá trị |\n")).collect();
        assert!(looping(&rows).is_none());
    }
}
