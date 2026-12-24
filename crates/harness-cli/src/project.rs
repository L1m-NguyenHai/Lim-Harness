//! `open-harness project`, `/project` and `/agent`: the skills and agents that come with the
//! workspace (`harness_plugins::project`), read by the person before any of them is used. The
//! choice is shared with the desktop app.
//!
//! The CLI has no agents of its own, so a project's agent narrows the current mode (Plan or
//! Build): its base and `tools` leave tools out, its rules refuse or ask more, never less.
use crate::{
    engine::{approval, Event, Turn},
    tui::{Row, Tone},
    workspace::text_arg,
};
use harness_core::trust::State;
use harness_plugins::{
    manifest::Agent,
    permission::{self, Effect},
    project::{self, Project, Skill, SKILL_TOOL},
};
use serde_json::Value;
use std::path::Path;
use tokio::sync::mpsc;

/// An allowed agent of the project, picked for a turn.
pub struct Picked(Agent);

/// The names the CLI's tools have in agent files (the desktop app's), and their permission action.
fn known_as(tool: &str) -> Option<(&'static [&'static str], &'static str)> {
    Some(match tool {
        "list_files" => (&["list_dir", "glob"], "read"),
        "search_text" => (&["grep"], "read"),
        "read_file" => (&["read_file"], "read"),
        "propose_edit" => (&["edit", "write_file"], "edit"),
        "request_check" => (&["run_command"], "shell"),
        SKILL_TOOL => (&[SKILL_TOOL], SKILL_TOOL),
        _ => return None,
    })
}

