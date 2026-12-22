//! shared_page: the page the person shares from their own Chrome or Edge (crate::webext). Read
//! only; sharing it, by clicking the extension's icon there, is the permission.
use super::*;
use serde_json::Value;

pub(crate) struct SharedPage;

impl Tool for SharedPage {
    fn name(&self) -> &'static str { "shared_page" }
    fn spec(&self) -> Value {
        function("shared_page", "Đọc trang người dùng đang chia sẻ từ Chrome hoặc Edge của họ. Dùng khi họ hỏi về trang này, bài này, tab đang mở. Trang dài chia thành nhiều phần.", json!({"part":{"type":"integer","description":"Phần cần đọc, từ 1 (mặc định 1)"}}), &[])
    }
    fn title(&self, args: &Value) -> String {
        match args["part"].as_u64() {
            Some(part) if part > 1 => format!("Đọc trang được chia sẻ (phần {part})"),
            _ => "Đọc trang được chia sẻ".into(),
        }
    }
    fn permission(&self, _args: &Value) -> &'static str { "shared_page" }
    fn resource(&self, _args: &Value) -> String { crate::webext::shared().map_or("*".into(), |s| s.url) }
    /// Offered only while a page is shared, which `AgentInfo::tools` checks.
    fn offered(&self, _agent: &str, _web: bool, _workspace: bool) -> bool { false }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        use crate::webext::Want;
        // `question` is the app's own, for models without tool calling (runtime/turn.rs).
        let want = match args["question"].as_str() {
            Some(question) => Want::About(question.into()),
            None => Want::Part(args["part"].as_u64().unwrap_or(1) as usize),
        };
        Box::pin(crate::webext::read(ctx.cap, want))
    }
}
