//! Agents as configuration (after anomalyco/opencode's agent definitions, MIT; no code copied).
//!
//! An agent is a pack: a base engine (`chat`, `agent`, `code`) plus its name, instructions, tools,
//! permission rules and limits. The app's three agents are packs in `src-tauri/agents/*.json`;
//! plugins add more in their `plugin.json` (`agents`). The base decides what an agent may do at
//! most: which tools exist, the permission rules, how the engine runs. A plugin's agent only
//! narrows that: a subset of the tools, stricter rules, fewer rounds and its own instructions
//! added to the base's. The mode select next to the input picks one per session.
use super::permission::{self, rules, strictest, Effect, Rule};
use crate::storage::InferenceSettings;
use harness_plugins::{manifest::Agent as Pack, project};
use serde_json::{json, Value};
use std::{sync::OnceLock, time::Duration};

/// The app's own agents, in the order of the mode select.
const BUILTIN: [&str; 3] = [include_str!("../../agents/chat.json"), include_str!("../../agents/agent.json"), include_str!("../../agents/code.json")];

/// Hint for answers that use web results, when the agent has no instructions of its own.
pub const WEB_HINT: &str = "Dùng kết quả tra cứu để trả lời và dẫn nguồn URL cụ thể. Nếu tra cứu thất bại, nói rõ và không tự tạo nguồn.";

#[derive(Clone, Debug)]
pub struct AgentInfo {
    /// `chat`, `agent`, `code`, or a plugin agent's id (`<plugin>_<name>`).
    pub id: String,
    pub name: String,
    pub description: String,
    /// The engine this agent runs on; behaviour that differs by engine checks this, never `id`.
    pub base: &'static str,
    /// The plugin that declares this agent; `None` for the app's own.
    pub plugin: Option<String>,
    /// Whether it comes with the project folder (`.openharness/agents`, harness_plugins::project).
    pub project: bool,
    /// Whether the small-model guards (agent/guards) run, and the turn is prepared with the
    /// decision, the clock and the recent context.
    pub guards: bool,
    /// The base's rules (the app's own packs).
    pub rules: Vec<Rule>,
    /// A plugin agent's rules; they can only make `rules` stricter (`effect`).
    pub extra: Vec<Rule>,
    /// Model rounds before the last, tool-less round.
    pub max_rounds: usize,
    /// Whole-turn limit, not counting time spent waiting for the user's approval.
    pub turn_limit: Duration,
    /// Whether memories are extracted from the turn afterwards. Code turns are not: commands,
    /// test output and file contents do not belong in the vault.
    pub extract_memory: bool,
    /// The pack's own instructions, added to the base's.
    pub notes: String,
    /// Tool names the pack keeps; all the base offers when `None`.
    pub keep: Option<Vec<String>>,
    /// Whether the tools of enabled plugins are offered.
    pub plugin_tools: bool,
}

fn base_name(base: &str) -> &'static str {
    match base {
        "agent" => "agent",
        "code" => "code",
        _ => "chat",
    }
}

fn builtin() -> &'static [AgentInfo] {
    static AGENTS: OnceLock<Vec<AgentInfo>> = OnceLock::new();
    AGENTS.get_or_init(|| {
        BUILTIN
            .iter()
            .map(|text| {
                let pack: Pack = serde_json::from_str(text).expect("built-in agent pack");
                pack.validate(None).expect("built-in agent pack");
                let base = base_name(&pack.base);
                AgentInfo {
                    id: pack.id.clone(),
                    name: pack.name.clone(),
                    description: pack.description.clone(),
                    base,
                    plugin: None,
                    project: false,
                    guards: pack.guards.unwrap_or(base == "agent"),
                    rules: rules(&pack.permission),
                    extra: Vec::new(),
                    max_rounds: pack.max_rounds.map_or(super::MAX_STEPS, |n| n as usize),
                    turn_limit: Duration::from_secs(u64::from(pack.turn_minutes.unwrap_or(5)) * 60),
                    extract_memory: pack.memory.unwrap_or(true),
                    notes: pack.instructions.clone(),
                    keep: pack.tools.clone(),
                    plugin_tools: pack.plugin_tools.unwrap_or(base == "agent"),
                }
            })
            .collect()
    })
}

