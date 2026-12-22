use crate::tasks::Task;
use fs2::FileExt;
use harness_store::chats;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::{
    cell::{Cell, OnceCell, RefCell},
    env,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

/// The CLI's own database (models, tasks and settings per folder) and the chats it shares
/// with the desktop app, which live in the app's database.
pub struct Store {
    db: Connection,
    workspace: String,
    _interactive: Option<File>,
    chats_file: PathBuf,
    chats: OnceCell<Connection>,
    /// A session made by `/new`, saved with its first turn so empty ones never fill the list.
    fresh: RefCell<Option<String>>,
    /// `PRAGMA data_version` of the chats at the last look.
    seen: Cell<i64>,
}

const NEW_TITLE: &str = "Phiên mới";

/// One message of a session, as the terminal shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub role: String,
    pub text: String,
    /// The answer's model, empty when not known (chats from before models were saved).
    pub model: String,
    /// "Plan" or "Build" for turns made here; empty for the app's.
    pub mode: String,
    pub seconds: Option<f64>,
    pub tokens_per_sec: Option<f64>,
    pub steps: Vec<String>,
}

/// How a turn went, saved with its answer so the app shows it too.
#[derive(Default)]
pub struct Details<'a> {
    pub error: Option<&'a str>,
    pub build: bool,
    pub seconds: f64,
    pub tokens_per_sec: f64,
    pub steps: &'a [String],
}

pub struct SessionRow {
    pub id: String,
    pub title: String,
    /// RFC 3339.
    pub updated: String,
    /// Belongs to this folder; otherwise it is an app chat without a folder.
    pub here: bool,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self, String> {
        Self::with(root, &data_dir()?, false, chats_file()?)
    }

    pub fn open_interactive(root: &Path) -> Result<Self, String> {
        Self::with(root, &data_dir()?, true, chats_file()?)
    }

    #[cfg(test)]
    pub(crate) fn at(root: &Path, directory: &Path, interactive: bool) -> Result<Self, String> {
        Self::with(root, directory, interactive, directory.join(CHATS))
    }

