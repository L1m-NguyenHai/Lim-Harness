//! Code agent: the model answers before calling any tool of its own. Measured on 10/12:
//! qwen2.5-coder:3b and llama3.2:3b answered "Đã tạo tệp hello.py …" or "Tôi đã sửa lỗi …" with
//! no tool call, and granite4:3b answered "hàm add được gọi ở đâu" without grep. The draft is
//! dropped and the model is reminded once, with tools still available.

use super::*;

pub(crate) struct ActFirst;

impl Guard for ActFirst {
    fn on_reply<'a>(&'a mut self, turn: &'a mut Turn<'_>, reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            // The project tree is a step the app runs; it does not count as the model acting.
            let acted = turn.steps.iter().any(|step| step["tool"] != "project_tree");
            if acted || !reply.calls_empty || reply.last_round || turn.nudged || !reply.done {
                return Flow::Continue;
            }
            turn.nudged = true;
            Flow::Retry { reminder: crate::agent::CODE_REMINDER, draft: None }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flow(steps: Vec<Value>, nudged: bool, reply: Reply) -> Option<&'static str> {
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content) = (0u64, "Đã tạo tệp hello.py".to_string());
        let mut turn = Turn {
            channel: &channel, run: "r", session: "s", sequence: &mut sequence, content: &mut content,
            client: reqwest::Client::new(), cap: 2000, question: "tạo tệp hello.py".into(),
            web_search: false, thinks: false, messages: vec![], steps, seen: String::new(),
            intent: Default::default(), site: String::new(), user_url: None, open_before: vec![],
            wants_info: false, force_answer: false, nudged, refused: 0, workspace: None,
        };
        match tauri::async_runtime::block_on(ActFirst.on_reply(&mut turn, &reply)) {
            Flow::Retry { reminder, draft: None } => {
                assert!(turn.nudged);
                Some(reminder)
            }
            Flow::Retry { .. } => panic!("the made-up draft is dropped"),
            _ => None,
        }
    }

    fn reply(calls_empty: bool, last_round: bool) -> Reply {
        Reply { round: 0, before: 0, calls_empty, last_round, done: true }
    }

    #[test]
    fn code_answers_without_tools_are_retried_once() {
        let tree = json!({"tool": "project_tree", "status": "done"});
        let read = json!({"tool": "read_file", "status": "done"});
        let reminder = flow(vec![tree.clone()], false, reply(true, false)).expect("retry");
        assert!(reminder.contains("run_command") && reminder.contains("grep"), "{reminder}");
        // A tool already ran, the model is calling one, it was reminded, or no round is left.
        assert!(flow(vec![tree.clone(), read], false, reply(true, false)).is_none());
        assert!(flow(vec![tree.clone()], false, reply(false, false)).is_none());
        assert!(flow(vec![tree.clone()], true, reply(true, false)).is_none());
        assert!(flow(vec![tree], false, reply(true, true)).is_none());
    }
}