/// A plugin's pack on top of the app's agent for its base: it can only narrow it.
pub fn from_plugin(plugin: &str, pack: &Pack) -> AgentInfo {
    let base = builtin().iter().find(|a| a.id == base_name(&pack.base)).cloned().unwrap_or_else(|| builtin()[0].clone());
    AgentInfo {
        id: pack.id.clone(),
        name: pack.name.clone(),
        description: pack.description.clone(),
        plugin: Some(plugin.to_string()),
        guards: base.guards && pack.guards.unwrap_or(true),
        extra: rules(&pack.permission),
        max_rounds: pack.max_rounds.map_or(base.max_rounds, |n| base.max_rounds.min(n as usize)),
        turn_limit: pack.turn_minutes.map_or(base.turn_limit, |m| base.turn_limit.min(Duration::from_secs(u64::from(m) * 60))),
        extract_memory: base.extract_memory && pack.memory.unwrap_or(true),
        notes: pack.instructions.clone(),
        keep: pack.tools.clone(),
        // Only where the base offers them: a chat-based agent cannot add other plugins' tools.
        plugin_tools: base.plugin_tools && pack.plugin_tools.unwrap_or(true),
        ..base
    }
}

/// The agents of the project folder, once the person has allowed them. The same as a plugin's:
/// they can only narrow their base.
fn from_project(folder: &str) -> Vec<AgentInfo> {
    let Some(found) = super::workspace_root(folder).ok().and_then(|root| project::allowed(&root)) else { return Vec::new() };
    found.agents.iter().map(|a| AgentInfo { id: project::agent_id(&a.pack.id), plugin: None, project: true, ..from_plugin("", &a.pack) }).collect()
}

/// The app's agents, then those of enabled plugins.
pub fn all() -> Vec<AgentInfo> {
    let mut agents = builtin().to_vec();
    for (plugin, pack) in crate::plugins::agents() {
        if !agents.iter().any(|a| a.id == pack.id) {
            agents.push(from_plugin(&plugin, &pack));
        }
    }
    agents
}

fn find(id: &str) -> Option<AgentInfo> {
    builtin().iter().find(|a| a.id == id).cloned().or_else(|| {
        crate::plugins::agents().into_iter().find(|(_, pack)| pack.id == id).map(|(plugin, pack)| from_plugin(&plugin, &pack))
    })
}

/// An agent by id; an unknown id (a removed plugin's) is chat.
pub fn by_id(id: &str) -> AgentInfo {
    find(id).unwrap_or_else(|| builtin()[0].clone())
}

/// The agent the session settings choose: the picked agent, else the old switches (Code wins).
pub fn select(settings: &InferenceSettings) -> AgentInfo {
    if !settings.agent.is_empty() {
        if let Some(agent) = find(&settings.agent) {
            return agent;
        }
        if settings.agent.starts_with(project::AGENT_PREFIX) {
            if let Some(agent) = from_project(&settings.agent_workspace).into_iter().find(|a| a.id == settings.agent) {
                return agent;
            }
        }
    }
    by_id(if settings.code_mode { "code" } else if settings.agent_mode { "agent" } else { "chat" })
}

/// A project's agent that is not allowed any more, or not in this folder, stops the turn: going on
/// with its base would drop the agent's own refusals without a word.
pub fn check_project(settings: &InferenceSettings) -> Result<(), String> {
    if settings.agent.starts_with(project::AGENT_PREFIX) && select(settings).id != settings.agent {
        return Err("Agent của dự án chưa được cho dùng, vừa thay đổi hoặc không có trong thư mục này. Xem lại agent của dự án hoặc chọn chế độ khác.".into());
    }
    Ok(())
}

/// The agents for the mode select; those of a project only while its `folder` is selected.
#[tauri::command]
pub fn agent_list(folder: String) -> Vec<Value> {
    all()
        .into_iter()
        .chain(from_project(&folder))
        .map(|a| json!({"id": a.id, "name": a.name, "description": a.description, "base": a.base, "plugin": a.plugin, "project": a.project}))
        .collect()
}

