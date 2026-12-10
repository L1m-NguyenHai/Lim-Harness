//! Agents as configuration (after anomalyco/opencode's agent definitions, MIT; no code copied).
//!
//! An agent is its tools, its instructions, its permission rules and whether the small-model
//! guards run. Two built-ins, picked by the existing Agent switch in Settings: "agent" and "chat".
use super::permission::{self, Rule};
use serde_json::Value;

pub struct AgentInfo {
    pub id: &'static str,
    /// Whether the small-model guards (agent/guards) run, and the turn is prepared with the
    /// decision, the clock and the recent context.
    pub guards: bool,
    pub rules: Vec<Rule>,
}

pub fn select(agent_mode: bool) -> AgentInfo {
    AgentInfo { id: if agent_mode { "agent" } else { "chat" }, guards: agent_mode, rules: permission::defaults() }
}

impl AgentInfo {
    /// The tools offered this turn (see `turn_tools` for which tools each setting allows).
    pub fn tools(&self, web: bool, workspace: bool) -> Value {
        super::turn_tools(self.id == "agent", web, workspace)
    }

    /// The agent's own instructions; chat has none (its system prompt is the user's setting).
    pub fn instructions(&self, web: bool, workspace: &str) -> Option<String> {
        (self.id == "agent").then(|| super::instructions(web, workspace))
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
        assert_eq!(names(select(false).tools(true, false)), ["current_time", "web_search", "fetch_url"]);
        assert_eq!(names(select(false).tools(false, false)), ["current_time"]);
        assert_eq!(names(select(true).tools(true, true)).len(), 15);
    }

    #[test]
    fn only_the_agent_has_guards_and_instructions() {
        assert!(select(true).guards && !select(false).guards);
        assert!(select(false).instructions(true, "").is_none());
        assert_eq!(select(true).instructions(true, "D:/x"), Some(crate::agent::instructions(true, "D:/x")));
        assert_eq!(select(true).id, "agent");
        assert_eq!(select(false).id, "chat");
    }
}
