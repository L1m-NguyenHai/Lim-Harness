//! A search or page read already done this turn is not run again: the earlier output is given
//! back and the model must answer with it (weak models repeat the same web_search in a loop).
use super::*;

pub(crate) struct Duplicate;

impl Guard for Duplicate {
    fn before_tool<'a>(&'a mut self, turn: &'a mut Turn<'_>, tool: &'a str, args: &'a Value) -> GuardFuture<'a, Check> {
        Box::pin(async move {
            let previous = turn.steps.iter().find(|step| crate::agent::same_search(step, tool, args)
                || (tool == "fetch_url" && step["tool"] == tool && step["args"]["url"] == args["url"]));
            match previous {
                Some(step) => Check::Reuse(step["output"].clone()),
                None => Check::Run,
            }
        })
    }
}
