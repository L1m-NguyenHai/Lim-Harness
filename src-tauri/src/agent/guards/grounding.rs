//! URLs the model opens or reads must come from the user's message or a tool result of this
//! turn: small models invent plausible addresses (5 refused in a row for vnexpress).
use super::*;

pub(crate) struct Grounding;

impl Guard for Grounding {
    fn before_tool<'a>(&'a mut self, turn: &'a mut Turn<'_>, tool: &'a str, args: &'a Value) -> GuardFuture<'a, Check> {
        Box::pin(async move {
            let url = args["url"].as_str().unwrap_or_default();
            if matches!(tool, "fetch_url" | "browser_open") && !url.is_empty() && !crate::agent::exact_url_seen(url, &turn.seen) {
                return Check::Block(crate::agent::ungrounded(tool, args, &turn.seen)
                    .unwrap_or_else(|| "URL cần đến từ tin nhắn người dùng hoặc kết quả công cụ.".to_string()));
            }
            Check::Run
        })
    }
}
