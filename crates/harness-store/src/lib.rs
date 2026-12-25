//! The desktop app's and the CLI's SQLite databases, encrypted at rest with SQLCipher
//! (AES-256, a page at a time; the WAL is encrypted too).
//!
//! - One random 256-bit key per Windows user, kept in Credential Manager as
//!   `OpenHarness/DatabaseKey`. Windows protects it with the user's login (DPAPI), so the files
//!   alone (a copied disk, a backup, a synced folder, another account) cannot be read.
//! - A database written before encryption is converted the first time it is opened here, and
//!   the plain file is overwritten before it is removed.
//! - Test binaries (`<crate>-<hash>`, see `test_binary`) use a random key of their own and never touch the
//!   Credential Manager.
//!
//! - Not on Windows, the key is a file: `database.key` in `user_dir`.
//!
//! Lost key, lost data: the key is not stored anywhere else.
pub mod chats;
pub use rusqlite;

use rusqlite::{Connection, OpenFlags};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

const KEY_NAME: &str = "OpenHarness/DatabaseKey";

/// Opens (creating if needed) an encrypted database, converting a plain one first.
pub fn open(path: &Path) -> Result<Connection, String> {
    let key = key(is_encrypted(path))?;
    // A conversion that stopped between its two renames left only the plain file, moved aside.
    let moved = sibling(path, ".plain");
    if moved.exists() && !path.exists() {
        std::fs::rename(&moved, path).map_err(|e| format!("Không khôi phục được {}: {e}", path.display()))?;
    }
    let fresh = std::fs::metadata(path).map_or(true, |m| m.len() == 0);
    let connection = keyed(Connection::open(path).map_err(error)?, &key)?;
    if fresh || readable(&connection) {
        // The encrypted copy is in place: the plain one of a stopped conversion can go.
        if !fresh && moved.exists() {
            remove_plain(&moved)?;
        }
        return Ok(connection);
    }
    drop(connection);
    let plain = Connection::open(path).map_err(error)?;
    if !readable(&plain) {
        return Err(format!(
            "Không mở được {}: khoá mã hoá trong Windows Credential Manager ({KEY_NAME}) không khớp với file, hoặc file hỏng.",
            path.display()
        ));
    }
    encrypt_in_place(plain, path, &key)?;
    keyed(Connection::open(path).map_err(error)?, &key)
}

/// Opens a database read-only: encrypted, or plain when it was not converted yet.
pub fn open_read_only(path: &Path) -> Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if !is_encrypted(path) {
        return Connection::open_with_flags(path, flags).map_err(error);
    }
    let connection = keyed(Connection::open_with_flags(path, flags).map_err(error)?, &key(true)?)?;
    if readable(&connection) {
        Ok(connection)
    } else {
        Err(format!("Không mở được {}: khoá mã hoá không khớp.", path.display()))
    }
}

/// Whether a file is not a plain SQLite database (a plain one starts with "SQLite format 3").
pub fn is_encrypted(path: &Path) -> bool {
    let mut header = [0u8; 16];
    match std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut header)) {
        Ok(()) => &header != b"SQLite format 3\0",
        Err(_) => false,
    }
}

fn error(e: rusqlite::Error) -> String {
    e.to_string()
}

fn keyed(connection: Connection, key: &str) -> Result<Connection, String> {
    // A raw key (x'…'): no passphrase derivation on every open.
    connection.execute_batch(&format!("PRAGMA key = \"x'{key}'\";")).map_err(error)?;
    Ok(connection)
}

fn readable(connection: &Connection) -> bool {
    connection.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_ok()
}

