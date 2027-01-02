//! update_todos: the task list of a long turn. The model sends the whole list each time, so the
//! list lives in the turn's steps and nothing else has to be stored.
use super::*;
use serde_json::Value;
use std::path::Path;

const MOST: usize = 12;

pub(crate) struct Todos;

/// The items as `{text, status}` with status "todo" | "doing" | "done", whatever shape a small
/// model gave them (plain strings, other key names, other words for the status, "[x] …" lines).
fn read(args: &Value) -> Vec<Value> {
    let list = ["items", "todos", "tasks", "list"].iter().map(|k| &args[*k]).find(|v| !v.is_null()).unwrap_or(&Value::Null);
    let parsed = list.as_str().and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_array);
    let items: Vec<Value> = match (parsed.as_ref().unwrap_or(list), list.as_str()) {
        (Value::Array(items), _) => items.clone(),
        (_, Some(text)) => text.lines().map(|line| json!(line)).collect(),
        _ => Vec::new(),
    };
    items.iter().filter_map(|item| {
        let of = |keys: &[&str]| keys.iter().find_map(|k| item[*k].as_str()).unwrap_or_default().trim().to_string();
        let raw = item.as_str().map_or_else(|| of(&["text", "content", "title", "task"]), |text| text.trim().trim_start_matches(['-', '*']).trim().to_string());
        let (text, ticked) = match raw.strip_prefix("[x]").or_else(|| raw.strip_prefix("[X]")) {
            Some(rest) => (rest.trim(), true),
            None => (raw.strip_prefix("[ ]").unwrap_or(&raw).trim(), false),
        };
        let status = match of(&["status", "state"]).to_lowercase().replace([' ', '-'], "_").as_str() {
            "done" | "completed" | "complete" | "xong" => "done",
            "doing" | "in_progress" | "active" | "đang_làm" => "doing",
            _ if ticked || item["done"] == true => "done",
            _ => "todo",
        };
        (!text.is_empty()).then(|| json!({"text": text.chars().take(200).collect::<String>(), "status": status}))
    }).collect()
}

/// The unfinished items of the last list in `steps`.
pub(crate) fn unfinished(steps: &[Value]) -> Vec<String> {
    let last = steps.iter().rev().find(|s| s["tool"] == "update_todos" && s["status"] == "done");
    last.and_then(|s| s["args"]["items"].as_array()).into_iter().flatten()
        .filter(|i| i["status"] != "done").filter_map(|i| i["text"].as_str().map(String::from)).collect()
}

fn count(args: &Value) -> (usize, usize) {
    let items = read(args);
    (items.iter().filter(|i| i["status"] == "done").count(), items.len())
}

impl Tool for Todos {
    fn name(&self) -> &'static str { "update_todos" }
    fn spec(&self) -> Value {
        function("update_todos", "Ghi danh sách việc của yêu cầu này, dùng khi có từ 3 bước trở lên. Mỗi lần gọi gửi lại cả danh sách. Gọi lại khi xong một việc.",
            json!({"items":{"type":"array","description":"Các việc theo thứ tự, tối đa 12","items":{"type":"object","properties":{
                "text":{"type":"string","description":"Việc cần làm, ngắn gọn"},
                "status":{"type":"string","enum":["todo","doing","done"],"description":"todo: chưa làm, doing: đang làm, done: đã xong"}},"required":["text","status"]}}}),
            &["items"])
    }
    fn title(&self, args: &Value) -> String {
        let (done, all) = count(args);
        format!("Danh sách việc: xong {done}/{all}")
    }
    fn permission(&self, _args: &Value) -> &'static str { "todo" }
    fn resource(&self, _args: &Value) -> String { "*".into() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool { agent == "code" && workspace }
    fn prepare(&self, args: &Value, _workspace: Option<&Path>) -> Result<Value, String> {
        let items = read(args);
        match items.len() {
            0 => Err("Danh sách trống. Gửi items là mảng các việc, mỗi việc có text và status.".into()),
            n if n > MOST => Err(format!("Danh sách có {n} việc, tối đa {MOST}. Gộp các việc nhỏ lại.")),
            _ => Ok(json!({"items": items})),
        }
    }
    fn run<'a>(&'a self, args: &'a Value, _ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let items = read(args);
            let (done, all) = count(args);
            if done == all {
                return Ok(format!("Đã ghi. Xong cả {all} việc; trả lời người dùng."));
            }
            let next = items.iter().find(|i| i["status"] == "doing").or_else(|| items.iter().find(|i| i["status"] == "todo"));
            Ok(format!("Đã ghi. Xong {done}/{all}. Việc đang làm: {}", next.and_then(|i| i["text"].as_str()).unwrap_or_default()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool::Registry;

    #[test]
    fn lists_are_read_in_the_shapes_models_write() {
        let want = json!([{"text": "Đọc mã", "status": "done"}, {"text": "Sửa lỗi", "status": "doing"}, {"text": "Chạy test", "status": "todo"}]);
        for args in [
            json!({"items": [{"text": "Đọc mã", "status": "done"}, {"text": "Sửa lỗi", "status": "doing"}, {"text": "Chạy test", "status": "todo"}]}),
            json!({"todos": [{"content": "Đọc mã", "status": "completed"}, {"content": "Sửa lỗi", "status": "in_progress"}, {"content": "Chạy test", "status": "pending"}]}),
            json!({"items": "[{\"text\":\"Đọc mã\",\"done\":true},{\"text\":\"Sửa lỗi\",\"status\":\"doing\"},\"Chạy test\"]"}),
        ] {
            assert_eq!(Todos.prepare(&args, None).unwrap()["items"], want, "{args}");
        }
        let lines = Todos.prepare(&json!({"items": "- [x] Đọc mã\n- [ ] Chạy test\n"}), None).unwrap();
        assert_eq!(lines["items"], json!([{"text": "Đọc mã", "status": "done"}, {"text": "Chạy test", "status": "todo"}]));
        // The repair of the code agent keeps the list.
        let args = json!({"items": [{"text": "Đọc mã", "status": "done"}]});
        assert_eq!(crate::agent::lenient_args(args.clone()), args);
    }

    #[test]
    fn empty_and_endless_lists_are_refused() {
        assert!(Todos.prepare(&json!({}), None).is_err());
        assert!(Todos.prepare(&json!({"items": []}), None).is_err());
        assert!(Todos.prepare(&json!({"items": vec!["việc"; 13]}), None).unwrap_err().contains("tối đa 12"));
    }

    #[test]
    fn the_model_is_told_what_is_next() {
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 2000, workspace: None, agent: "code" };
        let run = |args: Value| tauri::async_runtime::block_on(Registry::builtin().run("update_todos", &args, &ctx)).unwrap();
        assert!(run(json!({"items": [{"text": "a", "status": "done"}, {"text": "b", "status": "todo"}]})).ends_with("Việc đang làm: b"));
        assert!(run(json!({"items": [{"text": "a", "status": "done"}]})).contains("trả lời người dùng"));
        let step = |items: Value| json!({"tool": "update_todos", "status": "done", "args": {"items": items}});
        let first = step(json!([{"text": "a", "status": "doing"}, {"text": "b", "status": "todo"}]));
        assert_eq!(unfinished(&[first.clone()]), ["a", "b"]);
        assert!(unfinished(&[first, step(json!([{"text": "a", "status": "done"}]))]).is_empty(), "the last list counts");
    }
}
