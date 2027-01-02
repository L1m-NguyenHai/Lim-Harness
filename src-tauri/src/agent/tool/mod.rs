//! Tool registry (layout after anomalyco/opencode's tool registry, MIT; no code copied).
//!
//! A tool is one object: name, JSON schema for Ollama, a title for the step list, the permission
//! action it needs, where it is offered, and how it runs. Adding a tool is one file here plus one
//! line in `builtin`; the session still treats a few tools specially by name (which results count
//! as "seen" URLs, which calls are URL-checked), so a new web/browser tool may need those too.
pub(crate) mod ask;
mod browser;
mod clock;
pub(crate) mod code;
mod edit;
pub mod jobs;
mod shared_page;
mod shell;
mod skill;
mod tabs;
pub(crate) mod todos;
pub(crate) mod files;
pub(crate) mod web;

pub(crate) use crate::agent::function;
pub(crate) use serde_json::json;
use serde_json::Value;
use std::{future::Future, path::Path, pin::Pin, sync::OnceLock};

pub type ToolFuture<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;

pub struct ToolContext<'a> {
    pub client: &'a reqwest::Client,
    /// Bound on the text returned to the model, in bytes.
    pub cap: usize,
    pub workspace: Option<&'a Path>,
    /// The agent running the tool: "chat" | "agent" | "code".
    pub agent: &'a str,
}

pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn spec(&self) -> Value;
    fn title(&self, args: &Value) -> String;
    /// Action for the permission rules: "time" | "web" | "browser" | "browser_act" | "read" | "edit".
    fn permission(&self, args: &Value) -> &'static str;
    /// What the action applies to (a path or URL), "*" when nothing in particular.
    fn resource(&self, args: &Value) -> String;
    /// Whether the tool is offered in a turn: the agent ("chat" | "agent" | "code"), web lookup
    /// on, a workspace set.
    fn offered(&self, agent: &str, web: bool, workspace: bool) -> bool;
    /// Its `path` argument is resolved inside the workspace before it runs (and before approval).
    fn in_workspace(&self) -> bool {
        false
    }
    /// Checked after the path is resolved and before the permission rules: an error blocks the
    /// call (no approval asked); an object is added to the call's arguments for the approval card
    /// (e.g. the diff of an edit).
    fn prepare(&self, _args: &Value, _workspace: Option<&Path>) -> Result<Value, String> {
        Ok(Value::Null)
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a>;
}

pub struct Registry {
    tools: Vec<Box<dyn Tool>>,
}

