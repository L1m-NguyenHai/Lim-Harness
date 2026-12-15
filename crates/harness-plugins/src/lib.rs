//! Open Harness plugin host, shared by the desktop app and the CLI.
//!
//! A plugin is a folder (or .zip) with `plugin.json` and an ES module entry.
//! The module runs in a QuickJS sandbox and reaches the outside world only
//! through `globalThis.host`, limited by the permissions in its manifest.
//! See `docs/plugins.md` for the plugin author's view.

pub mod http;
pub mod kit;
pub mod manifest;
pub mod oauth;
pub mod registry;
mod runtime;
pub mod secrets;

use manifest::{Manifest, SettingKind, Tool};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// What the embedding app provides to plugins.
pub trait Services: Send + Sync {
    /// Draft text with the local model (`host.llm.draft`).
    fn draft(&self, system: &str, prompt: &str) -> Result<String, String>;
    /// Open a sign-in or result page. A CLI may print the URL instead.
    fn open_url(&self, url: &str) -> Result<(), String>;
    /// `"desktop"` or `"cli"`, passed to plugins in `ctx.surface`.
    fn surface(&self) -> &'static str;
    fn log(&self, plugin: &str, message: &str) {
        eprintln!("[plugin {plugin}] {message}");
    }
}

/// Plugins shipped inside the binary: installed on first run, restorable after removal.
pub struct Bundled {
    pub id: &'static str,
    pub manifest: &'static str,
    pub source: &'static str,
    /// SVG icon written as `icon.svg`.
    pub icon: &'static str,
}

pub const BUNDLED: &[Bundled] = &[
    Bundled { id: "discord", manifest: include_str!("../../../plugins/discord/plugin.json"), source: include_str!("../../../plugins/discord/main.js"), icon: include_str!("../../../plugins/discord/icon.svg") },
    Bundled { id: "slack", manifest: include_str!("../../../plugins/slack/plugin.json"), source: include_str!("../../../plugins/slack/main.js"), icon: include_str!("../../../plugins/slack/icon.svg") },
    Bundled { id: "gdrive", manifest: include_str!("../../../plugins/gdrive/plugin.json"), source: include_str!("../../../plugins/gdrive/main.js"), icon: include_str!("../../../plugins/gdrive/icon.svg") },
    Bundled { id: "jira", manifest: include_str!("../../../plugins/jira/plugin.json"), source: include_str!("../../../plugins/jira/main.js"), icon: include_str!("../../../plugins/jira/icon.svg") },
];

const BUNDLED_MARK: &str = ".bundled";

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub session: String,
    pub workspace: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub manifest: Option<Manifest>,
    pub enabled: bool,
    pub bundled: bool,
    /// Values of the declared non-secret settings.
    pub config: Map<String, Value>,
    /// Declared secret settings that have a value.
    pub secrets_set: Vec<String>,
    /// What the plugin's optional `status()` export reports, e.g. the signed-in account.
    pub status: Value,
    pub error: Option<String>,
    /// The manifest's icon as a data: URL, if the plugin has a readable one.
    pub icon: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub icon: Option<String>,
}

pub struct PluginHost {
    root: PathBuf,
    secrets: Arc<dyn secrets::SecretStore>,
    services: Arc<dyn Services>,
    overrides: HashMap<String, String>,
    oauth_lock: Arc<Mutex<()>>,
    lock: Mutex<()>,
    budget: std::time::Duration,
}

const MAX_ICON: u64 = 256 * 1024;