impl Picked {
    /// The project's agent `id`; an error when it is not there or no longer allowed, so a turn
    /// never goes on without the limits the person picked.
    pub fn find(root: &Path, id: &str) -> Result<Self, String> {
        project::allowed(root)
            .and_then(|found| found.agents.into_iter().find(|a| a.pack.id == id))
            .map(|agent| Self(agent.pack))
            .ok_or_else(|| format!("Agent {id} không có, chưa được cho dùng hoặc vừa thay đổi. Xem /project, hoặc /agent off để bỏ."))
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// What the agent's base has in the app, narrowed by its own list.
    pub fn offers(&self, tool: &str) -> bool {
        let kept = |name: &str| self.0.tools.as_ref().is_none_or(|keep| keep.iter().any(|k| k == name));
        match known_as(tool) {
            Some((names, action)) => {
                (self.0.base == "code" || self.0.base == "agent" && action != "shell") && names.iter().any(|name| kept(name))
            }
            None => self.0.base == "agent" && self.0.plugin_tools.unwrap_or(true) && kept(tool),
        }
    }

    pub fn rounds(&self, most: usize) -> usize {
        self.0.max_rounds.map_or(most, |n| most.min(n as usize + 1))
    }

    /// Added to the system prompt.
    pub fn notes(&self) -> String {
        let notes = self.0.instructions.trim();
        if notes.is_empty() { String::new() } else { format!("\n\nHướng dẫn riêng của agent {}: {notes}", self.0.name) }
    }

    fn effect(&self, action: &str, resource: &str) -> Option<Effect> {
        permission::last_match(&permission::rules(&self.0.permission), action, resource)
    }
}

/// The agent's rules on a call, before the tool's own checks and approval.
pub async fn check(turn: &Turn<'_>, tool: &str, args: &Value, events: &mpsc::Sender<Event>) -> Result<(), String> {
    let Some(agent) = turn.agent else { return Ok(()) };
    if !agent.offers(tool) {
        return Err("Công cụ không khả dụng với agent đang chọn.".into());
    }
    let action = known_as(tool).map_or("plugin", |(_, action)| action);
    // The same resources as in the app, so a rule works in both.
    let resource = match tool {
        "read_file" | "propose_edit" => {
            let kind = if tool == "read_file" { "read_file" } else { "write_file" };
            harness_core::workspace::workspace_path(turn.root, kind, text_arg(args, "path")?)?.display().to_string()
        }
        "list_files" | "search_text" => turn.root.display().to_string(),
        "request_check" => {
            let name = text_arg(args, "name")?;
            turn.tasks.iter().find(|task| task.name == name).map(|task| format!("{} {}", task.executable.display(), task.args.join(" "))).unwrap_or_default()
        }
        SKILL_TOOL => args["name"].as_str().unwrap_or_default().trim().to_string(),
        _ => tool.to_string(),
    };
    // These ask by themselves; `allow` in a project's file does not change that.
    let asks_anyway = matches!(tool, "propose_edit" | "request_check")
        || action == "plugin" && crate::plugins::host(Some(turn.model)).needs_approval(tool).unwrap_or(true);
    match agent.effect(action, &resource) {
        Some(Effect::Deny) => Err("Thao tác này bị chặn theo luật quyền.".into()),
        Some(Effect::Ask) if !asks_anyway => {
            let detail = serde_json::to_string_pretty(args).unwrap_or_default();
            if approval(events, format!("{tool} (agent {} hỏi trước)", agent.name()), detail).await {
                Ok(())
            } else {
                Err("Người dùng từ chối thao tác. Không yêu cầu lại cùng thao tác.".into())
            }
        }
        _ => Ok(()),
    }
}

/// The allowed skills a turn may read.
pub fn skills(root: &Path, agent: Option<&Picked>) -> Vec<Skill> {
    if agent.is_some_and(|agent| !agent.offers(SKILL_TOOL)) {
        return Vec::new();
    }
    project::allowed(root).map(|found| found.skills).unwrap_or_default()
}

/// Bytes of the skill list for a model here (8K window) and for an online one.
fn limit(online: bool) -> usize {
    if online { 6_000 } else { 1_500 }
}

/// The names of the skills, then the project's rules (`rules::for_turn`).
pub fn with_skills(rules: String, root: &Path, online: bool, agent: Option<&Picked>) -> String {
    let (skills, _) = project::skills_prompt(&skills(root, agent), limit(online));
    [skills, rules].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

fn summary(found: &Project) -> String {
    format!("{} agent, {} skill", found.agents.len(), found.skills.len())
}

/// What to tell once at start: something waits for a decision, or cannot be used.
pub fn notice(root: &Path) -> Option<String> {
    let found = project::read(root);
    match found.state {
        State::New if !found.is_empty() => Some(format!("Dự án có {}, chưa được dùng.", summary(&found))),
        State::Changed => Some("Agent hoặc skill của dự án đã thay đổi nên tạm không được dùng.".into()),
        State::New if !found.problems.is_empty() => Some("Dự án có tệp agent hoặc skill bị lỗi.".into()),
        _ => None,
    }
}

fn status(state: State) -> &'static str {
    match state {
        State::New => "chưa quyết định, chưa được dùng",
        State::Changed => "đã thay đổi từ lần cho dùng, tạm không được dùng",
        State::Allowed => "đang dùng",
        State::Refused => "không dùng",
    }
}

/// Everything the person allows, as they read it.
fn content(found: &Project) -> Vec<String> {
    let mut lines = Vec::new();
    for agent in &found.agents {
        lines.push(format!("── agent {} · {}", agent.pack.id, agent.pack.name));
        lines.extend(agent.text.lines().map(str::to_string));
        lines.push(String::new());
    }
    for skill in &found.skills {
        lines.push(format!("── skill {}", skill.name));
        lines.extend(skill.text.lines().map(|line| line.replace('\t', "    ")));
        lines.push(String::new());
    }
    lines
}

fn problems(found: &Project) -> Vec<String> {
    let mut lines: Vec<String> = found.problems.iter().map(|p| format!("Không dùng được {}: {}", p.file, p.reason)).collect();
    let (_, listed) = project::skills_prompt(&found.skills, limit(false));
    if listed < found.skills.len() {
        lines.push(format!("Model trên máy chỉ được giới thiệu {listed}/{} skill đầu.", found.skills.len()));
    }
    lines
}

const NONE: &str = "Workspace này không có agent hoặc skill (.openharness/agents, .agents/skills).";

/// The `/project` panel, after `allowed` is applied. Allowing needs the same content to have
/// been printed before (`shown`).
pub fn panel(root: &Path, allowed: Option<bool>, shown: &mut Option<String>) -> Result<Vec<Row>, String> {
    let mut found = project::read(root);
    let muted = |text: String| vec![(Tone::Muted, text)];
    if found.is_empty() {
        return Ok(if found.problems.is_empty() { vec![muted(NONE.into())] } else { problems(&found).into_iter().map(muted).collect() });
    }
    let unread = allowed == Some(true) && shown.as_ref() != Some(&found.digest);
    if let Some(allowed) = allowed.filter(|_| !unread) {
        project::decide(root, &found.digest, allowed)?;
        found.state = if allowed { State::Allowed } else { State::Refused };
    }
    let mut rows: Vec<Row> = vec![vec![
        (Tone::Plain, format!("{}: ", summary(&found))),
        (if found.state == State::Allowed { Tone::Green } else { Tone::Bold }, status(found.state).into()),
    ]];
    if allowed.is_none() || unread {
        rows.push(Vec::new());
        rows.extend(content(&found).into_iter().map(|line| vec![(Tone::Plain, line)]));
        *shown = Some(found.digest.clone());
    }
    rows.extend(problems(&found).into_iter().map(muted));
    rows.push(muted(match (unread, found.state) {
        (true, _) => "Đọc nội dung trên rồi gõ /project on lần nữa để dùng.",
        (_, State::Allowed) => "/agent để chọn agent, /project off để bỏ, áp dụng cho cả app",
        _ => "/project on để dùng, /project off để bỏ, áp dụng cho cả app",
    }.into()));
    Ok(rows)
}

/// The `/agent` panel: what can be picked.
pub fn agents_panel(root: &Path, picked: Option<&str>) -> Vec<Row> {
    let agents = project::allowed(root).map(|found| found.agents).unwrap_or_default();
    if agents.is_empty() {
        return vec![vec![(Tone::Muted, "Chưa có agent nào của dự án được cho dùng. Xem /project.".into())]];
    }
    let mut rows: Vec<Row> = agents.iter().map(|a| {
        let on = picked == Some(a.pack.id.as_str());
        vec![
            (if on { Tone::Green } else { Tone::Bold }, format!("{} {}", if on { "✓" } else { " " }, a.pack.id)),
            (Tone::Plain, format!("  {} · dự án", a.pack.name)),
            (Tone::Muted, format!("  {}", a.pack.description)),
        ]
    }).collect();
    rows.push(vec![(Tone::Muted, "/agent ID để dùng, /agent off để bỏ. Agent chỉ thu hẹp chế độ Plan hoặc Build đang chọn.".into())]);
    rows
}

pub fn command(args: &[&str], root: &Path) -> Result<u8, String> {
    let allowed = match args {
        [] => None,
        ["on"] => Some(true),
        ["off"] => Some(false),
        _ => return Err("Dùng open-harness project [on|off].".into()),
    };
    let found = project::read(root);
    if found.is_empty() {
        println!("{NONE}");
    } else if let Some(allowed) = allowed {
        project::decide(root, &found.digest, allowed)?;
        println!("{}: {}", summary(&found), status(if allowed { State::Allowed } else { State::Refused }));
    } else {
        println!("{}\n{}: {}", content(&found).join("\n"), summary(&found), status(found.state));
    }
    for line in problems(&found) {
        println!("{line}");
    }
    if allowed.is_none() && !found.is_empty() {
        println!("open-harness project on để dùng, off để bỏ (áp dụng cho cả app).");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn picked(pack: Value) -> Picked {
        Picked(serde_json::from_value(pack).unwrap())
    }

    const TOOLS: [&str; 7] = ["list_files", "search_text", "read_file", "propose_edit", "request_check", "skill", "discord_read"];

    #[test]
    fn an_agent_offers_what_its_base_has_and_its_list_keeps() {
        let offered = |pack: Value| -> Vec<&str> { let agent = picked(pack); TOOLS.into_iter().filter(|t| agent.offers(t)).collect() };
        assert_eq!(offered(json!({"id":"a","name":"A","base":"code"})), TOOLS[..6]);
        assert_eq!(offered(json!({"id":"a","name":"A","base":"agent"})), ["list_files", "search_text", "read_file", "propose_edit", "skill", "discord_read"]);
        assert!(offered(json!({"id":"a","name":"A","base":"chat"})).is_empty());
        assert_eq!(offered(json!({"id":"a","name":"A","base":"code","tools":["read_file","grep","discord_read"]})), ["search_text", "read_file"]);
        assert_eq!(picked(json!({"id":"a","name":"A","base":"code","maxRounds":2})).rounds(7), 3);
        assert_eq!(picked(json!({"id":"a","name":"A","base":"code","maxRounds":50})).rounds(7), 7);
    }

    #[tokio::test]
    async fn rules_refuse_and_ask_more_but_never_less() {
        let root = std::env::temp_dir().join(format!("oh-agent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        for name in ["a.txt", "secret.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let agent = picked(json!({"id":"a","name":"A","base":"code","permission":[
            {"action":"*","effect":"allow"}, {"action":"read","resource":"*secret*","effect":"deny"},
            {"action":"skill","effect":"ask"}, {"action":"edit","resource":"*.lock","effect":"deny"}]}));
        let turn = Turn { root: &root, model: "m", history: &[], prompt: "x", files: &[], build: true, tasks: &[], shield: None, memory: &[], rules: "", agent: Some(&agent) };
        let (events, mut rx) = mpsc::channel(2);
        assert!(check(&turn, "read_file", &json!({"path":"a.txt"}), &events).await.is_ok());
        assert!(check(&turn, "read_file", &json!({"path":"secret.txt"}), &events).await.unwrap_err().contains("luật quyền"));
        assert!(check(&turn, "propose_edit", &json!({"path":"x.lock"}), &events).await.unwrap_err().contains("luật quyền"));
        assert!(check(&turn, "discord_read", &json!({}), &events).await.is_err(), "the code base has no plugin tools");
        // `allow` passes here, and the edit still asks on its own (engine::execute).
        assert!(check(&turn, "propose_edit", &json!({"path":"a.txt"}), &events).await.is_ok());
        assert!(rx.try_recv().is_err());
        let args = json!({"name":"release"});
        let answer = async {
            let Some(Event::Approval { reply, .. }) = rx.recv().await else { panic!("expected approval") };
            reply.send(false).unwrap();
        };
        let (result, ()) = tokio::join!(check(&turn, "skill", &args, &events), answer);
        assert!(result.unwrap_err().starts_with("Người dùng từ chối"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
