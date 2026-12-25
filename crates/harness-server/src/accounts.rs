//! `server.sqlite3`: people, sessions, access keys, join codes and the activity log. Tokens are
//! kept as SHA-256 only, so looking one up by its hash says nothing about the others.
use crate::error::{ApiError, ApiResult};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use harness_store::rusqlite::{self, params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use unicode_normalization::UnicodeNormalization;

const DAY: i64 = 24 * 3600 * 1000;
pub const CODE_LIFE: i64 = DAY;
/// A session ends after this long without use, and after `SESSION_LIFE` in any case.
const SESSION_IDLE: i64 = 30 * DAY;
pub const SESSION_LIFE: i64 = 90 * DAY;
const ACTIVITY_KEPT: i64 = 90 * DAY;
/// `last_used` is written at most this often.
const TOUCH: i64 = 60 * 1000;
pub const MAX_KEYS: i64 = 20;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash(token: &str) -> String {
    hash_bytes(token.as_bytes())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// 256 random bits as hex.
fn token() -> Result<String, String> {
    Ok(random::<32>()?.iter().map(|b| format!("{b:02x}")).collect())
}

/// Crockford's base 32: no I, L, O or U to misread.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 80 random bits as `XXXX-XXXX-XXXX-XXXX`.
fn join_code() -> Result<String, String> {
    let bits = random::<10>()?.iter().fold(0u128, |all, b| all << 8 | u128::from(*b));
    let letters: Vec<u8> = (0..16).rev().map(|i| LETTERS[(bits >> (5 * i)) as usize & 31]).collect();
    Ok(letters.chunks(4).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join("-"))
}

/// A code as typed: any case, with or without dashes, O for 0 and I or L for 1.
fn plain_code(typed: &str) -> String {
    typed.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    }).take(40).collect()
}

/// What a name is compared by: a phone may send decomposed accents or a capital letter.
pub fn name_key(name: &str) -> String {
    name.trim().nfkc().collect::<String>().to_lowercase()
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::encode_b64(&random::<16>()?).map_err(|e| e.to_string())?;
    Argon2::default().hash_password(password.nfc().collect::<String>().as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| e.to_string())
}

pub fn password_matches(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|stored| Argon2::default().verify_password(password.nfc().collect::<String>().as_bytes(), &stored).is_ok())
}

pub fn check_password(password: &str) -> ApiResult<()> {
    match password.chars().count() {
        10..=128 => Ok(()),
        _ => Err(ApiError::bad("The password must have 10 to 128 characters.")),
    }
}

/// A short label from a client: one line, at most 60 characters.
pub fn label(text: &str, fallback: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text: String = text.trim().chars().take(60).collect();
    if text.is_empty() { fallback.into() } else { text }
}

/// Who a request is from.
#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Raised by `disable` and `reset`: work started under an older one is ended.
    pub epoch: i64,
    pub via: Via,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    Session(String),
    Key(String),
}

/// One line of the activity log. Never content.
#[derive(Default)]
pub struct Activity<'a> {
    pub kind: &'a str,
    pub model: Option<&'a str>,
    pub prompt_tokens: Option<i64>,
    pub answer_tokens: Option<i64>,
    pub outcome: &'a str,
}

#[derive(Clone)]
pub struct Accounts {
    connection: Arc<Mutex<Connection>>,
}

