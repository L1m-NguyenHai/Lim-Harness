use crate::tasks::Task;
use fs2::FileExt;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    env,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub struct Store {
    db: Connection,
    workspace: String,
    _interactive: Option<File>,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self, String> {
        Self::at(root, &data_dir()?, false)
    }

    pub fn open_interactive(root: &Path) -> Result<Self, String> {
        Self::at(root, &data_dir()?, true)
    }

    pub(crate) fn at(root: &Path, directory: &Path, interactive: bool) -> Result<Self, String> {
        fs::create_dir_all(directory)
            .map_err(|error| format!("Không tạo được thư mục dữ liệu CLI: {error}"))?;
        let lock = if interactive {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(directory.join("interactive.lock"))
                .map_err(|error| format!("Không mở được khóa phiên CLI: {error}"))?;
            lock.try_lock_exclusive().map_err(|error| {
                format!("Không lấy được khóa phiên CLI. Kiểm tra cửa sổ CLI khác đang mở. {error}")
            })?;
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
        if interactive {
            db.execute(
                "UPDATE turns SET status = 'interrupted' WHERE status = 'running'",
                [],
            )
            .map_err(db_error)?;
        }

        let workspace = root
            .to_str()
            .ok_or("Tên workspace không mã hóa được thành Unicode.")?
            .to_owned();
        db.execute(
            "INSERT OR IGNORE INTO workspaces(root) VALUES (?1)",
            [&workspace],
        )
        .map_err(db_error)?;
        Ok(Self {
            db,
            workspace,
            _interactive: lock,
        })
    }

    pub fn session(&self) -> Result<(String, String), String> {
        let result = self
            .db
            .query_row(
                "SELECT s.id, s.title FROM workspaces w JOIN sessions s ON s.id = w.active_session
             WHERE w.root = ?1 AND s.root = w.root",
                [&self.workspace],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        match result {
            Some(session) => Ok(session),
            None => self.create_session(),
        }
    }

    pub fn switch_session(&self, id: &str) -> Result<(String, String), String> {
        let transaction = self.db.unchecked_transaction().map_err(db_error)?;
        let title = transaction
            .query_row(
                "SELECT title FROM sessions WHERE id = ?1 AND root = ?2",
                params![id, self.workspace],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?
            .ok_or("Phiên này không có trong workspace.")?;
        transaction
            .execute(
                "UPDATE workspaces SET active_session = ?1 WHERE root = ?2",
                params![id, self.workspace],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "UPDATE sessions SET touched = unixepoch() WHERE id = ?1",
                [id],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        Ok((id.to_owned(), title))
    }

    pub fn create_session(&self) -> Result<(String, String), String> {
        let id = Uuid::new_v4().to_string();
        let title = "Phiên mới".to_owned();
        let transaction = self.db.unchecked_transaction().map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO sessions(id, root, title, touched) VALUES (?1, ?2, ?3, unixepoch())",
                params![id, self.workspace, title],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "UPDATE workspaces SET active_session = ?1 WHERE root = ?2",
                params![id, self.workspace],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        Ok((id, title))
    }

    pub fn list_sessions(&self) -> Result<Vec<(String, String)>, String> {
        let mut query = self
            .db
            .prepare(
                "SELECT id, title FROM sessions WHERE root = ?1 ORDER BY touched DESC, rowid DESC",
            )
            .map_err(db_error)?;
        let rows = query
            .query_map([&self.workspace], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    pub fn history(&self, session: &str) -> Result<Vec<(String, String)>, String> {
        let mut query = self.db.prepare(
            "SELECT t.prompt, t.output, t.status FROM turns t JOIN sessions s ON t.session = s.id
             WHERE t.session = ?1 AND s.root = ?2 ORDER BY t.row_id DESC LIMIT 240",
        ).map_err(db_error)?;
        let rows = query
            .query_map(params![session, self.workspace], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(db_error)?;
        let mut history = Vec::new();
        let mut bytes = 0;
        for row in rows {
            let (prompt, output, status) = row.map_err(db_error)?;
            bytes += prompt.len() + output.len();
            if !history.is_empty() && bytes > 2 * 1024 * 1024 {
                break;
            }
            let output = match status.as_str() {
                "interrupted" if output.is_empty() => "⟪Lượt bị gián đoạn⟫".to_owned(),
                "interrupted" => format!("{output}\n⟪Lượt bị gián đoạn⟫"),
                _ => output,
            };
            if !output.is_empty() {
                history.push(("assistant".to_owned(), output));
            }
            history.push(("user".to_owned(), prompt));
        }
        history.reverse();
        Ok(history)
    }

    pub fn begin(&self, session: &str, prompt: &str) -> Result<String, String> {
        let id = Uuid::new_v4().to_string();
        let title = prompt
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(65)
            .collect::<String>();
        let transaction = self.db.unchecked_transaction().map_err(db_error)?;
        let changed = transaction
            .execute(
                "INSERT INTO turns(id, session, prompt, status)
             SELECT ?1, id, ?3, 'running' FROM sessions WHERE id = ?2 AND root = ?4",
                params![id, session, prompt, self.workspace],
            )
            .map_err(db_error)?;
        if changed == 0 {
            return Err("Không tìm được phiên trong workspace.".into());
        }
        transaction.execute(
            "UPDATE sessions SET touched = unixepoch(),
             title = CASE WHEN title = 'Phiên mới' AND ?2 <> '' THEN ?2 ELSE title END WHERE id = ?1",
            params![session, title],
        ).map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        Ok(id)
    }

    pub fn checkpoint(&self, id: &str, output: &str) -> Result<(), String> {
        self.update(id, output, "running")
    }

    pub fn finish(&self, id: &str, output: &str, status: &str) -> Result<(), String> {
        if !matches!(
            status,
            "done" | "completed" | "cancelled" | "canceled" | "error" | "failed" | "interrupted"
        ) {
            return Err("Trạng thái kết thúc lượt không hợp lệ.".into());
        }
        self.update(id, output, status)
    }

    fn update(&self, id: &str, output: &str, status: &str) -> Result<(), String> {
        let changed = self
            .db
            .execute(
                "UPDATE turns SET output = ?2, status = ?3 WHERE id = ?1 AND status = 'running'
             AND EXISTS (SELECT 1 FROM sessions WHERE id = turns.session AND root = ?4)",
                params![id, output, status, self.workspace],
            )
            .map_err(db_error)?;
        if changed == 0 {
            return Err("Lượt này đã kết thúc hoặc không thuộc workspace.".into());
        }
        Ok(())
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

pub(crate) fn data_dir() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("OPEN_HARNESS_DATA_DIR").filter(|path| !path.is_empty()) {
        let path = PathBuf::from(path);
        return if path.is_absolute() {
            Ok(path)
        } else {
            Err("OPEN_HARNESS_DATA_DIR phải là đường dẫn tuyệt đối.".into())
        };
    }
    let base = env::var_os("LOCALAPPDATA").ok_or("Không tìm được thư mục LOCALAPPDATA.")?;
    Ok(PathBuf::from(base).join("OpenHarness").join("cli"))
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
        let turn = store.begin(&session, "Câu hỏi thử").unwrap();
        assert!(store.begin(&session, "Lượt thứ hai song song").is_err());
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

        let next = resumed.begin(&session, "Tiếp tục").unwrap();
        resumed
            .finish(&next, "Giữ lại câu trả lời", "cancelled")
            .unwrap();
        assert_eq!(
            resumed.history(&session).unwrap().last().unwrap().1,
            "Giữ lại câu trả lời"
        );
        drop(resumed);
        for file in [
            "harness.sqlite3",
            "harness.sqlite3-wal",
            "harness.sqlite3-shm",
            "interactive.lock",
        ] {
            let _ = fs::remove_file(data.join(file));
        }
        let _ = fs::remove_dir(data);
        let _ = fs::remove_dir(directory);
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
