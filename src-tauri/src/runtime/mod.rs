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
pub(crate) async fn model_show(runtime: &Runtime, model: &str) -> Option<Value> {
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
    ollama: Ollama,
    pub(crate) model_gate: Arc<RwLock<()>>,
    /// Agent steps waiting for the user's Allow/Deny, keyed by approval id.
    pub(crate) approvals: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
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
