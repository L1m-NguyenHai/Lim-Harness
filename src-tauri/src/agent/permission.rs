//! Permission rules live in harness-plugins, next to the agent format, so the CLI uses the same.
pub use harness_plugins::permission::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn last_matching_rule_wins() {
        let rules = vec![rule("*", "*", Effect::Allow), rule("edit", "*", Effect::Ask), rule("edit", "*.md", Effect::Allow)];
        assert_eq!(evaluate(&rules, "edit", "notes/a.md"), Effect::Allow);
        assert_eq!(evaluate(&rules, "edit", "a.rs"), Effect::Ask);
        assert_eq!(evaluate(&rules, "read", "a.rs"), Effect::Allow);
        assert_eq!(evaluate(&[], "read", "x"), Effect::Ask);
    }

    fn asks(name: &str, args: Value) -> bool {
        let tool = crate::agent::tool::Registry::builtin().get(name).unwrap();
        // The agent pack's rules (agents/agent.json): what the app asked before packs existed.
        evaluate(&crate::agent::agents::by_id("agent").rules, tool.permission(&args), &tool.resource(&args)) == Effect::Ask
    }

    #[test]
    fn defaults_ask_like_before() {
        for name in ["write_file", "delete_file", "browser_click", "browser_type"] {
            assert!(asks(name, json!({"path": "a.txt", "index": 1})), "{name}");
        }
        for name in ["read_file", "list_dir", "web_search", "fetch_url", "browser_read", "current_time", "browser_search", "browser_scroll", "browser_back", "browser_tabs"] {
            assert!(!asks(name, json!({"path": "a.txt", "query": "x", "url": "https://a.vn"})), "{name}");
        }
    }

    #[test]
    fn browser_open_asks_only_without_url() {
        assert!(asks("browser_open", json!({"index": 3})));
        assert!(!asks("browser_open", json!({"url": "https://a.vn"})));
    }
}
