//! Asked to open something and the turn ends without that page open: the app searches (when
//! nothing was) and opens the best result itself, for any model. llama3.2:1b opened the song in
//! 1 of 3 tries on its own; qwen3.5:2b once said "Đã mở bài hát Hello" with only a Google results
//! page open.
use super::*;
use serde_json::json;

pub(crate) struct Lookup;

impl Guard for Lookup {
    fn on_stop<'a>(&'a mut self, turn: &'a mut Turn<'_>, reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if turn.force_answer || !turn.intent.opens() || crate::agent::opened_new_page(&turn.steps, &turn.site, &turn.open_before).is_some() {
                return Flow::Continue;
            }
            if turn.user_url.is_none() && turn.web_search && !turn.question.is_empty()
                && crate::agent::first_result_url(&turn.steps, &turn.site).is_none() {
                let args = json!({"query": turn.intent.query(&turn.question)});
                if !turn.steps.iter().any(|step| crate::agent::same_search(step, "web_search", &args)) {
                    let step = turn.app_runs(turn.cap, "web_search", args).await;
                    turn.steps.push(step);
                }
            }
            let Some(url) = turn.user_url.clone().or_else(|| crate::agent::first_result_url(&turn.steps, &turn.site)) else {
                return Flow::Continue;
            };
            let entry = turn.app_runs(turn.cap, "browser_open", json!({"url": url})).await;
            let done = entry["status"] == "done";
            let output = entry["output"].clone();
            turn.steps.push(entry);
            if !done {
                return Flow::Continue;
            }
            if let Some(output) = output.as_str() {
                turn.see(output);
            }
            // What the model wrote did not open the page; say what was opened instead.
            turn.content.clear();
            turn.emit(json!({"type":"text_reset","text":""}));
            // "mở trang thời tiết … và thống kê": the first page was a bot check, the app reopened
            // it and the turn ended with "Đã mở" and no figures. The model answers from the page.
            if turn.wants_info && reply.round < crate::agent::MAX_STEPS {
                turn.messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"browser_open","arguments":{"url": url}}}]}));
                turn.messages.push(json!({"role":"tool","tool_name":"browser_open","content":output}));
                turn.messages.push(json!({"role":"user","content":crate::agent::ANSWER_FROM_PAGE}));
                turn.force_answer = true;
                return Flow::NextRound;
            }
            Flow::Continue
        })
    }
}
