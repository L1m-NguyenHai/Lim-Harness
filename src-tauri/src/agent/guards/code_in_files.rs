//! Code agent: the model writes the program into its answer instead of into files. Measured on
//! 10/12 (GREEN LEAF landing page, qwen3.5:2b): the whole index.html went into the answer, the
//! turn stopped at the output limit, the project folder stayed empty, and "Tiếp tục" only wrote
//! more code into the chat. The draft is dropped and the model is told to write files (twice at
//! most per turn).

use super::*;

/// A fenced code block this long in an answer is a file, not an example.
const LONG_BLOCK: usize = 20;

#[derive(Default)]
pub(crate) struct CodeInFiles {
    retries: usize,
}

/// The longest fenced code block in `text`, in lines (an unclosed block counts to the end).
pub(crate) fn longest_block(text: &str) -> usize {
    let (mut longest, mut current) = (0, None::<usize>);
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            current = match current {
                Some(lines) => {
                    longest = longest.max(lines);
                    None
                }
                None => Some(0),
            };
        } else if let Some(lines) = current.as_mut() {
            *lines += 1;
        }
    }
    longest.max(current.unwrap_or(0))
}

impl Guard for CodeInFiles {
    fn on_reply<'a>(&'a mut self, turn: &'a mut Turn<'_>, reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if !reply.calls_empty || reply.last_round || self.retries >= 2 {
                return Flow::Continue;
            }
            let draft = &turn.content[reply.before..];
            if reply.done && longest_block(draft) < LONG_BLOCK {
                return Flow::Continue;
            }
            self.retries += 1;
            Flow::Retry { reminder: crate::agent::FILES_REMINDER, draft: None }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(guard: &mut CodeInFiles, draft: &str, calls_empty: bool, done: bool) -> bool {
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content) = (0u64, draft.to_string());
        let mut turn = Turn {
            channel: &channel, run: "r", session: "s", sequence: &mut sequence, content: &mut content,
            client: reqwest::Client::new(), cap: 2000, question: "làm landing page".into(),
            web_search: false, thinks: false, messages: vec![], steps: vec![], seen: String::new(),
            intent: Default::default(), site: String::new(), user_url: None, open_before: vec![],
            wants_info: false, force_answer: false, nudged: false, refused: 0, workspace: None,
        };
        let reply = Reply { round: 1, before: 0, calls_empty, last_round: false, done };
        matches!(tauri::async_runtime::block_on(guard.on_reply(&mut turn, &reply)), Flow::Retry { draft: None, .. })
    }

    #[test]
    fn code_written_into_the_answer_is_sent_to_files() {
        let page = format!("Tôi sẽ tạo index.html:\n```html\n{}", "<div></div>\n".repeat(30));
        let mut guard = CodeInFiles::default();
        // Cut at the output limit, or a whole file in a finished answer.
        assert!(flow(&mut guard, &page, true, false));
        assert!(flow(&mut guard, &format!("{page}```\nXong."), true, true));
        assert!(!flow(&mut guard, &page, true, false), "twice at most");
        let mut guard = CodeInFiles::default();
        // A short example in an answer, or code alongside a tool call, stays.
        assert!(!flow(&mut guard, "Hàm add:\n```python\ndef add(a, b):\n    return a + b\n```", true, true));
        assert!(!flow(&mut guard, &page, false, true));
        assert!(crate::agent::FILES_REMINDER.contains("write_file"));
        assert_eq!(longest_block("```\na\nb\n```\n```\nc\n"), 2);
    }
}
