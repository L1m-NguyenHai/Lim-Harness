//! Chat with remote providers in Ollama's shape. A turn is built as an Ollama `/api/chat` request
//! (`messages`, `tools`, tool results as `role: "tool"`) and read back as Ollama frames
//! (`message.content`, `message.thinking`, `message.tool_calls`, `done`), so the tool loop, the
//! privacy filter (which masks requests and restores frames) and the screen work unchanged.
//! Two wire formats: OpenAI Chat Completions and the Responses API, both streamed as SSE.
use futures_util::{stream, Stream, TryStreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::VecDeque, io, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::io::StreamReader;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Api {
    ChatCompletions,
    Responses,
}

/// One SSE line (an event's JSON) at most, and the whole answer at most.
const MAX_LINE: u64 = 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;

fn text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn arguments_text(arguments: &Value) -> String {
    match arguments {
        Value::String(text) => text.clone(),
        Value::Null => "{}".into(),
        other => other.to_string(),
    }
}

/// Ollama tool calls carry no ids; the provider needs one per call. They are numbered in order,
/// and tool results take them in the same order (the engine answers calls in order).
struct Ids {
    next: usize,
    pending: VecDeque<String>,
}

impl Ids {
    fn new() -> Self {
        Self { next: 0, pending: VecDeque::new() }
    }
    fn issue(&mut self) -> String {
        self.next += 1;
        let id = format!("call_{}", self.next);
        self.pending.push_back(id.clone());
        id
    }
    fn answer(&mut self) -> String {
        self.pending.pop_front().unwrap_or_else(|| format!("call_{}", self.next.max(1)))
    }
}

fn max_tokens(request: &Value) -> Option<u64> {
    request["options"]["num_predict"].as_u64()
}

/// A picture as Ollama takes it (plain base64) -> the address OpenAI-compatible servers take.
fn data_url(base64: &str) -> String {
    let kind = match base64 {
        b if b.starts_with("iVBOR") => "png",
        b if b.starts_with("UklGR") => "webp",
        _ => "jpeg",
    };
    format!("data:image/{kind};base64,{base64}")
}

/// Text, or pictures and then the text.
fn content(message: &Value) -> Value {
    let images: Vec<Value> = message["images"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .map(|image| json!({"type": "image_url", "image_url": {"url": data_url(image)}})).collect();
    if images.is_empty() {
        return json!(text(message));
    }
    let mut parts = images;
    if !text(message).trim().is_empty() {
        parts.push(json!({"type": "text", "text": text(message)}));
    }
    json!(parts)
}

/// Ollama request -> Chat Completions body. `stream_options` is passed on when the caller set it.
pub fn chat_request(model: &str, request: &Value) -> Value {
    let mut ids = Ids::new();
    let mut messages = Vec::new();
    for message in request["messages"].as_array().into_iter().flatten() {
        match message["role"].as_str().unwrap_or("user") {
            "assistant" => {
                let calls: Vec<Value> = message["tool_calls"].as_array().into_iter().flatten().map(|call| {
                    json!({"id": ids.issue(), "type": "function", "function": {
                        "name": call["function"]["name"], "arguments": arguments_text(&call["function"]["arguments"])}})
                }).collect();
                let mut out = json!({"role": "assistant", "content": text(message)});
                if !calls.is_empty() {
                    out["tool_calls"] = json!(calls);
                    if out["content"] == "" {
                        out["content"] = Value::Null;
                    }
                }
                messages.push(out);
            }
            "tool" => messages.push(json!({"role": "tool", "tool_call_id": ids.answer(), "content": text(message)})),
            role => messages.push(json!({"role": role, "content": content(message)})),
        }
    }
    let mut body = json!({"model": model, "messages": messages, "stream": true});
    if request["stream_options"].is_object() {
        body["stream_options"] = request["stream_options"].clone();
    }
    if let Some(tools) = request["tools"].as_array().filter(|tools| !tools.is_empty()) {
        body["tools"] = json!(tools);
    }
    if let Some(max) = max_tokens(request) {
        body["max_tokens"] = json!(max);
    }
    body
}

/// Ollama request -> Responses body: system messages become `instructions`, tool calls and
/// results become `function_call` / `function_call_output` items.
pub fn responses_request(model: &str, request: &Value) -> Value {
    let mut ids = Ids::new();
    let mut instructions = Vec::new();
    let mut input = Vec::new();
    for message in request["messages"].as_array().into_iter().flatten() {
        match message["role"].as_str().unwrap_or("user") {
            "system" => instructions.push(text(message)),
            "assistant" => {
                let content = text(message);
                if !content.trim().is_empty() {
                    input.push(json!({"role": "assistant", "content": content}));
                }
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    input.push(json!({"type": "function_call", "call_id": ids.issue(),
                        "name": call["function"]["name"], "arguments": arguments_text(&call["function"]["arguments"])}));
                }
            }
            "tool" => input.push(json!({"type": "function_call_output", "call_id": ids.answer(), "output": text(message)})),
            _ => input.push(json!({"role": "user", "content": text(message)})),
        }
    }
    let mut body = json!({"model": model, "input": input, "store": false, "stream": true});
    if !instructions.is_empty() {
        body["instructions"] = json!(instructions.join("\n\n"));
    }
    if let Some(tools) = request["tools"].as_array().filter(|tools| !tools.is_empty()) {
        let tools: Vec<Value> = tools.iter().map(|tool| {
            let function = &tool["function"];
            json!({"type": "function", "name": function["name"], "description": function["description"], "parameters": function["parameters"]})
        }).collect();
        body["tools"] = json!(tools);
    }
    if let Some(max) = max_tokens(request) {
        body["max_output_tokens"] = json!(max);
    }
    body
}

#[derive(Default)]
struct Call {
    name: String,
    arguments: String,
}

/// Reads SSE `data:` payloads and yields Ollama-shaped frames.
pub struct Decoder {
    api: Api,
    calls: Vec<Call>,
    text: bool,
    done: bool,
    /// Token counts were asked for: they come after the finish reason, in a chunk of their own.
    counted: bool,
    /// The finish reason came; only the counts are waited for.
    ending: bool,
    usage: Option<(u64, u64)>,
}

fn content_frame(content: &str) -> Value {
    json!({"message": {"role": "assistant", "content": content}, "done": false})
}

fn thinking_frame(thinking: &str) -> Value {
    json!({"message": {"role": "assistant", "content": "", "thinking": thinking}, "done": false})
}

fn error_text(event: &Value) -> Option<String> {
    let message = event["error"]["message"].as_str()
        .or_else(|| event["response"]["error"]["message"].as_str())
        .or_else(|| event["message"].as_str())
        .or_else(|| event["response"]["incomplete_details"]["reason"].as_str())?;
    Some(message.chars().take(300).collect())
}

impl Decoder {
    pub fn new(api: Api) -> Self {
        Self { api, calls: Vec::new(), text: false, done: false, counted: false, ending: false, usage: None }
    }

    /// For a request with `stream_options.include_usage`: the last frame carries the counts.
    pub fn counted(mut self, counted: bool) -> Self {
        self.counted = counted;
        self
    }

    pub fn finished(&self) -> bool {
        self.done
    }

    fn finish(&mut self) -> Value {
        self.done = true;
        let calls: Vec<Value> = self.calls.drain(..).filter(|call| !call.name.is_empty()).map(|call| {
            let arguments = serde_json::from_str::<Value>(&call.arguments).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
            json!({"function": {"name": call.name, "arguments": arguments}})
        }).collect();
        let mut message = json!({"role": "assistant", "content": ""});
        if !calls.is_empty() {
            message["tool_calls"] = json!(calls);
        }
        let mut frame = json!({"message": message, "done": true});
        if let Some((prompt, answer)) = self.usage {
            frame["prompt_eval_count"] = json!(prompt);
            frame["eval_count"] = json!(answer);
        }
        frame
    }

    /// The connection closed before the provider said it was done: what came is the answer when
    /// there is some (some servers skip `[DONE]`), else the turn failed.
    pub fn end(&mut self) -> Result<Value, String> {
        if self.text || self.ending || !self.calls.is_empty() {
            Ok(self.finish())
        } else {
            self.done = true;
            Err("Luồng của nhà cung cấp kết thúc trước khi trả lời.".into())
        }
    }

    /// One `data:` payload (without the prefix).
    pub fn data(&mut self, payload: &str) -> Vec<Result<Value, String>> {
        let payload = payload.trim();
        if self.done || payload.is_empty() {
            return Vec::new();
        }
        if payload == "[DONE]" {
            return vec![Ok(self.finish())];
        }
        let Ok(event) = serde_json::from_str::<Value>(payload) else { return Vec::new() };
        match self.api {
            Api::ChatCompletions => self.chat(&event),
            Api::Responses => self.responses(&event),
        }
    }

    fn chat(&mut self, event: &Value) -> Vec<Result<Value, String>> {
        if event.get("error").is_some() {
            self.done = true;
            return vec![Err(format!("Nhà cung cấp báo lỗi: {}", error_text(event).unwrap_or_else(|| "không rõ".into())))];
        }
        let mut out = Vec::new();
        if self.counted {
            if let (Some(prompt), Some(answer)) = (event["usage"]["prompt_tokens"].as_u64(), event["usage"]["completion_tokens"].as_u64()) {
                self.usage = Some((prompt, answer));
                if self.ending {
                    return vec![Ok(self.finish())];
                }
            }
        }
        let choice = &event["choices"][0];
        let delta = &choice["delta"];
        for key in ["reasoning_content", "reasoning"] {
            if let Some(thinking) = delta[key].as_str().filter(|t| !t.is_empty()) {
                out.push(Ok(thinking_frame(thinking)));
                break;
            }
        }
        if let Some(content) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.text = true;
            out.push(Ok(content_frame(content)));
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = call["index"].as_u64().unwrap_or(self.calls.len().saturating_sub(1) as u64) as usize;
            if index > 16 {
                continue;
            }
            while self.calls.len() <= index {
                self.calls.push(Call::default());
            }
            let slot = &mut self.calls[index];
            if let Some(name) = call["function"]["name"].as_str() {
                slot.name.push_str(name);
            }
            if let Some(arguments) = call["function"]["arguments"].as_str() {
                slot.arguments.push_str(arguments);
            }
        }
        if choice["finish_reason"].is_string() {
            if self.counted {
                self.ending = true;
            } else {
                out.push(Ok(self.finish()));
            }
        }
        out
    }

    fn responses(&mut self, event: &Value) -> Vec<Result<Value, String>> {
        match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => match event["delta"].as_str().filter(|t| !t.is_empty()) {
                Some(delta) => {
                    self.text |= !delta.trim().is_empty();
                    vec![Ok(content_frame(delta))]
                }
                None => Vec::new(),
            },
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                event["delta"].as_str().filter(|t| !t.is_empty()).map(|t| vec![Ok(thinking_frame(t))]).unwrap_or_default()
            }
            "response.output_item.done" if event["item"]["type"] == "function_call" => {
                let item = &event["item"];
                self.calls.push(Call {
                    name: item["name"].as_str().unwrap_or_default().into(),
                    arguments: item["arguments"].as_str().unwrap_or("{}").into(),
                });
                Vec::new()
            }
            "response.completed" => {
                if !self.text && self.calls.is_empty() {
                    self.done = true;
                    return vec![Err("Model không trả câu trả lời nào.".into())];
                }
                vec![Ok(self.finish())]
            }
            "error" | "response.failed" | "response.incomplete" => {
                self.done = true;
                let reason = error_text(event).unwrap_or_else(|| "không hoàn tất câu trả lời".into());
                vec![Err(format!("Nhà cung cấp báo lỗi: {reason}. Kiểm tra hạn mức hoặc thử model khác."))]
            }
            _ => Vec::new(),
        }
    }
}

