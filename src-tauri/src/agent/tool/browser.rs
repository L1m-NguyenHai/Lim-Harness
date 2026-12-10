//! browser_*: the in-app browser (crate::browser). Opening by index, clicking and typing act on
//! the page the user sees, so they ask first ("browser_act").
use super::*;
use crate::agent::arg;
use serde_json::Value;

pub(crate) struct Browser(pub &'static str);

impl Tool for Browser {
    fn name(&self) -> &'static str { self.0 }
    fn spec(&self) -> Value {
        match self.0 {
            "browser_open" => function("browser_open", "Mở một trang trong trình duyệt của app (người dùng thấy được) và trả về nội dung trang cùng các phần tử đánh số. Mở link trên trang đang xem bằng index [i]; chỉ dùng url khi URL có sẵn trong kết quả công cụ hoặc do người dùng đưa.", json!({"index":{"type":"integer","description":"Số [i] của link trên trang đang mở"},"url":{"type":"string","description":"Địa chỉ trang, chép đúng từ kết quả công cụ"},"new_tab":{"type":"boolean","description":"true để mở tab mới"}}), &[]),
            "browser_search" => function("browser_search", "Mở trang kết quả Google trong trình duyệt của app (người dùng muốn xem trang Google). Link kết quả Google là link chuyển hướng: chỉ mở được bằng index [i] và cần người dùng cho phép. Để tìm link rồi mở, dùng web_search.", json!({"query":{"type":"string","description":"Từ khóa tìm kiếm"}}), &["query"]),
            "browser_read" => function("browser_read", "Đọc lại trang đang mở trong trình duyệt của app.", json!({}), &[]),
            "browser_click" => function("browser_click", "Bấm vào phần tử số [index] trên trang đang mở (cần người dùng cho phép).", json!({"index":{"type":"integer","description":"Số thứ tự phần tử"}}), &["index"]),
            "browser_type" => function("browser_type", "Nhập chữ vào ô nhập số [index] trên trang đang mở, submit=true để gửi (cần người dùng cho phép).", json!({"index":{"type":"integer"},"text":{"type":"string"},"submit":{"type":"boolean"}}), &["index", "text"]),
            "browser_scroll" => function("browser_scroll", "Cuộn trang đang mở lên hoặc xuống.", json!({"direction":{"type":"string","enum":["down","up"]}}), &["direction"]),
            "browser_back" => function("browser_back", "Quay lại trang trước trong tab đang mở.", json!({}), &[]),
            _ => function("browser_tabs", "Xem danh sách tab, chuyển hoặc đóng tab.", json!({"action":{"type":"string","enum":["list","switch","close"]},"id":{"type":"integer","description":"id tab khi chuyển/đóng"}}), &["action"]),
        }
    }
    fn title(&self, args: &Value) -> String {
        match self.0 {
            "browser_open" => match args["index"].as_i64() {
                Some(index) if arg(args, "url").is_empty() => format!("Mở link [{index}] trên trang"),
                _ => format!("Mở trang: {}", arg(args, "url")),
            },
            "browser_search" => format!("Tìm trên trình duyệt: {}", arg(args, "query")),
            "browser_read" => "Đọc trang đang mở".to_string(),
            "browser_click" => format!("Bấm phần tử [{}]", args["index"]),
            "browser_type" => format!("Nhập \"{}\" vào ô [{}]{}", arg(args, "text"), args["index"], if args["submit"].as_bool().unwrap_or(false) { " rồi gửi" } else { "" }),
            "browser_scroll" => format!("Cuộn trang {}", if arg(args, "direction") == "up" { "lên" } else { "xuống" }),
            "browser_back" => "Quay lại trang trước".to_string(),
            _ => format!("Tab: {}", arg(args, "action")),
        }
    }
    fn permission(&self, args: &Value) -> &'static str {
        match self.0 {
            "browser_click" | "browser_type" => "browser_act",
            "browser_open" if arg(args, "url").is_empty() => "browser_act",
            _ => "browser",
        }
    }
    fn resource(&self, args: &Value) -> String {
        let url = arg(args, "url");
        if url.is_empty() { "*".into() } else { url.to_string() }
    }
    /// Google results (browser_search) only with web lookup on.
    fn offered(&self, agent: &str, web: bool, _workspace: bool) -> bool {
        agent == "agent" && (web || self.0 != "browser_search")
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        // The browser bounds its own read-out (page text first, then elements).
        Box::pin(crate::browser::run_tool(self.0, args, ctx.cap))
    }
}
