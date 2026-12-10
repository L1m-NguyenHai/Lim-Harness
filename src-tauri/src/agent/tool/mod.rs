//! Tool registry (layout after anomalyco/opencode's tool registry, MIT; no code copied).
//!
//! A tool is one object: name, JSON schema for Ollama, a title for the step list, the permission
//! action it needs, and how it runs. Adding a tool is one file here plus one line in `builtin`.
mod browser;
mod clock;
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
}

pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn spec(&self) -> Value;
    fn title(&self, args: &Value) -> String;
    /// Action for the permission rules: "time" | "web" | "browser" | "browser_act" | "read" | "edit".
    fn permission(&self, args: &Value) -> &'static str;
    /// What the action applies to (a path or URL), "*" when nothing in particular.
    fn resource(&self, args: &Value) -> String;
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
                Box::new(files::Files("write_file")),
                Box::new(files::Files("delete_file")),
            ],
        })
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools.iter().find(|t| t.name() == name).map(|t| t.as_ref())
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
        assert_eq!(names, ["current_time", "web_search", "fetch_url", "browser_open", "browser_search", "browser_read", "browser_click", "browser_type", "browser_scroll", "browser_back", "browser_tabs", "list_dir", "read_file", "write_file", "delete_file"]);
    }

    #[test]
    fn turn_tools_matches_old_filter() {
        let names = |a, w, ws| crate::agent::turn_tools(a, w, ws).as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(false, false, false), ["current_time"]);
        assert_eq!(names(false, true, false), ["current_time", "web_search", "fetch_url"]);
        assert_eq!(names(true, false, false), ["current_time", "browser_open", "browser_read", "browser_click", "browser_type", "browser_scroll", "browser_back", "browser_tabs"]);
        assert_eq!(names(true, true, true).len(), 15);
    }

    #[test]
    fn file_tools_reject_paths_outside_workspace() {
        let dir = std::env::temp_dir().join("lim-ws-test");
        std::fs::create_dir_all(&dir).unwrap();
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 2000, workspace: Some(&dir) };
        let out = tauri::async_runtime::block_on(Registry::builtin().run("read_file", &json!({"path": r"..\..\Windows\win.ini"}), &ctx));
        assert!(out.is_err(), "{out:?}");
    }
}