impl AgentInfo {
    /// Whether a call runs, asks or is refused: the base's rules, made stricter by a plugin's.
    pub fn effect(&self, action: &str, resource: &str) -> Effect {
        self.tighten(permission::evaluate(&self.rules, action, resource), action, resource)
    }

    /// `effect` made stricter by the pack's own rules (plugin tools: action `plugin`, resource
    /// the tool name).
    pub fn tighten(&self, effect: Effect, action: &str, resource: &str) -> Effect {
        permission::last_match(&self.extra, action, resource).map_or(effect, |own| strictest(effect, own))
    }

    /// The tools offered this turn: what the base offers (`Tool::offered`), plugin tools if the
    /// pack takes them, the page shared from a browser, the tabs of the person's own browser when
    /// the message is about them, narrowed to the pack's list.
    pub fn tools(&self, web: bool, workspace: bool, shared_page: bool, tabs: bool) -> Value {
        let mut tools = super::turn_tools(self.base, web, workspace);
        if self.plugin_tools {
            crate::plugins::extend_tools(&mut tools);
        }
        if let Some(list) = tools.as_array_mut().filter(|_| self.base != "code") {
            let specs = super::tool::Registry::builtin().specs(|name| shared_page && name == "shared_page" || tabs && name.starts_with("tab_"));
            list.extend(specs.as_array().into_iter().flatten().cloned());
        }
        if let (Some(keep), Some(list)) = (&self.keep, tools.as_array_mut()) {
            list.retain(|t| t["function"]["name"].as_str().is_some_and(|name| keep.iter().any(|k| k == name)));
        }
        tools
    }

    /// The base's instructions (chat has none: its system prompt is the user's setting), then the
    /// pack's own.
    pub fn instructions(&self, web: bool, workspace: &str) -> Option<String> {
        let base = match self.base {
            "agent" => Some(super::instructions(web, workspace)),
            "code" => Some(super::code_instructions(web, workspace)),
            _ if web && !self.notes.is_empty() => Some(WEB_HINT.to_string()),
            _ => None,
        };
        if self.notes.trim().is_empty() && self.missing().is_empty() {
            return base;
        }
        let missing = self.missing();
        let missing = if missing.is_empty() { String::new() } else {
            format!("Agent này không có công cụ {}. Đừng hứa hay thử dùng chúng; nếu yêu cầu cần đến, hãy nói rõ là agent này không làm được và nêu điều nên làm.\n\n", missing.join(", "))
        };
        let own = format!("{missing}Hướng dẫn riêng của agent {}: {}", self.name, self.notes.trim());
        Some(match base {
            Some(base) => format!("{base}\n\n{own}"),
            None => own,
        })
    }

