//! current_time: the local clock (also the only tool in plain chat).
use super::*;
use serde_json::Value;

pub(crate) struct Clock;

impl Tool for Clock {
    fn name(&self) -> &'static str { "current_time" }
    fn spec(&self) -> Value { function("current_time", "Xem ngày giờ hiện tại trên máy người dùng.", json!({}), &[]) }
    fn title(&self, _args: &Value) -> String { "Xem ngày giờ trên máy".to_string() }
    fn permission(&self, _args: &Value) -> &'static str { "time" }
    fn resource(&self, _args: &Value) -> String { "*".into() }
    fn run<'a>(&'a self, _args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let text = chrono::Local::now().format("Bây giờ là %H:%M:%S ngày %d/%m/%Y (múi giờ UTC%:z) trên máy người dùng.").to_string();
            Ok(crate::agent::truncate(&text, ctx.cap))
        })
    }
}
