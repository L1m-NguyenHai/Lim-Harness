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
    let safe = path.len() <= 100
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
    if !safe {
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
        for origin in &self.permissions.http {
            let url = url::Url::parse(origin).map_err(|_| format!("Origin không hợp lệ: {origin}"))?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || url.path() != "/"
                || url.query().is_some()
                || !url.username().is_empty()
                || origin.trim_end_matches('/') != url.origin().ascii_serialization()
            {
                return Err(format!("Quyền http chỉ nhận origin HTTPS, ví dụ https://example.com: {origin}"));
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
        ];
        for (key, value) in cases {
            let mut manifest = sample();
            manifest[key] = value;
            assert!(Manifest::parse(&manifest.to_string()).is_err(), "{key} should be rejected");
        }
    }
}