/// Copies a plain database into an encrypted one next to it, then swaps them.
fn encrypt_in_place(plain: Connection, path: &Path, key: &str) -> Result<(), String> {
    let version: i64 = plain.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(error)?;
    plain.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(error)?;
    let temp = sibling(path, ".encrypting");
    let _ = std::fs::remove_file(&temp);
    plain
        .execute("ATTACH DATABASE ?1 AS encrypted KEY ?2", [temp.to_string_lossy().to_string(), format!("x'{key}'")])
        .map_err(|e| format!("Không mã hoá được DB: {e}"))?;
    plain.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(())).map_err(|e| format!("Không mã hoá được DB: {e}"))?;
    plain.execute_batch(&format!("PRAGMA encrypted.user_version = {version}; DETACH DATABASE encrypted;")).map_err(error)?;
    drop(plain);
    // The plain file is moved aside before anything is overwritten: when the app or the CLI still
    // has it open, Windows refuses the move and the data stays as it was. A stop after the move is
    // undone by `open`.
    let moved = sibling(path, ".plain");
    std::fs::rename(path, &moved).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("Chưa mã hoá được DB, dữ liệu vẫn nguyên. Đóng app và CLI đang mở rồi thử lại: {e}")
    })?;
    for suffix in ["-wal", "-shm"] {
        remove_plain(&sibling(path, suffix))?;
    }
    if let Err(e) = std::fs::rename(&temp, path) {
        let _ = std::fs::rename(&moved, path);
        return Err(format!("Không thay được DB bằng bản đã mã hoá: {e}"));
    }
    remove_plain(&moved)
}

fn remove_plain(file: &Path) -> Result<(), String> {
    if file.exists() {
        overwrite(file);
        std::fs::remove_file(file).map_err(|e| format!("Không xoá được bản chưa mã hoá {}: {e}", file.display()))?;
    }
    Ok(())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Zeros over the plain bytes before the file goes. On an SSD the old blocks may survive in
/// the drive; full-disk encryption (BitLocker) covers that.
fn overwrite(file: &Path) {
    if let Ok(len) = std::fs::metadata(file).map(|m| m.len()) {
        if let Ok(mut out) = std::fs::OpenOptions::new().write(true).open(file) {
            let zeros = vec![0u8; 1 << 16];
            let mut left = len;
            while left > 0 {
                let n = left.min(zeros.len() as u64) as usize;
                if out.write_all(&zeros[..n]).is_err() {
                    return;
                }
                left -= n as u64;
            }
            let _ = out.sync_all();
        }
    }
}

/// The key as 64 hex digits, read once per process. `needed`: an encrypted database is there
/// already, so only the key it was written with is of use.
fn key(needed: bool) -> Result<String, String> {
    static KEY: OnceLock<String> = OnceLock::new();
    if let Some(key) = KEY.get() {
        return Ok(key.clone());
    }
    let key = if test_binary() { random_key()? } else { stored_key(needed)? };
    Ok(KEY.get_or_init(|| key).clone())
}

fn random_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("Không tạo được khoá ngẫu nhiên: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A `cargo test` binary: named `<crate>-<16 hex digits>` (the hash cargo adds), and in older
/// cargo layouts kept in `target/<profile>/deps/`. The app and the CLI are named without a hash.
fn test_binary() -> bool {
    std::env::current_exe().ok().is_some_and(|exe| {
        let hashed = exe.file_stem().and_then(|s| s.to_str()).and_then(|s| s.rsplit_once('-')).is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        hashed || exe.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "deps")
    })
}

fn valid(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The stored key, created on first use. A lock file keeps the app and the CLI, starting at the
/// same moment, from creating two different keys.
fn stored_key(needed: bool) -> Result<String, String> {
    if let Some(key) = secret::get(KEY_NAME)?.filter(|k| valid(k)) {
        return Ok(key);
    }
    // A new key would only hide that the old one is lost, and be used for new databases.
    #[cfg(not(windows))]
    if needed {
        return Err(secret::missing());
    }
    #[cfg(windows)]
    let _ = needed;
    let dir = user_dir()?;
    private_dir(&dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    let lock = dir.join("database-key.lock");
    let started = Instant::now();
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => break,
            Err(_) if started.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(50)),
            // A lock left by a crash: the read below still guards against a second key.
            Err(_) => break,
        }
    }
    let result = (|| {
        if let Some(key) = secret::get(KEY_NAME)?.filter(|k| valid(k)) {
            return Ok(key);
        }
        let key = random_key()?;
        secret::set(KEY_NAME, &key)?;
        secret::get(KEY_NAME)?.filter(|k| valid(k)).ok_or_else(|| "Không lưu được khoá mã hoá DB.".to_string())
    })();
    let _ = std::fs::remove_file(&lock);
    result
}