/// Opens a database for use next to other processes (`serve` and a `user` command). The last
/// process closing the file holds it for a moment, and `open` cannot tell that from a wrong key.
/// SQLCipher otherwise prints a line for each page of memory Windows does not let it lock.
pub fn open_shared(path: &Path) -> Result<Connection, String> {
    let mut tries = 0;
    let connection = loop {
        match harness_store::open(path) {
            Ok(connection) => break connection,
            Err(error) if tries >= 20 => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
        tries += 1;
    };
    connection.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
    connection
        .execute_batch("PRAGMA cipher_log_level=ERROR; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")
        .map_err(|e| e.to_string())?;
    Ok(connection)
}

const PERSON_COLUMNS: &str = "p.id, p.name, p.epoch";

impl Accounts {
    pub fn open(data: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
        let path: PathBuf = data.join("server.sqlite3");
        // Starting with no accounts would leave everyone's chats behind without a word.
        if !path.exists() && std::fs::read_dir(data.join("people")).is_ok_and(|mut dir| dir.next().is_some()) {
            return Err(format!("Thiếu {} trong khi thư mục people vẫn có dữ liệu. Khôi phục file này từ bản sao lưu.", path.display()));
        }
        let connection = open_shared(&path)?;
        connection.execute_batch(
            "BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS people(id TEXT PRIMARY KEY, name TEXT NOT NULL, name_key TEXT NOT NULL UNIQUE,
                password TEXT, disabled INTEGER NOT NULL DEFAULT 0, epoch INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY, person TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
                hash TEXT NOT NULL UNIQUE, device TEXT NOT NULL, created INTEGER NOT NULL, last_used INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS keys(id TEXT PRIMARY KEY, person TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
                hash TEXT NOT NULL UNIQUE, label TEXT NOT NULL, created INTEGER NOT NULL, last_used INTEGER);
            CREATE TABLE IF NOT EXISTS join_codes(person TEXT PRIMARY KEY REFERENCES people(id) ON DELETE CASCADE,
                hash TEXT NOT NULL UNIQUE, expires INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS activity(at INTEGER NOT NULL, person TEXT NOT NULL, kind TEXT NOT NULL, model TEXT,
                prompt_tokens INTEGER, answer_tokens INTEGER, outcome TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS activity_at ON activity(at);
            COMMIT;",
        ).map_err(|e| e.to_string())?;
        Ok(Self { connection: Arc::new(Mutex::new(connection)) })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drops what has expired; called when the server starts and once a day.
    pub fn tidy(&self) -> rusqlite::Result<()> {
        let (db, now) = (self.lock(), now());
        db.execute("DELETE FROM activity WHERE at < ?1", [now - ACTIVITY_KEPT])?;
        db.execute("DELETE FROM sessions WHERE last_used < ?1 OR created < ?2", [now - SESSION_IDLE, now - SESSION_LIFE])?;
        db.execute("DELETE FROM join_codes WHERE expires < ?1", [now])?;
        Ok(())
    }

    pub fn log(&self, person: &str, entry: &Activity) {
        let result = self.lock().execute(
            "INSERT INTO activity VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now(), person, entry.kind, entry.model, entry.prompt_tokens, entry.answer_tokens, entry.outcome],
        );
        if let Err(error) = result {
            eprintln!("activity log: {error}");
        }
    }

    // ── administrator ──

    /// A new person and their join code.
    pub fn add(&self, name: &str) -> Result<String, String> {
        let shown = name.trim().nfc().collect::<String>();
        let key = name_key(&shown);
        if shown.is_empty() || shown.chars().count() > 40 || shown.starts_with('-') || shown.chars().any(char::is_control) {
            return Err("Tên cần từ 1 đến 40 ký tự và không bắt đầu bằng dấu -.".into());
        }
        let mut db = self.lock();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let id = uuid::Uuid::new_v4().to_string();
        let added = tx.execute("INSERT OR IGNORE INTO people(id, name, name_key, created) VALUES (?1, ?2, ?3, ?4)", params![id, shown, key, now()]).map_err(|e| e.to_string())?;
        if added == 0 {
            return Err(format!("Đã có người tên {shown}. Dùng `user reset` để cấp mã mới."));
        }
        let code = new_code(&tx, &id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(code)
    }

    /// A new join code. The old password, sessions and keys end: the person lost access, or
    /// someone else may have it.
    pub fn reset(&self, name: &str) -> Result<String, String> {
        let mut db = self.lock();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let id = find(&tx, name)?;
        end_access(&tx, &id).and_then(|()| tx.execute("UPDATE people SET password = NULL, epoch = epoch + 1 WHERE id = ?1", [&id])).map_err(|e| e.to_string())?;
        let code = new_code(&tx, &id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(code)
    }

    pub fn set_disabled(&self, name: &str, disabled: bool) -> Result<(), String> {
        let mut db = self.lock();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let id = find(&tx, name)?;
        (|| {
            if disabled {
                end_access(&tx, &id)?;
                tx.execute("UPDATE people SET disabled = 1, epoch = epoch + 1 WHERE id = ?1", [&id])?;
            } else {
                tx.execute("UPDATE people SET disabled = 0 WHERE id = ?1", [&id])?;
            }
            tx.commit()
        })().map_err(|e: rusqlite::Error| e.to_string())
    }

    /// (name, state, last used) of everyone.
    pub fn list(&self) -> Result<Vec<(String, &'static str, Option<i64>)>, String> {
        let db = self.lock();
        let mut query = db.prepare(
            "SELECT name, disabled, password IS NOT NULL, (SELECT max(at) FROM activity WHERE person = p.id) FROM people p ORDER BY name_key",
        ).map_err(|e| e.to_string())?;
        let rows = query.query_map([], |r| {
            let state = match (r.get::<_, bool>(1)?, r.get::<_, bool>(2)?) {
                (true, _) => "đã khoá",
                (false, true) => "đang dùng",
                (false, false) => "chưa vào",
            };
            Ok((r.get(0)?, state, r.get(3)?))
        }).and_then(|rows| rows.collect());
        rows.map_err(|e| e.to_string())
    }

    /// The newest lines of the activity log: (at, name, kind, model, prompt and answer tokens, outcome).
    #[allow(clippy::type_complexity)]
    pub fn activity(&self, limit: i64) -> Result<Vec<(i64, String, String, Option<String>, Option<i64>, Option<i64>, String)>, String> {
        let db = self.lock();
        let mut query = db.prepare(
            "SELECT at, coalesce((SELECT name FROM people WHERE id = person), person), kind, model, prompt_tokens, answer_tokens, outcome FROM activity ORDER BY at DESC LIMIT ?1",
        ).map_err(|e| e.to_string())?;
        let rows = query.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).and_then(|rows| rows.collect());
        rows.map_err(|e| e.to_string())
    }

    // ── signing in ──

    /// The person a join code is for, while it is valid.
    pub fn code_owner(&self, code: &str) -> ApiResult<Option<String>> {
        Ok(self.lock().query_row(
            "SELECT p.id FROM join_codes c JOIN people p ON p.id = c.person WHERE c.hash = ?1 AND c.expires > ?2 AND p.disabled = 0",
            params![hash(&plain_code(code)), now()], |r| r.get(0),
        ).optional()?)
    }

    /// Uses up the code: sets the password and opens a session. None when it was used meanwhile.
    pub fn join(&self, code: &str, password_hash: &str, device: &str) -> ApiResult<Option<(Person, String)>> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let person: Option<String> = tx.query_row(
            "DELETE FROM join_codes WHERE hash = ?1 AND expires > ?2 AND person IN (SELECT id FROM people WHERE disabled = 0) RETURNING person",
            params![hash(&plain_code(code)), now()], |r| r.get(0),
        ).optional()?;
        let Some(person) = person else { return Ok(None) };
        end_access(&tx, &person)?;
        tx.execute("UPDATE people SET password = ?2 WHERE id = ?1", params![person, password_hash])?;
        let opened = open_session(&tx, &person, password_hash, device)?;
        tx.commit()?;
        Ok(opened)
    }

    /// (id, password hash, may sign in) of a name.
    pub fn login_row(&self, name: &str) -> ApiResult<Option<(String, Option<String>, bool)>> {
        Ok(self.lock().query_row("SELECT id, password, disabled = 0 FROM people WHERE name_key = ?1", [name_key(name)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
    }

    /// Opens a session when the password checked is still the person's and they are not disabled.
    pub fn sign_in(&self, person: &str, password_hash: &str, device: &str) -> ApiResult<Option<(Person, String)>> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let opened = open_session(&tx, person, password_hash, device)?;
        tx.commit()?;
        Ok(opened)
    }

    pub fn by_session(&self, token: &str) -> ApiResult<Option<Person>> {
        let (db, now) = (self.lock(), now());
        let found = db.query_row(
            &format!("SELECT {PERSON_COLUMNS}, s.id, s.last_used FROM sessions s JOIN people p ON p.id = s.person
                WHERE s.hash = ?1 AND p.disabled = 0 AND s.last_used > ?2 AND s.created > ?3"),
            params![hash(token), now - SESSION_IDLE, now - SESSION_LIFE],
            |r| Ok((Person { id: r.get(0)?, name: r.get(1)?, epoch: r.get(2)?, via: Via::Session(r.get(3)?) }, r.get::<_, i64>(4)?)),
        ).optional()?;
        let Some((person, last_used)) = found else { return Ok(None) };
        if let (Via::Session(id), true) = (&person.via, now - last_used > TOUCH) {
            db.execute("UPDATE sessions SET last_used = ?2 WHERE id = ?1", params![id, now])?;
        }
        Ok(Some(person))
    }

    pub fn by_key(&self, key: &str) -> ApiResult<Option<Person>> {
        let (db, now) = (self.lock(), now());
        let found = db.query_row(
            &format!("SELECT {PERSON_COLUMNS}, k.id, k.last_used FROM keys k JOIN people p ON p.id = k.person WHERE k.hash = ?1 AND p.disabled = 0"),
            [hash(key)],
            |r| Ok((Person { id: r.get(0)?, name: r.get(1)?, epoch: r.get(2)?, via: Via::Key(r.get(3)?) }, r.get::<_, Option<i64>>(4)?)),
        ).optional()?;
        let Some((person, last_used)) = found else { return Ok(None) };
        if let (Via::Key(id), true) = (&person.via, last_used.is_none_or(|at| now - at > TOUCH)) {
            db.execute("UPDATE keys SET last_used = ?2 WHERE id = ?1", params![id, now])?;
        }
        Ok(Some(person))
    }

    /// Whether work a person started may go on: not disabled or reset since, and the key or
    /// session it came with still exists. An answer in a chat outlives its session (`via` None).
    pub fn still_allowed(&self, person: &str, epoch: i64, via: Option<&Via>) -> ApiResult<bool> {
        let db = self.lock();
        let same: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM people WHERE id = ?1 AND epoch = ?2 AND disabled = 0)", params![person, epoch], |r| r.get(0))?;
        let (table, id) = match via {
            _ if !same => return Ok(false),
            None => return Ok(true),
            Some(Via::Session(id)) => ("sessions", id),
            Some(Via::Key(id)) => ("keys", id),
        };
        Ok(db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"), [id], |r| r.get(0))?)
    }

    // ── a person's own account ──

    pub fn me(&self, person: &Person) -> ApiResult<Value> {
        let db = self.lock();
        let devices: Vec<Value> = db.prepare("SELECT id, device, last_used FROM sessions WHERE person = ?1 ORDER BY last_used DESC, created DESC")?
            .query_map([&person.id], |r| {
                let id: String = r.get(0)?;
                let current = person.via == Via::Session(id.clone());
                Ok(json!({"id": id, "device": r.get::<_, String>(1)?, "last_used": r.get::<_, i64>(2)?, "current": current}))
            })?.collect::<Result<_, _>>()?;
        let keys: Vec<Value> = db.prepare("SELECT id, label, created, last_used FROM keys WHERE person = ?1 ORDER BY created DESC")?
            .query_map([&person.id], |r| Ok(json!({"id": r.get::<_, String>(0)?, "label": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?, "last_used": r.get::<_, Option<i64>>(3)?})))?
            .collect::<Result<_, _>>()?;
        Ok(json!({"name": person.name, "devices": devices, "keys": keys}))
    }

    pub fn password_hash(&self, person: &str) -> ApiResult<Option<String>> {
        Ok(self.lock().query_row("SELECT password FROM people WHERE id = ?1", [person], |r| r.get(0)).optional()?.flatten())
    }

    /// Replaces the password that was just checked and ends the person's other sessions.
    pub fn change_password(&self, person: &Person, old_hash: &str, new_hash: &str) -> ApiResult<bool> {
        let current = match &person.via {
            Via::Session(id) => id.as_str(),
            Via::Key(_) => "",
        };
        let mut db = self.lock();
        let tx = db.transaction()?;
        let changed = tx.execute("UPDATE people SET password = ?3 WHERE id = ?1 AND password = ?2 AND disabled = 0", params![person.id, old_hash, new_hash])?;
        if changed == 1 {
            tx.execute("DELETE FROM sessions WHERE person = ?1 AND id != ?2", params![person.id, current])?;
            tx.commit()?;
        }
        Ok(changed == 1)
    }

    pub fn end_session(&self, person: &str, id: &str) -> ApiResult<bool> {
        Ok(self.lock().execute("DELETE FROM sessions WHERE person = ?1 AND id = ?2", [person, id])? == 1)
    }

    pub fn create_key(&self, person: &Person, label: &str) -> ApiResult<(String, String)> {
        let id = uuid::Uuid::new_v4().to_string();
        let key = format!("oh_{}", token().map_err(|_| ApiError::internal())?);
        let db = self.lock();
        // One statement, so a person disabled this moment gets no key.
        let added = db.execute(
            "INSERT INTO keys(id, person, hash, label, created) SELECT ?1, id, ?2, ?3, ?4 FROM people
             WHERE id = ?5 AND epoch = ?6 AND disabled = 0 AND (SELECT count(*) FROM keys WHERE person = ?5) < ?7",
            params![id, hash(&key), label, now(), person.id, person.epoch, MAX_KEYS],
        )?;
        if added == 0 {
            return Err(ApiError::bad(format!("At most {MAX_KEYS} access keys; delete one first.")));
        }
        Ok((id, key))
    }

    pub fn delete_key(&self, person: &str, id: &str) -> ApiResult<bool> {
        Ok(self.lock().execute("DELETE FROM keys WHERE person = ?1 AND id = ?2", [person, id])? == 1)
    }
}

fn find(db: &Connection, name: &str) -> Result<String, String> {
    db.query_row("SELECT id FROM people WHERE name_key = ?1", [name_key(name)], |r| r.get(0))
        .optional().map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Không có người tên {}.", name.trim()))
}

fn end_access(db: &Connection, person: &str) -> rusqlite::Result<()> {
    for table in ["sessions", "keys", "join_codes"] {
        db.execute(&format!("DELETE FROM {table} WHERE person = ?1"), [person])?;
    }
    Ok(())
}

fn new_code(db: &Connection, person: &str) -> Result<String, String> {
    let code = join_code()?;
    db.execute("INSERT OR REPLACE INTO join_codes(person, hash, expires) VALUES (?1, ?2, ?3)", params![person, hash(&plain_code(&code)), now() + CODE_LIFE])
        .map_err(|e| e.to_string())?;
    Ok(code)
}

fn open_session(db: &Connection, person: &str, password_hash: &str, device: &str) -> ApiResult<Option<(Person, String)>> {
    let (id, token) = (uuid::Uuid::new_v4().to_string(), token().map_err(|_| ApiError::internal())?);
    let added = db.execute(
        "INSERT INTO sessions(id, person, hash, device, created, last_used)
         SELECT ?1, id, ?2, ?3, ?4, ?4 FROM people WHERE id = ?5 AND password = ?6 AND disabled = 0",
        params![id, hash(&token), device, now(), person, password_hash],
    )?;
    if added == 0 {
        return Ok(None);
    }
    let person = db.query_row(&format!("SELECT {PERSON_COLUMNS} FROM people p WHERE p.id = ?1"), [person], |r| {
        Ok(Person { id: r.get(0)?, name: r.get(1)?, epoch: r.get(2)?, via: Via::Session(id) })
    })?;
    Ok(Some((person, token)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_80_bits_and_forgive_typing() {
        let code = join_code().unwrap();
        assert_eq!(code.len(), 19);
        assert_eq!(plain_code(&code).len(), 16);
        assert_eq!(plain_code(&format!(" {} ", code.to_lowercase().replace('-', " "))), plain_code(&code));
        assert_eq!(plain_code("oil0-l"), "01101");
        assert_ne!(join_code().unwrap(), code);
    }

    #[test]
    fn codes_and_sessions_expire() {
        let dir = std::env::temp_dir().join(format!("oh-accounts-{}", uuid::Uuid::new_v4()));
        let accounts = Accounts::open(&dir).unwrap();
        let set = |sql: &str, at: i64| accounts.lock().execute(sql, [at]).unwrap();
        let code = accounts.add("Lan").unwrap();
        set("UPDATE join_codes SET expires = ?1", now() - 1);
        assert!(accounts.code_owner(&code).unwrap().is_none() && accounts.join(&code, "hash", "phone").unwrap().is_none());
        set("UPDATE join_codes SET expires = ?1", now() + 1000);
        let (_, token) = accounts.join(&code, "hash", "phone").unwrap().unwrap();
        assert!(accounts.by_session(&token).unwrap().is_some());
        set("UPDATE sessions SET last_used = ?1", now() - SESSION_IDLE - 1);
        assert!(accounts.by_session(&token).unwrap().is_none(), "not used for a month");
        set("UPDATE sessions SET last_used = ?1", now());
        set("UPDATE sessions SET created = ?1", now() - SESSION_LIFE - 1);
        assert!(accounts.by_session(&token).unwrap().is_none(), "too old even when used");
        drop(accounts);
        std::fs::create_dir_all(dir.join("people/x")).unwrap();
        std::fs::remove_file(dir.join("server.sqlite3")).unwrap();
        assert!(Accounts::open(&dir).err().unwrap().contains("server.sqlite3"), "lost accounts are not replaced by none");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_are_compared_without_case_or_accent_form() {
        assert_eq!(name_key(" Hải "), name_key("ha\u{309}i"));
        let stored = hash_password("mật khẩu dài").unwrap();
        assert!(stored.starts_with("$argon2id$"));
        assert!(password_matches("mật khẩu dài", &stored) && !password_matches("mật khẩu dái", &stored));
    }
}
