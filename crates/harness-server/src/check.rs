//! `open-harness-server check`: asks the model server what a chat will ask of it, and says in
//! one line each what is wrong and how to fix it. The key never appears in what is printed.
use crate::upstream::{Model, Upstream};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Ollama may have to load the model first.
const ANSWER: Duration = Duration::from_secs(180);
const ANSWER_TOKENS: u64 = 512;
/// The window of phone chats unless `--context` says otherwise.
const WINDOW: u64 = 8192;

#[derive(PartialEq)]
enum Kind {
    Ollama,
    Vllm,
    Other,
}

/// Returns whether chat works.
pub async fn run(typed: &str, key: Option<&str>, model: Option<&str>, say: &mut (dyn FnMut(String) + Send)) -> bool {
    // A server may repeat what it was sent.
    let mut say = |line: String| say(match key {
        Some(key) => line.replace(key, "…"),
        None => line,
    });
    match look(typed, key, model, &mut say).await {
        Ok(()) => true,
        Err((problem, fix)) => {
            say(format!("LỖI: {problem}"));
            say(format!("  → {fix}"));
            false
        }
    }
}

type Problem = (String, String);

fn problem<T>(problem: impl Into<String>, fix: impl Into<String>) -> Result<T, Problem> {
    Err((problem.into(), fix.into()))
}

async fn look(typed: &str, key: Option<&str>, wanted: Option<&str>, say: &mut (dyn FnMut(String) + Send)) -> Result<(), Problem> {
    let upstream = Upstream::new(typed, key).map_err(|e| (e, "Sửa --upstream hoặc biến môi trường OPEN_HARNESS_UPSTREAM_KEY.".to_string()))?;
    if upstream.check_network().is_err() {
        return problem("Máy này đang ở chế độ chỉ dùng cục bộ, còn máy chủ model ở máy khác.", "Tắt chế độ chỉ dùng cục bộ, hoặc chạy model trên máy này.");
    }
    let Ok(ollama) = upstream.recognise().await else {
        return problem(format!("Không kết nối được {}.", upstream.v1), "Kiểm tra máy chủ model đã chạy và đúng địa chỉ, cổng. vLLM chỉ mở cổng sau khi nạp xong model: xem log của nó.");
    };
    let root = upstream.v1.trim_end_matches("/v1").to_string();
    let get = |path: &str| upstream.client.get(format!("{root}{path}")).timeout(Duration::from_secs(10)).send();
    let version = |reply: Option<Value>| reply.and_then(|v| v["version"].as_str().map(|v| format!(" {}", brief(v)))).unwrap_or_default();
    let read = |path: &'static str| async move {
        match get(path).await {
            Ok(reply) if reply.status().is_success() => reply.json::<Value>().await.ok(),
            _ => None,
        }
    };

    let kind = if ollama {
        say(format!("Kết nối: được, Ollama{} tại {}", version(read("/api/version").await), upstream.v1));
        Kind::Ollama
    } else {
        let list = match upstream.v1_list().await {
            Ok(list) => list,
            Err(Some(401 | 403)) => return problem("Máy chủ model từ chối khoá.", "Đặt OPEN_HARNESS_UPSTREAM_KEY đúng bằng khoá của máy chủ model (vLLM: --api-key hoặc VLLM_API_KEY)."),
            Err(Some(code)) => return problem(format!("{}/models trả HTTP {code}, không phải danh sách model.", upstream.v1), "Kiểm tra địa chỉ: thường là http://máy:cổng/v1."),
            Err(None) => return problem(format!("Không đọc được {}/models.", upstream.v1), "Xem log của máy chủ model."),
        };
        let vllm = list["data"].as_array().is_some_and(|models| models.iter().any(|m| m["owned_by"] == "vllm"));
        if vllm {
            say(format!("Kết nối: được, vLLM{} tại {}", version(read("/version").await), upstream.v1));
            // The list still answers when the engine behind it is gone.
            if get("/health").await.is_ok_and(|r| r.status() == 503) {
                return problem("vLLM báo phần chạy model đã dừng (/health trả 503).", "Khởi động lại vLLM và xem log; thường do hết bộ nhớ GPU: giảm --max-model-len hoặc --gpu-memory-utilization.");
            }
            Kind::Vllm
        } else {
            say(format!("Kết nối: được, máy chủ kiểu OpenAI tại {}", upstream.v1));
            Kind::Other
        }
    };
    if kind == Kind::Vllm && !harness_privacy::is_loopback(&upstream.v1) {
        say("  Lưu ý: chỉ để máy chủ này tới được cổng của vLLM; khoá của vLLM không che hết các đường dẫn.".into());
    }

    let models = match upstream.models().await {
        Ok(models) if !models.is_empty() => models,
        Ok(_) if kind == Kind::Ollama => return problem("Ollama chưa có model chat nào.", "Tải một model: ollama pull TÊN"),
        Ok(_) => return problem("Máy chủ model không có model chat nào.", "Khởi động nó với một model chat, không phải model embedding."),
        Err(_) => return problem("Không đọc được danh sách model.", "Xem log của máy chủ model."),
    };
    let tested = match wanted {
        None => models[0].clone(),
        Some(name) => match models.iter().find(|m| m.id == name || m.name == name) {
            Some(model) => model.clone(),
            None => return problem(format!("Không có model {name}."), format!("Các model đang có: {}", models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", "))),
        },
    };
    for model in models.iter() {
        describe(&upstream, &kind, model, say).await;
    }
    answer(&upstream, &kind, &tested, say).await
}