    fn with(root: &Path, directory: &Path, interactive: bool, chats_file: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(directory)
            .map_err(|error| format!("Không tạo được thư mục dữ liệu CLI: {error}"))?;
        let lock = if interactive {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(chats::cli_lock(directory))
                .map_err(|error| format!("Không mở được khóa phiên CLI: {error}"))?;
            // The app tests this lock for an instant, so one refusal is not yet another CLI.
            let mut tries = 0;
            while let Err(error) = lock.try_lock_exclusive() {
                tries += 1;
                if tries > 5 {
                    return Err(format!("Không lấy được khóa phiên CLI. Kiểm tra cửa sổ CLI khác đang mở. {error}"));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Some(lock)
        } else {
            None
        };

        // Encrypted with SQLCipher; a plain database from before is converted here.
        let db = harness_store::open(&directory.join("harness.sqlite3"))?;
        db.busy_timeout(Duration::from_secs(2)).map_err(db_error)?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON; PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS workspaces (
               root TEXT PRIMARY KEY, model TEXT, active_session TEXT
             );
             CREATE TABLE IF NOT EXISTS sessions (
               id TEXT PRIMARY KEY, root TEXT NOT NULL REFERENCES workspaces(root),
               title TEXT NOT NULL, touched INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS workspace_sessions ON sessions(root, touched);
             CREATE TABLE IF NOT EXISTS turns (
               row_id INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
               session TEXT NOT NULL REFERENCES sessions(id), prompt TEXT NOT NULL,
               output TEXT NOT NULL DEFAULT '', status TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS session_turns ON turns(session, row_id);
             CREATE UNIQUE INDEX IF NOT EXISTS one_running_turn ON turns(session) WHERE status = 'running';
             CREATE TABLE IF NOT EXISTS tasks (
               root TEXT NOT NULL REFERENCES workspaces(root), name TEXT NOT NULL,
               task_json TEXT NOT NULL, PRIMARY KEY(root, name)
             );
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS memory_usage (
               target TEXT NOT NULL, id TEXT NOT NULL, recalled INTEGER NOT NULL DEFAULT 0,
               cited INTEGER NOT NULL DEFAULT 0, last_used TEXT, PRIMARY KEY(target, id)
             );
             CREATE TABLE IF NOT EXISTS memory_vectors (
               target TEXT NOT NULL, id TEXT NOT NULL, model TEXT NOT NULL, hash TEXT NOT NULL,
               vector TEXT NOT NULL, PRIMARY KEY(target, id, model)
             );
             CREATE TABLE IF NOT EXISTS memory_proposals (
               id TEXT PRIMARY KEY, at INTEGER NOT NULL, source TEXT NOT NULL,
               title TEXT NOT NULL, category TEXT NOT NULL, content TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS privacy_log (
               id INTEGER PRIMARY KEY, at INTEGER NOT NULL, model TEXT NOT NULL,
               counts TEXT NOT NULL, ner INTEGER NOT NULL
             );",
        )
        .map_err(db_error)?;
        let workspace = root
            .to_str()
            .ok_or("Tên workspace không mã hóa được thành Unicode.")?
            .to_owned();
        db.execute(
            "INSERT OR IGNORE INTO workspaces(root) VALUES (?1)",
            [&workspace],
        )
        .map_err(db_error)?;
        let store = Self {
            db,
            workspace,
            _interactive: lock,
            chats_file,
            chats: OnceCell::new(),
            fresh: RefCell::new(None),
            seen: Cell::new(0),
        };
        if interactive {
            let chats = store.chats()?;
            // Under the lock: turns of a CLI that was killed.
            chats::interrupt(chats, true, &now())?;
            store.move_old_chats()?;
            store.changed()?;
        }
        Ok(store)
    }

    /// The shared chats, opened on first use: most commands never need them.
    fn chats(&self) -> Result<&Connection, String> {
        if let Some(db) = self.chats.get() {
            return Ok(db);
        }
        if let Some(parent) = self.chats_file.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("Không tạo được thư mục phiên chung: {error}"))?;
        }
        let db = harness_store::open(&self.chats_file)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(db_error)?;
        chats::prepare(&db)?;
        Ok(self.chats.get_or_init(|| db))
    }

    fn write(&self) -> Result<Transaction<'_>, String> {
        Transaction::new_unchecked(self.chats()?, TransactionBehavior::Immediate).map_err(db_error)
    }

    /// Chats from before the CLI shared the app's: moved once, and removed here only after
    /// every turn is found in the shared database.
    fn move_old_chats(&self) -> Result<(), String> {
        type Old = (String, String, i64, String);
        let sessions: Vec<Old> = self
            .db
            .prepare("SELECT id, title, touched, root FROM sessions")
            .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
            .map_err(db_error)?;
        if sessions.is_empty() {
            return Ok(());
        }
        let tx = self.write()?;
        let mut moved = Vec::new();
        for (id, title, touched, root) in &sessions {
            let turns: Vec<(String, String, String, String)> = self
                .db
                .prepare("SELECT id, prompt, output, status FROM turns WHERE session = ?1 ORDER BY row_id")
                .and_then(|mut q| q.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
                .map_err(db_error)?;
            if turns.is_empty() {
                continue;
            }
            let at = chrono::DateTime::from_timestamp(*touched, 0).unwrap_or_default().to_rfc3339();
            tx.execute(
                "INSERT OR IGNORE INTO sessions(id, title, created, updated, config) VALUES (?1, ?2, ?3, ?3, ?4)",
                params![id, title, at, folder_config(root)],
            )
            .map_err(db_error)?;
            for (index, (turn, prompt, output, status)) in turns.iter().enumerate() {
                let status = if status == "running" { "interrupted" } else { shared_status(status) };
                let added = tx
                    .execute(
                        "INSERT OR IGNORE INTO runs(id, session_id, model, status, started, ended, origin) VALUES (?1, ?2, '', ?3, ?4, ?4, ?5)",
                        params![turn, id, status, at, chats::CLI],
                    )
                    .map_err(db_error)?;
                if added == 1 {
                    for (offset, role, text, source, status) in [(0, "user", prompt, "user", "completed"), (1, "assistant", output, "model", status)] {
                        tx.execute(
                            "INSERT INTO messages(id, session_id, run_id, role, text, source, status, created, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                            params![Uuid::new_v4().to_string(), id, turn, role, text, source, status, at, index as i64 * 2 + offset],
                        )
                        .map_err(db_error)?;
                    }
                }
                moved.push(turn.clone());
            }
        }
        tx.commit().map_err(db_error)?;
        for turn in &moved {
            let messages: i64 = self
                .chats()?
                .query_row("SELECT COUNT(*) FROM messages WHERE run_id = ?1", [turn], |r| r.get(0))
                .map_err(db_error)?;
            if messages != 2 {
                return Err("Chưa chuyển đủ phiên cũ của CLI sang kho chung; bản cũ vẫn còn nguyên.".into());
            }
        }
        // One place for a chat: deleting it in the app must leave no copy behind.
        self.db
            .execute_batch("BEGIN IMMEDIATE; DELETE FROM turns; DELETE FROM sessions; COMMIT; PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(db_error)
    }

    /// Whether another program (the app) wrote to the chats since the last call.
    pub fn changed(&self) -> Result<bool, String> {
        let version = self.chats()?.query_row("PRAGMA data_version", [], |r| r.get(0)).map_err(db_error)?;
        Ok(self.seen.replace(version) != version)
    }

    /// The title of a session of this folder, or of an app chat without a folder.
    fn title(&self, id: &str) -> Result<Option<String>, String> {
        let row: Option<(String, String)> = self
            .chats()?
            .query_row(&format!("SELECT title, {FOLDER} FROM sessions WHERE id = ?1"), [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_error)?;
        Ok(row.filter(|(_, folder)| folder.trim().is_empty() || self.is_here(folder)).map(|(title, _)| title))
    }

    fn is_here(&self, folder: &str) -> bool {
        folder_key(folder) == folder_key(&self.workspace)
    }

    fn set_active(&self, id: Option<&str>) -> Result<(), String> {
        self.db
            .execute("UPDATE workspaces SET active_session = ?1 WHERE root = ?2", params![id, self.workspace])
            .map(|_| ())
            .map_err(db_error)
    }

    pub fn session(&self) -> Result<(String, String), String> {
        let active: Option<String> = self
            .db
            .query_row("SELECT active_session FROM workspaces WHERE root = ?1", [&self.workspace], |row| row.get(0))
            .map_err(db_error)?;
        if let Some(id) = active {
            if let Some(title) = self.title(&id)? {
                return Ok((id, title));
            }
        }
        self.create_session()
    }

    pub fn switch_session(&self, id: &str) -> Result<(String, String), String> {
        let title = self.title(id)?.ok_or("Phiên này không có trong workspace.")?;
        self.set_active(Some(id))?;
        self.fresh.replace(None);
        Ok((id.to_owned(), title))
    }

    pub fn create_session(&self) -> Result<(String, String), String> {
        let id = Uuid::new_v4().to_string();
        self.set_active(None)?;
        self.fresh.replace(Some(id.clone()));
        Ok((id, NEW_TITLE.to_owned()))
    }

    /// This folder's sessions, then the app's chats without a folder; newest first in each.
    pub fn list_sessions(&self) -> Result<Vec<SessionRow>, String> {
        let mut query = self
            .chats()?
            .prepare(&format!(
                "SELECT id, title, updated, {FOLDER} FROM sessions s
                 WHERE EXISTS (SELECT 1 FROM messages WHERE session_id = s.id) ORDER BY updated DESC, rowid DESC"
            ))
            .map_err(db_error)?;
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, String>(3)?)))
            .map_err(db_error)?;
        let mut found = Vec::new();
        for row in rows {
            let (id, title, updated, folder) = row.map_err(db_error)?;
            let here = self.is_here(&folder);
            if here || folder.trim().is_empty() {
                found.push(SessionRow { id, title, updated, here });
            }
        }
        found.sort_by_key(|row| !row.here);
        Ok(found)
    }

    /// (role, text) of each message.
    #[cfg(test)]
    pub fn history(&self, session: &str) -> Result<Vec<(String, String)>, String> {
        Ok(self.entries(session)?.into_iter().map(|entry| (entry.role, entry.text)).collect())
    }

    /// The latest messages of a session, wherever they were written.
    pub fn entries(&self, session: &str) -> Result<Vec<Entry>, String> {
        if self.title(session)?.is_none() {
            return Ok(Vec::new());
        }
        let mut query = self
            .chats()?
            .prepare(
                "SELECT m.role, m.text, COALESCE(m.status, ''), COALESCE(m.model, ''), COALESCE(m.metrics, ''), COALESCE(m.steps, ''),
                        (SELECT COUNT(*) FROM message_images i WHERE i.message_id = m.id), COALESCE(r.origin, '')
                 FROM messages m LEFT JOIN runs r ON r.id = m.run_id
                 WHERE m.session_id = ?1 AND m.source <> 'ui_preview' ORDER BY m.position DESC, m.rowid DESC LIMIT 480",
            )
            .map_err(db_error)?;
        let rows = query
            .query_map([session], |row| {
                let metrics: serde_json::Value = serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
                let steps: serde_json::Value = serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default();
                let entry = Entry {
                    role: row.get(0)?,
                    text: row.get(1)?,
                    model: row.get(3)?,
                    mode: metrics["mode"].as_str().unwrap_or_default().into(),
                    seconds: metrics["totalDurationMs"].as_f64().map(|ms| ms / 1000.0),
                    tokens_per_sec: metrics["tokensPerSecond"].as_f64(),
                    steps: steps.as_array().into_iter().flatten().filter_map(|step| step["title"].as_str().map(str::to_owned)).collect(),
                };
                Ok((entry, row.get::<_, String>(2)?, row.get::<_, i64>(6)?, row.get::<_, String>(7)?))
            })
            .map_err(db_error)?;
        let mut entries = Vec::new();
        let mut bytes = 0;
        for row in rows {
            let (mut entry, status, images, origin) = row.map_err(db_error)?;
            bytes += entry.text.len();
            if !entries.is_empty() && bytes > 2 * 1024 * 1024 {
                break;
            }
            let mark = match status.as_str() {
                "interrupted" => "⟪Lượt bị gián đoạn⟫".to_owned(),
                "running" if origin != chats::CLI => "⟪App đang trả lời…⟫".to_owned(),
                _ if images > 0 => format!("⟪{images} ảnh, xem trong app⟫"),
                _ => String::new(),
            };
            if !mark.is_empty() {
                entry.text = if entry.text.is_empty() { mark } else { format!("{}\n{mark}", entry.text) };
            }
            if !entry.text.is_empty() {
                entries.push(entry);
            }
        }
        entries.reverse();
        Ok(entries)
    }

    /// Saves the question and an empty answer; returns the answer's id for `checkpoint`/`finish`.
    pub fn begin(&self, session: &str, model: &str, prompt: &str) -> Result<String, String> {
        let fresh = self.fresh.borrow().as_deref() == Some(session);
        if !fresh && self.title(session)?.is_none() {
            return Err("Phiên này không còn trong workspace (có thể đã xoá trong app). Gõ /new để mở phiên mới.".into());
        }
        let (run, id, at) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string(), now());
        let tx = self.write()?;
        if fresh {
            tx.execute(
                "INSERT INTO sessions(id, title, created, updated, config) VALUES (?1, ?2, ?3, ?3, ?4)",
                params![session, NEW_TITLE, at, folder_config(&self.workspace)],
            )
            .map_err(db_error)?;
        }
        tx.execute(
            "INSERT INTO runs(id, session_id, model, status, started, origin) VALUES (?1, ?2, ?3, 'running', ?4, ?5)",
            params![run, session, model, at, chats::CLI],
        )
        .map_err(|error| match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => "Phiên này đang có một lượt chạy trong app. Chờ lượt đó xong, hoặc gõ /new.".into(),
            _ => db_error(error),
        })?;
        let position: i64 = tx
            .query_row("SELECT COALESCE(MAX(position) + 1, 0) FROM messages WHERE session_id = ?1", [session], |r| r.get(0))
            .map_err(db_error)?;
        for (offset, id, role, text, source, status, model) in [
            (0, Uuid::new_v4().to_string(), "user", prompt, "user", "completed", None),
            (1, id.clone(), "assistant", "", "model", "running", Some(model)),
        ] {
            tx.execute(
                "INSERT INTO messages(id, session_id, run_id, role, text, source, status, created, position, model) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![id, session, run, role, text, source, status, at, position + offset, model],
            )
            .map_err(db_error)?;
        }
        tx.execute(
            "UPDATE sessions SET updated = ?2, title = CASE WHEN title = ?3 AND ?4 <> '' THEN ?4 ELSE title END WHERE id = ?1",
            params![session, at, NEW_TITLE, title_of(prompt)],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        if fresh {
            self.fresh.replace(None);
            self.set_active(Some(session))?;
        }
        Ok(id)
    }

