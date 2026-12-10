//! Answering from a page. "mở trang thời tiết Đà Nẵng và thống kê cho tôi": the page is opened to
//! answer from it. Finishing with "Đã mở" dropped the statistics, and before that qwen3.5:4b went
//! on to a Hà Nội YouTube channel (10/12). Once a page is open, the model answers from it.
use super::*;
use serde_json::json;

pub(crate) struct Answer;

impl Guard for Answer {
    fn after_round<'a>(&'a mut self, turn: &'a mut Turn<'_>) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if !turn.force_answer && turn.intent.opens() && turn.wants_info {
                // "có những gì trong này": reading the page already open is enough too; the model
                // read it, then reopened it and the turn ended with "Đã mở" (10/12).
                let read = turn.steps.iter().any(|s| s["tool"] == "browser_read" && s["status"] == "done");
                if read || crate::agent::opened_new_page(&turn.steps, "", &turn.open_before).is_some() {
                    turn.force_answer = true;
                    turn.messages.push(json!({"role":"user","content":crate::agent::ANSWER_FROM_PAGE}));
                }
            }
            Flow::Continue
        })
    }

    /// A weak model's own words after opening a page were often wrong ("Tôi xin lỗi vì không thể
    /// thực hiện" with the song playing) or a pasted page read-out: for an open request, or any
    /// pasted read-out, state what is open instead (the session adds that note).
    fn on_stop<'a>(&'a mut self, turn: &'a mut Turn<'_>, _reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            let page_open = turn.steps.iter().any(|s| matches!(s["tool"].as_str(), Some("browser_open" | "browser_search" | "browser_click" | "browser_back")) && s["status"] == "done");
            if !turn.thinks && page_open && (turn.intent.opens() || crate::agent::echoes_tool_output(turn.content)) {
                turn.content.clear();
                turn.emit(json!({"type":"text_reset","text":""}));
            }
            Flow::Continue
        })
    }
}
