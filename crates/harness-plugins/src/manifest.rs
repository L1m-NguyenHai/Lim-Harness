//! `plugin.json`: what a plugin is, what it may do and what it offers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Plugin API versions this host can run.
pub const SUPPORTED_API: &[u32] = &[1];
const MAX_TOOLS: usize = 32;
const MAX_SETTINGS: usize = 24;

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
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// A background part (`export function listen(ctx)`), started and stopped by the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listener: Option<Listener>,
    /// A page the app shows in its own window (`panel.html`), sandboxed: see `docs/plugins.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
}

/// Cues a panel can take from answers: at most this many, each this long.
pub const MAX_CUES: usize = 24;
const MAX_CUE_HINT: usize = 600;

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
        let manifest: Manifest = serde_json::from_str(text)
            .map_err(|e| format!("plugin.json không hợp lệ: {e}"))?;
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
        }
        if let Some(listener) = &self.listener {
            if listener.label.trim().is_empty() || listener.label.len() > 40 {
                return Err("listener.label cần từ 1 đến 40 byte.".into());
            }
        }
        if self.settings.len() > MAX_SETTINGS || self.tools.len() > MAX_TOOLS || self.actions.len() > MAX_SETTINGS {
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
        assert_eq!(panel_mime("model.vrm"), None);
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
        ];
        for (key, value) in cases {
            let mut manifest = sample();
            manifest[key] = value;
            assert!(Manifest::parse(&manifest.to_string()).is_err(), "{key} should be rejected");
        }
    }
}
