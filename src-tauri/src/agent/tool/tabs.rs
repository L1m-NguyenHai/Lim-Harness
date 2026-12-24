//! tab_*: tabs of the person's own browser (crate::webext::tabs). The list needs no question; the
//! person turned it on in the extension. Reading or opening one asks first ("tab").
use super::*;
use crate::agent::arg;
use crate::webext::tabs;
use serde_json::Value;

pub(crate) struct Tabs(pub &'static str);

impl Tool for Tabs {
    fn name(&self) -> &'static str { self.0 }
    fn spec(&self) -> Value {
        match self.0 {
            "tab_list" => function("tab_list", "Xem tên các tab đang mở trong trình duyệt thật của người dùng (Chrome, Edge, Brave).", json!({}), &[]),
            "tab_read" => function("tab_read", "Đọc một tab đang mở trong trình duyệt thật của người dùng (app hỏi người dùng trước). Số tab lấy từ tab_list.", json!({"tab":{"type":"integer","description":"Số của tab trong tab_list"},"part":{"type":"integer","description":"Phần cần đọc của trang dài, từ 1 (mặc định 1)"}}), &["tab"]),
            _ => function("tab_open", "Mở một trang trong trình duyệt thật của người dùng (app hỏi người dùng trước). Chỉ dùng URL người dùng đưa hoặc có trong kết quả công cụ.", json!({"url":{"type":"string","description":"Địa chỉ trang, chép đúng"}}), &["url"]),
        }
    }
    fn title(&self, args: &Value) -> String {
        match self.0 {
            "tab_list" => "Xem các tab trong trình duyệt của bạn".into(),
            "tab_read" => match arg(args, "title") {
                "" => format!("Đọc tab: {}", args["tab"]),
                title => format!("Đọc tab: {title}"),
            },
            _ => format!("Mở trong trình duyệt của bạn: {}", arg(args, "url")),
        }
    }
    fn permission(&self, _args: &Value) -> &'static str {
        if self.0 == "tab_list" { "tab_list" } else { "tab" }
    }
    fn resource(&self, args: &Value) -> String {
        match arg(args, "page") {
            "" => "*".into(),
            page => page.into(),
        }
    }
    /// Offered only when a message is about the person's browser, which `AgentInfo::tools` checks.
    fn offered(&self, _agent: &str, _web: bool, _workspace: bool) -> bool { false }
    fn prepare(&self, args: &Value, _workspace: Option<&Path>) -> Result<Value, String> {
        match self.0 {
            "tab_read" => {
                // Small models also write the number as text.
                let number = args["tab"].as_u64().or_else(|| arg(args, "tab").parse().ok()).unwrap_or(0);
                tabs::target(number as usize)
            }
            "tab_open" => tabs::address(arg(args, "url")),
            _ => Ok(Value::Null),
        }
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            match self.0 {
                "tab_list" => tabs::list().await,
                "tab_read" => tabs::read(args, ctx.cap, crate::webext::Want::Part(args["part"].as_u64().unwrap_or(1) as usize)).await,
                _ => tabs::open(arg(args, "url")).await,
            }
        })
    }
}
