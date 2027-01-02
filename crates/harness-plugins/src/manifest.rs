//! `plugin.json`: what a plugin is, what it may do and what it offers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Plugin API versions this host can run.
pub const SUPPORTED_API: &[u32] = &[1];
const MAX_TOOLS: usize = 32;
const MAX_SETTINGS: usize = 24;
const MAX_AGENTS: usize = 8;
/// Engines an agent can be built on; each sets what the agent may do at most.
pub const AGENT_BASES: &[&str] = &["chat", "agent", "code"];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Editor hint (`sdk/plugin/plugin.schema.json`); ignored by the host.
    #[serde(default, rename = "$schema", skip_serializing)]
    pub schema: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: u32,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub description: String,
    /// Who made the plugin, shown in the plugin list.
    #[serde(default)]
    pub author: String,
    /// Optional icon inside the package: .svg, .png, .jpg or .webp. A default icon is used without one.
    #[serde(default)]
    pub icon: String,
    /// The group it is listed under among the plugins that come with the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Agents (modes next to the chat input) built on one of the app's engines.
    #[serde(default)]
    pub agents: Vec<Agent>,
    /// A background part (`export function listen(ctx)`), started and stopped by the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listener: Option<Listener>,
    /// A page the app shows in its own window (`panel.html`), sandboxed: see `docs/plugins.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
    /// A decision model the person can put in place of the app's own: see `docs/plugins.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// An MCP server the person added (`mcp.rs`). Written by the app only: a package with it is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<crate::mcp::Mcp>,
}

/// A model that picks answers with probabilities instead of writing text, spoken to in the
/// System One format (TypeSafe Jev, Ollama and Ollaya share it). Only declared: the app makes the
/// call, so it can tell a model on this machine from an online one, and mask what goes online.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    /// HTTPS, or HTTP on this machine.
    pub url: String,
    /// The model's name; a setting with key `model` overrides it.
    pub model: String,
    /// The secret setting sent as a Bearer token.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// Useful right after installing: no account, key or server of the person's own.
    Base,
    /// Works with an account at another service.
    Connect,
}