    pub fn checkpoint(&self, id: &str, output: &str) -> Result<(), String> {
        self.own_turn(id)?;
        self.chats()?
            .execute("UPDATE messages SET text = ?2 WHERE id = ?1 AND status = 'running'", params![id, output])
            .map(|_| ())
            .map_err(db_error)
    }

    /// Keeps the request the turn is about to send to an online model, for the app to show.
    pub fn save_sent(&self, id: &str, sent: &serde_json::Value) -> Result<(), String> {
        let (run, _) = self.own_turn(id)?;
        chats::save_sent(self.chats()?, &run, &sent.to_string())
    }

    pub fn finish(&self, id: &str, output: &str, status: &str, details: &Details<'_>) -> Result<(), String> {
        if !matches!(
            status,
            "done" | "completed" | "cancelled" | "canceled" | "error" | "failed" | "interrupted"
        ) {
            return Err("Trạng thái kết thúc lượt không hợp lệ.".into());
        }
        let (run, session) = self.own_turn(id)?;
        let status = shared_status(status);
        let speed = Some(details.tokens_per_sec).filter(|speed| speed.is_finite() && *speed > 0.0);
        // The shapes the app stores for its own answers (ChatMetrics, agent steps).
        let metrics = serde_json::json!({
            "totalDurationMs": (details.seconds.max(0.0) * 1000.0) as u64,
            "tokensPerSecond": speed,
            "mode": if details.build { "Build" } else { "Plan" },
        });
        let steps = (!details.steps.is_empty()).then(|| {
            let steps: Vec<_> = details.steps.iter().map(|title| serde_json::json!({
                "id": Uuid::new_v4().to_string(), "tool": "cli", "title": title, "args": {}, "status": "done", "output": "",
            })).collect();
            serde_json::Value::from(steps).to_string()
        });
        let at = now();
        let tx = self.write()?;
        if !output.is_empty() {
            chats::sent_answered(&tx, &run)?;
        }
        tx.execute(
            "UPDATE messages SET text = ?2, status = ?3, metrics = ?4, steps = ?5 WHERE id = ?1",
            params![id, output, status, metrics.to_string(), steps],
        )
        .map_err(db_error)?;
        tx.execute("UPDATE runs SET status = ?2, ended = ?3, error = ?4 WHERE id = ?1", params![run, status, at, details.error])
            .map_err(db_error)?;
        tx.execute("UPDATE sessions SET updated = ?2 WHERE id = ?1", params![session, at]).map_err(db_error)?;
        tx.commit().map_err(db_error)
    }