/// Where Open Harness keeps this user's files.
#[cfg(windows)]
pub fn user_dir() -> Result<PathBuf, String> {
    Ok(std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("OpenHarness"))
}

/// Where Open Harness keeps this user's files: `$XDG_DATA_HOME` or `~/.local/share`, never the
/// temporary folder, which is emptied at a restart.
#[cfg(not(windows))]
pub fn user_dir() -> Result<PathBuf, String> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
        .map(|dir| dir.join("OpenHarness"))
        .ok_or_else(|| "Không biết lưu khoá mã hoá ở đâu: đặt HOME hoặc XDG_DATA_HOME.".into())
}

#[cfg(windows)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(not(windows))]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
mod secret {
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn get(name: &str) -> Result<Option<String>, String> {
        let target = wide(name);
        let mut value = std::ptr::null_mut();
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut value) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                return Ok(None);
            }
            return Err(format!("Windows Credential Manager: {error}"));
        }
        let text = unsafe {
            let entry = &*value;
            let bytes = std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize);
            let text = String::from_utf8_lossy(bytes).into_owned();
            CredFree(value.cast());
            text
        };
        Ok(Some(text))
    }

    pub fn set(name: &str, value: &str) -> Result<(), String> {
        let mut target = wide(name);
        let mut blob = value.as_bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        let ok = unsafe { CredWriteW(&credential, 0) };
        let last = std::io::Error::last_os_error();
        blob.fill(0);
        if ok == 0 {
            return Err(format!("Windows Credential Manager: {last}"));
        }
        Ok(())
    }
}

/// Elsewhere: `database.key` in `user_dir`, readable by the user only.
#[cfg(not(windows))]
mod secret {
    use std::{io::ErrorKind, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf};

    fn file() -> Result<PathBuf, String> {
        Ok(super::user_dir()?.join("database.key"))
    }

