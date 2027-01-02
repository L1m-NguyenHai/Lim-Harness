//! Runtime: sessions, turns and streaming from Ollama (split after opencode's session/ layout).
//! - `mod.rs`: `Runtime`, events (`emit`), token budget and summary helpers, model info.
//! - `commands.rs`: Tauri commands for sessions, settings, models, vault, agent setup, approvals.
//! - `turn.rs`: start/continue/cancel a turn and generate the answer (agent turns go to agent::session).
//! - `stream.rs`: streaming a chat request and splitting thinking from the answer.
//! - `compaction.rs`: summarising old messages when the context fills up.
mod commands;
mod compaction;
mod stream;
mod turn;
#[cfg(test)]
mod project_tests;
pub use commands::*;
pub(crate) use compaction::*;
pub(crate) use stream::*;
pub use turn::*;

use crate::{
    chatgpt::{self, ChatGpt, PlanAccess},
    storage::{estimate_tokens, InferenceSettings, Message, Session, Snapshot, Store},
    vault,
};
use futures_util::{pin_mut, StreamExt};
use harness_core::ollama::Ollama;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{ipc::Channel, State, Webview};
use tokio::sync::{watch, OwnedRwLockReadGuard, RwLock};
use uuid::Uuid;

/// Tokens left for summary, notes and conversation after the system prompt, the output
/// reservation and a framing margin.
pub(crate) fn input_budget(context_size: usize, settings: &InferenceSettings) -> usize {
    context_size.saturating_sub(settings.output_reserve() + estimate_tokens(&settings.system_prompt) + 256)
}

/// Context a stored message takes: its text, plus its images.
pub(crate) fn message_tokens(message: &Message) -> usize {
    estimate_tokens(&message.text) + message.images.unwrap_or(0) * crate::images::IMAGE_TOKENS
}