    /// (run, session) of an answer the CLI is still writing in this workspace.
    fn own_turn(&self, id: &str) -> Result<(String, String), String> {
        let found: Option<(String, String)> = self
            .chats()?
            .query_row(
                "SELECT r.id, r.session_id FROM messages m JOIN runs r ON r.id = m.run_id
                 WHERE m.id = ?1 AND m.status = 'running' AND r.origin = 'cli'",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        match found {
            Some((run, session)) if self.title(&session)?.is_some() => Ok((run, session)),
            _ => Err("Lượt này đã kết thúc hoặc không thuộc workspace.".into()),
        }
    }

    pub fn model(&self) -> Result<Option<String>, String> {
        self.db
            .query_row(
                "SELECT model FROM workspaces WHERE root = ?1",
                [&self.workspace],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn set_model(&self, name: &str) -> Result<(), String> {
        self.db
            .execute(
                "UPDATE workspaces SET model = ?1 WHERE root = ?2",
                params![name, self.workspace],
            )
            .map(|_| ())
            .map_err(db_error)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, String> {
        self.db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0))
            .optional()
            .map_err(db_error)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), String> {
        match value {
            Some(value) => self.db.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [key, value],
            ),
            None => self.db.execute("DELETE FROM settings WHERE key = ?1", [key]),
        }
        .map(|_| ())
        .map_err(db_error)
    }