/// A readable message for a failed HTTP call, with the provider's own reason when it sent one.
fn http_error(status: u16, body: &str) -> String {
    let reason = serde_json::from_str::<Value>(body).ok().and_then(|v| error_text(&v));
    let base = match status {
        401 | 403 => "Khoá API không hợp lệ, đã bị thu hồi, hoặc phiên đã hết hạn. Chạy /connect để kết nối lại.".to_string(),
        402 => "Tài khoản hết tín dụng hoặc hạn mức.".to_string(),
        404 => "Không có model này ở nhà cung cấp.".to_string(),
        429 => "Nhà cung cấp đang giới hạn tốc độ hoặc hết hạn mức; thử lại sau.".to_string(),
        _ => format!("Nhà cung cấp trả HTTP {status}."),
    };
    match reason {
        Some(reason) => format!("{base} ({reason})"),
        None => base,
    }
}

/// Posts `body` to `url` with a bearer token (none when empty) and streams Ollama-shaped frames.
pub async fn stream(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    body: &Value,
    api: Api,
    idle: Duration,
) -> Result<impl Stream<Item = Result<Value, String>> + Send, String> {
    let mut request = client.post(url).header("accept", "text/event-stream").json(body);
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    let response = tokio::time::timeout(idle, request.send())
        .await
        .map_err(|_| "Nhà cung cấp không phản hồi; lượt đã dừng.".to_string())?
        .map_err(|_| if harness_privacy::is_loopback(url) {
            "Không kết nối được máy chủ model trên máy này. Kiểm tra máy chủ đã bật.".to_string()
        } else {
            "Không kết nối được nhà cung cấp. Kiểm tra mạng.".to_string()
        })?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(http_error(status, &body));
    }
    let reader = BufReader::new(StreamReader::new(response.bytes_stream().map_err(io::Error::other)));
    let decoder = Decoder::new(api).counted(body["stream_options"]["include_usage"] == true);
    let state = (reader, decoder, VecDeque::<Result<Value, String>>::new(), 0usize, false);
    Ok(stream::unfold(Some(state), move |state| async move {
        let (mut reader, mut decoder, mut queue, mut total, mut ended) = state?;
        loop {
            if let Some(item) = queue.pop_front() {
                let stop = item.is_err() || (queue.is_empty() && decoder.finished());
                let next = if stop && queue.is_empty() { None } else { Some((reader, decoder, queue, total, ended)) };
                return Some((item, next));
            }
            if ended {
                return None;
            }
            let mut line = String::new();
            let read = tokio::time::timeout(idle, (&mut reader).take(MAX_LINE).read_line(&mut line)).await;
            match read {
                Err(_) => queue.push_back(Err("Nhà cung cấp không gửi dữ liệu; lượt đã dừng.".into())),
                Ok(Err(_)) => queue.push_back(Err("Kết nối tới nhà cung cấp bị gián đoạn.".into())),
                Ok(Ok(0)) => {
                    ended = true;
                    if !decoder.finished() {
                        queue.push_back(decoder.end());
                    }
                }
                Ok(Ok(n)) => {
                    total += n;
                    if total > MAX_TOTAL {
                        queue.push_back(Err("Phản hồi của nhà cung cấp vượt giới hạn.".into()));
                    } else if let Some(data) = line.trim_end().strip_prefix("data:") {
                        queue.extend(decoder.data(data));
                    }
                }
            }
        }
    }))
}

