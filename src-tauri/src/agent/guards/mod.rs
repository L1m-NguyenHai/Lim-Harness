//! Guards: the rules that keep small models on track, hooked into the session loop
//! (agent/session.rs). Each guard keeps the comments that say why it exists (which model failed,
//! how often). Two are universal (they also ran in plain chat with a tools-capable model):
//! `duplicate` and `grounding`. `read_first` runs for the "code" agent, the others for the
//! "agent" agent only.
//!
//! Hook points, in the order the loop reaches them each round:
//! - `before_round`: before calling the model (an open request already done → "Đã mở …").
//! - `on_reply`: the model answered without a tool call (nudge it once).
//! - `on_stop`: the turn is about to end (the app looks up and opens the page itself).
//! - `before_tool`: before a tool call runs (reuse a repeated search, refuse a made-up URL).
//! - `after_round`: after the round's tool calls ran (answer from the page / finish when open).
use crate::agent::agents::AgentInfo;
use crate::agent::Intent;
use serde_json::Value;
use std::{future::Future, pin::Pin};
use tauri::ipc::Channel;

mod act_first;
mod answer;
mod code_in_files;
pub(crate) use code_in_files::longest_block;
mod duplicate;
mod grounding;
mod lookup;
mod nudge;
mod open;
mod read_first;
mod todos;

pub(crate) type GuardFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// State of one agent turn that guards read and change.
pub(crate) struct Turn<'t> {
    pub channel: &'t Channel<Value>,
    pub run: &'t str,
    pub session: &'t str,
    pub sequence: &'t mut u64,
    /// The answer shown so far.
    pub content: &'t mut String,
    pub client: reqwest::Client,
    /// Bound on each tool result, in bytes.
    pub cap: usize,
    pub question: String,
    pub web_search: bool,
    pub thinks: bool,
    pub messages: Vec<Value>,
    pub steps: Vec<Value>,
    /// Everything the user wrote and every tool result of this turn: URLs the model opens must
    /// come from here (kept apart from `messages`, whose old results get shrunk).
    pub seen: String,
    pub intent: Intent,
    pub site: String,
    pub user_url: Option<String>,
    /// Pages already open before this turn do not finish an open request.
    pub open_before: Vec<String>,
    /// "mở trang … và thống kê": the page is opened to answer from it.
    pub wants_info: bool,
    /// The next round gets no tools, so the model answers.
    pub force_answer: bool,
    pub nudged: bool,
    /// Made-up URLs refused this turn.
    pub refused: usize,
    /// The project folder of a code or agent turn.
    pub workspace: Option<std::path::PathBuf>,
}

impl Turn<'_> {
    pub fn emit(&mut self, event: Value) {
        let _ = crate::runtime::emit(self.channel, self.run, self.session, &mut *self.sequence, event);
    }

    /// The app runs a tool itself, shown as a step.
    pub async fn app_runs(&mut self, cap: usize, tool: &str, args: Value) -> Value {
        crate::agent::session::app_runs(&self.client, cap, tool, args, self.channel, self.run, self.session, &mut *self.sequence).await
    }

    /// Adds a done tool output to what counts as seen.
    pub fn see(&mut self, output: &str) {
        self.seen.push('\n');
        self.seen.push_str(output);
    }
}

/// What the loop does after a hook.
pub(crate) enum Flow {
    Continue,
    /// End the turn with this answer; `reset` clears what the model wrote first.
    Finish { text: String, reset: bool },
    /// Drop the model's draft and ask again with this reminder (the draft is kept in the
    /// conversation when given).
    Retry { reminder: &'static str, draft: Option<String> },
    /// Go straight to the next round (the guard has set up the messages).
    NextRound,
}

/// What happens to a tool call.
pub(crate) enum Check {
    Run,
    /// Refused with this reason (shown as an error step).
    Block(String),
    /// Not run again: the earlier output is given back and the model must answer.
    Reuse(Value),
}

/// The model's reply in this round, for `on_reply` and `on_stop`.
pub(crate) struct Reply {
    pub round: usize,
    /// Where this round's text starts in `content`.
    pub before: usize,
    pub calls_empty: bool,
    pub last_round: bool,
    /// The model finished normally (not at the output limit).
    pub done: bool,
}

pub(crate) trait Guard: Send {
    fn before_round<'a>(&'a mut self, _turn: &'a mut Turn<'_>, _round: usize) -> GuardFuture<'a, Flow> {
        Box::pin(async { Flow::Continue })
    }
    fn on_reply<'a>(&'a mut self, _turn: &'a mut Turn<'_>, _reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async { Flow::Continue })
    }
    fn on_stop<'a>(&'a mut self, _turn: &'a mut Turn<'_>, _reply: &'a Reply) -> GuardFuture<'a, Flow> {
        Box::pin(async { Flow::Continue })
    }
    fn before_tool<'a>(&'a mut self, _turn: &'a mut Turn<'_>, _tool: &'a str, _args: &'a Value) -> GuardFuture<'a, Check> {
        Box::pin(async { Check::Run })
    }
    fn after_round<'a>(&'a mut self, _turn: &'a mut Turn<'_>) -> GuardFuture<'a, Flow> {
        Box::pin(async { Flow::Continue })
    }
}

/// The guards for this agent, in the order they are asked at each hook.
pub(crate) fn all(agent: &AgentInfo) -> Vec<Box<dyn Guard>> {
    let mut guards: Vec<Box<dyn Guard>> = vec![Box::new(duplicate::Duplicate), Box::new(grounding::Grounding)];
    if agent.guards {
        guards.push(Box::new(nudge::Nudge));
        guards.push(Box::new(lookup::Lookup));
        guards.push(Box::new(answer::Answer));
        guards.push(Box::new(open::Open));
    }
    if agent.base == "code" {
        guards.push(Box::new(read_first::ReadFirst));
        // These two tell the model to write files, which a read-only agent cannot.
        if agent.writes() {
            guards.push(Box::new(code_in_files::CodeInFiles::default()));
            guards.push(Box::new(act_first::ActFirst));
        }
        guards.push(Box::new(todos::Todos::default()));
    }
    guards
}

/// "Đã mở **title** …" for an open page.
pub(crate) fn opened_note(title: &str, url: &str) -> String {
    format!("Đã mở **{}** trong trình duyệt bên cạnh: {url}", if title.is_empty() { url } else { title })
}
