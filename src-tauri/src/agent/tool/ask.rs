//! ask_user: a question to the person in the middle of a turn. The wait needs the runtime, so
//! agent/session.rs shows the question and gets the answer; `run` is only reached without it.
use super::*;
use crate::agent::arg;
use serde_json::Value;
use std::path::Path;

/// Questions in one turn; past this a small model is stalling.
pub(crate) const MOST: usize = 3;
pub(crate) const UNANSWERED: &str = "Người dùng không trả lời câu hỏi này. Đừng hỏi lại; tự chọn cách an toàn nhất, làm tiếp và nói rõ đã chọn gì.";

pub(crate) struct Ask;

fn options(args: &Value) -> Vec<String> {
    let list = ["options", "choices"].iter().map(|k| &args[*k]).find(|v| !v.is_null()).unwrap_or(&Value::Null);
    let parsed = list.as_str().and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_array);
    let mut found: Vec<String> = Vec::new();
    for item in parsed.as_ref().unwrap_or(list).as_array().into_iter().flatten() {
        let text = item.as_str().or_else(|| item["label"].as_str()).or_else(|| item["text"].as_str()).unwrap_or_default().trim();
        let text: String = text.chars().take(120).collect();
        if !text.is_empty() && !found.contains(&text) {
            found.push(text);
        }
    }
    found.truncate(4);
    found
}

/// What the model reads for the person's answer; None or blank: no answer.
pub(crate) fn told(answer: Option<&str>) -> String {
    match answer.map(str::trim).filter(|a| !a.is_empty()) {
        Some(answer) => format!("Người dùng trả lời: {answer}"),
        None => UNANSWERED.into(),
    }
}

impl Tool for Ask {
    fn name(&self) -> &'static str { "ask_user" }
    fn spec(&self) -> Value {
        function("ask_user", "Hỏi người dùng một câu và chờ trả lời. Chỉ dùng khi yêu cầu có nhiều cách hiểu khác hẳn nhau và đọc dự án không tự trả lời được.",
            json!({"question":{"type":"string","description":"Một câu hỏi ngắn"},
                "options":{"type":"array","items":{"type":"string"},"description":"2 đến 4 lựa chọn để người dùng bấm; họ vẫn có thể tự gõ"}}),
            &["question"])
    }
    fn title(&self, args: &Value) -> String { format!("Hỏi: {}", arg(args, "question")) }
    fn permission(&self, _args: &Value) -> &'static str { "ask" }
    fn resource(&self, _args: &Value) -> String { "*".into() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool { agent == "code" && workspace }
    fn prepare(&self, args: &Value, _workspace: Option<&Path>) -> Result<Value, String> {
        let question: String = arg(args, "question").chars().take(600).collect();
        if question.is_empty() {
            return Err("Thiếu câu hỏi (question).".into());
        }
        Ok(json!({"question": question, "options": options(args)}))
    }
    fn run<'a>(&'a self, _args: &'a Value, _ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async { Ok(UNANSWERED.into()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_cleaned_for_the_card() {
        let card = Ask.prepare(&json!({"question": " Dùng SQLite hay tệp JSON? ", "options": ["SQLite", {"label": "JSON"}, "", "SQLite", "CSV", "YAML", "TOML"]}), None).unwrap();
        assert_eq!(card, json!({"question": "Dùng SQLite hay tệp JSON?", "options": ["SQLite", "JSON", "CSV", "YAML"]}));
        assert_eq!(Ask.prepare(&json!({"question": "Tên dự án?", "options": "[\"a\",\"b\"]"}), None).unwrap()["options"], json!(["a", "b"]));
        assert!(Ask.prepare(&json!({"options": ["a"]}), None).is_err());
        assert_eq!(told(Some(" SQLite ")), "Người dùng trả lời: SQLite");
        assert_eq!(told(Some("  ")), UNANSWERED);
        assert_eq!(told(None), UNANSWERED);
    }
}
