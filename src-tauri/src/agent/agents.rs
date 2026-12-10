//! Agents as configuration (after anomalyco/opencode's agent definitions, MIT; no code copied).
//!
//! An agent is its tools, its instructions, its permission rules and whether the small-model
//! guards run. Three built-ins, picked by the mode select next to the input: "chat", "agent"
//! (web pages and the in-app browser) and "code" (files and commands in the project folder).
use super::permission::{self, Rule};
use crate::storage::InferenceSettings;
use serde_json::Value;
use std::time::Duration;

pub struct AgentInfo {
    pub id: &'static str,
    /// Whether the small-model guards (agent/guards) run, and the turn is prepared with the
    /// decision, the clock and the recent context.
    pub guards: bool,
    pub rules: Vec<Rule>,
    /// Model rounds before the last, tool-less round.
    pub max_rounds: usize,
    /// Whole-turn limit, not counting time spent waiting for the user's approval.
    pub turn_limit: Duration,
    /// Whether memories are extracted from the turn afterwards. Code turns are not: commands,
    /// test output and file contents do not belong in the vault.
    pub extract_memory: bool,
}

/// "chat" | "agent" | "code"; anything else is chat.
pub fn by_id(id: &str) -> AgentInfo {
    match id {
        "agent" => AgentInfo { id: "agent", guards: true, rules: permission::defaults(), max_rounds: super::MAX_STEPS, turn_limit: Duration::from_secs(300), extract_memory: true },
        // A code turn reads, edits, waits for approval, runs tests and fixes again: longer and more rounds.
        "code" => AgentInfo { id: "code", guards: false, rules: permission::code_defaults(), max_rounds: 25, turn_limit: Duration::from_secs(1800), extract_memory: false },
        _ => AgentInfo { id: "chat", guards: false, rules: permission::defaults(), max_rounds: super::MAX_STEPS, turn_limit: Duration::from_secs(300), extract_memory: true },
    }
}

/// The agent the session settings choose; Code wins when both switches are on.
pub fn select(settings: &InferenceSettings) -> AgentInfo {
    by_id(if settings.code_mode { "code" } else if settings.agent_mode { "agent" } else { "chat" })
}

impl AgentInfo {
    /// The tools offered this turn (each tool declares where it belongs, `Tool::offered`).
    pub fn tools(&self, web: bool, workspace: bool) -> Value {
        super::turn_tools(self.id, web, workspace)
    }

    /// The agent's own instructions; chat has none (its system prompt is the user's setting).
    pub fn instructions(&self, web: bool, workspace: &str) -> Option<String> {
        match self.id {
            "agent" => Some(super::instructions(web, workspace)),
            "code" => Some(super::code_instructions(web, workspace)),
            _ => None,
        }
    }

