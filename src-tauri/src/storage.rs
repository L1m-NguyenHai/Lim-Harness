use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

pub fn now() -> String {
    Utc::now().to_rfc3339()
}
fn preview_source() -> String {
    "ui_preview".into()
}
/// Context windows a session can pick; a model's own maximum is applied when it runs.
pub const CONTEXT_SIZES: [usize; 6] = [4096, 8192, 16384, 32768, 65536, 131072];
/// Token estimate without a tokenizer (Ollama exposes none): ~3 UTF-8 bytes per token plus
/// a few tokens of chat framing per message. Vietnamese runs close to 3 bytes/token.
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(3) + 4
}
fn check_window(context_size: usize, settings: &InferenceSettings) -> Result<(), String> {
    if !CONTEXT_SIZES.contains(&context_size) {
        return Err("Context phải là 4K, 8K, 16K, 32K, 64K hoặc 128K token.".into());
    }
    if context_size.saturating_sub(settings.output_reserve() + estimate_tokens(&settings.system_prompt) + 256) < 64 {
        return Err("Context phải còn ít nhất 64 token cho hội thoại sau khi dành output, system prompt và framing. Giảm giới hạn output/system prompt hoặc tăng context.".into());
    }
    Ok(())
}
// Kept short: rules for Obsidian notes travel with the notes (vault::memory_context).
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are a helpful assistant.";
const LEGACY_SYSTEM_PROMPT: &str = "Bạn là Lim, trợ lý AI chạy trên máy của người dùng. Mặc định trả lời bằng tiếng Việt, tự nhiên và ngắn gọn. Bạn chỉ trò chuyện bằng văn bản, không chạy lệnh và không đọc hay sửa tệp.";
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InferenceSettings {
    pub system_prompt: String,
    pub temperature: f64,
    pub top_p: f64,
    pub top_k: usize,
    pub repeat_penalty: f64,
    /// Output tokens per turn, shared by thinking and answer (Ollama's num_predict).
    pub num_predict: usize,
    /// Older builds stored a separate thinking budget; `normalize` folds it into num_predict.
    #[serde(default, rename = "thinkPredict", skip_serializing)]
    pub(crate) legacy_think_predict: usize,
    pub seed: Option<i64>,
    /// Summarize older turns when the conversation nears the context limit.
    pub auto_compact: bool,
    /// Agent can use the in-app browser and the explicitly selected folder.
    pub agent_mode: bool,
    /// Code mode: files and commands in the workspace (the "code" agent); wins over agent_mode.
    pub code_mode: bool,
    pub web_search: bool,
    pub agent_workspace: String,
    /// The agent picked in the mode select (agent/agents.rs); empty: chosen by the switches above.
    pub agent: String,
}
impl Default for InferenceSettings {
    fn default() -> Self {
        Self {
            system_prompt: DEFAULT_SYSTEM_PROMPT.into(),
            temperature: 0.7,
            top_p: 0.9,
            top_k: 40,
            repeat_penalty: 1.1,
            num_predict: 2048,
            legacy_think_predict: 0,
            seed: None,
            auto_compact: true,
            agent_mode: false,
            code_mode: false,
            web_search: false,
            agent_workspace: String::new(),
            agent: String::new(),
        }
    }
}
impl InferenceSettings {
    /// Tokens the window must keep free for generation (thinking and answer share it).
    pub fn output_reserve(&self) -> usize {
        self.num_predict
    }
    fn normalize(&mut self) {
        if self.system_prompt == LEGACY_SYSTEM_PROMPT {
            self.system_prompt = DEFAULT_SYSTEM_PROMPT.into();
        }
        if self.legacy_think_predict > 0 {
            self.num_predict = (self.num_predict + self.legacy_think_predict).min(8192);
            self.legacy_think_predict = 0;
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.system_prompt.len() > 12_000 {
            return Err("System prompt không được vượt quá 12.000 byte UTF-8.".into());
        }
        for (name, value, maximum) in [
            ("temperature", self.temperature, 2.0),
            ("topP", self.top_p, 1.0),
            ("repeatPenalty", self.repeat_penalty, 2.0),
        ] {
            if !value.is_finite() || !(0.0..=maximum).contains(&value) {
                return Err(format!("{name} phải là số hữu hạn từ 0 đến {maximum}."));
            }
        }
        if self.agent.len() > 64 || !self.agent.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            return Err("Mã agent không hợp lệ.".into());
        }
        if self.top_k > 100 {
            return Err("topK phải là số nguyên từ 0 đến 100.".into());
        }
        if !(128..=8192).contains(&self.num_predict) {
            return Err("numPredict phải là số nguyên từ 128 đến 8192.".into());
        }
        if self
            .seed
            .is_some_and(|seed| !(0..=2_147_483_647).contains(&seed))
        {
            return Err("Seed phải là số nguyên từ 0 đến 2147483647 hoặc để trống.".into());
        }
        Ok(())
    }
}

fn with_web_default(mut stored: serde_json::Value) -> serde_json::Value {
    if let Some(fields) = stored.as_object_mut() {
        if let Some(agent) = fields.get("agentMode").and_then(serde_json::Value::as_bool) {
            fields.entry("webSearch").or_insert(serde_json::Value::Bool(agent));
        }
    }
    stored
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMetrics {
    pub output_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub eval_duration_ms: Option<u64>,
    pub total_duration_ms: Option<u64>,
    pub tokens_per_second: Option<f64>,
    /// Streamed-chunk counts (≈ tokens) per phase; estimates, not Ollama counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_tokens: Option<u64>,
    /// Output limit granted to this answer so far; each "continue" adds that run's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_limit: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub text: String,
    #[serde(default = "preview_source")]
    pub source: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<crate::vault::VaultHit>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<ChatMetrics>,
    /// Failure reason of the run that produced a failed assistant message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Agent mode: tool steps taken while producing this answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<serde_json::Value>>,
    /// Images sent with a user message (message_images); fetched one by one for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<usize>,
    /// The request this answer's turn sent to an online model is kept (`sent_request`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
}
/// Every run setting of one session: its context window plus all inference parameters.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionConfig {
    pub context_size: usize,
    #[serde(flatten)]
    pub settings: InferenceSettings,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub created: String,
    pub messages: Vec<Message>,
    /// None: the session follows the global defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<SessionConfig>,
    /// Summary of older turns (auto/manual compaction) and the last message it covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, rename = "summaryUntil", skip_serializing_if = "Option::is_none")]
    pub summary_until: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub model: String,
    pub vault_path: String,
    pub context_size: usize,
    pub inference_settings: InferenceSettings,
}