/// Cues a panel can take from answers: at most this many, each this long.
pub const MAX_CUES: usize = 24;
const MAX_CUE_HINT: usize = 800;
const MAX_LANGUAGES: usize = 8;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Panel {
    /// The panel's HTML page inside the package, e.g. `panel.html`.
    pub entry: String,
    /// Window title.
    pub title: String,
    /// Words the model may write as `[word]` in an answer while the panel is open (`happy`,
    /// `wave`…). The app takes them out of the shown text and passes them to the panel.
    #[serde(default)]
    pub cues: Vec<String>,
    /// When to use the cues, added to the model's instructions with the list.
    #[serde(default)]
    pub cue_hint: String,
    /// Languages of code blocks the panel can show (`mermaid`): such a block in an answer gets a
    /// button that opens the panel with its code.
    #[serde(default)]
    pub languages: Vec<String>,
    /// The panel can play a character: the app asks it to draw each cue as a short clip
    /// (`harness:clip`) and shows the clips next to the answers.
    #[serde(default)]
    pub character: Option<CharacterPlayer>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterPlayer {
    /// Extensions of the model files it plays, without the dot, e.g. `vrm`.
    pub extensions: Vec<String>,
    /// The package has a sample character, played until the person picks a file.
    #[serde(default)]
    pub sample: bool,
}

/// File extensions a panel may ask the person for.
pub fn picked_extensions(extensions: &[String]) -> bool {
    (1..=8).contains(&extensions.len()) && extensions.iter().all(|e| (1..=8).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Listener {
    /// Button label, e.g. "Chạy bot".
    pub label: String,
    #[serde(default)]
    pub help: String,
}

fn default_entry() -> String {
    "main.js".into()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Permissions {
    /// HTTPS origins the plugin may call, e.g. `https://discord.com`.
    #[serde(default)]
    pub http: Vec<String>,
    #[serde(default)]
    pub secrets: bool,
    #[serde(default)]
    pub oauth: bool,
    #[serde(default)]
    pub llm: bool,
    /// WSS origins for `host.ws`, e.g. `wss://gateway.discord.gg`.
    #[serde(default)]
    pub ws: Vec<String>,
    /// `host.chat`: answers from the person's model, chat only (no tools).
    #[serde(default)]
    pub chat: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    Text,
    Secret,
    Url,
    Select,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    /// Writes and other outward actions: the host asks the person before running.
    #[serde(default)]
    pub approval: bool,
    /// Step title, `{arg}` placeholders are filled from the call arguments.
    #[serde(default)]
    pub title: String,
}

/// An agent as configuration: a base engine plus what this agent narrows or adds.
///
/// The base (`chat`, `agent`, `code`) decides what the agent may do at most: which tools exist,
/// the permission rules, the engine behaviour. A plugin's agent can only narrow that: a subset of
/// the tools, stricter rules, fewer rounds, its own instructions added to the base's.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub base: String,
    /// Added to the base's instructions.
    #[serde(default)]
    pub instructions: String,
    /// Tool names this agent keeps (built-in or plugin tools); all of the base's when absent.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Offer the tools of enabled plugins; by default only the `agent` base does.
    #[serde(default)]
    pub plugin_tools: Option<bool>,
    /// Permission rules; the last match wins. A plugin's rules can only make the base stricter.
    #[serde(default)]
    pub permission: Vec<AgentRule>,
    #[serde(default)]
    pub max_rounds: Option<u32>,
    #[serde(default)]
    pub turn_minutes: Option<u32>,
    /// Extract memories from the turn afterwards (only where the base does).
    #[serde(default)]
    pub memory: Option<bool>,
    /// The small-model checks of the `agent` base.
    #[serde(default)]
    pub guards: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRule {
    /// What a tool does: `read`, `edit`, `shell`, `web`, `browser`, `browser_act`, … or `*`.
    pub action: String,
    /// Path or URL pattern with `*` wildcards.
    #[serde(default = "any")]
    pub resource: String,
    /// `allow`, `ask` or `deny`.
    pub effect: String,
}

fn any() -> String {
    "*".into()
}

impl Agent {
    /// Checks shape and limits. Plugin agents' ids start with `<plugin id>_` like their tools;
    /// the app's own agents pass no prefix.
    pub fn validate(&self, prefix: Option<&str>) -> Result<(), String> {
        let id_ok = simple_id(&self.id, 64) && prefix.is_none_or(|p| self.id.starts_with(p));
        if !id_ok {
            return Err(format!("id agent phải bắt đầu bằng {}, chỉ gồm chữ thường, số và gạch dưới: {}", prefix.unwrap_or(""), self.id));
        }
        if self.name.trim().is_empty() || self.name.len() > 40 {
            return Err(format!("Tên agent {} cần từ 1 đến 40 byte.", self.id));
        }
        if self.description.len() > 200 || self.instructions.len() > 4000 {
            return Err(format!("Agent {}: mô tả tối đa 200 byte, instructions tối đa 4000 byte.", self.id));
        }
        if !AGENT_BASES.contains(&self.base.as_str()) {
            return Err(format!("Agent {}: base là chat, agent hoặc code.", self.id));
        }
        if let Some(tools) = &self.tools {
            if tools.len() > 64 || tools.iter().any(|t| !simple_id(t, 64)) {
                return Err(format!("Agent {}: tools là danh sách tên tool (tối đa 64).", self.id));
            }
        }
        if self.permission.len() > 32 {
            return Err(format!("Agent {}: tối đa 32 luật quyền.", self.id));
        }
        for rule in &self.permission {
            let action_ok = !rule.action.is_empty()
                && rule.action.len() <= 40
                && rule.action.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'*');
            if !action_ok || rule.resource.is_empty() || rule.resource.len() > 200 || !["allow", "ask", "deny"].contains(&rule.effect.as_str()) {
                return Err(format!("Agent {}: luật quyền cần action, resource và effect allow/ask/deny.", self.id));
            }
        }
        if self.max_rounds.is_some_and(|n| !(1..=50).contains(&n)) || self.turn_minutes.is_some_and(|n| !(1..=60).contains(&n)) {
            return Err(format!("Agent {}: maxRounds từ 1 đến 50, turnMinutes từ 1 đến 60.", self.id));
        }
        Ok(())
    }
}

/// MIME type of a valid icon path: relative, inside the package, a known image type.
pub fn icon_mime(path: &str) -> Option<&'static str> {
    if !safe_path(path) {
        return None;
    }
    let lower = path.to_ascii_lowercase();
    let (_, extension) = lower.rsplit_once('.')?;
    match extension {
        "svg" => Some("image/svg+xml"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// A relative path inside the package: no root, drive, backslash, `.` or `..` part.
fn safe_path(path: &str) -> bool {
    path.len() <= 100
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The content type of a file a panel may load from its package; None for anything else.
pub fn panel_mime(path: &str) -> Option<&'static str> {
    if !safe_path(path) {
        return None;
    }
    let lower = path.to_ascii_lowercase();
    let (_, extension) = lower.rsplit_once('.')?;
    match extension {
        "html" => Some("text/html; charset=utf-8"),
        "js" => Some("text/javascript; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "json" => Some("application/json"),
        // A sample character model the panel loads itself.
        "vrm" | "glb" => Some("model/gltf-binary"),
        _ => icon_mime(path),
    }
}

fn simple_id(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= max
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// Setting keys and action ids: camelCase allowed (`clientId`).
fn key_id(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= max
        && bytes[0].is_ascii_alphabetic()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_origin(origin: &str, scheme: &str) -> bool {
    // ws may name every subdomain of a domain: wss://*.discord.gg
    if scheme == "wss" {
        if let Some(domain) = origin.strip_prefix("wss://*.") {
            return domain.contains('.') && !domain.contains(['*', '/', ':', '@']) && is_origin(&format!("wss://{domain}"), scheme);
        }
    }
    let Ok(url) = url::Url::parse(origin) else { return false };
    url.scheme() == scheme
        && url.host_str().is_some()
        && url.path() == "/"
        && url.query().is_none()
        && url.username().is_empty()
        && origin.trim_end_matches('/') == url.origin().ascii_serialization()
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut manifest: Manifest = serde_json::from_str(text)
            .map_err(|e| format!("plugin.json không hợp lệ: {e}"))?;
        // A server's tools always ask: what they do is only known from the server itself.
        if let Some(mcp) = &manifest.mcp {
            manifest.tools = mcp.tools.iter().filter(|tool| tool.on)
                .map(|tool| Tool { name: tool.name.clone(), description: tool.description.clone(), parameters: tool.parameters.clone(), approval: true, title: format!("{}: {}", manifest.name, tool.remote) })
                .collect();
            if manifest.tools.len() > MAX_TOOLS {
                return Err(format!("Bật tối đa {MAX_TOOLS} tool cho mỗi MCP server."));
            }
        }
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), String> {
        // Ids are used in paths, credential names and tool prefixes.
        if !simple_id(&self.id, 32) || self.id.contains('_') {
            return Err("id plugin chỉ gồm chữ thường và số, bắt đầu bằng chữ, tối đa 32 ký tự.".into());
        }
        if !SUPPORTED_API.contains(&self.api) {
            return Err(format!("Plugin cần API {} mà ứng dụng chưa hỗ trợ.", self.api));
        }
        if self.name.trim().is_empty() || self.name.len() > 80 {
            return Err("Tên plugin cần từ 1 đến 80 byte.".into());
        }
        if self.version.trim().is_empty() || self.version.len() > 32 {
            return Err("Phiên bản plugin không hợp lệ.".into());
        }
        if self.author.len() > 80 {
            return Err("Tên tác giả plugin tối đa 80 byte.".into());
        }
        if !self.icon.is_empty() && icon_mime(&self.icon).is_none() {
            return Err("icon phải là tệp .svg, .png, .jpg hoặc .webp trong gói plugin.".into());
        }
        if self.entry.contains(['/', '\\']) || !self.entry.ends_with(".js") {
            return Err("entry phải là tên tệp .js ở thư mục gốc của plugin.".into());
        }
        for (origins, scheme, example) in [(&self.permissions.http, "https", "https://example.com"), (&self.permissions.ws, "wss", "wss://example.com")] {
            for origin in origins {
                if !is_origin(origin, scheme) {
                    let kind = if scheme == "https" { "http" } else { "ws" };
                    return Err(format!("Quyền {kind} chỉ nhận origin {}, ví dụ {example}: {origin}", scheme.to_uppercase()));
                }
            }
        }
        if let Some(panel) = &self.panel {
            if !panel.entry.to_ascii_lowercase().ends_with(".html") || panel_mime(&panel.entry).is_none() {
                return Err("panel.entry phải là tệp .html trong gói plugin.".into());
            }
            if panel.title.trim().is_empty() || panel.title.len() > 40 {
                return Err("panel.title cần từ 1 đến 40 byte.".into());
            }
            let mut seen = std::collections::HashSet::new();
            if panel.cues.len() > MAX_CUES || panel.cues.iter().any(|cue| !simple_id(cue, 24) || !seen.insert(cue.as_str())) {
                return Err(format!("panel.cues tối đa {MAX_CUES} từ khác nhau, mỗi từ chữ thường, số hoặc gạch dưới, tối đa 24 ký tự."));
            }
            if panel.cue_hint.len() > MAX_CUE_HINT {
                return Err(format!("panel.cueHint tối đa {MAX_CUE_HINT} byte."));
            }
            if panel.languages.len() > MAX_LANGUAGES || panel.languages.iter().any(|language| !simple_id(language, 24)) {
                return Err(format!("panel.languages tối đa {MAX_LANGUAGES} tên ngôn ngữ, chữ thường, số hoặc gạch dưới."));
            }
            if panel.character.as_ref().is_some_and(|player| !picked_extensions(&player.extensions) || panel.cues.is_empty()) {
                return Err("panel.character cần 1 đến 8 đuôi tệp (chỉ chữ và số) và ít nhất một cue.".into());
            }
        }
        if let Some(listener) = &self.listener {
            if listener.label.trim().is_empty() || listener.label.len() > 40 {
                return Err("listener.label cần từ 1 đến 40 byte.".into());
            }
        }
        if self.settings.len() > MAX_SETTINGS || self.tools.len() > MAX_TOOLS || self.actions.len() > MAX_SETTINGS || self.agents.len() > MAX_AGENTS {
            return Err("Plugin khai báo quá nhiều cài đặt, hành động hoặc tool.".into());
        }
        let mut keys = std::collections::HashSet::new();
        for setting in &self.settings {
            if !key_id(&setting.key, 40) || !keys.insert(setting.key.as_str()) {
                return Err(format!("Khoá cài đặt không hợp lệ hoặc bị trùng: {}", setting.key));
            }
            if setting.kind == SettingKind::Secret && !self.permissions.secrets {
                return Err("Cài đặt kiểu secret cần quyền secrets.".into());
            }
            if setting.kind == SettingKind::Select && setting.options.is_empty() {
                return Err(format!("Cài đặt {} cần danh sách options.", setting.key));
            }
        }
        if let Some(decision) = &self.decision {
            let local = harness_privacy::is_loopback(&decision.url);
            let url_ok = url::Url::parse(&decision.url).is_ok_and(|u| {
                u.host_str().is_some() && u.username().is_empty() && u.password().is_none() && u.query().is_none() && (u.scheme() == "https" || u.scheme() == "http" && local)
            });
            if !url_ok {
                return Err("decision.url phải là địa chỉ HTTPS, hoặc HTTP trên máy này.".into());
            }
            if decision.model.trim().is_empty() || decision.model.len() > 200 {
                return Err("decision.model cần từ 1 đến 200 byte.".into());
            }
            if !decision.key.is_empty() && !self.setting(&decision.key).is_some_and(|s| s.kind == SettingKind::Secret) {
                return Err("decision.key phải là một cài đặt kiểu secret.".into());
            }
        }
        let mut actions = std::collections::HashSet::new();
        for action in &self.actions {
            if !key_id(&action.id, 40) || !actions.insert(action.id.as_str()) {
                return Err(format!("Mã hành động không hợp lệ hoặc bị trùng: {}", action.id));
            }
        }
        let prefix = format!("{}_", self.id);
        let mut names = std::collections::HashSet::new();
        for tool in &self.tools {
            if !tool.name.starts_with(&prefix)
                || !simple_id(&tool.name, 64)
                || !names.insert(tool.name.as_str())
            {
                return Err(format!(
                    "Tên tool phải bắt đầu bằng {prefix}, chỉ gồm chữ thường, số, gạch dưới và không trùng: {}",
                    tool.name
                ));
            }
            if tool.description.trim().is_empty() || tool.parameters["type"] != "object" {
                return Err(format!("Tool {} cần mô tả và parameters kiểu object.", tool.name));
            }
        }
        let mut agents = std::collections::HashSet::new();
        for agent in &self.agents {
            agent.validate(Some(&prefix))?;
            if !agents.insert(agent.id.as_str()) {
                return Err(format!("Agent bị trùng: {}", agent.id));
            }
        }
        Ok(())
    }

    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    pub fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|setting| setting.key == key)
    }
}

impl Tool {
    /// Function spec in the shape Ollama and OpenAI-style APIs take.
    pub fn spec(&self) -> Value {
        serde_json::json!({
            "type": "function",
            "function": {"name": self.name, "description": self.description, "parameters": self.parameters}
        })
    }

    pub fn render_title(&self, args: &Value) -> String {
        if self.title.is_empty() {
            return self.name.clone();
        }
        let mut out = String::new();
        let mut rest = self.title.as_str();
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            match after.find('}') {
                Some(end) => {
                    let key = &after[..end];
                    let value = match &args[key] {
                        Value::String(text) => text.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    out.extend(value.chars().take(80));
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_checked_like_tools() {
        let mut ok = sample();
        ok["agents"] = serde_json::json!([{"id": "demo_review", "name": "Review", "base": "code",
            "tools": ["read_file", "grep"], "permission": [{"action": "edit", "effect": "deny"}], "maxRounds": 8}]);
        let manifest = Manifest::parse(&ok.to_string()).unwrap();
        assert_eq!(manifest.agents[0].permission[0].resource, "*");
        for (field, value) in [
            ("id", serde_json::json!("review")),
            ("base", serde_json::json!("root")),
            ("maxRounds", serde_json::json!(500)),
            ("permission", serde_json::json!([{"action": "shell", "effect": "always"}])),
            ("tools", serde_json::json!(["Run Command"])),
        ] {
            let mut bad = ok.clone();
            bad["agents"][0][field] = value;
            assert!(Manifest::parse(&bad.to_string()).is_err(), "{field} should be refused");
        }
        let mut twice = ok.clone();
        twice["agents"] = serde_json::json!([ok["agents"][0], ok["agents"][0]]);
        assert!(Manifest::parse(&twice.to_string()).is_err());
    }

    fn sample() -> serde_json::Value {
        serde_json::json!({
            "id": "demo", "name": "Demo", "version": "1.0.0", "api": 1,
            "permissions": {"http": ["https://example.com"], "secrets": true},
            "settings": [{"key": "token", "label": "Token", "type": "secret"}],
            "tools": [{"name": "demo_send", "description": "Gửi", "approval": true,
                       "title": "Gửi tới {channel}",
                       "parameters": {"type": "object", "properties": {}}}]
        })
    }

    #[test]
    fn accepts_a_valid_manifest() {
        let manifest = Manifest::parse(&sample().to_string()).unwrap();
        assert_eq!(manifest.entry, "main.js");
        let tool = manifest.tool("demo_send").unwrap();
        assert_eq!(tool.render_title(&serde_json::json!({"channel": "#chung"})), "Gửi tới #chung");
        let mut background = sample();
        background["permissions"]["ws"] = serde_json::json!(["wss://gateway.example.com"]);
        background["permissions"]["chat"] = serde_json::json!(true);
        background["listener"] = serde_json::json!({"label": "Chạy bot"});
        let manifest = Manifest::parse(&background.to_string()).unwrap();
        assert_eq!(manifest.listener.unwrap().label, "Chạy bot");
        assert!(manifest.permissions.chat);
        let mut panel = sample();
        panel["panel"] = serde_json::json!({"entry": "ui/panel.html", "title": "Avatar", "cues": ["happy", "wave"], "cueHint": "Khi chào."});
        let manifest = Manifest::parse(&panel.to_string()).unwrap();
        assert_eq!(manifest.panel.unwrap().cues, ["happy", "wave"]);
        assert_eq!(panel_mime("ui/panel.js"), Some("text/javascript; charset=utf-8"));
        assert_eq!(panel_mime("../secret.js"), None);
        assert_eq!(panel_mime("model.vrm"), Some("model/gltf-binary"));
        assert_eq!(panel_mime("tool.exe"), None);
        panel["panel"]["character"] = serde_json::json!({"extensions": ["vrm"], "sample": true});
        assert!(Manifest::parse(&panel.to_string()).unwrap().panel.unwrap().character.unwrap().sample);
    }

    #[test]
    fn rejects_unsafe_or_ambiguous_manifests() {
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("id", serde_json::json!("../x")),
            ("id", serde_json::json!("has-dash")),
            ("api", serde_json::json!(99)),
            ("entry", serde_json::json!("../main.js")),
            ("permissions", serde_json::json!({"http": ["http://example.com"]})),
            ("permissions", serde_json::json!({"http": ["https://example.com/path"]})),
            ("permissions", serde_json::json!({"http": ["https://example.com"]})), // secret setting without secrets
            ("tools", serde_json::json!([{"name": "other_send", "description": "x", "parameters": {"type": "object"}}])),
            ("unknown", serde_json::json!(true)),
            ("permissions", serde_json::json!({"secrets": true, "ws": ["https://gateway.example.com"]})),
            ("permissions", serde_json::json!({"secrets": true, "ws": ["wss://gateway.example.com/path"]})),
            ("listener", serde_json::json!({"label": ""})),
            ("panel", serde_json::json!({"entry": "../panel.html", "title": "x"})),
            ("panel", serde_json::json!({"entry": "panel.js", "title": "x"})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": ""})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "cues": ["Happy"]})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "cues": ["a", "a"]})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "script": "y"})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "languages": ["C++"]})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "cues": ["a"], "character": {"extensions": [".vrm"]}})),
            ("panel", serde_json::json!({"entry": "panel.html", "title": "x", "character": {"extensions": ["vrm"]}})),
            ("category", serde_json::json!("featured")),
        ];
        for (key, value) in cases {
            let mut manifest = sample();
            manifest[key] = value;
            assert!(Manifest::parse(&manifest.to_string()).is_err(), "{key} should be rejected");
        }
    }
}
