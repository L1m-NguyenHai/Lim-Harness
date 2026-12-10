//! Agent mode: tools the local model calls through Ollama tool calling, plus the helpers that
//! keep small models on track. Sections: (1) prompt and tool specs, (2) intent: reading the
//! request, (3) turn context, (4) weak-model repairs, (5) URL checks, (6) tool implementations.
//!
//! File tools stay inside the session workspace. Changes and browser clicks/typing require approval.
pub use harness_core::workspace::{workspace_path, workspace_root};
use regex::Regex;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

pub const MAX_STEPS: usize = 10;
/// Sent once when the model ended an agent turn without doing or saying anything.
pub const ACT_REMINDER: &str = "(Nhắc từ Lim Harness) Bạn chưa gọi công cụ nào và chưa trả lời. Hãy làm điều người dùng vừa nhờ: gọi công cụ phù hợp ngay (ví dụ web_search, browser_search, browser_open), hoặc nếu không cần công cụ thì trả lời ngắn gọn.";
/// Sent once when the user asked to open something and the model only answered with text.
pub const OPEN_REMINDER: &str = "(Nhắc từ Lim Harness) Người dùng muốn bạn MỞ trang trong trình duyệt của app, chưa phải chỉ đưa link. Hãy gọi browser_open ngay với một URL thật lấy nguyên văn từ kết quả công cụ (kể cả mục \"Liên kết thật từ kết quả công cụ ở các lượt trước\"), hoặc browser_open với index [i] trên trang đang mở. Nếu chưa có URL thật cho thứ người dùng cần, hãy web_search hoặc browser_search trước. browser_open không cần xin phép.";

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