async fn describe(upstream: &Upstream, kind: &Kind, model: &Model, say: &mut (dyn FnMut(String) + Send)) {
    let (tools, vision) = if *kind == Kind::Ollama { (model.tools, model.vision) } else { tokio::join!(upstream.ask_tools(model), upstream.ask_vision(model)) };
    let word = |answer: Option<bool>| match answer {
        Some(true) => "có",
        Some(false) => "không",
        None => "không rõ",
    };
    let window = match model.context {
        Some(tokens) => format!("{tokens} token"),
        None if *kind == Kind::Ollama => "theo --context".into(),
        None => "máy chủ không cho biết".into(),
    };
    say(format!("Model {}: cửa sổ {window}, công cụ: {}, ảnh: {}", brief(&model.id), word(tools), word(vision)));
    if model.context.is_some_and(|tokens| tokens < WINDOW) {
        let fix = if *kind == Kind::Vllm { "tăng --max-model-len của vLLM nếu đủ bộ nhớ GPU" } else { "khởi động máy chủ model với cửa sổ lớn hơn" };
        say(format!("  → Cửa sổ nhỏ, chat dài sẽ mất phần đầu: {fix}."));
    }
    if tools == Some(false) {
        say(match kind {
            Kind::Vllm => "  → Muốn dùng công cụ (tìm web nhiều bước, app và CLI): chạy vLLM với --enable-auto-tool-choice --tool-call-parser TÊN, ví dụ qwen3_coder cho Qwen3.5, hermes cho Qwen3.",
            Kind::Ollama => "  → Muốn dùng công cụ: chọn model có nhãn \"tools\" trên ollama.com.",
            Kind::Other => "  → Muốn dùng công cụ: bật tool calling ở máy chủ model (llama.cpp: --jinja) hoặc chọn model khác.",
        }.into());
    }
    if vision == Some(false) && *kind == Kind::Vllm {
        say("  → Muốn gửi ảnh: dùng model đọc được ảnh, không kèm --language-model-only hay --limit-mm-per-prompt đặt ảnh bằng 0.".into());
    }
}

/// The same way a phone chat goes, so what works here works there.
async fn answer(upstream: &Upstream, kind: &Kind, model: &Model, say: &mut (dyn FnMut(String) + Send)) -> Result<(), Problem> {
    let (backend, name) = upstream.backend(&model.id);
    let window = model.context.unwrap_or(WINDOW).min(WINDOW);
    let mut request = json!({
        "model": name, "stream": true, "options": {"num_ctx": window, "num_predict": ANSWER_TOKENS.min(window / 2)},
        "messages": [{"role": "system", "content": "Answer briefly."}, {"role": "user", "content": "Reply with exactly: OK"}],
    });
    if model.thinks {
        request["think"] = json!(false);
    }
    if *kind != Kind::Ollama {
        request["stream_options"] = json!({"include_usage": true});
    }
    let begun = Instant::now();
    let work = async {
        let mut frames = backend.stream(&request).await?;
        let (mut text, mut thought) = (String::new(), false);
        while let Some(frame) = frames.next().await {
            let frame = frame?;
            text.push_str(frame["message"]["content"].as_str().unwrap_or_default());
            thought |= frame["message"]["thinking"].as_str().is_some_and(|t| !t.is_empty());
            if frame["done"] == true {
                break;
            }
        }
        Ok::<_, String>((text, thought))
    };
    let failed = |reason: &str| format!("Model {} không trả lời được: {reason}", brief(&model.id));
    let (text, thought) = match tokio::time::timeout(ANSWER, work).await {
        Err(_) => return problem(failed("quá lâu."), "Xem log của máy chủ model; máy có thể đang quá tải hoặc thiếu bộ nhớ."),
        Ok(Err(error)) => {
            let lower = error.to_ascii_lowercase();
            let fix = if lower.contains("chat template") || lower.contains("chat_template") {
                "Model này thiếu mẫu chat: chọn bản Instruct/Chat, hoặc cho vLLM một mẫu bằng --chat-template."
            } else if lower.contains("system") && lower.contains("role") {
                "Mẫu chat của model không nhận lời dặn hệ thống: chọn model khác hoặc đổi mẫu bằng --chat-template."
            } else {
                "Xem log của máy chủ model; đây có thể không phải model chat."
            };
            return problem(failed(&brief(&error)), fix);
        }
        Ok(Ok(done)) => done,
    };
    let time = format!("{:.1} giây", begun.elapsed().as_secs_f64());
    if text.trim().is_empty() && !thought {
        return problem(failed("câu trả lời rỗng."), "Thử model khác, hoặc xem mẫu chat của model.");
    }
    if text.trim().is_empty() {
        say(format!("Trả lời thử ({}): model suy nghĩ hết {ANSWER_TOKENS} token, chưa kịp trả lời, {time}", brief(&model.id)));
    } else {
        let shown = text.rsplit("</think>").next().unwrap_or_default();
        say(format!("Trả lời thử ({}): \"{}\", {time}", brief(&model.id), brief(shown.trim())));
    }
    if text.contains("<think>") || text.contains("</think>") {
        say(match kind {
            Kind::Vllm => "  → Phần suy nghĩ lẫn vào câu trả lời: chạy vLLM với --reasoning-parser TÊN, ví dụ qwen3 cho Qwen3 và Qwen3.5.",
            _ => "  → Phần suy nghĩ lẫn vào câu trả lời: bật tách suy nghĩ (reasoning) ở máy chủ model.",
        }.into());
    }
    say("Chat dùng được.".into());
    Ok(())
}

/// One short line without control characters, for text that came from the server.
fn brief(text: &str) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    match line.char_indices().nth(300) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}
