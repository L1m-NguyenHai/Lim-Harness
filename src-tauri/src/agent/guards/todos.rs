//! Code agent: the model wants to answer while its own task list still has open items. It is told
//! so once, with tools still available; the second time its answer stands.

use super::*;

const REMINDER: &str = "(Nhắc từ hệ thống) Danh sách việc còn mục chưa xong. Làm tiếp các mục đó bằng công cụ. Nếu thật ra đã xong hoặc không cần nữa, gọi update_todos để ghi lại rồi trả lời.";

#[derive(Default)]
pub(crate) struct Todos {
    reminded: bool,
}

impl Guard for Todos {
    fn on_reply<'a>(&'a mut self, turn: &'a mut Turn<'_>, reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if self.reminded || !reply.calls_empty || reply.last_round || !reply.done || crate::agent::tool::todos::unfinished(&turn.steps).is_empty() {
                return Flow::Continue;
            }
            self.reminded = true;
            Flow::Retry { reminder: REMINDER, draft: Some(turn.content[reply.before..].to_string()) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_with_open_items_is_held_once() {
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content) = (0u64, "Xong một nửa".to_string());
        let list = |status: &str| json!({"tool": "update_todos", "status": "done", "args": {"items": [{"text": "a", "status": "done"}, {"text": "b", "status": status}]}});
        let mut turn = Turn {
            channel: &channel, run: "r", session: "s", sequence: &mut sequence, content: &mut content,
            client: reqwest::Client::new(), cap: 2000, question: "làm a rồi b".into(),
            web_search: false, thinks: false, messages: vec![], steps: vec![list("todo")], seen: String::new(),
            intent: Default::default(), site: String::new(), user_url: None, open_before: vec![],
            wants_info: false, force_answer: false, nudged: false, refused: 0, workspace: None,
        };
        let reply = |last_round| Reply { round: 1, before: 0, calls_empty: true, last_round, done: true };
        let mut guard = Todos::default();
        let mut held = |turn: &mut Turn<'_>, reply: Reply| matches!(tauri::async_runtime::block_on(guard.on_reply(turn, &reply)), Flow::Retry { draft: Some(_), .. });
        assert!(!held(&mut turn, reply(true)), "no round is left to work in");
        assert!(held(&mut turn, reply(false)));
        assert!(!held(&mut turn, reply(false)), "only once");
        turn.steps.push(list("done"));
        let mut fresh = Todos::default();
        assert!(matches!(tauri::async_runtime::block_on(fresh.on_reply(&mut turn, &reply(false))), Flow::Continue));
    }
}