    /// One line per request to an online model: kinds and counts masked, never the values.
    pub fn log_privacy(&self, model: &str, report: &harness_privacy::Report) -> Result<(), String> {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let counts = serde_json::to_string(&report.counts).map_err(|e| e.to_string())?;
        self.db
            .execute(
                "INSERT INTO privacy_log (at, model, counts, ner) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![at, model, counts, report.ner],
            )
            .map_err(db_error)?;
        self.db
            .execute("DELETE FROM privacy_log WHERE id <= (SELECT MAX(id) FROM privacy_log) - 2000", [])
            .map_err(db_error)?;
        Ok(())
    }

    /// Newest first: (unix seconds, model, counts, ner).
    pub fn privacy_log(&self, limit: usize) -> Result<Vec<(i64, String, std::collections::BTreeMap<String, usize>, bool)>, String> {
        let mut query = self
            .db
            .prepare("SELECT at, model, counts, ner FROM privacy_log ORDER BY id DESC LIMIT ?1")
            .map_err(db_error)?;
        let rows = query
            .query_map([limit as i64], |row| {
                let counts: String = row.get(2)?;
                Ok((row.get(0)?, row.get(1)?, serde_json::from_str(&counts).unwrap_or_default(), row.get(3)?))
            })
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)
    }

    pub fn tasks(&self) -> Result<Vec<Task>, String> {
        let mut query = self
            .db
            .prepare("SELECT task_json FROM tasks WHERE root = ?1 ORDER BY name")
            .map_err(db_error)?;
        let rows = query
            .query_map([&self.workspace], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        rows.map(|result| {
            let text = result.map_err(db_error)?;
            serde_json::from_str(&text).map_err(|error| format!("Không đọc được tác vụ: {error}"))
        })
        .collect()
    }

    pub fn add_task(&self, task: &Task) -> Result<(), String> {
        let json = serde_json::to_string(task)
            .map_err(|error| format!("Không lưu được tác vụ: {error}"))?;
        self.db
            .execute(
                "INSERT INTO tasks(root, name, task_json) VALUES (?1, ?2, ?3)
             ON CONFLICT(root, name) DO UPDATE SET task_json = excluded.task_json",
                params![self.workspace, task.name, json],
            )
            .map(|_| ())
            .map_err(db_error)
    }
}

