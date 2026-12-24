//! Permission rules (after anomalyco/opencode's allow/ask/deny rules, MIT; no code copied).
//!
//! Shared by the desktop app and the CLI. A rule names an action (`Tool::permission`) and a resource (`Tool::resource`, a path or URL),
//! each with `*` wildcards. The last matching rule wins; with no match the user is asked.
use crate::manifest::AgentRule;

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
    last_match(rules, action, resource).unwrap_or(Effect::Ask)
}

/// The effect of the last rule that matches, if any.
pub fn last_match(rules: &[Rule], action: &str, resource: &str) -> Option<Effect> {
    rules.iter().rev().find(|r| wildcard(&r.action, action) && wildcard(&r.resource, resource)).map(|r| r.effect)
}

/// The rules of an agent pack.
pub fn rules(list: &[AgentRule]) -> Vec<Rule> {
    list.iter()
        .map(|r| {
            let effect = match r.effect.as_str() {
                "allow" => Effect::Allow,
                "deny" => Effect::Deny,
                _ => Effect::Ask,
            };
            rule(&r.action, &r.resource, effect)
        })
        .collect()
}

/// Of two effects the one that lets less through: how an agent's own rules join its base's.
pub fn strictest(a: Effect, b: Effect) -> Effect {
    let rank = |e: Effect| match e {
        Effect::Allow => 0,
        Effect::Ask => 1,
        Effect::Deny => 2,
    };
    if rank(a) >= rank(b) { a } else { b }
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