fn data_url(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine;
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Reads a plugin's icon for the UI. Missing, oversized or unknown files give no icon.
fn icon_url(dir: &Path, icon: &str) -> Option<String> {
    let mime = manifest::icon_mime(icon)?;
    let path = dir.join(icon);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ICON {
        return None;
    }
    Some(data_url(mime, &std::fs::read(path).ok()?))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// `%APPDATA%\OpenHarness` on Windows; `OPEN_HARNESS_HOME` overrides it.
pub fn default_root() -> PathBuf {
    if let Some(home) = std::env::var_os("OPEN_HARNESS_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("OpenHarness");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".open-harness")
}

fn tool_text(value: Value) -> String {
    match value {
        Value::String(text) => text,
        Value::Object(ref object) if object.contains_key("text") => {
            let text = object["text"].as_str().unwrap_or_default();
            match object.get("url").and_then(Value::as_str).filter(|url| !url.is_empty()) {
                Some(url) => format!("{text}\nLiên kết: {url}"),
                None => text.to_string(),
            }
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl PluginHost {
    pub fn new(root: PathBuf, services: Arc<dyn Services>) -> Self {
        Self::with_secrets(root, services, Arc::new(secrets::SystemSecrets))
    }

    pub fn with_secrets(root: PathBuf, services: Arc<dyn Services>, secrets: Arc<dyn secrets::SecretStore>) -> Self {
        Self {
            root,
            secrets,
            services,
            overrides: HashMap::new(),
            oauth_lock: Arc::new(Mutex::new(())),
            lock: Mutex::new(()),
            budget: runtime::BUDGET,
        }
    }

    /// Sends requests for `origin` to `target` instead. For tests against a local mock.
    pub fn override_origin(&mut self, origin: &str, target: &str) {
        self.overrides.insert(origin.trim_end_matches('/').into(), target.into());
    }

    /// Script time allowed per call (host calls extend it). Default 60 s.
    pub fn set_budget(&mut self, budget: std::time::Duration) {
        self.budget = budget;
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    fn data_dir(&self, id: &str) -> PathBuf {
        self.root.join("plugin-data").join(id)
    }

    fn state(&self) -> registry::State {
        std::fs::read(self.plugins_dir().join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save_state(&self, state: &registry::State) -> Result<(), String> {
        std::fs::create_dir_all(self.plugins_dir()).map_err(|e| e.to_string())?;
        let text = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
        std::fs::write(self.plugins_dir().join("state.json"), text).map_err(|e| e.to_string())
    }

    fn valid_id(id: &str) -> Result<(), String> {
        let ok = !id.is_empty()
            && id.len() <= 32
            && id.as_bytes()[0].is_ascii_lowercase()
            && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if ok { Ok(()) } else { Err(format!("Không có plugin {id}.")) }
    }

    fn load(&self, id: &str) -> Result<(Manifest, String), String> {
        Self::valid_id(id)?;
        let dir = self.plugins_dir().join(id);
        let text = std::fs::read_to_string(dir.join("plugin.json")).map_err(|_| format!("Không có plugin {id}."))?;
        let manifest = Manifest::parse(&text)?;
        if manifest.id != id {
            return Err(format!("Thư mục {id} chứa plugin {}.", manifest.id));
        }
        let source = std::fs::read_to_string(dir.join(&manifest.entry))
            .map_err(|_| format!("Plugin {id} thiếu tệp {}.", manifest.entry))?;
        Ok((manifest, source))
    }

    fn installed_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = std::fs::read_dir(self.plugins_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| Self::valid_id(name).is_ok())
            .collect();
        ids.sort();
        ids
    }

    fn enabled(&self, id: &str) -> bool {
        !self.state().disabled.iter().any(|item| item == id)
    }

    fn env(&self, manifest: Manifest, source: String) -> runtime::Env {
        runtime::Env {
            data_dir: self.data_dir(&manifest.id),
            manifest,
            source,
            secrets: self.secrets.clone(),
            services: self.services.clone(),
            overrides: self.overrides.clone(),
            oauth_lock: self.oauth_lock.clone(),
            budget: self.budget,
        }
    }

    fn ctx(&self, ctx: &Context) -> Value {
        json!({"session": ctx.session, "workspace": ctx.workspace, "surface": self.services.surface()})
    }

    fn config(&self, id: &str) -> Map<String, Value> {
        std::fs::read(self.data_dir(id).join("config.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Installs bundled plugins that are missing and not removed by the person,
    /// and refreshes bundled installs whose version changed.
    pub fn seed(&self) -> Result<(), String> {
        let _lock = self.lock.lock().unwrap();
        let state = self.state();
        for bundled in BUNDLED {
            if state.removed.iter().any(|id| id == bundled.id) {
                continue;
            }
            let dir = self.plugins_dir().join(bundled.id);
            let current = std::fs::read_to_string(dir.join("plugin.json"))
                .ok()
                .and_then(|text| Manifest::parse(&text).ok());
            let fresh = Manifest::parse(bundled.manifest)?;
            let stale = match &current {
                None => !dir.exists(),
                Some(current) => dir.join(BUNDLED_MARK).exists() && current.version != fresh.version,
            };
            if stale {
                self.write_bundled(bundled)?;
            }
        }
        Ok(())
    }

    fn write_bundled(&self, bundled: &Bundled) -> Result<Manifest, String> {
        let mut files = registry::Files::new();
        files.insert("plugin.json".into(), bundled.manifest.as_bytes().to_vec());
        let manifest = Manifest::parse(bundled.manifest)?;
        files.insert(manifest.entry.clone(), bundled.source.as_bytes().to_vec());
        if !manifest.icon.is_empty() {
            files.insert(manifest.icon.clone(), bundled.icon.as_bytes().to_vec());
        }
        files.insert(BUNDLED_MARK.into(), Vec::new());
        registry::write(&self.plugins_dir(), &manifest.id, &files)?;
        Ok(manifest)
    }

    pub fn list(&self) -> Vec<PluginInfo> {
        let state = self.state();
        self.installed_ids()
            .into_iter()
            .map(|id| {
                let enabled = !state.disabled.contains(&id);
                let bundled = self.plugins_dir().join(&id).join(BUNDLED_MARK).exists();
                match self.load(&id) {
                    Ok((manifest, source)) => {
                        let config = self.config(&id);
                        let mut shown = Map::new();
                        let mut secrets_set = Vec::new();
                        for setting in &manifest.settings {
                            if setting.kind == SettingKind::Secret {
                                let set = self
                                    .secrets
                                    .get(&secrets::name(&id, &setting.key))
                                    .ok()
                                    .flatten()
                                    .is_some();
                                if set {
                                    secrets_set.push(setting.key.clone());
                                }
                            } else if let Some(value) = config.get(&setting.key) {
                                shown.insert(setting.key.clone(), value.clone());
                            }
                        }
                        let (status, error) =
                            match runtime::invoke(self.env(manifest.clone(), source), "status", vec![self.ctx(&Context::default())], true) {
                                Ok(value) => (value.unwrap_or(Value::Null), None),
                                Err(error) => (Value::Null, Some(error)),
                            };
                        let icon = icon_url(&self.plugins_dir().join(&id), &manifest.icon);
                        PluginInfo { id, manifest: Some(manifest), enabled, bundled, config: shown, secrets_set, status, error, icon }
                    }
                    Err(error) => PluginInfo {
                        id,
                        manifest: None,
                        enabled,
                        bundled,
                        config: Map::new(),
                        secrets_set: Vec::new(),
                        status: Value::Null,
                        error: Some(error),
                        icon: None,
                    },
                }
            })
            .collect()
    }

    /// Bundled plugins that are not installed right now.
    pub fn available(&self) -> Vec<Available> {
        let installed = self.installed_ids();
        BUNDLED
            .iter()
            .filter(|bundled| !installed.iter().any(|id| id == bundled.id))
            .filter_map(|bundled| Manifest::parse(bundled.manifest).ok().map(|m| (m, bundled.icon)))
            .map(|(m, svg)| Available {
                icon: (!m.icon.is_empty()).then(|| data_url("image/svg+xml", svg.as_bytes())),
                id: m.id,
                name: m.name,
                version: m.version,
                description: m.description,
                author: m.author,
            })
            .collect()
    }

    /// Installs or upgrades from a .zip file or a folder. Settings and secrets are kept.
    pub fn install(&self, path: &Path) -> Result<Manifest, String> {
        let files = if path.is_dir() { registry::read_dir(path)? } else { registry::read_zip(path)? };
        let (manifest, mut files) = registry::package(files)?;
        files.remove(BUNDLED_MARK);
        let _lock = self.lock.lock().unwrap();
        registry::write(&self.plugins_dir(), &manifest.id, &files)?;
        let mut state = self.state();
        state.removed.retain(|id| id != &manifest.id);
        self.save_state(&state)?;
        Ok(manifest)
    }

    pub fn install_bundled(&self, id: &str) -> Result<Manifest, String> {
        let bundled = BUNDLED
            .iter()
            .find(|bundled| bundled.id == id)
            .ok_or_else(|| format!("Không có plugin dựng sẵn {id}."))?;
        let _lock = self.lock.lock().unwrap();
        let manifest = self.write_bundled(bundled)?;
        let mut state = self.state();
        state.removed.retain(|item| item != id);
        self.save_state(&state)?;
        Ok(manifest)
    }

    /// Deletes the code, settings, history and secrets of a plugin.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        Self::valid_id(id)?;
        let _lock = self.lock.lock().unwrap();
        let dir = self.plugins_dir().join(id);
        if !dir.exists() {
            return Err(format!("Không có plugin {id}."));
        }
        for name in self.secrets.list(&secrets::prefix(id))? {
            self.secrets.delete(&name)?;
        }
        registry::remove_tree(&dir).map_err(|e| format!("Không xoá được plugin: {e}"))?;
        let data = self.data_dir(id);
        if data.exists() {
            registry::remove_tree(&data).map_err(|e| format!("Không xoá được dữ liệu plugin: {e}"))?;
        }
        let mut state = self.state();
        state.disabled.retain(|item| item != id);
        if BUNDLED.iter().any(|bundled| bundled.id == id) && !state.removed.iter().any(|item| item == id) {
            state.removed.push(id.into());
        }
        self.save_state(&state)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.load(id)?;
        let _lock = self.lock.lock().unwrap();
        let mut state = self.state();
        state.disabled.retain(|item| item != id);
        if !enabled {
            state.disabled.push(id.into());
        }
        self.save_state(&state)
    }

    /// Sets one declared setting; `None` or an empty value clears it.
    pub fn configure(&self, id: &str, key: &str, value: Option<&str>) -> Result<(), String> {
        let (manifest, _) = self.load(id)?;
        let setting = manifest
            .setting(key)
            .ok_or_else(|| format!("Plugin {id} không có cài đặt {key}."))?;
        let value = value.map(str::trim).filter(|v| !v.is_empty());
        if let Some(value) = value {
            if value.len() > 4096 {
                return Err("Giá trị quá dài.".into());
            }
            match setting.kind {
                SettingKind::Url => {
                    let url = url::Url::parse(value).map_err(|_| "Địa chỉ không hợp lệ.")?;
                    if url.scheme() != "https" {
                        return Err("Chỉ nhận địa chỉ HTTPS.".into());
                    }
                }
                SettingKind::Select if !setting.options.iter().any(|option| option == value) => {
                    return Err("Giá trị không nằm trong danh sách cho phép.".into());
                }
                _ => {}
            }
        }
        let _lock = self.lock.lock().unwrap();
        if setting.kind == SettingKind::Secret {
            let name = secrets::name(id, key);
            return match value {
                Some(value) => self.secrets.set(&name, value),
                None => self.secrets.delete(&name),
            };
        }
        let mut config = self.config(id);
        match value {
            Some(value) => config.insert(key.into(), json!(value)),
            None => config.remove(key),
        };
        let dir = self.data_dir(id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("config.json"), serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    /// Runs a declared action such as `connect`; returns the plugin's message.
    pub fn action(&self, id: &str, action: &str, ctx: &Context) -> Result<String, String> {
        let (manifest, source) = self.load(id)?;
        if !self.enabled(id) {
            return Err(format!("Plugin {} đang tắt.", manifest.name));
        }
        if !manifest.actions.iter().any(|item| item.id == action) {
            return Err(format!("Plugin {} không có hành động {action}.", manifest.name));
        }
        let value = runtime::invoke(self.env(manifest, source), "action", vec![json!(action), self.ctx(ctx)], false)?;
        Ok(tool_text(value.unwrap_or(Value::Null)))
    }

    /// Agents of enabled plugins, with the id of the plugin that declares each.
    pub fn agents(&self) -> Vec<(String, manifest::Agent)> {
        let state = self.state();
        self.installed_ids()
            .into_iter()
            .filter(|id| !state.disabled.contains(id))
            .filter_map(|id| self.load(&id).ok())
            .flat_map(|(manifest, _)| manifest.agents.into_iter().map(move |agent| (manifest.id.clone(), agent)))
            .collect()
    }

    /// Specs of the tools of enabled plugins, for the model.
    pub fn tool_specs(&self) -> Vec<Value> {
        let state = self.state();
        self.installed_ids()
            .into_iter()
            .filter(|id| !state.disabled.contains(id))
            .filter_map(|id| self.load(&id).ok())
            .flat_map(|(manifest, _)| manifest.tools.iter().map(Tool::spec).collect::<Vec<_>>())
            .collect()
    }

    /// The enabled plugin that owns `name`, with the tool's manifest entry.
    pub fn tool(&self, name: &str) -> Option<(Manifest, Tool)> {
        let id = name.split_once('_')?.0;
        if !self.enabled(id) {
            return None;
        }
        let (manifest, _) = self.load(id).ok()?;
        let tool = manifest.tool(name)?.clone();
        Some((manifest, tool))
    }

    pub fn needs_approval(&self, name: &str) -> Option<bool> {
        self.tool(name).map(|(_, tool)| tool.approval)
    }

    pub fn title(&self, name: &str, args: &Value) -> Option<String> {
        self.tool(name).map(|(manifest, tool)| {
            let title = tool.render_title(args);
            if title == tool.name { format!("{}: {}", manifest.name, tool.name) } else { title }
        })
    }

    /// Runs the plugin's optional `validate(name, args)` before asking for approval.
    pub fn validate(&self, name: &str, args: &Value, ctx: &Context) -> Result<(), String> {
        let (manifest, _) = self.tool(name).ok_or_else(|| format!("Công cụ {name} không tồn tại"))?;
        let (manifest, source) = self.load(&manifest.id)?;
        runtime::invoke(self.env(manifest, source), "validate", vec![json!(name), args.clone(), self.ctx(ctx)], true)?;
        Ok(())
    }

    /// Runs a tool. A tool that needs approval runs only with `approved`; the caller
    /// shows the request (approval card, Y/N prompt) before passing `true`.
    pub fn call_tool(&self, name: &str, args: &Value, ctx: &Context, approved: bool) -> Result<String, String> {
        let (manifest, tool) = self.tool(name).ok_or_else(|| format!("Công cụ {name} không tồn tại"))?;
        if !args.is_object() {
            return Err("Tham số của tool phải là object JSON.".into());
        }
        if tool.approval && !approved {
            return Err("Thao tác này cần được duyệt trước khi chạy.".into());
        }
        let (manifest, source) = self.load(&manifest.id)?;
        let id = manifest.id.clone();
        let title = tool.render_title(args);
        let result = runtime::invoke(self.env(manifest, source), "tool", vec![json!(name), args.clone(), self.ctx(ctx)], false)
            .map(|value| tool_text(value.unwrap_or(Value::Null)));
        if tool.approval {
            let (outcome, detail) = match &result {
                Ok(text) => ("done", text.lines().find(|l| l.starts_with("Liên kết: ")).unwrap_or_default().to_string()),
                Err(error) if error.contains("Chưa rõ kết quả") => ("unknown", error.clone()),
                Err(error) => ("error", error.clone()),
            };
            self.record(&id, json!({"at": now(), "tool": name, "title": title, "outcome": outcome, "detail": detail, "session": ctx.session}));
        }
        result
    }

    /// Records that the person refused a tool call.
    pub fn record_denied(&self, name: &str, args: &Value, ctx: &Context) {
        if let Some((manifest, tool)) = self.tool(name) {
            self.record(&manifest.id, json!({"at": now(), "tool": name, "title": tool.render_title(args), "outcome": "denied", "detail": "", "session": ctx.session}));
        }
    }

    fn record(&self, id: &str, entry: Value) {
        let dir = self.data_dir(id);
        let path = dir.join("audit.jsonl");
        let mut lines: Vec<String> = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        lines.push(entry.to_string());
        let keep = lines.len().saturating_sub(200);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&path, lines[keep..].join("\n") + "\n");
    }

    /// Newest first.
    pub fn audit(&self, id: &str) -> Vec<Value> {
        if Self::valid_id(id).is_err() {
            return Vec::new();
        }
        let mut entries: Vec<Value> = std::fs::read_to_string(self.data_dir(id).join("audit.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        entries.reverse();
        entries
    }
}

#[cfg(test)]
mod tests;
