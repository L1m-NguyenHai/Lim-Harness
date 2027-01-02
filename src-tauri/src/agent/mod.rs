//! Agent mode: tools the local model calls through Ollama tool calling, plus the helpers that
//! keep small models on track. Laid out after anomalyco/opencode (MIT; structure only, no code
//! copied): agents as configuration, a tool registry, permission rules and a session loop.
//!
//! - `agents.rs`: the built-in agents ("agent", "chat"): tools, instructions, rules, guards on/off.
//! - `tool/`: the tool registry, one file per tool group (clock, web, browser, files).
//! - `permission.rs`: allow/ask/deny rules on (action, resource); the last match wins.
//! - `session.rs`: one agent turn: prepare it, then rounds of model call → tool calls.
//! - `guards/`: the small-model rules hooked into the session (nudge, lookup, open, answer,
//!   grounding, duplicate), each with the measurements that motivated it.
//! - `intent.rs`: the decision model reading the request; `context.rs`: what earlier turns found;
//!   `repair.rs`: fixing calls weak models get wrong; `urls.rs`, `pages.rs`: URL and page checks;
//!   `prompt.rs`: instructions and the tool lists per turn; `tools_impl.rs`: shared text helpers.
//!
//! File tools stay inside the session workspace. Changes and browser clicks/typing require approval.
pub use harness_core::workspace::{workspace_path, workspace_root};
use regex::Regex;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

pub const MAX_STEPS: usize = 10;
/// Sent once when the model ended an agent turn without doing or saying anything.
pub const CODE_REMINDER: &str = "(Nhắc từ hệ thống) Bạn chưa dùng công cụ nào nên chưa có gì được làm hay kiểm tra. Hãy làm thật bằng công cụ: read_file để đọc, edit hoặc write_file để sửa/tạo tệp, run_command để chạy lệnh, grep hoặc glob để tìm. Đừng mô tả việc chưa làm. Nếu câu hỏi không cần công cụ thì trả lời ngắn gọn.";

/// A note under the answer naming the steps the user denied, so a model's "đã sửa" is not taken
/// as done (qwen3.5:4b on 10/12 claimed a denied edit had been made and tested).
pub fn denied_note(steps: &[serde_json::Value]) -> Option<String> {
    let titles = |expired: bool| -> Vec<&str> {
        steps.iter().filter(|s| s["status"] == "denied" && (s["expired"] == true) == expired).filter_map(|s| s["title"].as_str()).collect()
    };
    let note = |why: &str, titles: Vec<&str>| (!titles.is_empty()).then(|| format!("\n\n> ⚠️ Chưa thực hiện vì {why}: {}.", titles.join("; ")));
    let notes: String = [note("bạn đã từ chối", titles(false)), note("hết thời gian chờ bạn cho phép", titles(true))].into_iter().flatten().collect();
    (!notes.is_empty()).then_some(notes)
}

/// The code agent wrote a program into its answer (see guards/code_in_files.rs).
pub const FILES_REMINDER: &str = "(Nhắc từ hệ thống) Đừng viết mã vào câu trả lời: người dùng cần tệp trong thư mục dự án, và câu trả lời dài bị cắt giữa chừng. Ghi mã bằng write_file (path và content), mỗi tệp một lần gọi. Tệp lớn thì chia nhỏ, ví dụ index.html, style.css, script.js, ghi lần lượt từng tệp. Câu trả lời cuối chỉ cần tóm tắt ngắn đã làm gì.";

/// The message a code turn continues with after "Tiếp tục": the steps already taken and what the
/// project folder holds now, so the model goes on with tools instead of writing code into the
/// chat (10/12, GREEN LEAF page).
pub fn code_continuation(steps: &[serde_json::Value], root: &std::path::Path) -> String {
    let done: Vec<String> = steps.iter()
        .filter(|s| s["tool"] != "project_tree")
        .filter_map(|s| {
            let title = s["title"].as_str()?;
            Some(match s["status"].as_str() {
                Some("done") => format!("- {title}"),
                Some("denied") if s["expired"] == true => format!("- (chưa được cho phép) {title}"),
                Some("denied") => format!("- (bị từ chối) {title}"),
                _ => format!("- (lỗi) {title}"),
            })
        })
        .collect();
    let left = tool::todos::unfinished(steps);
    let left = if left.is_empty() { String::new() } else { format!("\nViệc còn lại trong danh sách: {}", left.join("; ")) };
    let done = if done.is_empty() { "- (chưa có bước nào)".to_string() } else { done.join("\n") };
    format!("(Nhắc từ hệ thống) Lượt trước dừng giữa chừng vì hết giới hạn output. Các bước đã làm:\n{done}{left}\n\n{}\n\nTiếp tục phần việc còn lại bằng công cụ: ghi hoặc sửa tệp bằng write_file/edit (mỗi tệp một lần gọi, tệp lớn thì chia nhỏ), không viết mã vào câu trả lời. Xong thì tóm tắt ngắn.", tool::code::tree(root, 2, 100))
}

pub const FORMAT_REMINDER: &str = "(Nhắc từ hệ thống) Lời gọi công cụ vừa rồi sai định dạng nên không chạy được. Gọi lại công cụ đó, với tham số là JSON hợp lệ.";

/// Ollama ended the stream because the model's tool call did not parse: the round can be asked
/// again (qwen3.5:4b on 10/12: "XML syntax error … element <function> closed by </parameter>").
pub fn recoverable_tool_error(error: &str) -> bool {
    let error = error.to_lowercase();
    error.contains("xml syntax error") || error.contains("tool call")
}

pub const ACT_REMINDER: &str = "(Nhắc từ hệ thống) Bạn chưa gọi công cụ nào và chưa trả lời. Hãy làm điều người dùng vừa nhờ: gọi công cụ phù hợp ngay (ví dụ web_search, browser_search, browser_open), hoặc nếu không cần công cụ thì trả lời ngắn gọn.";
/// Sent once when the user asked to open something and the model only answered with text.
pub const OPEN_REMINDER: &str = "(Nhắc từ hệ thống) Người dùng muốn bạn MỞ trang trong trình duyệt của app, chưa phải chỉ đưa link. Hãy gọi browser_open ngay với một URL thật lấy nguyên văn từ kết quả công cụ (kể cả mục \"Liên kết thật từ kết quả công cụ ở các lượt trước\"), hoặc browser_open với index [i] trên trang đang mở. Nếu chưa có URL thật cho thứ người dùng cần, hãy web_search hoặc browser_search trước. browser_open không cần xin phép.";

mod prompt;
mod intent;
mod context;
mod repair;
mod pages;
mod urls;
mod tools_impl;
pub mod tool;
pub mod permission;
pub mod agents;
pub(crate) mod session;
pub(crate) mod guards;
#[cfg(debug_assertions)]
pub mod smoke;
#[allow(unused_imports)]
pub(crate) use tool::{files::*, web::*};
pub use prompt::*;
pub use intent::*;
pub use context::*;
pub use repair::*;
pub use pages::*;
pub use urls::*;
pub use tools_impl::*;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod training;