const CHATS: &str = "chats.sqlite3";
/// The folder a session works in, as the app keeps it in the session's settings.
const FOLDER: &str = "COALESCE(CASE WHEN json_valid(config) THEN json_extract(config, '$.agentWorkspace') END, '')";

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// A path as people write it, without the verbatim prefix `canonicalize` adds.
fn plain_path(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

fn folder_key(path: &str) -> String {
    let path = plain_path(path.trim());
    if cfg!(windows) { path.replace('/', "\\").trim_end_matches('\\').to_lowercase() } else { path.trim_end_matches('/').to_owned() }
}

/// Session settings with only the folder; the app fills in its defaults for the rest.
fn folder_config(root: &str) -> String {
    serde_json::json!({ "agentWorkspace": plain_path(root) }).to_string()
}

fn title_of(prompt: &str) -> String {
    prompt.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(48).collect()
}

/// The status names the app uses.
fn shared_status(status: &str) -> &str {
    match status {
        "done" => "completed",
        "canceled" => "cancelled",
        "error" => "failed",
        other => other,
    }
}

/// The app's database; with a data folder of its own (tests, trials) a file inside it.
fn chats_file() -> Result<PathBuf, String> {
    let set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
    if set("OPEN_HARNESS_DATA_DIR") && !set("LIM_HARNESS_DESKTOP_DB") {
        return Ok(data_dir()?.join(CHATS));
    }
    chats::desktop_db().ok_or_else(|| "Không tìm được thư mục APPDATA.".into())
}

pub(crate) fn data_dir() -> Result<PathBuf, String> {
    let dir = chats::cli_dir().ok_or("Không tìm được thư mục LOCALAPPDATA.")?;
    if dir.is_absolute() { Ok(dir) } else { Err("OPEN_HARNESS_DATA_DIR phải là đường dẫn tuyệt đối.".into()) }
}

/// A memory an outside agent suggested (MCP `memory_write`); it reaches the store only
/// when the user accepts it with `open-harness memory accept`.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub id: String,
    pub source: String,
    pub title: String,
    pub category: String,
    pub content: String,
}

impl Store {
    pub fn propose(&self, source: &str, title: &str, category: &str, content: &str) -> Result<String, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.db
            .execute(
                "INSERT INTO memory_proposals (id, at, source, title, category, content) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![id, at, source, title, category, content],
            )
            .map_err(db_error)?;
        Ok(id)
    }

    pub fn proposals(&self) -> Result<Vec<Proposal>, String> {
        let mut statement = self
            .db
            .prepare("SELECT id, source, title, category, content FROM memory_proposals ORDER BY at, id")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(Proposal { id: row.get(0)?, source: row.get(1)?, title: row.get(2)?, category: row.get(3)?, content: row.get(4)? })
            })
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)
    }

    pub fn drop_proposal(&self, id: &str) -> Result<(), String> {
        self.db.execute("DELETE FROM memory_proposals WHERE id = ?1", [id]).map(|_| ()).map_err(db_error)
    }
}