/// Request body for `api`.
pub fn body(api: Api, model: &str, request: &Value) -> Value {
    match api {
        Api::ChatCompletions => chat_request(model, request),
        Api::Responses => responses_request(model, request),
    }
}

/// Path appended to a provider's base URL for `api`.
pub fn path(api: Api) -> &'static str {
    match api {
        Api::ChatCompletions => "/chat/completions",
        Api::Responses => "/responses",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn() -> Value {
        json!({"model": "x", "options": {"num_ctx": 8192, "num_predict": 4096}, "messages": [
            {"role": "system", "content": "Bạn là trợ lý."},
            {"role": "user", "content": "Đọc README.md"},
            {"role": "assistant", "content": "", "tool_calls": [
                {"function": {"name": "read_file", "arguments": {"path": "README.md"}}},
                {"function": {"name": "list_files", "arguments": {}}}]},
            {"role": "tool", "content": "Nội dung README", "tool_name": "read_file"},
            {"role": "tool", "content": "a.rs\nb.rs", "tool_name": "list_files"},
            {"role": "assistant", "content": "Xong."}],
            "tools": [{"type": "function", "function": {"name": "read_file", "description": "Đọc tệp", "parameters": {"type": "object"}}}]})
    }

    #[test]
    fn chat_request_pairs_calls_and_results_by_order() {
        let body = chat_request("big-pickle", &turn());
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0], json!({"role": "system", "content": "Bạn là trợ lý."}));
        let calls = messages[2]["tool_calls"].as_array().unwrap();
        assert_eq!(messages[2]["content"], Value::Null);
        assert_eq!(calls[0]["function"]["arguments"], "{\"path\":\"README.md\"}");
        assert_eq!(messages[3]["tool_call_id"], calls[0]["id"]);
        assert_eq!(messages[4]["tool_call_id"], calls[1]["id"]);
        assert_ne!(calls[0]["id"], calls[1]["id"]);
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
        assert!(body.get("options").is_none());
    }

    #[test]
    fn responses_request_uses_instructions_and_function_items() {
        let body = responses_request("gpt-6.2-sol", &turn());
        assert_eq!(body["instructions"], "Bạn là trợ lý.");
        let input = body["input"].as_array().unwrap();
        assert_eq!(input[0], json!({"role": "user", "content": "Đọc README.md"}));
        assert_eq!(input[1]["type"], "function_call");
        assert_eq!(input[3]["type"], "function_call_output");
        assert_eq!(input[3]["call_id"], input[1]["call_id"]);
        assert_eq!(input[4]["call_id"], input[2]["call_id"]);
        assert_eq!(input[5], json!({"role": "assistant", "content": "Xong."}));
        assert_eq!(body["tools"][0], json!({"type": "function", "name": "read_file", "description": "Đọc tệp", "parameters": {"type": "object"}}));
        assert_eq!(body["max_output_tokens"], 4096);
        assert_eq!(body["store"], false);
    }

    #[test]
    fn chat_stream_yields_text_thinking_and_assembled_calls() {
        let mut d = Decoder::new(Api::ChatCompletions);
        let mut frames = Vec::new();
        for line in [
            r#"{"choices":[{"delta":{"reasoning_content":"nghĩ…"}}]}"#,
            r#"{"choices":[{"delta":{"content":"Chào "}}]}"#,
            r#"{"choices":[{"delta":{"content":"cậu"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"x","function":{"name":"read_","arguments":"{\"pa"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"file","arguments":"th\":\"a.rs\"}"}}]}}]}"#,
            r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ] {
            frames.extend(d.data(line).into_iter().map(Result::unwrap));
        }
        assert_eq!(frames[0]["message"]["thinking"], "nghĩ…");
        let text: String = frames.iter().filter_map(|f| f["message"]["content"].as_str()).collect();
        assert_eq!(text, "Chào cậu");
        let last = frames.last().unwrap();
        assert_eq!(last["done"], true);
        assert_eq!(last["message"]["tool_calls"][0]["function"], json!({"name": "read_file", "arguments": {"path": "a.rs"}}));
        assert_eq!(frames.iter().filter(|f| f["done"] == true).count(), 1, "[DONE] after finish adds nothing");
    }

    #[test]
    fn counts_are_waited_for_only_when_asked() {
        let read = |lines: &[&str], counted: bool| {
            let mut d = Decoder::new(Api::ChatCompletions).counted(counted);
            let mut frames: Vec<Value> = lines.iter().flat_map(|line| d.data(line)).map(Result::unwrap).collect();
            if !d.finished() {
                frames.push(d.end().unwrap());
            }
            assert_eq!(frames.iter().filter(|f| f["done"] == true).count(), 1);
            frames.last().unwrap().clone()
        };
        let finish = r#"{"choices":[{"delta":{"content":"","reasoning_content":null},"finish_reason":"length"}]}"#;
        let usage = r#"{"choices":[],"usage":{"prompt_tokens":12,"total_tokens":46,"completion_tokens":34,"completion_tokens_details":{"reasoning_tokens":0}}}"#;
        let last = read(&[finish, usage, "[DONE]"], true);
        assert_eq!((&last["prompt_eval_count"], &last["eval_count"]), (&json!(12), &json!(34)));
        // Servers that ignore the option, and callers that did not ask.
        for (lines, counted) in [(&[finish, "[DONE]"][..], true), (&[finish][..], true), (&[finish, usage, "[DONE]"][..], false)] {
            assert!(read(lines, counted).get("eval_count").is_none());
        }
    }

    #[test]
    fn pictures_become_data_urls() {
        let body = chat_request("m", &json!({"stream_options": {"include_usage": true}, "messages": [
            {"role": "system", "content": "s"}, {"role": "user", "content": "what?", "images": ["iVBORw0", "/9j/4AA"]}, {"role": "user", "content": "", "images": ["UklGRg"]}]}));
        let url = |n: usize, part: usize| body["messages"][n]["content"][part]["image_url"]["url"].as_str().unwrap();
        assert_eq!((url(1, 0), url(1, 1), url(2, 0)), ("data:image/png;base64,iVBORw0", "data:image/jpeg;base64,/9j/4AA", "data:image/webp;base64,UklGRg"));
        assert_eq!((&body["messages"][0]["content"], &body["messages"][1]["content"][2]), (&json!("s"), &json!({"type": "text", "text": "what?"})));
        assert_eq!(body["messages"][2]["content"].as_array().unwrap().len(), 1);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert!(chat_request("m", &json!({"messages": []})).get("stream_options").is_none());
    }

    #[test]
    fn responses_stream_yields_text_calls_and_errors() {
        let mut d = Decoder::new(Api::Responses);
        let mut frames = Vec::new();
        for line in [
            r#"{"type":"response.reasoning_summary_text.delta","delta":"tính"}"#,
            r#"{"type":"response.output_text.delta","delta":"OK"}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","name":"grep","arguments":"{\"q\":\"fn\"}","call_id":"c1"}}"#,
            r#"{"type":"response.completed","response":{}}"#,
        ] {
            frames.extend(d.data(line).into_iter().map(Result::unwrap));
        }
        assert_eq!(frames[0]["message"]["thinking"], "tính");
        assert_eq!(frames[1]["message"]["content"], "OK");
        assert_eq!(frames[2]["message"]["tool_calls"][0]["function"], json!({"name": "grep", "arguments": {"q": "fn"}}));
        assert_eq!(frames[2]["done"], true);

        let mut failed = Decoder::new(Api::Responses);
        let errors = failed.data(r#"{"type":"response.failed","response":{"error":{"message":"usage limit"}}}"#);
        assert!(errors[0].as_ref().unwrap_err().contains("usage limit"));
        let mut empty = Decoder::new(Api::Responses);
        assert!(empty.data(r#"{"type":"response.completed"}"#)[0].is_err());
    }

    #[test]
    fn http_errors_name_the_problem_and_keep_the_reason() {
        assert!(http_error(401, "").contains("/connect"));
        assert!(http_error(429, r#"{"error":{"message":"slow down"}}"#).contains("slow down"));
        assert_eq!(http_error(500, "<html>"), "Nhà cung cấp trả HTTP 500.");
    }

    #[tokio::test]
    async fn network_stream_reads_sse_from_a_server() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0u8; 8192];
            let _ = socket.read(&mut buffer).await;
            let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Xin \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"chào\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(reply.as_bytes()).await.unwrap();
        });
        let client = reqwest::Client::new();
        let frames: Vec<Value> = stream(&client, &format!("http://{address}/v1/chat/completions"), "k", &json!({}), Api::ChatCompletions, Duration::from_secs(5))
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let text: String = frames.iter().filter_map(|f| f["message"]["content"].as_str()).collect();
        assert_eq!(text, "Xin chào");
        assert_eq!(frames.last().unwrap()["done"], true);
    }
}
