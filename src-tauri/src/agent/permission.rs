//! Permission rules (after anomalyco/opencode's allow/ask/deny rules, MIT; no code copied).
//!
//! A rule names an action (`Tool::permission`) and a resource (`Tool::resource`, a path or URL),
//! each with `*` wildcards. The last matching rule wins; with no match the user is asked.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Allow,
    Ask,
    Deny,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub action: String,
    pub resource: String,
    pub effect: Effect,
}

pub fn rule(action: &str, resource: &str, effect: Effect) -> Rule {
    Rule { action: action.to_string(), resource: resource.to_string(), effect }
}

pub fn evaluate(rules: &[Rule], action: &str, resource: &str) -> Effect {
    rules.iter().rev().find(|r| wildcard(&r.action, action) && wildcard(&r.resource, resource)).map_or(Effect::Ask, |r| r.effect)
}

/// What the app asked before this module existed: changing files, and acting on the page the user
/// sees (clicking, typing, opening a link by its number) need approval; the rest runs.
pub fn defaults() -> Vec<Rule> {
    vec![rule("*", "*", Effect::Allow), rule("edit", "*", Effect::Ask), rule("browser_act", "*", Effect::Ask)]
}

/// The code agent also asks before every command.
pub fn code_defaults() -> Vec<Rule> {
    vec![rule("*", "*", Effect::Allow), rule("edit", "*", Effect::Ask), rule("shell", "*", Effect::Ask)]
}

/// `*` matches any run of characters (also none); everything else literally, ignoring case.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.to_lowercase(), text.to_lowercase());
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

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
        evaluate(&defaults(), tool.permission(&args), &tool.resource(&args)) == Effect::Ask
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