    /// How long Ollama may send nothing. It sends nothing while a model writes a tool call, so a
    /// code turn writing a long file needs minutes (the 30-minute turn limit still applies).
    pub fn silence(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if self.id == "code" { 600 } else { 120 })
    }

    /// Code writes a whole file in one tool call; a fixed output limit cuts the call off and it is
    /// lost. So each code round may use all the context left (session::output_room).
    pub fn fills_context(&self) -> bool {
        self.id == "code"
    }

    /// Code keeps at least half the window free for writing, so older steps are trimmed earlier
    /// instead of leaving a file no room.
    pub fn fit(&self, context_size: usize, mut settings: InferenceSettings) -> (usize, InferenceSettings) {
        if self.fills_context() {
            settings.num_predict = settings.num_predict.max(context_size / 2);
        }
        (context_size, settings)
    }

    /// The app may search the web before the model sees the request (with Tìm web on); Code
    /// never does (spec 5.1).
    pub fn searches_first(&self) -> bool {
        self.id != "code"
    }

    /// Code turns sample steadily: no repeat penalty (code repeats keywords, and the penalty broke
    /// tool calls), no top_p/top_k, temperature at most 0.3. Others keep the user's settings.
    pub fn sampling(&self, options: &mut Value) {
        if self.id != "code" {
            return;
        }
        if let Some(o) = options.as_object_mut() {
            for key in ["top_p", "top_k", "repeat_penalty"] {
                o.remove(key);
            }
            let temperature = o.get("temperature").and_then(Value::as_f64).unwrap_or(0.3).min(0.3);
            o.insert("temperature".into(), serde_json::json!(temperature));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tools: serde_json::Value) -> Vec<String> {
        tools.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn chat_and_agent_offer_the_old_tools() {
        assert_eq!(names(by_id("chat").tools(true, false)), ["current_time", "web_search", "fetch_url"]);
        assert_eq!(names(by_id("chat").tools(false, false)), ["current_time"]);
        assert_eq!(names(by_id("agent").tools(true, true)).len(), 15);
    }

    #[test]
    fn only_the_agent_has_guards_and_instructions() {
        assert!(by_id("agent").guards && !by_id("chat").guards);
        assert!(by_id("chat").instructions(true, "").is_none());
        assert_eq!(by_id("agent").instructions(true, "D:/x"), Some(crate::agent::instructions(true, "D:/x")));
        assert_eq!(by_id("agent").id, "agent");
        assert_eq!(by_id("chat").id, "chat");
    }

    #[test]
    fn code_agent_has_its_tools_rules_and_limits() {
        let code = by_id("code");
        assert_eq!(names(code.tools(false, true)), ["current_time", "list_dir", "read_file", "edit", "write_file", "delete_file", "glob", "grep", "run_command"]);
        assert_eq!(names(code.tools(true, true)), ["current_time", "web_search", "fetch_url", "list_dir", "read_file", "edit", "write_file", "delete_file", "glob", "grep", "run_command"]);
        assert!(!code.guards && !code.extract_memory);
        assert_eq!((code.max_rounds, code.turn_limit.as_secs()), (25, 1800), "qwen3.5:4b wrote the GREEN LEAF page (3 files) in 1120 s on 10/12");
        let agent = by_id("agent");
        assert_eq!((agent.max_rounds, agent.turn_limit.as_secs(), agent.extract_memory), (10, 300, true));
        assert_eq!(permission::evaluate(&code.rules, "shell", "cargo test"), permission::Effect::Ask);
        assert_eq!(permission::evaluate(&code.rules, "edit", "a.py"), permission::Effect::Ask);
        assert_eq!(permission::evaluate(&code.rules, "read", "a.py"), permission::Effect::Allow);
        assert!(code.instructions(false, "D:/x").unwrap().contains("D:/x"));
    }

    #[test]
    fn settings_pick_the_agent() {
        let mut s = crate::storage::InferenceSettings::default();
        assert_eq!(select(&s).id, "chat");
        s.agent_mode = true;
        assert_eq!(select(&s).id, "agent");
        s.code_mode = true;
        assert_eq!(select(&s).id, "code");
    }

    /// Spec 5.1: Code does not search the web before the model sees the request (file names and
    /// pasted code would go to the search engine).
    /// Ollama sends nothing while a model writes a tool call: a code turn writing a long file
    /// (qwen3.5:4b, GREEN LEAF page, 10/12) stayed silent past 2 minutes and was stopped.
    #[test]
    fn code_waits_longer_for_ollama() {
        assert_eq!(by_id("code").silence(), std::time::Duration::from_secs(600));
        assert_eq!(by_id("chat").silence(), std::time::Duration::from_secs(120));
    }

    #[test]
    fn only_code_rounds_fill_the_context() {
        assert!(by_id("code").fills_context());
        assert!(!by_id("chat").fills_context() && !by_id("agent").fills_context());
    }

    #[test]
    fn code_keeps_half_the_window_for_output() {
        let settings = crate::storage::InferenceSettings { num_predict: 2048, ..Default::default() };
        assert_eq!(by_id("code").fit(8192, settings.clone()).1.num_predict, 4096);
        assert_eq!(by_id("code").fit(32768, settings.clone()).1.num_predict, 16384);
        assert_eq!(by_id("code").fit(4096, settings.clone()).1.num_predict, 2048);
        assert_eq!(by_id("chat").fit(8192, settings).1.num_predict, 2048);
    }

    #[test]
    fn code_does_not_search_first() {
        assert!(!by_id("code").searches_first());
        assert!(by_id("chat").searches_first() && by_id("agent").searches_first());
    }

    #[test]
    fn code_sampling_is_steady() {
        let mut o = serde_json::json!({"temperature":0.7,"top_p":0.9,"top_k":40,"repeat_penalty":1.1,"num_ctx":8192});
        by_id("code").sampling(&mut o);
        assert_eq!(o, serde_json::json!({"temperature":0.3,"num_ctx":8192}));
        let mut low = serde_json::json!({"temperature":0.1});
        by_id("code").sampling(&mut low);
        assert_eq!(low["temperature"], 0.1);
        let mut same = serde_json::json!({"temperature":0.7,"top_p":0.9});
        by_id("agent").sampling(&mut same);
        assert_eq!(same, serde_json::json!({"temperature":0.7,"top_p":0.9}));
    }
}
