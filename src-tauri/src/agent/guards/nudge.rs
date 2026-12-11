//! The model stopped without acting: it wrote nothing ("đổi sang bài khác" → only thoughts), or
//! answered an open request with a bare link. Drop the draft and remind it once, with tools still
//! available. Measured: qwen3.5:2b often thinks "I'll search…" and then ends the turn without the call.
use super::*;

pub(crate) struct Nudge;

impl Guard for Nudge {
    fn on_reply<'a>(&'a mut self, turn: &'a mut Turn<'_>, reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            let opened = turn.steps.iter().any(|s| matches!(s["tool"].as_str(), Some("browser_open" | "browser_search")) && s["status"] == "done");
            let draft = turn.content[reply.before..].to_string();
            // Nothing, or a dangling start like "Câu trả lời:" (llama3.2:1b), counts as silent.
            let silent = { let draft = draft.trim(); draft.is_empty() || (draft.ends_with(':') && draft.chars().count() < 40) };
            let open_request = turn.intent.opens() && !opened;
            if !reply.calls_empty || reply.last_round || turn.nudged || !reply.done || !(silent || open_request) {
                return Flow::Continue;
            }
            turn.nudged = true;
            let reminder = if open_request { crate::agent::OPEN_REMINDER } else { crate::agent::ACT_REMINDER };
            Flow::Retry { reminder, draft: (!silent).then_some(draft) }
        })
    }
}
