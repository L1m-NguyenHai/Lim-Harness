//! `people/<uuid>.sqlite3`: one person's chats. A `Chats` is only ever made from the id of the
//! person a request is signed in as, so no query here needs (or could forget) a person.
use crate::{
    accounts::{now, open_shared},
    error::{ApiError, ApiResult},
};
use harness_store::rusqlite::{self, params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub struct People {
    dir: PathBuf,
    open: Mutex<HashMap<String, Arc<Mutex<Connection>>>>,
}

#[derive(Clone)]
pub struct Chats(Arc<Mutex<Connection>>);

/// One message as the model gets it.
pub struct Past {
    pub role: String,
    pub text: String,
    /// Base64.
    pub images: Vec<String>,
    pub image_count: i64,
}

pub struct NewImage {
    pub kind: String,
    pub bytes: Vec<u8>,
}

const COLUMNS: &str = "id, role, text, model, status, error_code, error_message, sources, images, created";
const SCHEMA: &str = "BEGIN IMMEDIATE;
    CREATE TABLE IF NOT EXISTS chats(id TEXT PRIMARY KEY, title TEXT NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS messages(seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
        chat TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE, role TEXT NOT NULL, text TEXT NOT NULL, model TEXT, status TEXT NOT NULL,
        error_code TEXT, error_message TEXT, sources TEXT, images INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS messages_chat ON messages(chat, seq);
    CREATE TABLE IF NOT EXISTS images(message TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE, n INTEGER NOT NULL,
        type TEXT NOT NULL, data BLOB NOT NULL, PRIMARY KEY(message, n));
    COMMIT;";

impl People {
    pub fn open(data: &Path) -> Result<Self, String> {
        let dir = data.join("people");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self { dir, open: Mutex::default() })
    }

    /// The chats of a person. Databases stay open: opening one takes longer than most queries.
    pub fn chats(&self, person: &str) -> ApiResult<Chats> {
        if uuid::Uuid::try_parse(person).is_err() {
            return Err(ApiError::internal());
        }
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(connection) = open.get(person) {
            return Ok(Chats(connection.clone()));
        }
        let connection = open_shared(&self.dir.join(format!("{person}.sqlite3"))).and_then(|c| c.execute_batch(SCHEMA).map(|()| c).map_err(|e| e.to_string())).map_err(|error| {
            eprintln!("person database: {error}");
            ApiError::internal()
        })?;
        let connection = Arc::new(Mutex::new(connection));
        open.insert(person.to_string(), connection.clone());
        Ok(Chats(connection))
    }

    /// Answers that were running when the server last stopped will not go on.
    pub fn fail_unfinished(&self) -> Result<(), String> {
        for entry in std::fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if path.extension().is_none_or(|e| e != "sqlite3") || uuid::Uuid::try_parse(id).is_err() {
                continue;
            }
            let chats = self.chats(id).map_err(|e| e.message)?;
            chats.lock().execute(
                "UPDATE messages SET status = 'failed', error_code = 'internal', error_message = ?1 WHERE status = 'running'",
                [RESTARTED],
            ).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

pub const RESTARTED: &str = "The server restarted before this answer was finished.";

fn message(row: &Row) -> rusqlite::Result<Value> {
    let status: String = row.get(4)?;
    // The text of an unfinished answer comes from its events, from the first one on.
    let text: String = if status == "running" { String::new() } else { row.get(2)? };
    let mut out = json!({"id": row.get::<_, String>(0)?, "role": row.get::<_, String>(1)?, "text": text, "status": status, "created": row.get::<_, i64>(9)?});
    if let Some(model) = row.get::<_, Option<String>>(3)? {
        out["model"] = model.into();
    }
    if let Some(code) = row.get::<_, Option<String>>(5)? {
        out["error"] = json!({"code": code, "message": row.get::<_, Option<String>>(6)?.unwrap_or_default()});
    }
    if let Some(sources) = row.get::<_, Option<String>>(7)?.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        out["sources"] = sources;
    }
    match row.get::<_, i64>(8)? {
        0 => {}
        images => out["images"] = images.into(),
    }
    Ok(out)
}

/// The first line of a question, cut at a word, as a chat's title.
fn title(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 60 {
        return line;
    }
    let cut: String = line.chars().take(60).collect();
    format!("{}…", cut.rsplit_once(' ').filter(|(head, _)| head.chars().count() > 20).map_or(cut.as_str(), |(head, _)| head))
}

impl Chats {
    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// (id, title, updated), newest first.
    pub fn list(&self) -> ApiResult<Vec<(String, String, i64)>> {
        let db = self.lock();
        let mut query = db.prepare("SELECT id, title, updated FROM chats ORDER BY updated DESC, created DESC")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn create(&self) -> ApiResult<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.lock().execute("INSERT INTO chats VALUES (?1, '', ?2, ?2)", params![id, now()])?;
        Ok(id)
    }

    /// (title, messages)
    pub fn read(&self, chat: &str) -> ApiResult<(String, Vec<Value>)> {
        let db = self.lock();
        let title = db.query_row("SELECT title FROM chats WHERE id = ?1", [chat], |r| r.get(0)).optional()?.ok_or_else(ApiError::not_found)?;
        let messages = db.prepare(&format!("SELECT {COLUMNS} FROM messages WHERE chat = ?1 ORDER BY seq"))?.query_map([chat], message)?.collect::<Result<_, _>>()?;
        Ok((title, messages))
    }

    pub fn exists(&self, chat: &str) -> ApiResult<bool> {
        Ok(self.lock().query_row("SELECT EXISTS(SELECT 1 FROM chats WHERE id = ?1)", [chat], |r| r.get(0))?)
    }

    pub fn rename(&self, chat: &str, title: &str) -> ApiResult<bool> {
        Ok(self.lock().execute("UPDATE chats SET title = ?2 WHERE id = ?1", [chat, title])? == 1)
    }

    pub fn delete(&self, chat: &str) -> ApiResult<bool> {
        Ok(self.lock().execute("DELETE FROM chats WHERE id = ?1", [chat])? == 1)
    }

    pub fn delete_all(&self) -> ApiResult<()> {
        self.lock().execute_batch("DELETE FROM chats; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Adds the question and an empty running answer; returns the answer's id.
    pub fn ask(&self, chat: &str, text: &str, model: &str, images: &[NewImage]) -> ApiResult<String> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let (now, question, answer) = (now(), uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        let named = title(if text.trim().is_empty() { "Image" } else { text });
        if tx.execute("UPDATE chats SET updated = ?2, title = CASE title WHEN '' THEN ?3 ELSE title END WHERE id = ?1", params![chat, now, named])? == 0 {
            return Err(ApiError::not_found());
        }
        tx.execute("INSERT INTO messages(id, chat, role, text, status, images, created) VALUES (?1, ?2, 'user', ?3, 'done', ?4, ?5)", params![question, chat, text, images.len() as i64, now])?;
        for (n, image) in images.iter().enumerate() {
            tx.execute("INSERT INTO images VALUES (?1, ?2, ?3, ?4)", params![question, n as i64, image.kind, image.bytes])?;
        }
        tx.execute("INSERT INTO messages(id, chat, role, text, model, status, created) VALUES (?1, ?2, 'assistant', '', ?3, 'running', ?4)", params![answer, chat, model, now])?;
        tx.commit()?;
        Ok(answer)
    }

    /// Keeps what an answer has so far, for a server that stops in the middle.
    pub fn save_partial(&self, answer: &str, text: &str) -> ApiResult<()> {
        self.lock().execute("UPDATE messages SET text = ?2 WHERE id = ?1 AND status = 'running'", [answer, text])?;
        Ok(())
    }

    /// Ends an answer and returns it; None when its chat was deleted meanwhile.
    pub fn finish(&self, answer: &str, text: &str, status: &str, error: Option<&ApiError>, sources: &[Value]) -> ApiResult<Option<Value>> {
        let db = self.lock();
        let sources = (!sources.is_empty()).then(|| json!(sources).to_string());
        db.execute(
            "UPDATE messages SET text = ?2, status = ?3, error_code = ?4, error_message = ?5, sources = ?6 WHERE id = ?1",
            params![answer, text, status, error.map(|e| e.code), error.map(|e| e.message.as_str()), sources],
        )?;
        db.execute("UPDATE chats SET updated = ?2 WHERE id = (SELECT chat FROM messages WHERE id = ?1)", params![answer, now()])?;
        Ok(db.query_row(&format!("SELECT {COLUMNS} FROM messages WHERE id = ?1"), [answer], message).optional()?)
    }

    /// The newest messages before `answer`, newest first. `images`: how many pictures to load,
    /// newest first; a message's pictures are loaded together or not at all.
    pub fn history(&self, answer: &str, limit: i64, mut images: i64) -> ApiResult<Vec<Past>> {
        use base64::Engine;
        let db = self.lock();
        let mut query = db.prepare(
            "SELECT id, role, text, images FROM messages WHERE chat = (SELECT chat FROM messages WHERE id = ?1)
             AND seq < (SELECT seq FROM messages WHERE id = ?1) AND (text != '' OR images > 0) ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows: Vec<(String, String, String, i64)> = query.query_map(params![answer, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, role, text, count) in rows {
            let mut loaded = Vec::new();
            if count > 0 && count <= images {
                images -= count;
                loaded = db.prepare("SELECT data FROM images WHERE message = ?1 ORDER BY n")?
                    .query_map([&id], |r| r.get::<_, Vec<u8>>(0))?
                    .map(|bytes| bytes.map(|b| base64::engine::general_purpose::STANDARD.encode(b)))
                    .collect::<Result<_, _>>()?;
            }
            out.push(Past { role, text, images: loaded, image_count: count });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(title("Giá vàng\nhôm nay"), "Giá vàng hôm nay");
        let long = title(&"một hai ba ".repeat(20));
        assert!(long.chars().count() <= 61 && long.ends_with('…') && !long.contains("  "), "{long}");
        assert_eq!(title(&"a".repeat(90)).chars().count(), 61);
    }
}