    /// The tools for changing things that the base's instructions speak of and this agent lacks.
    fn missing(&self) -> Vec<&'static str> {
        let Some(keep) = self.keep.as_ref().filter(|_| self.base == "code") else { return Vec::new() };
        ["edit", "write_file", "run_command"].into_iter().filter(|name| !keep.iter().any(|k| k == name)).collect()
    }

    /// Whether it can write files at all.
    pub fn writes(&self) -> bool {
        self.keep.as_ref().is_none_or(|keep| keep.iter().any(|k| k == "edit" || k == "write_file"))
    }

    /// A note for an answer of a read-only agent that claims a file was changed: qwen3-vl:8b
    /// wrote "Đã sửa tệp calc.py" without any tool to do it, and after being told so.
    pub fn unwritten_note(&self, answer: &str) -> Option<&'static str> {
        const CLAIMS: [&str; 12] = ["đã sửa", "đã tạo", "đã được sửa", "đã được tạo", "đã ghi", "đã cập nhật", "đã thêm", "đã xoá", "đã xóa", "i have updated", "i've updated", "has been updated"];
        let answer = answer.to_lowercase();
        (self.base == "code" && !self.writes() && CLAIMS.iter().any(|claim| answer.contains(claim)))
            .then_some("\n\n> ⚠️ Agent này chỉ đọc: chưa có tệp nào được sửa hay tạo.")
    }

    /// How long Ollama may send nothing. It sends nothing while a model writes a tool call, so a
    /// code turn writing a long file needs minutes (the 30-minute turn limit still applies).
    pub fn silence(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if self.base == "code" { 600 } else { 120 })
    }

    /// Code writes a whole file in one tool call; a fixed output limit cuts the call off and it is
    /// lost. So each code round may use all the context left (session::output_room).
    pub fn fills_context(&self) -> bool {
        self.base == "code"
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
        self.base != "code"
    }

    /// Code turns sample steadily: no repeat penalty (code repeats keywords, and the penalty broke
    /// tool calls), no top_p/top_k, temperature at most 0.3. Others keep the user's settings.
    pub fn sampling(&self, options: &mut Value) {
        if self.base != "code" {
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
        assert_eq!(names(by_id("chat").tools(true, false, false, false)), ["current_time", "web_search", "fetch_url"]);
        assert_eq!(names(by_id("chat").tools(false, false, false, false)), ["current_time"]);
        assert_eq!(names(by_id("agent").tools(true, true, false, false)).len(), 15);
        // A shared page is for talking about it: chat and agent, not code.
        assert_eq!(names(by_id("chat").tools(false, false, true, false)), ["current_time", "shared_page"]);
        assert_eq!(names(by_id("agent").tools(true, true, true, false)).last().unwrap(), "shared_page");
        assert!(!names(by_id("code").tools(true, true, true, false)).iter().any(|n| n == "shared_page"));
        assert_eq!(names(by_id("chat").tools(false, false, false, true)), ["current_time", "tab_list", "tab_read", "tab_open"]);
        assert!(!names(by_id("code").tools(true, true, false, true)).iter().any(|n| n.starts_with("tab_")));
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
        assert_eq!(names(code.tools(false, true, false, false)), ["current_time", "list_dir", "read_file", "edit", "write_file", "delete_file", "glob", "grep", "run_command", "background_job", "update_todos", "ask_user"]);
        assert_eq!(names(code.tools(true, true, false, false)), ["current_time", "web_search", "fetch_url", "list_dir", "read_file", "edit", "write_file", "delete_file", "glob", "grep", "run_command", "background_job", "update_todos", "ask_user"]);
        assert!(!code.guards && !code.extract_memory);
        assert_eq!((code.max_rounds, code.turn_limit.as_secs()), (25, 1800), "qwen3.5:4b wrote the GREEN LEAF page (3 files) in 1120 s on 10/12");
        let agent = by_id("agent");
        assert_eq!((agent.max_rounds, agent.turn_limit.as_secs(), agent.extract_memory), (10, 300, true));
        assert_eq!(permission::evaluate(&code.rules, "shell", "cargo test"), permission::Effect::Ask);
        assert_eq!(permission::evaluate(&code.rules, "edit", "a.py"), permission::Effect::Ask);
        assert_eq!(permission::evaluate(&code.rules, "read", "a.py"), permission::Effect::Allow);
        assert!(code.instructions(false, "D:/x").unwrap().contains("D:/x"));
    }

    fn pack(json: Value) -> Pack {
        let pack: Pack = serde_json::from_value(json).unwrap();
        pack.validate(Some("demo_")).unwrap();
        pack
    }

    #[test]
    fn builtin_packs_load_in_order() {
        let ids: Vec<String> = all().into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["chat", "agent", "code"]);
        assert!(builtin().iter().all(|a| a.plugin.is_none() && !a.name.is_empty() && !a.description.is_empty()));
    }

    /// A plugin's agent can narrow its base, never widen it: allowing commands without asking,
    /// tools the base does not have, more rounds or memory on Code are all ignored.
    #[test]
    fn plugin_agents_only_narrow_their_base() {
        let review = from_plugin("demo", &pack(json!({
            "id": "demo_review", "name": "Review", "base": "code",
            "instructions": "Chỉ đọc mã và nhận xét.",
            "tools": ["read_file", "grep", "browser_open"],
            "permission": [{"action": "shell", "effect": "allow"}, {"action": "edit", "effect": "deny"}],
            "maxRounds": 50, "turnMinutes": 60, "memory": true
        })));
        assert_eq!(review.base, "code");
        assert_eq!(review.plugin.as_deref(), Some("demo"));
        assert_eq!(names(review.tools(true, true, false, false)), ["read_file", "grep"], "browser_open is not a code tool");
        assert_eq!(review.effect("shell", "rm -rf ."), Effect::Ask, "an allow cannot skip the base's ask");
        assert_eq!(review.effect("edit", "a.py"), Effect::Deny);
        assert_eq!(review.effect("read", "a.py"), Effect::Allow);
        assert_eq!((review.max_rounds, review.turn_limit.as_secs()), (25, 1800));
        assert!(!review.extract_memory && !review.guards);
        let text = review.instructions(false, "D:/x").unwrap();
        assert!(text.contains("D:/x") && text.ends_with("Hướng dẫn riêng của agent Review: Chỉ đọc mã và nhận xét."));
        assert_eq!(review.silence(), Duration::from_secs(600), "engine behaviour follows the base");

        let short = from_plugin("demo", &pack(json!({"id": "demo_quick", "name": "Nhanh", "base": "agent", "maxRounds": 3, "turnMinutes": 1, "guards": false})));
        assert_eq!((short.max_rounds, short.turn_limit.as_secs(), short.guards), (3, 60, false));
        assert!(short.plugin_tools, "the agent base offers plugin tools");
        let narrowed = from_plugin("demo", &pack(json!({"id": "demo_plain", "name": "Thuần", "base": "agent", "pluginTools": false})));
        assert!(!narrowed.plugin_tools, "an agent can leave plugin tools out");
        let chat = from_plugin("demo", &pack(json!({"id": "demo_chat", "name": "Chat", "base": "chat", "pluginTools": true})));
        assert!(!chat.plugin_tools, "a chat-based agent cannot add plugin tools its base lacks");
    }

    #[test]
    fn plugin_rules_can_refuse_plugin_tools() {
        let quiet = from_plugin("demo", &pack(json!({"id": "demo_quiet", "name": "Quiet", "base": "agent",
            "permission": [{"action": "plugin", "resource": "discord_send", "effect": "deny"}]})));
        assert_eq!(quiet.tighten(Effect::Ask, "plugin", "discord_send"), Effect::Deny);
        assert_eq!(quiet.tighten(Effect::Allow, "plugin", "discord_read"), Effect::Allow);
        assert_eq!(by_id("agent").tighten(Effect::Allow, "plugin", "discord_send"), Effect::Allow);
    }

    #[test]
    fn chat_pack_with_notes_keeps_the_web_hint() {
        let notes = from_plugin("demo", &pack(json!({"id": "demo_notes", "name": "Ghi chú", "base": "chat", "instructions": "Trả lời bằng gạch đầu dòng."})));
        assert_eq!(notes.instructions(true, "").unwrap(), format!("{WEB_HINT}\n\nHướng dẫn riêng của agent Ghi chú: Trả lời bằng gạch đầu dòng."));
        assert_eq!(notes.instructions(false, "").unwrap(), "Hướng dẫn riêng của agent Ghi chú: Trả lời bằng gạch đầu dòng.");
        assert!(by_id("chat").instructions(true, "").is_none(), "plain chat still uses the turn's own web hint");
    }

    #[test]
    fn the_picked_agent_wins_and_unknown_ones_fall_back() {
        let mut s = crate::storage::InferenceSettings { agent: "code".into(), ..Default::default() };
        assert_eq!(select(&s).id, "code");
        s.agent = "gone_plugin_agent".into();
        s.agent_mode = true;
        assert_eq!(select(&s).id, "agent", "a removed plugin's agent falls back to the switches");
        assert_eq!(by_id("gone_plugin_agent").id, "chat");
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
