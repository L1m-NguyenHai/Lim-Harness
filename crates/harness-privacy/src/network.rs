//! Every connection to another machine, in one place: the "local only" switch and the log.
//!
//! - **Local only** (`network.json`, shared by the desktop app and the CLI): nothing leaves
//!   this machine. Online models, web search and pages, the model catalog and downloads,
//!   sign-ins and plugins' requests are refused where they start, through [`allow`].
//! - **Log** (`outbound.jsonl`): each connection that was made or refused: when, from which
//!   app, for what, to which host, how many bytes and which kinds of values were masked or
//!   found. Never the content.
//!
//! Both live in `%LOCALAPPDATA%\OpenHarness`; `OPEN_HARNESS_NETWORK_DIR` moves them (tests).
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Lines kept in `outbound.jsonl` when it is trimmed.
const KEEP: usize = 1000;
/// The log is trimmed once it grows past this.
const TRIM_AT: u64 = 512 * 1024;

/// What a connection is for. Shown to the person, so the names are stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// A model that does not run here (Ollama cloud, ChatGPT, OpenRouter…).
    Model,
    /// A web search.
    Search,
    /// A web page read by the agent or opened in the app's browser.
    Page,
    /// The model catalog (ollama.com, Hugging Face).
    Catalog,
    /// A model or tool download (Ollama pull, Hugging Face, pip).
    Download,
    /// A sign-in (ChatGPT, OAuth of a plugin).
    SignIn,
    /// A plugin's request to its service.
    Plugin,
}

impl Purpose {
    pub fn label(self) -> &'static str {
        match self {
            Purpose::Model => "model online",
            Purpose::Search => "tìm web",
            Purpose::Page => "trang web",
            Purpose::Catalog => "danh mục model",
            Purpose::Download => "tải về",
            Purpose::SignIn => "đăng nhập",
            Purpose::Plugin => "plugin",
        }
    }
}

/// One line of `outbound.jsonl`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds.
    pub at: u64,
    /// "desktop" or "cli".
    pub surface: String,
    pub purpose: Option<Purpose>,
    /// Host only (`api.openai.com`), or a model name for an online model.
    pub target: String,
    /// What asked: a model name, a tool, a plugin id.
    #[serde(default)]
    pub via: String,
    #[serde(default)]
    pub bytes: u64,
    /// Kinds of private values masked (model requests) or found (plugin requests).
    #[serde(default)]
    pub kinds: Vec<String>,
    /// "sent" or "blocked".
    pub outcome: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default)]
    local_only: bool,
}

pub fn dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPEN_HARNESS_NETWORK_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("OpenHarness")
}

static SURFACE: OnceLock<&'static str> = OnceLock::new();
/// The setting as last read: (file, when, value).
static CACHE: Mutex<Option<(PathBuf, Instant, bool)>> = Mutex::new(None);
/// Serializes writes from this process; other processes append whole lines.
static WRITE: Mutex<()> = Mutex::new(());

/// "desktop" or "cli", written on each log line. Set once at start.
pub fn set_surface(surface: &'static str) {
    let _ = SURFACE.set(surface);
}

fn surface() -> &'static str {
    SURFACE.get().copied().unwrap_or("cli")
}

/// Whether nothing may leave this machine. Read again at most once a second, so a switch in
/// the desktop app applies to a CLI already running (and the other way round) within a second.
pub fn local_only() -> bool {
    let path = dir().join("network.json");
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached, at, on)) = cache.as_ref() {
        if *cached == path && at.elapsed() < Duration::from_secs(1) {
            return *on;
        }
    }
    // No file means off; a file that cannot be read counts as on, so nothing leaves by accident.
    let on = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).map_or(true, |s| s.local_only),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    };
    *cache = Some((path, Instant::now(), on));
    on
}