    /// None only when there is no file: one that cannot be read must not be replaced.
    pub fn get(_: &str) -> Result<Option<String>, String> {
        let file = file()?;
        match std::fs::read_to_string(&file) {
            Ok(text) => Ok(Some(text.trim().to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Không đọc được khoá mã hoá {}: {e}", file.display())),
        }
    }

    /// Encrypted data without its key. Older versions kept the key in the temporary folder.
    pub fn missing() -> String {
        let file = file().map(|f| f.display().to_string()).unwrap_or_default();
        let old = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("OpenHarness/database.key");
        let moved = if old.exists() { format!(" Bản cũ lưu khoá ở {}: chuyển file đó sang chỗ mới.", old.display()) } else { String::new() };
        format!("Có dữ liệu đã mã hoá nhưng không có khoá hợp lệ ở {file}. Khôi phục khoá từ bản sao lưu; không tạo khoá mới vì sẽ không mở được dữ liệu cũ.{moved}")
    }

    /// Writes a new file and never over an existing one.
    pub fn set(_: &str, value: &str) -> Result<(), String> {
        let file = file()?;
        let failed = |e: std::io::Error| format!("Không lưu được khoá mã hoá {}: {e}", file.display());
        let mut out = match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file) {
            // Another process was faster; the caller reads its key.
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(()),
            other => other.map_err(failed)?,
        };
        out.write_all(value.as_bytes()).and_then(|()| out.sync_all()).map_err(failed)?;
        // The folder too, or the new name may be lost in a power cut while databases stay.
        std::fs::File::open(file.parent().unwrap_or(&file)).and_then(|dir| dir.sync_all()).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oh-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn contains(path: &Path, needle: &[u8]) -> bool {
        std::fs::read(path).unwrap_or_default().windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn tests_never_use_the_stored_key() {
        assert!(test_binary());
        assert!(valid(&key(false).unwrap()));
    }

    /// The only test that sets the variable, and nothing else here reads it.
    #[cfg(not(windows))]
    #[test]
    fn the_key_file_is_private_and_never_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let home = temp("key");
        std::env::set_var("XDG_DATA_HOME", &home);
        let file = home.join("OpenHarness/database.key");
        assert!(stored_key(true).unwrap_err().contains("database.key"), "encrypted data without a key");
        assert!(!file.exists(), "and none is made up");
        let key = stored_key(false).unwrap();
        assert_eq!(stored_key(true).unwrap(), key);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&file), mode(file.parent().unwrap())), (0o600, 0o700));
        std::fs::write(&file, "damaged").unwrap();
        assert!(stored_key(false).is_err() && stored_key(true).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "damaged");
    }

    #[test]
    fn new_databases_are_encrypted_and_reopen() {
        let dir = temp("new");
        let file = dir.join("a.sqlite3");
        let db = open(&file).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x TEXT); INSERT INTO t VALUES ('CANARY-STORE-NEW');").unwrap();
        drop(db);
        assert!(is_encrypted(&file));
        assert!(!contains(&file, b"CANARY-STORE-NEW") && !contains(&dir.join("a.sqlite3-wal"), b"CANARY-STORE-NEW"));
        let again: String = open(&file).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(again, "CANARY-STORE-NEW");
        let read: String = open_read_only(&file).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(read, "CANARY-STORE-NEW");
        // Without the key the file is not a database.
        assert!(rusqlite::Connection::open(&file).unwrap().query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err());
    }

    #[test]
    fn plain_databases_are_converted_on_first_open() {
        let dir = temp("plain");
        let file = dir.join("old.sqlite3");
        {
            let plain = rusqlite::Connection::open(&file).unwrap();
            plain.execute_batch("PRAGMA journal_mode=WAL; PRAGMA user_version=7; CREATE TABLE t(x TEXT); INSERT INTO t VALUES ('CANARY-STORE-OLD');").unwrap();
        }
        assert!(!is_encrypted(&file) && contains(&file, b"CANARY-STORE-OLD"));
        let plain_read: String = open_read_only(&file).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(plain_read, "CANARY-STORE-OLD", "read-only access before conversion");

        let db = open(&file).unwrap();
        let (x, version): (String, i64) = db.query_row("SELECT x, (SELECT user_version FROM pragma_user_version) FROM t", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((x.as_str(), version), ("CANARY-STORE-OLD", 7));
        drop(db);
        assert!(is_encrypted(&file));
        for name in ["old.sqlite3", "old.sqlite3-wal", "old.sqlite3.encrypting", "old.sqlite3.plain"] {
            assert!(!contains(&dir.join(name), b"CANARY-STORE-OLD"), "{name}");
        }
    }

    fn plain_database(file: &Path) -> rusqlite::Connection {
        let plain = rusqlite::Connection::open(file).unwrap();
        plain.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x TEXT); INSERT INTO t VALUES ('kept');").unwrap();
        plain
    }

    /// The old app still had the database open: its file was zeroed before the delete failed.
    #[cfg(windows)]
    #[test]
    fn a_database_open_elsewhere_is_not_damaged_by_the_conversion() {
        let file = temp("busy").join("busy.sqlite3");
        let other = plain_database(&file);
        assert!(open(&file).is_err());
        let x: String = other.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "kept");
        drop(other);
        let x: String = open(&file).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "kept");
    }

    /// Stopped between the two renames: the next start must not begin with an empty database.
    #[test]
    fn a_stopped_conversion_goes_on_at_the_next_open() {
        let file = temp("stopped").join("stopped.sqlite3");
        drop(plain_database(&file));
        std::fs::rename(&file, sibling(&file, ".plain")).unwrap();
        let x: String = open(&file).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "kept");
        assert!(is_encrypted(&file) && !sibling(&file, ".plain").exists());
    }

    #[test]
    fn backups_made_with_vacuum_into_are_encrypted_too() {
        let dir = temp("backup");
        let db = open(&dir.join("a.sqlite3")).unwrap();
        db.execute_batch("CREATE TABLE t(x TEXT); INSERT INTO t VALUES ('CANARY-STORE-BACKUP');").unwrap();
        let backup = dir.join("backup.sqlite3");
        db.execute("VACUUM INTO ?1", [backup.to_string_lossy().to_string()]).unwrap();
        assert!(is_encrypted(&backup) && !contains(&backup, b"CANARY-STORE-BACKUP"));
        let x: String = open(&backup).unwrap().query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "CANARY-STORE-BACKUP");
    }
}