pub struct Store {
    connection: Mutex<Connection>,
    path: std::path::PathBuf,
    /// `PRAGMA data_version` at the last `changed_snapshot`: it moves when another connection
    /// (the CLI) writes.
    seen: std::sync::atomic::AtomicI64,
}

/// Turns the CLI left running when it was killed; none while a CLI is open.
fn close_dead_cli_turns(connection: &Connection) -> Result<(), String> {
    let running: bool = connection
        .query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE status='running' AND origin='cli')", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !running {
        return Ok(());
    }
    let open = harness_store::chats::cli_dir().is_some_and(|dir| harness_store::chats::cli_open(&harness_store::chats::cli_lock(&dir)));
    if open { Ok(()) } else { harness_store::chats::interrupt(connection, true, &now()) }
}
fn data_version(connection: &Connection) -> Result<i64, String> {
    connection.query_row("PRAGMA data_version", [], |r| r.get(0)).map_err(|e| e.to_string())
}
/// A second run in a session breaks the one_running_session index.
fn run_error(error: rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => "Phiên này đang có một lượt chạy, có thể ở CLI. Chờ lượt đó xong.".into(),
        _ => error.to_string(),
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryJob {
    pub id: String,
    pub session_id: String,
    pub model: String,
    pub vault: String,
    pub generation: String,
    pub context_size: usize,
    pub messages: Vec<Message>,
    pub status: String,
    pub error: Option<String>,
    pub changed_count: usize,
    pub created_at: String,
    #[serde(default)]
    pub plan: Option<serde_json::Value>,
    #[serde(default)]
    pub baseline: std::collections::BTreeMap<String, (String, String)>,
    #[serde(default)]
    pub baseline_error: Option<String>,
}
impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        // Encrypted with SQLCipher; a plain database from before is converted here.
        let connection = harness_store::open(path)?;
        // Sessions, runs and messages, shared with the CLI.
        harness_store::chats::prepare(&connection)?;
        connection.execute_batch("CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS memory_jobs(id TEXT PRIMARY KEY,payload TEXT NOT NULL,status TEXT NOT NULL,error TEXT,changed_count INTEGER NOT NULL DEFAULT 0);
          CREATE TABLE IF NOT EXISTS memory_turn_targets(message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,target TEXT NOT NULL);").map_err(|e| e.to_string())?;
        // The default memory store when no Obsidian vault is used (see memory.rs).
        connection.execute_batch(crate::memory::MEMORY_TABLE).map_err(|e| e.to_string())?;
        // Ranking signals stay outside the notes so recall never rewrites a file the user may be editing.
        connection.execute_batch("CREATE TABLE IF NOT EXISTS memory_usage(target TEXT NOT NULL,id TEXT NOT NULL,recalled INTEGER NOT NULL DEFAULT 0,cited INTEGER NOT NULL DEFAULT 0,last_used TEXT,PRIMARY KEY(target,id));
          CREATE TABLE IF NOT EXISTS memory_vectors(target TEXT NOT NULL,id TEXT NOT NULL,model TEXT NOT NULL,hash TEXT NOT NULL,vector TEXT NOT NULL,PRIMARY KEY(target,id,model));
          CREATE TABLE IF NOT EXISTS privacy_log(id INTEGER PRIMARY KEY,at TEXT NOT NULL,provider TEXT NOT NULL,model TEXT NOT NULL,counts TEXT NOT NULL,ner INTEGER NOT NULL,approved INTEGER NOT NULL);").map_err(|e| e.to_string())?;
        connection
            .execute(
                "UPDATE memory_jobs SET status='pending',error=NULL WHERE status='running'",
                [],
            )
            .map_err(|e| e.to_string())?;
        harness_store::chats::interrupt(&connection, false, &now())?;
        close_dead_cli_turns(&connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
            // Absolute, so the memory store's own connection opens the same file.
            path: std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
            seen: Default::default(),
        })
    }
    /// The database file (the memory store opens its own connection to it).
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Structure of the app database for the Settings viewer: every table with its columns,
    /// foreign keys, indexes and row count. No row contents.
    pub fn schema(&self) -> Result<serde_json::Value, String> {
        let db = self.db()?;
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for table in tables {
            let quoted = format!("\"{}\"", table.replace('"', "\"\""));
            let columns: Vec<serde_json::Value> = db
                .prepare(&format!("PRAGMA table_info({quoted})"))
                .and_then(|mut s| {
                    s.query_map([], |r| {
                        Ok(serde_json::json!({
                            "name": r.get::<_, String>(1)?,
                            "type": r.get::<_, String>(2)?,
                            "notNull": r.get::<_, i64>(3)? != 0,
                            "primaryKey": r.get::<_, i64>(5)? != 0,
                        }))
                    })?
                    .collect()
                })
                .map_err(|e| e.to_string())?;
            let foreign: Vec<serde_json::Value> = db
                .prepare(&format!("PRAGMA foreign_key_list({quoted})"))
                .and_then(|mut s| {
                    s.query_map([], |r| {
                        Ok(serde_json::json!({
                            "column": r.get::<_, String>(3)?,
                            "table": r.get::<_, String>(2)?,
                            "to": r.get::<_, Option<String>>(4)?.unwrap_or_else(|| "id".into()),
                        }))
                    })?
                    .collect()
                })
                .map_err(|e| e.to_string())?;
            let indexes: Vec<String> = db
                .prepare(&format!("PRAGMA index_list({quoted})"))
                .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1))?.collect())
                .map_err(|e| e.to_string())?;
            let rows: i64 = db
                .query_row(&format!("SELECT COUNT(*) FROM {quoted}"), [], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            out.push(serde_json::json!({"name": table, "columns": columns, "foreignKeys": foreign, "indexes": indexes, "rows": rows}));
        }
        Ok(serde_json::json!({"path": self.path.display().to_string().trim_start_matches(r"\\?\").to_string(), "encrypted": harness_store::is_encrypted(&self.path), "tables": out}))
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.connection
            .lock()
            .map_err(|_| "Kho hội thoại không khả dụng".into())
    }
    pub fn setting(&self, key: &str) -> Result<String, String> {
        self.db()?
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map(|v| v.unwrap_or_default())
            .map_err(|e| e.to_string())
    }
    /// One line per request to an online model: kinds and counts masked, never the values.
    pub fn log_privacy(&self, provider: &str, model: &str, report: &crate::privacy::Report, approved: bool) -> Result<(), String> {
        let counts = serde_json::to_string(&report.counts).map_err(|e| e.to_string())?;
        let db = self.db()?;
        db.execute(
            "INSERT INTO privacy_log(at,provider,model,counts,ner,approved) VALUES(?1,?2,?3,?4,?5,?6)",
            params![chrono::Utc::now().to_rfc3339(), provider, model, counts, report.ner, approved],
        )
        .map_err(|e| e.to_string())?;
        db.execute("DELETE FROM privacy_log WHERE id <= (SELECT MAX(id) FROM privacy_log) - 2000", []).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn save_sent(&self, run: &str, body: &serde_json::Value) -> Result<(), String> {
        harness_store::chats::save_sent(&*self.db()?, run, &body.to_string())
    }
    pub fn sent_answered(&self, run: &str) -> Result<(), String> {
        harness_store::chats::sent_answered(&*self.db()?, run)
    }
    /// What a turn sent to its online model: `parts`, `values`, `tools` and `answered`.
    pub fn sent_request(&self, run: &str) -> Result<Option<serde_json::Value>, String> {
        let Some((body, answered)) = harness_store::chats::sent(&*self.db()?, run)? else { return Ok(None) };
        let mut body: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        body["answered"] = answered.into();
        Ok(Some(body))
    }
    /// Newest first: (at, provider, model, counts JSON, ner, approved).
    pub fn privacy_log(&self, limit: usize) -> Result<Vec<serde_json::Value>, String> {
        let db = self.db()?;
        let mut statement = db
            .prepare("SELECT at,provider,model,counts,ner,approved FROM privacy_log ORDER BY id DESC LIMIT ?1")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([limit as i64], |r| {
                let counts: String = r.get(3)?;
                Ok(serde_json::json!({
                    "at": r.get::<_, String>(0)?, "provider": r.get::<_, String>(1)?, "model": r.get::<_, String>(2)?,
                    "counts": serde_json::from_str::<serde_json::Value>(&counts).unwrap_or_default(),
                    "ner": r.get::<_, bool>(4)?, "approved": r.get::<_, bool>(5)?
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.db()?.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value]).map(|_|()).map_err(|e|e.to_string())
    }
    pub fn set_model_config(&self, model: &str, context_size: usize) -> Result<(), String> {
        let mut db = self.db()?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for (key, value) in [
            ("model", model.to_string()),
            ("context_size", context_size.to_string()),
        ] {
            tx.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value]).map_err(|e|e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }
    /// The snapshot again when another program changed the database since the last one.
    pub fn changed_snapshot(&self) -> Result<Option<Snapshot>, String> {
        let version = {
            let db = self.db()?;
            close_dead_cli_turns(&db)?;
            data_version(&db)?
        };
        if version == self.seen.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(None);
        }
        let snapshot = self.snapshot()?;
        // The version from before the read: a write in between only causes one more refresh.
        self.seen.store(version, std::sync::atomic::Ordering::Relaxed);
        Ok(Some(snapshot))
    }
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let sessions = {
            let db = self.db()?;
            let mut stmt = db
                .prepare("SELECT id,title,created,config,summary,summary_until FROM sessions ORDER BY updated DESC,rowid DESC")

                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    let config: Option<String> = r.get(3).unwrap_or(None);
                    Ok(Session {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        created: r.get(2)?,
                        messages: vec![],
                        config: config.and_then(|raw| serde_json::from_str(&raw).ok()),
                        summary: r.get(4).unwrap_or(None),
                        summary_until: r.get(5).unwrap_or(None),
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        let mut populated = Vec::new();
        for mut session in sessions {
            session.messages = self.messages(&session.id)?;
            // A damaged session config must not block loading the app; show global values instead.
            let (context_size, settings) = self
                .session_config(&session.id)
                .or_else(|_| self.inference_config())?;
            session.config = Some(SessionConfig {
                context_size,
                settings,
            });
            populated.push(session);
        }
        let (context_size, inference_settings) = self.inference_config()?;
        Ok(Snapshot {
            sessions: populated,
            model: self.setting("model")?,
            vault_path: self.setting("vault")?,
            context_size,
            inference_settings,
        })
    }
    pub fn inference_config(&self) -> Result<(usize, InferenceSettings), String> {
        let db = self.db()?;
        let mut statement = db
            .prepare(
                "SELECT key,value FROM settings WHERE key IN ('context_size','inference_settings')",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut context_size = 4096;
        let mut settings = InferenceSettings::default();
        for row in rows {
            let (key, value) = row.map_err(|e| e.to_string())?;
            match key.as_str() {
                "context_size" => {
                    let value = value.parse().unwrap_or(4096);
                    context_size = if CONTEXT_SIZES.contains(&value) {
                        value
                    } else {
                        4096
                    };
                }
                "inference_settings" if !value.is_empty() => {
                    let stored = serde_json::from_str(&value).map_err(|_| {
                        "Cấu hình inference đã lưu không hợp lệ; cần lưu lại cấu hình."
                    })?;
                    settings = serde_json::from_value(with_web_default(stored)).map_err(|_| {
                        "Cấu hình inference đã lưu không hợp lệ; cần lưu lại cấu hình."
                    })?;
                    settings.normalize();
                }
                _ => {}
            }
        }
        settings.validate()?;
        Ok((context_size, settings))
    }
    pub fn set_inference_config(
        &self,
        settings: &InferenceSettings,
        context_size: usize,
    ) -> Result<(), String> {
        settings.validate()?;
        check_window(context_size, settings)?;
        let encoded = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let mut db = self.db()?;
        let transaction = db.transaction().map_err(|e| e.to_string())?;
        for (key, value) in [
            ("inference_settings", encoded),
            ("context_size", context_size.to_string()),
        ] {
            transaction.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value]).map_err(|e|e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }
    pub fn messages(&self, session: &str) -> Result<Vec<Message>, String> {
        let db = self.db()?;
        let mut stmt=db.prepare("SELECT m.id,m.role,m.text,m.source,m.run_id,m.status,m.sources,m.model,m.thinking,m.metrics,CASE WHEN m.role='assistant' AND m.status='failed' THEN r.error END,m.steps,(SELECT COUNT(*) FROM message_images i WHERE i.message_id=m.id),(m.role='assistant' AND EXISTS(SELECT 1 FROM sent_requests q WHERE q.run_id=m.run_id)) FROM messages m LEFT JOIN runs r ON r.id=m.run_id WHERE m.session_id=?1 ORDER BY m.position,m.rowid").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([session], |r| {
                let raw: Option<String> = r.get(6)?;
                let model: Option<String> = r.get(7).unwrap_or(None);
                let thinking: Option<String> = r.get(8).unwrap_or_default();
                let metrics_raw: Option<String> = r.get(9).unwrap_or(None);
                Ok(Message {
                    id: r.get(0)?,
                    role: r.get(1)?,
                    text: r.get(2)?,
                    source: r.get(3)?,
                    run_id: r.get(4)?,
                    status: r.get(5)?,
                    sources: raw.and_then(|s| serde_json::from_str(&s).ok()),
                    model,
                    thinking: thinking.filter(|t| !t.is_empty()),
                    metrics: metrics_raw.and_then(|s| serde_json::from_str(&s).ok()),
                    error: r.get(10).unwrap_or(None),
                    steps: r.get::<_, Option<String>>(11).unwrap_or(None).and_then(|s| serde_json::from_str(&s).ok()),
                    images: r.get::<_, i64>(12).ok().filter(|n| *n > 0).map(|n| n as usize),
                    sent: r.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn create_session(&self) -> Result<Session, String> {
        let db = self.db()?;
        Self::insert_session(&db)
    }

    fn insert_session(db: &Connection) -> Result<Session, String> {
        // Each new session starts from the built-in defaults, independent of other sessions.
        let config = SessionConfig {
            context_size: 4096,
            settings: InferenceSettings::default(),
        };
        let session = Session {
            id: Uuid::new_v4().to_string(),
            title: "Phiên mới".into(),
            created: now(),
            messages: vec![],
            config: Some(config.clone()),
            summary: None,
            summary_until: None,
        };
        let encoded = serde_json::to_string(&config).map_err(|e| e.to_string())?;
        db.execute(
            "INSERT INTO sessions(id,title,created,updated,config) VALUES(?1,?2,?3,?3,?4)",
            params![session.id, session.title, session.created, encoded],
        )
        .map_err(|e| e.to_string())?;
        Ok(session)
    }
    /// Run settings of one session. Sessions saved before per-session settings existed (no or
    /// partial config) keep the previously global values for any field they do not store.
    pub fn session_config(&self, session: &str) -> Result<(usize, InferenceSettings), String> {
        let (context_size, settings) = self.inference_config()?;
        let raw: Option<String> = self
            .db()?
            .query_row("SELECT config FROM sessions WHERE id=?1", [session], |r| {
                r.get(0)
            })
            .map_err(|_| "Không tìm thấy phiên".to_string())?;
        let Some(stored) = raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        else {
            return Ok((context_size, settings));
        };
        let stored = with_web_default(stored);
        let mut merged = serde_json::to_value(SessionConfig {
            context_size,
            settings,
        })
        .map_err(|e| e.to_string())?;
        if let (Some(target), Some(fields)) = (merged.as_object_mut(), stored.as_object()) {
            for (key, value) in fields {
                target.insert(key.clone(), value.clone());
            }
        }
        let mut config: SessionConfig = serde_json::from_value(merged)
            .map_err(|_| "Cấu hình của phiên không hợp lệ; cần lưu lại.")?;
        config.settings.normalize();
        config.settings.validate()?;
        Ok((config.context_size, config.settings))
    }
    pub fn set_session_config(&self, session: &str, config: &SessionConfig) -> Result<(), String> {
        let mut config = config.clone();
        config.settings.normalize();
        let workspace = config.settings.agent_workspace.trim();
        if !workspace.is_empty() && !self.session_config(session).is_ok_and(|(_, current)| workspace == current.agent_workspace) {
            crate::agent::workspace_root(workspace)?;
        }
        config.settings.agent_workspace = workspace.to_string();
        let config = &config;
        config.settings.validate()?;
        check_window(config.context_size, &config.settings)?;
        let encoded = serde_json::to_string(config).map_err(|e| e.to_string())?;
        let changed = self
            .db()?
            .execute(
                "UPDATE sessions SET config=?2 WHERE id=?1",
                params![session, encoded],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("Không tìm thấy phiên".into());
        }
        Ok(())
    }
    pub fn session_summary(&self, session: &str) -> Result<(Option<String>, Option<String>), String> {
        self.db()?
            .query_row("SELECT summary,summary_until FROM sessions WHERE id=?1", [session], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| "Không tìm thấy phiên".to_string())
    }
    pub fn set_session_summary(&self, session: &str, summary: &str, until: &str) -> Result<(), String> {
        self.db()?
            .execute("UPDATE sessions SET summary=?2,summary_until=?3 WHERE id=?1", params![session, summary, until])
            .map_err(|e| e.to_string())
            .map(|_| ())
    }
    /// Deletes an idle session and returns a replacement if it was the last one.
    /// Settings → Reset dữ liệu DB: deletes every session, message, run, memory job and the
    /// memories of the built-in store, then rebuilds the file so nothing deleted stays in it.
    /// Settings stay. With `keep_backup` the whole database is first copied next to it
    /// (`harness-backup-<UTC time>.sqlite3`, encrypted like the database) and its path returned;
    /// without, older backups go too, since they hold what is being erased.
    pub fn reset_data(&self, keep_backup: bool) -> Result<Option<String>, String> {
        let mut db = self.db()?;
        close_dead_cli_turns(&db)?;
        let running: i64 = db
            .query_row("SELECT COUNT(*) FROM runs WHERE status='running'", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if running > 0 {
            return Err("Đang có lượt chạy; dừng trả lời trước khi reset.".into());
        }
        let backup = self.path.with_file_name(format!("harness-backup-{}.sqlite3", Utc::now().format("%Y%m%d-%H%M%S")));
        if keep_backup {
            if backup.exists() {
                return Err("Bản sao lưu cùng thời điểm đã tồn tại; thử lại sau một giây.".into());
            }
            // VACUUM INTO writes one consistent copy, including what is still in the WAL file.
            db.execute("VACUUM INTO ?1", [backup.to_string_lossy().to_string()])
                .map_err(|e| format!("Không sao lưu được DB, chưa xoá gì: {e}"))?;
        } else {
            for old in self.backups()? {
                std::fs::remove_file(&old).map_err(|e| format!("Không xoá được bản sao lưu cũ {}: {e}", old.display()))?;
            }
        }
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        for sql in [
            "DELETE FROM memory_turn_targets",
            "DELETE FROM memory_jobs",
            "DELETE FROM message_images",
            "DELETE FROM messages",
            "DELETE FROM runs",
            "DELETE FROM sessions",
            "DELETE FROM memories",
        ] {
            tx.execute(sql, []).map_err(|e| e.to_string())?;
        }
        // What recall kept about the deleted memories; a vault's notes stay, and so do its rows.
        let target = crate::memory::database_target(&self.path);
        for sql in ["DELETE FROM memory_vectors WHERE target=?1", "DELETE FROM memory_usage WHERE target=?1"] {
            tx.execute(sql, [&target]).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        // Free pages and the WAL can still hold deleted text: rebuild, then empty the WAL.
        db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);").map_err(|e| e.to_string())?;
        Ok(keep_backup.then(|| backup.display().to_string().trim_start_matches(r"\\?\").to_string()))
    }

    /// Backups left by earlier resets, next to the database.
    pub fn backups(&self) -> Result<Vec<std::path::PathBuf>, String> {
        let Some(dir) = self.path.parent() else { return Ok(Vec::new()) };
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("harness-backup-") && name.contains(".sqlite3") {
                found.push(entry.path());
            }
        }
        found.sort();
        Ok(found)
    }
    pub fn delete_session(&self, session: &str) -> Result<Option<Session>, String> {
        let mut db = self.db()?;
        close_dead_cli_turns(&db)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let running: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM runs WHERE session_id=?1 AND status='running'",
                [session],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if running > 0 {
            return Err("Phiên đang có lượt chạy; dừng trả lời trước khi xoá.".into());
        }
        for sql in [
            "DELETE FROM memory_jobs WHERE json_extract(payload,'$.sessionId')=?1",
            "DELETE FROM message_images WHERE message_id IN (SELECT id FROM messages WHERE session_id=?1)",
            "DELETE FROM messages WHERE session_id=?1",
            "DELETE FROM runs WHERE session_id=?1",
            "DELETE FROM sessions WHERE id=?1",
        ] {
            tx.execute(sql, [session]).map_err(|e| e.to_string())?;
        }
        // (secure_delete overwrites the rows; the WAL is emptied after the commit below.)
        let has_sessions: bool = tx
            .query_row("SELECT EXISTS(SELECT 1 FROM sessions)", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let replacement = if has_sessions {
            None
        } else {
            Some(Self::insert_session(&tx)?)
        };
        tx.commit().map_err(|e| e.to_string())?;
        // The WAL still has the deleted pages as they were; fold it in and empty it.
        let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(replacement)
    }
    pub fn session_exists(&self, session: &str) -> Result<bool, String> {
        self.db()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                [session],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }
    pub fn import_sessions(&self, sessions: Vec<Session>) -> Result<(), String> {
        if sessions.len() > 1000 {
            return Err("Quá nhiều phiên để chuyển một lần".into());
        }
        let mut db = self.db()?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for session in sessions {
            if session.id.len() > 128
                || session.id.is_empty()
                || session.title.len() > 1000
                || chrono::DateTime::parse_from_rfc3339(&session.created).is_err()
                || session.messages.len() > 10000
            {
                return Err("Dữ liệu phiên cũ không hợp lệ".into());
            }
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO sessions(id,title,created,updated) VALUES(?1,?2,?3,?3)",
                    params![session.id, session.title, session.created],
                )
                .map_err(|e| e.to_string())?;
            if inserted == 0 {
                continue;
            }
            for (position, message) in session.messages.iter().enumerate() {
                if !["user", "assistant"].contains(&message.role.as_str())
                    || message.text.len() > 2_000_000
                    || message.id.len() > 128
                    || message.id.is_empty()
                {
                    return Err("Tin nhắn cũ không hợp lệ".into());
                }
                let source = if message.role == "assistant" {
                    "ui_preview"
                } else {
                    "user"
                };
                tx.execute("INSERT INTO messages(id,session_id,role,text,source,status,created,position) VALUES(?1,?2,?3,?4,?5,'completed',?6,?7)",params![message.id,session.id,message.role,message.text,source,session.created,position as i64]).map_err(|e|e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
    #[cfg(test)]
    pub fn begin(
        &self,
        session: &str,
        run: &str,
        model: &str,
        text: &str,
    ) -> Result<(Message, Message), String> {
        self.begin_with_memory_target(session, run, model, text, None)
    }
    pub fn begin_with_memory_target(
        &self,
        session: &str,
        run: &str,
        model: &str,
        text: &str,
        target: Option<&(String, String)>,
    ) -> Result<(Message, Message), String> {
        self.begin_turn(session, run, model, text, target, &[])
    }
    /// Saves the user's message (with its images) and an empty answer for a new run.
    pub fn begin_turn(
        &self,
        session: &str,
        run: &str,
        model: &str,
        text: &str,
        target: Option<&(String, String)>,
        images: &[crate::images::Image],
    ) -> Result<(Message, Message), String> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                [session],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err("Không tìm thấy phiên hội thoại".into());
        }
        let position: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM messages WHERE session_id=?1",
                [session],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let timestamp = now();
        tx.execute(
            "INSERT INTO runs(id,session_id,model,status,started) VALUES(?1,?2,?3,'running',?4)",
            params![run, session, model, timestamp],
        )
        .map_err(run_error)?;
        let user = Message {
            id: Uuid::new_v4().to_string(),
            role: "user".into(),
            text: text.into(),
            source: "user".into(),
            run_id: Some(run.into()),
            status: Some("completed".into()),
            sources: None,
            model: None,
            thinking: None,
            metrics: None,
            error: None,
            steps: None,
            images: (!images.is_empty()).then_some(images.len()),
            sent: false,
        };
        let assistant = Message {
            id: Uuid::new_v4().to_string(),
            role: "assistant".into(),
            text: String::new(),
            source: "model".into(),
            run_id: Some(run.into()),
            status: Some("running".into()),
            sources: None,
            model: Some(model.into()),
            thinking: None,
            metrics: None,
            error: None,
            steps: None,
            images: None,
            sent: false,
        };
        for (offset, message) in [&user, &assistant].iter().enumerate() {
            tx.execute("INSERT INTO messages(id,session_id,run_id,role,text,source,status,created,position,model,thinking) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'')",params![message.id,session,run,message.role,message.text,message.source,message.status,timestamp,position+offset as i64,message.model]).map_err(|e|e.to_string())?;
        }
        for (index, image) in images.iter().enumerate() {
            tx.execute("INSERT INTO message_images(message_id,position,mime,data) VALUES(?1,?2,?3,?4)", params![user.id, index as i64, image.mime, image.data]).map_err(|e| e.to_string())?;
        }
        tx.execute(
            "INSERT INTO memory_turn_targets(message_id,target) VALUES(?1,?2)",
            params![
                assistant.id,
                serde_json::to_string(&target).map_err(|e| e.to_string())?
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("UPDATE sessions SET title=CASE WHEN ?2=0 THEN ?3 ELSE title END,updated=?4 WHERE id=?1",params![session,position,crate::runtime::session_title(text),timestamp]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((user, assistant))
    }
    /// The images of a message, in the order they were sent.
    pub fn message_images(&self, message_id: &str) -> Result<Vec<crate::images::Image>, String> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT mime,data FROM message_images WHERE message_id=?1 ORDER BY position").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([message_id], |r| Ok(crate::images::Image { mime: r.get(0)?, data: r.get(1)? })).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }
    /// One image of a message as a data URL, for display.
    pub fn message_image(&self, message_id: &str, index: usize) -> Result<String, String> {
        self.db()?
            .query_row("SELECT mime,data FROM message_images WHERE message_id=?1 AND position=?2", params![message_id, index as i64], |r| Ok(crate::images::Image { mime: r.get(0)?, data: r.get(1)? }))
            .map(|image| image.data_url())
            .map_err(|_| "Không tìm thấy ảnh.".to_string())
    }
    pub fn memory_turn_target(&self, message_id: &str) -> Result<Option<(String, String)>, String> {
        let raw: Option<String> = self
            .db()?
            .query_row(
                "SELECT target FROM memory_turn_targets WHERE message_id=?1",
                [message_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        raw.map(|raw| serde_json::from_str(&raw).map_err(|e| e.to_string()))
            .transpose()
            .map(Option::flatten)
    }
    pub fn checkpoint(&self, id: &str, text: &str, thinking: &str) -> Result<(), String> {
        self.db()?
            .execute(
                "UPDATE messages SET text=?2,thinking=?3 WHERE id=?1 AND status='running'",
                params![id, text, thinking],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    /// Counts memories given to the model in one answer and those the answer cited.
    pub fn record_memory_usage(&self, target: &str, recalled: &[String], cited: &[String]) -> Result<(), String> {
        let mut db = self.db()?;
        let transaction = db.transaction().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        for id in recalled {
            let cited = i64::from(cited.contains(id));
            transaction
                .execute(
                    "INSERT INTO memory_usage(target,id,recalled,cited,last_used) VALUES(?1,?2,1,?3,?4)
                     ON CONFLICT(target,id) DO UPDATE SET recalled=recalled+1,cited=cited+excluded.cited,last_used=excluded.last_used",
                    params![target, id, cited, now],
                )
                .map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }
    pub fn memory_usage(&self, target: &str) -> Result<std::collections::HashMap<String, crate::memory::Usage>, String> {
        let db = self.db()?;
        let mut statement = db
            .prepare("SELECT id,recalled,cited,last_used FROM memory_usage WHERE target=?1")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([target], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    crate::memory::Usage {
                        recalled: row.get::<_, i64>(1)?.max(0) as u32,
                        cited: row.get::<_, i64>(2)?.max(0) as u32,
                        last_used: row.get(3)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
    /// Cached embeddings for one store and model: id -> (content hash, vector).
    pub fn memory_vectors(&self, target: &str, model: &str) -> Result<std::collections::HashMap<String, (String, Vec<f32>)>, String> {
        let db = self.db()?;
        let mut statement = db
            .prepare("SELECT id,hash,vector FROM memory_vectors WHERE target=?1 AND model=?2")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([target, model], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?;
        let mut vectors = std::collections::HashMap::new();
        for row in rows {
            let (id, hash, raw) = row.map_err(|e| e.to_string())?;
            if let Ok(vector) = serde_json::from_str::<Vec<f32>>(&raw) {
                vectors.insert(id, (hash, vector));
            }
        }
        Ok(vectors)
    }
    pub fn save_memory_vector(&self, target: &str, id: &str, model: &str, hash: &str, vector: &[f32]) -> Result<(), String> {
        let raw = serde_json::to_string(vector).map_err(|e| e.to_string())?;
        self.db()?
            .execute(
                "INSERT INTO memory_vectors(target,id,model,hash,vector) VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(target,id,model) DO UPDATE SET hash=excluded.hash,vector=excluded.vector",
                params![target, id, model, hash, raw],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    pub fn save_sources(&self, id: &str, sources: &[crate::vault::VaultHit]) -> Result<(), String> {
        let raw = serde_json::to_string(sources).map_err(|e| e.to_string())?;
        self.db()?
            .execute(
                "UPDATE messages SET sources=?2 WHERE id=?1",
                params![id, raw],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    /// Reopens an answer that stopped at the output limit so a new run can continue it.
    pub fn begin_continue(
        &self,
        session: &str,
        run: &str,
        message_id: &str,
        model: &str,
    ) -> Result<Message, String> {
        {
            let mut db = self.db()?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
            let status: Option<String> = tx
                .query_row(
                    "SELECT status FROM messages WHERE id=?1 AND session_id=?2 AND role='assistant'",
                    params![message_id, session],
                    |r| r.get(0),
                )
                .map_err(|_| "Không tìm thấy câu trả lời cần tiếp tục".to_string())?;
            if status.as_deref() != Some("truncated") {
                return Err("Chỉ tiếp tục được câu trả lời đã dừng vì hết token.".into());
            }
            let newer: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND position>(SELECT position FROM messages WHERE id=?2))",
                    params![session, message_id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if newer {
                return Err(
                    "Đã có tin nhắn mới hơn; chỉ tiếp tục được câu trả lời mới nhất.".into(),
                );
            }
            tx.execute(
                "INSERT INTO runs(id,session_id,model,status,started) VALUES(?1,?2,?3,'running',?4)",
                params![run, session, model, now()],
            )
            .map_err(run_error)?;
            tx.execute(
                "UPDATE messages SET status='running',run_id=?2 WHERE id=?1",
                params![message_id, run],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        self.messages(session)?
            .into_iter()
            .find(|m| m.id == message_id)
            .ok_or_else(|| "Không tìm thấy câu trả lời cần tiếp tục".into())
    }
    pub fn finish(
        &self,
        session: &str,
        message: &Message,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.finish_with_memory(session, message, status, error, None)
    }
    pub fn finish_with_memory(
        &self,
        session: &str,
        message: &Message,
        status: &str,
        error: Option<&str>,
        job: Option<&MemoryJob>,
    ) -> Result<(), String> {
        let mut db = self.db()?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let metrics_raw = message
            .metrics
            .as_ref()
            .and_then(|m| serde_json::to_string(m).ok());
        let thinking_raw = message.thinking.clone().unwrap_or_default();
        let steps_raw = message.steps.as_ref().and_then(|s| serde_json::to_string(s).ok());
        tx.execute(
            "UPDATE messages SET text=?2,status=?3,thinking=?4,metrics=?5,model=COALESCE(model,?6),steps=COALESCE(?7,steps) WHERE id=?1 AND status='running'",
            params![message.id, message.text, status, thinking_raw, metrics_raw, message.model, steps_raw],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE runs SET status=?2,ended=?3,error=?4 WHERE id=?1 AND status='running'",
            params![message.run_id, status, now(), error],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE sessions SET updated=?2 WHERE id=?1",
            params![session, now()],
        )
        .map_err(|e| e.to_string())?;
        if status == "completed" {
            if let Some(job) = job {
                let payload = serde_json::to_string(job).map_err(|e| e.to_string())?;
                tx.execute("INSERT OR IGNORE INTO memory_jobs(id,payload,status,error) VALUES(?1,?2,?3,?4)", params![job.id,payload,job.status,job.error]).map_err(|e|e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
    pub fn memory_jobs(&self) -> Result<Vec<MemoryJob>, String> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT payload,status,error,changed_count FROM memory_jobs ORDER BY rowid DESC LIMIT 200").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.map(|row| {
            let (payload, status, error, changed_count) = row.map_err(|e| e.to_string())?;
            let mut job: MemoryJob = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
            job.status = status;
            job.error = error;
            job.changed_count = changed_count as usize;
            Ok(job)
        })
        .collect()
    }
    pub fn next_memory_job(&self) -> Result<Option<MemoryJob>, String> {
        let db = self.db()?;
        let raw: Option<String> = db
            .query_row(
                "SELECT payload FROM memory_jobs WHERE status='pending' ORDER BY rowid LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        raw.map(|raw| serde_json::from_str(&raw).map_err(|e| e.to_string()))
            .transpose()
    }
    pub fn memory_job_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        changed: usize,
    ) -> Result<(), String> {
        self.db()?
            .execute(
                "UPDATE memory_jobs SET status=?2,error=?3,changed_count=?4 WHERE id=?1",
                params![id, status, error, changed as i64],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    pub fn save_memory_plan(&self, job: &MemoryJob) -> Result<(), String> {
        let raw = serde_json::to_string(job).map_err(|e| e.to_string())?;
        self.db()?
            .execute(
                "UPDATE memory_jobs SET payload=?2 WHERE id=?1",
                params![job.id, raw],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    pub fn advance_memory_baselines(
        &self,
        finished: &MemoryJob,
        record: &crate::memory::MemoryRecord,
        before: Option<&str>,
    ) -> Result<(), String> {
        let mut db = self.db()?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let payloads = {
            let mut stmt = tx
                .prepare("SELECT payload FROM memory_jobs WHERE status='pending' AND id!=?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&finished.id], |row| row.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        for raw in payloads {
            let mut pending: MemoryJob = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if pending.vault != finished.vault
                || pending.generation != finished.generation
                || pending.created_at <= finished.created_at
                || record.status != "active"
            {
                continue;
            }
            let baseline = pending
                .baseline
                .get(&record.id)
                .map(|(revision, _)| revision.as_str());
            if baseline == before {
                pending.baseline.insert(
                    record.id.clone(),
                    (record.revision.clone(), record.status.clone()),
                );
                // Re-evaluate against the new preceding Lim commit, not an older generated plan.
                pending.plan = None;
                tx.execute(
                    "UPDATE memory_jobs SET payload=?2 WHERE id=?1",
                    params![
                        pending.id,
                        serde_json::to_string(&pending).map_err(|e| e.to_string())?
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
    pub fn invalidate_memory_jobs(&self) -> Result<(), String> {
        self.db()?.execute("UPDATE memory_jobs SET status='obsolete',error='Cấu hình hoặc memory đã thay đổi; không áp dụng nguồn cũ' WHERE status IN ('pending','running','failed')",[]).map(|_|()).map_err(|e|e.to_string())
    }
}

#[cfg(test)]
mod delete_tests {
    use super::*;
    #[test]
    fn agent_sessions_migrate_web_only_when_missing() {
        let legacy = with_web_default(serde_json::json!({"agentMode":true}));
        let settings: InferenceSettings = serde_json::from_value(legacy).unwrap();
        assert!(settings.agent_mode && settings.web_search);
        assert!(settings.agent_workspace.is_empty());
        let explicit = with_web_default(serde_json::json!({"agentMode":true,"webSearch":false}));
        let settings: InferenceSettings = serde_json::from_value(explicit).unwrap();
        assert!(settings.agent_mode && !settings.web_search);
        assert!(!InferenceSettings::default().web_search);
    }

    #[test]
    fn deletes_idle_session_and_refuses_running_one() {
        let dir = std::env::temp_dir().join(format!("lim-del-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("t.sqlite3")).unwrap();
        let busy = store.create_session().unwrap().id;
        store
            .begin(&busy, &Uuid::new_v4().to_string(), "m", "hi")
            .unwrap();
        assert!(
            store.delete_session(&busy).is_err(),
            "running session must not be deleted"
        );
        assert_eq!(store.messages(&busy).unwrap().len(), 2);
        let idle = store.create_session().unwrap().id;
        store.delete_session(&idle).unwrap();
        assert!(store
            .snapshot()
            .unwrap()
            .sessions
            .iter()
            .all(|s| s.id != idle));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_says_its_request_is_kept_until_the_chat_is_deleted() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let session = store.create_session().unwrap().id;
        store.begin(&session, "run", "x-cloud", "chào chị Lan").unwrap();
        assert!(store.messages(&session).unwrap().iter().all(|m| !m.sent));
        store.save_sent("run", &serde_json::json!({"parts": [], "values": {}, "tools": 0})).unwrap();
        let flags: Vec<_> = store.messages(&session).unwrap().iter().map(|m| (m.role.clone(), m.sent)).collect();
        assert_eq!(flags, [("user".to_string(), false), ("assistant".to_string(), true)]);
        assert_eq!(store.sent_request("run").unwrap().unwrap()["answered"], false);
        store.sent_answered("run").unwrap();
        assert_eq!(store.sent_request("run").unwrap().unwrap()["answered"], true);
        let answer = store.messages(&session).unwrap().remove(1);
        store.finish(&session, &answer, "completed", None).unwrap();
        store.delete_session(&session).unwrap();
        assert!(store.sent_request("run").unwrap().is_none());
    }

    #[test]
    fn a_cli_turn_shows_up_and_blocks_a_second_one() {
        let dir = std::env::temp_dir().join(format!("lim-cli-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.sqlite3");
        let store = Store::open(&file).unwrap();
        store.changed_snapshot().unwrap();
        assert!(store.changed_snapshot().unwrap().is_none(), "nothing new");
        store.create_session().unwrap();
        assert!(store.changed_snapshot().unwrap().is_none(), "the app's own writes are not news");

        // What the CLI writes, through a connection of its own: a partial config with the folder.
        let cli = harness_store::open(&file).unwrap();
        cli.execute_batch("INSERT INTO sessions(id,title,created,updated,config) VALUES('c','từ CLI','2026-12-22T00:00:00Z','2099-01-01T00:00:00Z','{\"agentWorkspace\":\"D:/du-an\"}');
          INSERT INTO runs(id,session_id,model,status,started,origin) VALUES('r','c','qwen3:4b','completed','','cli');
          INSERT INTO messages(id,session_id,run_id,role,text,source,status,created,position,model,metrics,steps) VALUES('u','c','r','user','hỏi','user','completed','',0,NULL,NULL,NULL),
          ('a','c','r','assistant','đáp','model','completed','',1,'qwen3:4b','{\"totalDurationMs\":1500,\"tokensPerSecond\":null,\"mode\":\"Plan\"}','[{\"id\":\"s\",\"tool\":\"cli\",\"title\":\"Đọc a.rs\",\"args\":{},\"status\":\"done\",\"output\":\"\"}]');").unwrap();
        let session = store.changed_snapshot().unwrap().expect("the CLI's chat").sessions.remove(0);
        assert_eq!((session.id.as_str(), session.messages.len()), ("c", 2));
        let config = session.config.unwrap();
        assert_eq!((config.settings.agent_workspace.as_str(), config.settings.num_predict), ("D:/du-an", 2048));
        assert_eq!(session.messages[1].metrics.as_ref().unwrap().total_duration_ms, Some(1500));
        assert_eq!(session.messages[1].steps.as_ref().unwrap()[0]["title"], "Đọc a.rs");

        cli.execute_batch("INSERT INTO runs(id,session_id,model,status,started,origin) VALUES('live','c','m','running','','cli');").unwrap();
        assert!(store.begin("c", "x", "m", "hi").err().unwrap().contains("CLI"));
        // No CLI turn is running once its process is gone; the app closes it and carries on.
        cli.execute_batch("UPDATE runs SET status='interrupted' WHERE id='live';").unwrap();
        store.begin("c", "x", "m", "hi").unwrap();
        drop((store, cli));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_last_session_replaces_it_or_rolls_back() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let original = store.create_session().unwrap();
        store.db().unwrap().execute_batch(
            "CREATE TRIGGER fail_replacement BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        ).unwrap();

        assert!(store.delete_session(&original.id).is_err());
        assert!(store.session_exists(&original.id).unwrap());

        store.db().unwrap().execute_batch("DROP TRIGGER fail_replacement").unwrap();
        let replacement = store.delete_session(&original.id).unwrap().unwrap();
        assert_ne!(replacement.id, original.id);
        assert_eq!(store.snapshot().unwrap().sessions[0].id, replacement.id);
    }
}

#[cfg(test)]
mod session_config_tests {
    #[test]
    fn minimal_default_migrates_only_old_stock_prompt() {
        let mut settings = super::InferenceSettings::default();
        assert_eq!(settings.system_prompt, "You are a helpful assistant.");
        settings.system_prompt = super::LEGACY_SYSTEM_PROMPT.into();
        settings.normalize();
        assert_eq!(settings.system_prompt, super::DEFAULT_SYSTEM_PROMPT);
        for prompt in ["", "Reply in English."] {
            settings.system_prompt = prompt.into();
            settings.normalize();
            assert_eq!(settings.system_prompt, prompt);
        }
    }
    use super::*;
    #[test]
    fn sessions_keep_independent_run_settings() {
        let dir = std::env::temp_dir().join(format!("lim-cfg-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("t.sqlite3")).unwrap();
        let a = store.create_session().unwrap().id;
        let mut custom = InferenceSettings {
            temperature: 1.3,
            num_predict: 6000,
            system_prompt: "Bạn là trợ lý viết văn.".into(),
            ..Default::default()
        };
        store
            .set_session_config(
                &a,
                &SessionConfig {
                    context_size: 16384,
                    settings: custom.clone(),
                },
            )
            .unwrap();
        // A session created afterwards starts from defaults, not from the last applied session.
        let b = store.create_session().unwrap().id;
        let (ctx_a, set_a) = store.session_config(&a).unwrap();
        let (ctx_b, set_b) = store.session_config(&b).unwrap();
        assert_eq!(
            (
                ctx_a,
                set_a.temperature,
                set_a.num_predict,
                set_a.system_prompt.as_str()
            ),
            (16384, 1.3, 6000, "Bạn là trợ lý viết văn.")
        );
        assert_eq!(
            (ctx_b, set_b.temperature, set_b.num_predict),
            (4096, 0.7, 2048)
        );
        assert_eq!(set_b.system_prompt, DEFAULT_SYSTEM_PROMPT);
        // An invalid window is rejected and the previous value stays.
        custom.num_predict = 8000;
        assert!(store
            .set_session_config(
                &b,
                &SessionConfig {
                    context_size: 4096,
                    settings: custom
                }
            )
            .is_err());
        assert_eq!(store.session_config(&b).unwrap().0, 4096);
        // Older partial configs fill missing fields from the global settings.
        store
            .db()
            .unwrap()
            .execute(
                "UPDATE sessions SET config='{\"contextSize\":8192}' WHERE id=?1",
                [&b],
            )
            .unwrap();
        let (ctx, settings) = store.session_config(&b).unwrap();
        assert_eq!((ctx, settings.temperature), (8192, 0.7));
        // A config saved with separate thinking/answer budgets is folded into one output limit.
        store.db().unwrap().execute("UPDATE sessions SET config='{\"contextSize\":8192,\"numPredict\":1024,\"thinkPredict\":1024}' WHERE id=?1", [&b]).unwrap();
        assert_eq!(store.session_config(&b).unwrap().1.num_predict, 2048);
        assert!(store
            .snapshot()
            .unwrap()
            .sessions
            .iter()
            .all(|s| s.config.is_some()));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Usage counts and embedding vectors for recall, kept in the app DB (see harness-memory).
impl harness_memory::recall::Index for Store {
    fn usage(&self, target: &str) -> std::collections::HashMap<String, crate::memory::Usage> {
        self.memory_usage(target).unwrap_or_default()
    }
    fn vectors(&self, target: &str, model: &str) -> std::collections::HashMap<String, (String, Vec<f32>)> {
        self.memory_vectors(target, model).unwrap_or_default()
    }
    fn save_vector(&self, target: &str, id: &str, model: &str, hash: &str, vector: &[f32]) {
        let _ = self.save_memory_vector(target, id, model, hash, vector);
    }
    fn record_usage(&self, target: &str, recalled: &[String], cited: &[String]) {
        let _ = self.record_memory_usage(target, recalled, cited);
    }
}