pub fn set_local_only(on: bool) -> Result<(), String> {
    let dir = dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Không ghi được cài đặt mạng: {e}"))?;
    let text = serde_json::to_vec_pretty(&Settings { local_only: on }).map_err(|e| e.to_string())?;
    let temp = dir.join("network.json.tmp");
    std::fs::write(&temp, text).map_err(|e| format!("Không ghi được cài đặt mạng: {e}"))?;
    std::fs::rename(&temp, dir.join("network.json")).map_err(|e| format!("Không ghi được cài đặt mạng: {e}"))?;
    // This process sees the change at once.
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

/// The host of a URL, or the text itself when it is not one (a model name).
pub fn host(target: &str) -> String {
    let Some((_, rest)) = target.split_once("://") else { return target.to_string() };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_string()
}

/// The checkpoint before a connection: refused (and logged) in local-only mode. A caller that
/// knows more (bytes, masked kinds) logs the connection itself with [`record`] after this.
pub fn allow(purpose: Purpose, target: &str, via: &str) -> Result<(), String> {
    if !local_only() {
        return Ok(());
    }
    record(Entry { purpose: Some(purpose), target: host(target), via: via.to_string(), outcome: "blocked".into(), ..Entry::default() });
    Err(format!(
        "Đang bật chế độ chỉ chạy trên máy: không kết nối ra ngoài ({} · {}). Tắt trong Cài đặt → Kết nối ra ngoài, hoặc `open-harness privacy local-only off`.",
        purpose.label(),
        host(target)
    ))
}

/// [`allow`], then a "sent" line: for callers that have nothing more to add.
pub fn connect(purpose: Purpose, target: &str, via: &str) -> Result<(), String> {
    allow(purpose, target, via)?;
    record(Entry { purpose: Some(purpose), target: host(target), via: via.to_string(), outcome: "sent".into(), ..Entry::default() });
    Ok(())
}

/// Appends one line to `outbound.jsonl`. Logging never fails the connection it describes.
pub fn record(mut entry: Entry) {
    if entry.at == 0 {
        entry.at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
    }
    if entry.surface.is_empty() {
        entry.surface = surface().to_string();
    }
    let Ok(line) = serde_json::to_string(&entry) else { return };
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = dir();
    let path = dir.join("outbound.jsonl");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > TRIM_AT) {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let keep = lines.len().saturating_sub(KEEP);
        let temp = dir.join("outbound.jsonl.tmp");
        if std::fs::write(&temp, lines[keep..].join("\n") + "\n").is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

/// Kinds of the `[KIND_n]` placeholders in a masked request ("EMAIL", "PERSON"…), sorted.
pub fn masked_kinds(text: &str) -> Vec<String> {
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| regex::Regex::new(r"\[([A-Z]+)_\d+\]").unwrap());
    let mut kinds: Vec<String> = pattern.captures_iter(text).map(|c| c[1].to_string()).collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// The newest `limit` entries, newest first.
pub fn recent(limit: usize) -> Vec<Entry> {
    let text = std::fs::read_to_string(dir().join("outbound.jsonl")).unwrap_or_default();
    let mut entries: Vec<Entry> = text.lines().rev().filter_map(|line| serde_json::from_str(line).ok()).take(limit).collect();
    entries.shrink_to_fit();
    entries
}

/// Tests of other crates: points the switch and the log at a folder of this test process, so
/// they neither read the person's local-only setting nor write to their log.
#[doc(hidden)]
pub fn isolate_for_tests() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("oh-network-test-{}", std::process::id()));
        std::env::set_var("OPEN_HARNESS_NETWORK_DIR", dir);
    });
}

/// Serializes tests that set `OPEN_HARNESS_NETWORK_DIR` (one process environment).
#[doc(hidden)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_only_refuses_and_logs_without_content() {
        let _lock = test_lock();
        let dir = std::env::temp_dir().join(format!("oh-network-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("OPEN_HARNESS_NETWORK_DIR", &dir);

        assert!(!local_only());
        connect(Purpose::Search, "https://www.bing.com/search?q=secret%20thing", "web_search").unwrap();
        set_local_only(true).unwrap();
        assert!(local_only());
        let error = allow(Purpose::Model, "gpt-oss:120b-cloud", "chat").unwrap_err();
        assert!(error.contains("chỉ chạy trên máy") && error.contains("gpt-oss:120b-cloud"), "{error}");
        set_local_only(false).unwrap();
        assert!(allow(Purpose::Model, "gpt-oss:120b-cloud", "chat").is_ok());
        std::fs::write(dir.join("network.json"), "{").unwrap();
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        assert!(local_only(), "a damaged setting is not off");
        set_local_only(false).unwrap();

        let log = recent(10);
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].outcome.as_str(), log[0].purpose), ("blocked", Some(Purpose::Model)));
        assert_eq!((log[1].outcome.as_str(), log[1].target.as_str()), ("sent", "www.bing.com"));
        let written = std::fs::read_to_string(dir.join("outbound.jsonl")).unwrap();
        assert!(!written.contains("secret"), "only the host is kept: {written}");

        std::env::remove_var("OPEN_HARNESS_NETWORK_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kinds_of_placeholders() {
        assert_eq!(masked_kinds("gửi [PERSON_1] và [EMAIL_2], lại [PERSON_1]; [link]"), ["EMAIL", "PERSON"]);
    }

    #[test]
    fn hosts_of_urls_and_names() {
        assert_eq!(host("https://user@api.openai.com:443/v1/chat?x=1"), "api.openai.com:443");
        assert_eq!(host("kimi-k2:cloud"), "kimi-k2:cloud");
    }
}