impl Registry {
    /// The built-in tools, in the order they are offered to the model.
    pub fn builtin() -> &'static Registry {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        REGISTRY.get_or_init(|| Registry {
            tools: vec![
                Box::new(clock::Clock),
                Box::new(web::Web("web_search")),
                Box::new(web::Web("fetch_url")),
                Box::new(browser::Browser("browser_open")),
                Box::new(browser::Browser("browser_search")),
                Box::new(browser::Browser("browser_read")),
                Box::new(browser::Browser("browser_click")),
                Box::new(browser::Browser("browser_type")),
                Box::new(browser::Browser("browser_scroll")),
                Box::new(browser::Browser("browser_back")),
                Box::new(browser::Browser("browser_tabs")),
                Box::new(files::Files("list_dir")),
                Box::new(files::Files("read_file")),
                Box::new(edit::Edit),
                Box::new(files::Files("write_file")),
                Box::new(files::Files("delete_file")),
                Box::new(code::Code("glob")),
                Box::new(code::Code("grep")),
                Box::new(shell::Shell),
                Box::new(jobs::BackgroundJob),
                Box::new(todos::Todos),
                Box::new(ask::Ask),
                Box::new(shared_page::SharedPage),
                Box::new(tabs::Tabs("tab_list")),
                Box::new(tabs::Tabs("tab_read")),
                Box::new(tabs::Tabs("tab_open")),
                Box::new(skill::Skill),
            ],
        })
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools.iter().find(|t| t.name() == name).map(|t| t.as_ref())
    }

    /// The schemas of the tools offered for these settings, in registry order.
    pub fn offered(&self, agent: &str, web: bool, workspace: bool) -> Value {
        Value::Array(self.tools.iter().filter(|t| t.offered(agent, web, workspace)).map(|t| t.spec()).collect())
    }

    /// The schemas of the tools `keep` accepts, in registry order.
    pub fn specs(&self, keep: impl Fn(&str) -> bool) -> Value {
        Value::Array(self.tools.iter().filter(|t| keep(t.name())).map(|t| t.spec()).collect())
    }

    pub async fn run(&self, name: &str, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        match self.get(name) {
            Some(tool) => tool.run(args, ctx).await,
            None => Err(format!("Công cụ {name} không tồn tại")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registry_keeps_tool_order() {
        let names: Vec<&str> = Registry::builtin().tools.iter().map(|t| t.name()).collect();
        assert_eq!(names, ["current_time", "web_search", "fetch_url", "browser_open", "browser_search", "browser_read", "browser_click", "browser_type", "browser_scroll", "browser_back", "browser_tabs", "list_dir", "read_file", "edit", "write_file", "delete_file", "glob", "grep", "run_command", "background_job", "update_todos", "ask_user", "shared_page", "tab_list", "tab_read", "tab_open", "skill"]);
    }

    #[test]
    fn turn_tools_matches_old_filter() {
        let names = |a, w, ws| crate::agent::turn_tools(a, w, ws).as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names("chat", false, false), ["current_time"]);
        assert_eq!(names("chat", true, false), ["current_time", "web_search", "fetch_url"]);
        assert_eq!(names("agent", false, false), ["current_time", "browser_open", "browser_read", "browser_click", "browser_type", "browser_scroll", "browser_back", "browser_tabs"]);
        assert_eq!(names("agent", true, true).len(), 15);
    }

    /// A registered tool is offered where it says it belongs, with no name list elsewhere.
    #[test]
    fn each_tool_declares_where_it_is_offered() {
        for (agent, flags) in ["chat", "agent", "code"].into_iter().flat_map(|a| (0..4).map(move |f| (a, f))) {
            let (web, workspace) = (flags & 2 != 0, flags & 1 != 0);
            let expected: Vec<&str> = Registry::builtin().tools.iter().filter(|t| t.offered(agent, web, workspace)).map(|t| t.name()).collect();
            let offered = crate::agent::turn_tools(agent, web, workspace);
            let names: Vec<&str> = offered.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
            assert_eq!(names, expected, "agent={agent} web={web} workspace={workspace}");
        }
        let in_workspace: Vec<&str> = Registry::builtin().tools.iter().filter(|t| t.in_workspace()).map(|t| t.name()).collect();
        assert_eq!(in_workspace, ["list_dir", "read_file", "edit", "write_file", "delete_file"]);
    }

    #[test]
    fn file_tools_reject_paths_outside_workspace() {
        // A real file next to the workspace: reading it must fail because it is outside, not
        // because it is missing.
        let base = std::env::temp_dir().join(format!("lim-ws-{}", uuid::Uuid::new_v4()));
        let (dir, sibling) = (base.join("ws"), base.join("other"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sibling.join("secret.txt"), "secret").unwrap();
        std::fs::write(dir.join("note.txt"), "inside").unwrap();
        let root = crate::agent::workspace_root(dir.to_str().unwrap()).unwrap();
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 2000, workspace: Some(&root), agent: "agent" };
        let read = |path: &str| tauri::async_runtime::block_on(Registry::builtin().run("read_file", &json!({"path": path}), &ctx));
        let outside = sibling.join("secret.txt");
        for path in ["../other/secret.txt", r"..\other\secret.txt", outside.to_str().unwrap()] {
            let out = read(path);
            assert!(out.as_ref().is_err_and(|e| e.contains("thư mục làm việc")), "{path}: {out:?}");
        }
        assert!(read("note.txt").is_ok_and(|text| text.contains("inside")));
        let _ = std::fs::remove_dir_all(base);
    }
}
