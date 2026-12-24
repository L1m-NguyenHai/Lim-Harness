//! skill: the instructions of one of the project's skills (harness_plugins::project). Read only;
//! the person has allowed these texts for this folder.
use super::*;
use crate::agent::arg;
use harness_plugins::project;
use serde_json::Value;

pub(crate) struct Skill;

impl Tool for Skill {
    fn name(&self) -> &'static str { project::SKILL_TOOL }
    fn spec(&self) -> Value { project::skill_spec() }
    fn title(&self, args: &Value) -> String { format!("Đọc skill: {}", arg(args, "name")) }
    fn permission(&self, _args: &Value) -> &'static str { project::SKILL_TOOL }
    fn resource(&self, args: &Value) -> String { arg(args, "name").to_string() }
    /// Offered only when the project has allowed skills, which `runtime::offer_skills` checks.
    fn offered(&self, _agent: &str, _web: bool, _workspace: bool) -> bool { false }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move { project::read_skill(ctx.workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?, args, ctx.cap) })
    }
}