/// Instructions for the tools of this turn, added to the system prompt (Agent/Code, or Tìm web).
pub(crate) fn tool_instructions(settings: &InferenceSettings) -> String {
    let base = if let Some(instructions) = crate::agent::agents::select(settings).instructions(settings.web_search, &settings.agent_workspace) {
        instructions
    } else if settings.web_search {
        crate::agent::agents::WEB_HINT.into()
    } else {
        String::new()
    };
    // Cues of open plugin panels (an avatar's expressions); Code turns write files, not cues.
    let cues = if settings.code_mode { String::new() } else { crate::panels::cue_prompt() };
    [base, cues].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Tokens left after the agent's output room and its tool instructions, before the project's rules.
fn room_before_rules(context_size: usize, settings: &InferenceSettings) -> usize {
    let (context_size, fitted) = crate::agent::agents::select(settings).fit(context_size, settings.clone());
    let instructions = tool_instructions(settings);
    input_budget(context_size, &fitted)
        .saturating_sub(if instructions.is_empty() { 0 } else { estimate_tokens(&instructions) + 600 })
}

/// Bytes the project's AGENTS.md may take: a third of the room, at most 16.000.
pub(crate) fn rules_limit(context_size: usize, settings: &InferenceSettings) -> usize {
    room_before_rules(context_size, settings).min(16_000)
}

/// Bytes the list of the project's skills may take: a sixth of the room, at most 1.500.
pub(crate) fn skills_limit(context_size: usize, settings: &InferenceSettings) -> usize {
    (room_before_rules(context_size, settings) / 2).min(1_500)
}

/// The project's skills this session's agent may read, once the person has allowed them
/// (harness_plugins::project). Chat has no working folder; an agent with its own tool list needs
/// `skill` in it.
pub(crate) fn project_skills(settings: &InferenceSettings) -> Vec<harness_plugins::project::Skill> {
    let agent = crate::agent::agents::select(settings);
    let reads = agent.keep.as_ref().is_none_or(|keep| keep.iter().any(|name| name == harness_plugins::project::SKILL_TOOL));
    if settings.agent_workspace.is_empty() || agent.base == "chat" || !reads {
        return Vec::new();
    }
    crate::agent::workspace_root(&settings.agent_workspace).ok()
        .and_then(|root| harness_plugins::project::allowed(&root))
        .map(|found| found.skills)
        .unwrap_or_default()
}

/// Adds the `skill` tool when the project has skills to read.
pub(crate) fn offer_skills(settings: &InferenceSettings, tools: &mut Value) {
    if let Some(list) = tools.as_array_mut().filter(|_| !project_skills(settings).is_empty()) {
        list.push(harness_plugins::project::skill_spec());
    }
}

/// The names of the project's skills and its AGENTS.md, each once the person has allowed it
/// (harness_plugins::project, harness_core::rules). Chat has no working folder, so it gets none.
pub(crate) fn project_rules(context_size: usize, settings: &InferenceSettings) -> String {
    if settings.agent_workspace.is_empty() || crate::agent::agents::select(settings).base == "chat" {
        return String::new();
    }
    let rules = crate::agent::workspace_root(&settings.agent_workspace)
        .map(|root| harness_core::rules::prompt_for(&root, rules_limit(context_size, settings)))
        .unwrap_or_default();
    let (skills, _) = harness_plugins::project::skills_prompt(&project_skills(settings), skills_limit(context_size, settings));
    [skills, rules].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Tokens the conversation, new message included, may fill: the input budget after the agent's
/// output room, its tool instructions and the project's rules, as `generate_with` spends them.
pub(crate) fn message_room(context_size: usize, settings: &InferenceSettings) -> usize {
    let rules = project_rules(context_size, settings);
    room_before_rules(context_size, settings).saturating_sub(if rules.is_empty() { 0 } else { estimate_tokens(&rules) })
}

/// Largest message in UTF-8 bytes (~3 bytes per token), at most 8.000.
pub(crate) fn message_limit_bytes(context_size: usize, settings: &InferenceSettings) -> usize {
    message_room(context_size, settings).saturating_sub(16).saturating_mul(3).min(8000)
}

/// Auto-compaction starts when summary + conversation pass this share of the input budget.
pub(crate) const COMPACT_AT_PERCENT: usize = 75;

/// After compaction the newest turns kept verbatim take about this share.
pub(crate) const KEEP_RECENT_PERCENT: usize = 35;

pub(crate) fn summary_block(summary: &str) -> String {
    format!("Tóm tắt phần hội thoại trước (đã thu gọn để tiết kiệm context):\n{summary}")
}

/// Messages after the last one covered by the session summary.
pub(crate) fn after_summary(messages: Vec<Message>, until: Option<&str>) -> Vec<Message> {
    match until.and_then(|id| messages.iter().position(|m| m.id == id)) {
        Some(index) => messages.into_iter().skip(index + 1).collect(),
        None => messages,
    }
}

/// System prompt with the session summary appended.
pub(crate) fn system_with_summary(system: &str, summary: Option<&str>) -> String {
    match summary.filter(|s| !s.trim().is_empty()) {
        Some(summary) if system.is_empty() => summary_block(summary),
        Some(summary) => format!("{system}\n\n{}", summary_block(summary)),
        None => system.to_string(),
    }
}

/// `/api/show` for a model, or None when Ollama does not answer.
/// For a provider model (OpenRouter…), what its provider lists instead.
pub(crate) async fn model_show(runtime: &Runtime, model: &str) -> Option<Value> {
    if crate::providers::is_provider_model(model) {
        return crate::providers::info(model).await;
    }
    runtime.ollama.model_info(model).await.ok()
}

/// The model's trained context length from GGUF metadata (e.g. qwen35.context_length).
pub(crate) fn context_limit(info: &Value) -> Option<usize> {
    info["model_info"].as_object()?.iter().find(|(key, _)| key.ends_with(".context_length")).and_then(|(_, v)| v.as_u64()).map(|v| v as usize)
}

/// Streamed chunk counts. Ollama streams about one token per chunk, so these are live
/// estimates; the final Ollama eval_count stays the authoritative total.
pub(crate) struct Counts {
    pub(crate) thinking: u64,
    pub(crate) answer: u64,
    pub(crate) budget: u64,
    /// Agent mode collects tool calls instead of rejecting them.
    pub(crate) agent: bool,
    pub(crate) tool_calls: Vec<Value>,
    /// How long Ollama may send nothing (see `AgentInfo::silence`).
    pub(crate) silence: Duration,
}

impl Counts {
    pub(crate) fn usage(&self) -> Value {
        json!({"type":"usage","usage":{"thinkingTokens":self.thinking,"answerTokens":self.answer,"budget":self.budget}})
    }
}

pub(crate) enum Step {
    Continue,
    Done,
    /// Ollama stopped at num_predict (done_reason "length").
    Length,
}

pub(crate) struct ActiveRun {
    id: String,
    cancel: watch::Sender<bool>,
}

pub struct Runtime {
    pub store: Store,
    active: Mutex<HashMap<String, ActiveRun>>,
    pub(crate) client: reqwest::Client,
    pub(crate) ollama: Ollama,
    pub(crate) model_gate: Arc<RwLock<()>>,
    /// Agent steps waiting for the user's Allow/Deny, keyed by approval id.
    pub(crate) approvals: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
    /// Questions of the model (ask_user) waiting for the person's words; None: skipped.
    pub(crate) questions: Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<String>>>>,
    /// Time each run spent waiting for approvals, and when the current wait began, keyed by run
    /// id; not counted in the turn limit.
    pub(crate) approval_wait: Mutex<HashMap<String, (Duration, Option<std::time::Instant>)>>,
    pub(crate) memory_control: Mutex<()>,
    pub(crate) memory_cancel: watch::Sender<u64>,
    pub(crate) memory_running: AtomicBool,
    pub(crate) foreground_waiting: AtomicUsize,
    /// Masks everything sent to online models and restores their answers.
    pub privacy: crate::privacy::Privacy,
}

impl Runtime {
    /// Time run `run` has spent waiting for approvals, the current wait included.
    pub(crate) fn waited(&self, run: &str) -> Duration {
        let Ok(wait) = self.approval_wait.lock() else { return Duration::ZERO };
        wait.get(run).map_or(Duration::ZERO, |(total, since)| *total + since.map_or(Duration::ZERO, |s| s.elapsed()))
    }

    pub fn new(store: Store) -> Result<Self, String> {
        let ollama = Ollama::new()?;
        Ok(Self {
            store,
            active: Mutex::new(HashMap::new()),
            client: ollama.client().clone(),
            ollama,
            model_gate: Arc::new(RwLock::new(())),
            approvals: Mutex::new(HashMap::new()),
            questions: Mutex::new(HashMap::new()),
            approval_wait: Mutex::new(HashMap::new()),
            memory_control: Mutex::new(()),
            memory_cancel: watch::channel(0).0,
            memory_running: AtomicBool::new(false),
            foreground_waiting: AtomicUsize::new(0),
            privacy: crate::privacy::Privacy::new(),
        })
    }
}

pub(crate) fn emit(
    channel: &Channel<Value>,
    run: &str,
    session: &str,
    sequence: &mut u64,
    mut event: Value,
) -> Result<(), String> {
    event["runId"] = json!(run);
    event["sessionId"] = json!(session);
    event["sequence"] = json!(*sequence);
    *sequence += 1;
    channel
        .send(event)
        .map_err(|_| "Kênh giao diện đã đóng".into())
}
