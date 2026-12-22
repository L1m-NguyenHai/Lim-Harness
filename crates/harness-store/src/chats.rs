//! The chats the desktop app and the CLI share: sessions, runs and messages in the app's
//! database. Both prepare the same tables here, so either can be installed or started first.
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

/// `runs.origin` of a turn the CLI runs; the app's own runs have none.
pub const CLI: &str = "cli";

/// The app's database: `LIM_HARNESS_DESKTOP_DB`, else `%APPDATA%\dev.lim.harness\harness.sqlite3`.
pub fn desktop_db() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LIM_HARNESS_DESKTOP_DB").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("dev.lim.harness").join("harness.sqlite3"))
}

/// The CLI's own folder: `OPEN_HARNESS_DATA_DIR`, else `%LOCALAPPDATA%\OpenHarness\cli`.
pub fn cli_dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OPEN_HARNESS_DATA_DIR").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("OpenHarness").join("cli"))
}

/// Held by the interactive CLI for as long as it is open.
pub fn cli_lock(dir: &Path) -> PathBuf {
    dir.join("interactive.lock")
}

/// Whether an interactive CLI is open now, judged by its lock file.
pub fn cli_open(lock: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(lock) else { return false };
    let held = matches!(File::try_lock(&file), Err(TryLockError::WouldBlock));
    if !held {
        let _ = file.unlock();
    }
    held
}

/// Creates the chat tables, or adds the columns an older database lacks.
pub fn prepare(db: &Connection) -> Result<(), String> {
    // secure_delete: deleted rows are overwritten in the file, not only marked free.
    db.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY,title TEXT NOT NULL,created TEXT NOT NULL,updated TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id),model TEXT NOT NULL,status TEXT NOT NULL,started TEXT NOT NULL,ended TEXT,error TEXT);
         CREATE UNIQUE INDEX IF NOT EXISTS one_running_session ON runs(session_id) WHERE status='running';
         CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id),run_id TEXT REFERENCES runs(id),role TEXT NOT NULL,text TEXT NOT NULL,source TEXT NOT NULL,status TEXT,created TEXT NOT NULL,position INTEGER NOT NULL,sources TEXT,model TEXT,thinking TEXT NOT NULL DEFAULT '',metrics TEXT);
         CREATE INDEX IF NOT EXISTS ordered_messages ON messages(session_id,position);
         CREATE TABLE IF NOT EXISTS message_images(message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,position INTEGER NOT NULL,mime TEXT NOT NULL,data BLOB NOT NULL,PRIMARY KEY(message_id,position));
         CREATE TABLE IF NOT EXISTS sent_requests(run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,body TEXT NOT NULL,answered INTEGER NOT NULL DEFAULT 0);",
    )
    .map_err(|e| e.to_string())?;
    for (table, column, kind) in [
        ("messages", "model", "TEXT"),
        ("messages", "thinking", "TEXT NOT NULL DEFAULT ''"),
        ("messages", "metrics", "TEXT"),
        ("messages", "steps", "TEXT"),
        ("sessions", "config", "TEXT"),
        ("sessions", "summary", "TEXT"),
        ("sessions", "summary_until", "TEXT"),
        ("runs", "origin", "TEXT"),
    ] {
        let known = "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)";
        let has = |db: &Connection| db.query_row(known, [table, column], |r| r.get::<_, bool>(0)).map_err(|e| e.to_string());
        if !has(db)? {
            if let Err(error) = db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}")) {
                // The other program may have added it since the check.
                if !has(db)? {
                    return Err(error.to_string());
                }
            }
        }
    }
    Ok(())
}

/// Turns whose last request to an online model is kept for the user to look at.
const SENT_KEPT: i64 = 200;