fn db_error(error: rusqlite::Error) -> String {
    format!("SQLite CLI: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_state_and_recovers_interrupted_turns_only_under_lock() {
        let directory = env::temp_dir().join(format!("open-harness-store-test-{}", Uuid::new_v4()));
        let first = directory.join("repo-one");
        let second = directory.join("repo-two");
        let data = directory.join("state");
        let store = Store::at(&first, &data, true).unwrap();
        let (session, _) = store.session().unwrap();
        store.set_model("model-a").unwrap();
        let turn = store.begin(&session, "m", "Câu hỏi thử").unwrap();
        assert!(store.begin(&session, "m", "Lượt thứ hai song song").is_err());
        store.checkpoint(&turn, "Câu trả lời đang dở").unwrap();

        let other = Store::at(&second, &data, false).unwrap();
        assert!(other.model().unwrap().is_none());
        assert!(other.switch_session(&session).is_err());
        assert!(other.history(&session).unwrap().is_empty());
        assert!(other.checkpoint(&turn, "không thể ghi").is_err());
        assert!(Store::at(&second, &data, true).is_err());
        assert_eq!(store.history(&session).unwrap()[1].1, "Câu trả lời đang dở");
        drop(store);
        drop(other);

        let resumed = Store::at(&first, &data, true).unwrap();
        assert_eq!(
            resumed.session().unwrap(),
            (session.clone(), "Câu hỏi thử".into())
        );
        assert_eq!(resumed.model().unwrap().as_deref(), Some("model-a"));
        assert!(resumed.history(&session).unwrap()[1]
            .1
            .ends_with("⟪Lượt bị gián đoạn⟫"));
        assert!(resumed.checkpoint(&turn, "").is_err());

        let next = resumed.begin(&session, "m", "Tiếp tục").unwrap();
        resumed
            .finish(&next, "Giữ lại câu trả lời", "cancelled", &Details::default())
            .unwrap();
        assert_eq!(
            resumed.history(&session).unwrap().last().unwrap().1,
            "Giữ lại câu trả lời"
        );
        drop(resumed);
        let _ = fs::remove_dir_all(directory);
    }

    fn temp() -> PathBuf {
        env::temp_dir().join(format!("open-harness-store-test-{}", Uuid::new_v4()))
    }

    #[test]
    fn chats_of_the_app_and_the_cli_are_one_list() {
        let dir = temp();
        let store = Store::at(&dir.join("Repo"), &dir, true).unwrap();
        let (empty, _) = store.session().unwrap();
        assert!(store.list_sessions().unwrap().is_empty(), "a session without a turn is not saved");
        assert!(store.entries(&empty).unwrap().is_empty());

        // What the app writes: a chat without a folder, one in this folder, one elsewhere.
        let app = store.chats().unwrap();
        for (id, folder) in [("free", ""), ("here", dir.join("repo").to_str().unwrap()), ("else", r"D:\khac")] {
            let config = serde_json::json!({"contextSize": 4096, "agentWorkspace": folder}).to_string();
            app.execute("INSERT INTO sessions(id,title,created,updated,config) VALUES(?1,?1,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',?2)", [id, &config]).unwrap();
            app.execute("INSERT INTO runs(id,session_id,model,status,started) VALUES(?1,?1,'qwen3:8b','completed','')", [id]).unwrap();
            app.execute("INSERT INTO messages(id,session_id,run_id,role,text,source,status,created,position,model,steps) VALUES(?1||'-u',?1,?1,'user','hỏi','user','completed','',0,NULL,NULL),(?1||'-a',?1,?1,'assistant','đáp','model','completed','',1,'qwen3:8b','[{\"title\":\"Đọc a.rs\"}]')", [id]).unwrap();
        }
        let rows: Vec<_> = store.list_sessions().unwrap().into_iter().map(|row| (row.id, row.here)).collect();
        if cfg!(windows) {
            assert_eq!(rows, [("here".to_string(), true), ("free".to_string(), false)]);
        }
        assert!(store.switch_session("else").is_err());

        // A question from here continues the app's chat, in the app's own format.
        store.switch_session("free").unwrap();
        let turn = store.begin("free", "opencode:x", "tiếp").unwrap();
        store
            .finish(&turn, "xong", "done", &Details { build: true, seconds: 1.5, tokens_per_sec: 20.0, steps: &["Đọc b.rs".into()], error: None })
            .unwrap();
        let entries = store.entries("free").unwrap();
        assert_eq!(entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["hỏi", "đáp", "tiếp", "xong"]);
        assert_eq!((entries[1].model.as_str(), entries[1].steps.len()), ("qwen3:8b", 1));
        assert_eq!((entries[3].model.as_str(), entries[3].mode.as_str(), entries[3].seconds), ("opencode:x", "Build", Some(1.5)));

        // While the app answers there, the CLI is told so; a chat deleted there is gone here.
        app.execute("INSERT INTO runs(id,session_id,model,status,started) VALUES('live','free','m','running','')", []).unwrap();
        assert!(store.begin("free", "m", "nữa").unwrap_err().contains("trong app"));
        app.execute_batch("DELETE FROM messages WHERE session_id='free'; DELETE FROM runs WHERE session_id='free'; DELETE FROM sessions WHERE id='free';").unwrap();
        assert!(store.begin("free", "m", "nữa").unwrap_err().contains("/new"));
        assert_ne!(store.session().unwrap().0, "free");
        drop(store);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn old_cli_chats_move_once_and_do_not_come_back() {
        let dir = temp();
        let root = dir.join("repo");
        let text = root.to_str().unwrap().to_owned();
        {
            let store = Store::at(&root, &dir, false).unwrap();
            store.db.execute("INSERT INTO sessions VALUES('old',?1,'Phiên cũ',1700000000),('empty',?1,'Phiên mới',1700000000)", [&text]).unwrap();
            store.db.execute_batch("INSERT INTO turns(id,session,prompt,output,status) VALUES('t1','old','một','trả lời một','done'),('t2','old','hai','dở','running'); UPDATE workspaces SET active_session='old';").unwrap();
        }
        let store = Store::at(&root, &dir, true).unwrap();
        assert_eq!(store.session().unwrap(), ("old".into(), "Phiên cũ".into()), "the open session stays open");
        let texts: Vec<_> = store.history("old").unwrap().into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts, ["một", "trả lời một", "hai", "dở\n⟪Lượt bị gián đoạn⟫"]);
        assert_eq!(store.list_sessions().unwrap().len(), 1);
        let left: i64 = store.db.query_row("SELECT (SELECT COUNT(*) FROM turns) + (SELECT COUNT(*) FROM sessions)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        store.chats().unwrap().execute_batch("DELETE FROM messages; DELETE FROM runs; DELETE FROM sessions;").unwrap();
        drop(store);
        assert!(Store::at(&root, &dir, true).unwrap().list_sessions().unwrap().is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}

/// Recall's usage counts and embedding vectors, kept in the CLI database
/// (memories themselves stay in the vault or the desktop database, unchanged by recall).
impl harness_memory::recall::Index for Store {
    fn usage(&self, target: &str) -> std::collections::HashMap<String, harness_memory::memory::Usage> {
        let Ok(mut query) = self.db.prepare("SELECT id, recalled, cited, last_used FROM memory_usage WHERE target = ?1") else {
            return Default::default();
        };
        query
            .query_map([target], |row| {
                Ok((row.get::<_, String>(0)?, harness_memory::memory::Usage { recalled: row.get(1)?, cited: row.get(2)?, last_used: row.get(3)? }))
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    fn vectors(&self, target: &str, model: &str) -> std::collections::HashMap<String, (String, Vec<f32>)> {
        let Ok(mut query) = self.db.prepare("SELECT id, hash, vector FROM memory_vectors WHERE target = ?1 AND model = ?2") else {
            return Default::default();
        };
        query
            .query_map([target, model], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))
            .map(|rows| {
                rows.filter_map(Result::ok)
                    .filter_map(|(id, hash, raw)| serde_json::from_str(&raw).ok().map(|vector| (id, (hash, vector))))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn save_vector(&self, target: &str, id: &str, model: &str, hash: &str, vector: &[f32]) {
        if let Ok(raw) = serde_json::to_string(vector) {
            let _ = self.db.execute(
                "INSERT INTO memory_vectors (target, id, model, hash, vector) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(target, id, model) DO UPDATE SET hash = excluded.hash, vector = excluded.vector",
                [target, id, model, hash, &raw],
            );
        }
    }

    fn record_usage(&self, target: &str, recalled: &[String], cited: &[String]) {
        let now = chrono::Utc::now().to_rfc3339();
        for id in recalled {
            let _ = self.db.execute(
                "INSERT INTO memory_usage (target, id, recalled, cited, last_used) VALUES (?1, ?2, 1, ?3, ?4)
                 ON CONFLICT(target, id) DO UPDATE SET recalled = recalled + 1, cited = cited + excluded.cited, last_used = excluded.last_used",
                params![target, id, i64::from(cited.contains(id)), now],
            );
        }
    }
}