/// Keeps the masked request a turn is about to send (`Shield::sent`, as JSON). A turn with
/// several requests keeps the last: it repeats the earlier ones. Deleted with its run.
pub fn save_sent(db: &Connection, run: &str, body: &str) -> Result<(), String> {
    db.execute(
        "INSERT INTO sent_requests(run_id,body) SELECT id,?2 FROM runs WHERE id=?1 ON CONFLICT(run_id) DO UPDATE SET body=excluded.body,answered=0",
        [run, body],
    )
    .and_then(|_| db.execute("DELETE FROM sent_requests WHERE rowid <= (SELECT MAX(rowid) FROM sent_requests) - ?1", [SENT_KEPT]))
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The model began to answer, so the request did arrive.
pub fn sent_answered(db: &Connection, run: &str) -> Result<(), String> {
    db.execute("UPDATE sent_requests SET answered=1 WHERE run_id=?1", [run]).map(|_| ()).map_err(|e| e.to_string())
}

/// (body, whether the model answered) of a turn, if it is kept.
pub fn sent(db: &Connection, run: &str) -> Result<Option<(String, bool)>, String> {
    db.query_row("SELECT body,answered FROM sent_requests WHERE run_id=?1", [run], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| e.to_string())
}

/// Closes the turns a program left running when it ended: the CLI's (`cli`) or the app's.
/// Never both at once, since the other program may be answering right now.
pub fn interrupt(db: &Connection, cli: bool, now: &str) -> Result<(), String> {
    let mine = if cli { "origin IS 'cli'" } else { "origin IS NOT 'cli'" };
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let orphans = if cli { "" } else { " OR run_id IS NULL" };
    tx.execute(
        &format!("UPDATE messages SET status='interrupted' WHERE status='running' AND (run_id IN (SELECT id FROM runs WHERE {mine}){orphans})"),
        [],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE runs SET status='interrupted',ended=?1,error='Ứng dụng đóng trước khi lượt hoàn tất' WHERE status='running' AND {mine}"),
        params![now],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(db: &Connection, run: &str) -> (String, String) {
        db.query_row("SELECT r.status, m.status FROM runs r JOIN messages m ON m.run_id=r.id WHERE r.id=?1", [run], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    }

    #[test]
    fn each_program_closes_only_its_own_turns() {
        let db = Connection::open_in_memory().unwrap();
        prepare(&db).unwrap();
        prepare(&db).unwrap();
        for (id, origin) in [("app", None), ("cli", Some(CLI))] {
            db.execute("INSERT INTO sessions(id,title,created,updated) VALUES(?1,'t','','')", [id]).unwrap();
            db.execute("INSERT INTO runs(id,session_id,model,status,started,origin) VALUES(?1,?1,'m','running','',?2)", params![id, origin]).unwrap();
            db.execute("INSERT INTO messages(id,session_id,run_id,role,text,source,status,created,position) VALUES(?1,?1,?1,'assistant','','model','running','',1)", [id]).unwrap();
        }
        interrupt(&db, false, "now").unwrap();
        assert_eq!(status(&db, "app"), ("interrupted".into(), "interrupted".into()));
        assert_eq!(status(&db, "cli"), ("running".into(), "running".into()));
        interrupt(&db, true, "now").unwrap();
        assert_eq!(status(&db, "cli"), ("interrupted".into(), "interrupted".into()));
    }

    #[test]
    fn a_turn_keeps_its_last_request_until_it_is_deleted() {
        let db = Connection::open_in_memory().unwrap();
        prepare(&db).unwrap();
        db.execute_batch("INSERT INTO sessions(id,title,created,updated) VALUES('s','t','','');").unwrap();
        for n in 0..=SENT_KEPT {
            db.execute("INSERT INTO runs(id,session_id,model,status,started) VALUES(?1,'s','m','completed','')", [n.to_string()]).unwrap();
            save_sent(&db, &n.to_string(), "một").unwrap();
        }
        assert!(sent(&db, "0").unwrap().is_none(), "only the newest are kept");
        sent_answered(&db, "9").unwrap();
        assert_eq!(sent(&db, "9").unwrap(), Some(("một".into(), true)));
        save_sent(&db, "9", "hai").unwrap();
        assert_eq!(sent(&db, "9").unwrap(), Some(("hai".into(), false)));
        save_sent(&db, "không có lượt này", "x").unwrap();
        db.execute("DELETE FROM runs WHERE id='9'", []).unwrap();
        assert!(sent(&db, "9").unwrap().is_none());
    }

    #[test]
    fn an_older_database_gains_the_new_columns() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE runs(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,model TEXT NOT NULL,status TEXT NOT NULL,started TEXT NOT NULL,ended TEXT,error TEXT); INSERT INTO runs VALUES('r','s','m','completed','',NULL,NULL);").unwrap();
        prepare(&db).unwrap();
        assert!(db.query_row("SELECT origin FROM runs WHERE id='r'", [], |r| r.get::<_, Option<String>>(0)).unwrap().is_none());
    }

    #[test]
    fn an_open_cli_is_seen_through_its_lock() {
        let lock = std::env::temp_dir().join(format!("oh-lock-{}", std::process::id()));
        let _ = std::fs::remove_file(&lock);
        assert!(!cli_open(&lock));
        let file = File::create(&lock).unwrap();
        assert!(!cli_open(&lock));
        file.try_lock().unwrap();
        assert!(cli_open(&lock));
        drop(file);
        assert!(!cli_open(&lock));
        let _ = std::fs::remove_file(lock);
    }
}
