//! `open-harness memory` and recall for chat turns. The memory store is the same one the
//! desktop app uses (Obsidian vault or the app database, `crates/harness-memory`), unless the
//! CLI is pointed at another one with `memory use`. The CLI reads memories; it does not
//! write new ones on its own yet.
use crate::store::Store;
use harness_core::ollama::Ollama;
use harness_memory::{
    memory::{self, MemoryRecord},
    recall::{self, select_hits},
    vault::VaultHit,
};
use crate::tui::{Row, Tone};
use harness_store::chats::desktop_db;
use rusqlite::OptionalExtension;
use std::path::Path;

pub const HELP: &str = "\
Bộ nhớ (dùng chung với app desktop: vault Obsidian hoặc DB của app)
  open-harness memory status                 Đang dùng kho nào, bao nhiêu ghi nhớ
  open-harness memory list                   Liệt kê ghi nhớ đang dùng
  open-harness memory search \"câu hỏi\"       Xem ghi nhớ nào sẽ được đưa vào lượt chat
  open-harness memory show ID                Xem một ghi nhớ
  open-harness memory forget ID [--yes]      Thu hồi một ghi nhớ (không xoá lịch sử)
  open-harness memory use PATH|desktop|off   Chọn vault khác, theo app desktop, hoặc tắt
  open-harness memory proposals              Ghi nhớ agent ngoài (MCP) đề xuất, chờ duyệt
  open-harness memory accept|reject ID       Duyệt hoặc bỏ một đề xuất
";

/// Categories the desktop app's extraction uses.
pub const CATEGORIES: [&str; 3] = ["preference", "personal", "work"];

fn proposal(store: &Store, prefix: &str) -> Result<crate::store::Proposal, String> {
    let mut found = store.proposals()?.into_iter().filter(|p| p.id.starts_with(prefix));
    match (found.next(), found.next()) {
        (Some(p), None) if prefix.len() >= 4 => Ok(p),
        (Some(_), Some(_)) => Err("Nhiều đề xuất khớp; gõ thêm ký tự của ID.".into()),
        _ => Err("Không tìm thấy đề xuất (dùng ít nhất 4 ký tự đầu của ID).".into()),
    }
}

/// Writes an accepted proposal into the store as an active memory.
pub fn accept(store: &Store, target: &str, prefix: &str) -> Result<MemoryRecord, String> {
    let p = proposal(store, prefix)?;
    let source = memory::MemorySource {
        session_id: p.source.clone(),
        message_id: p.id.clone(),
        quote: p.content.chars().take(2000).collect(),
    };
    let record = memory::create(target, &p.title, &p.category, &p.content, &[source], &format!("proposal:{}", p.id))?.record;
    store.drop_proposal(&p.id)?;
    Ok(record)
}

/// Bytes of memory context per turn; the CLI chat context is 8192 tokens.
const BUDGET: usize = 6000;
const SETTING: &str = "memory_target";

/// The desktop app's memory target and whether it lets chats use memory, read-only.
fn desktop_target(db: &Path) -> Option<String> {
    let db = harness_store::open_read_only(db).ok()?;
    let setting = |key: &str| -> String {
        db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0)).optional().ok().flatten().unwrap_or_default()
    };
    let (vault, choice) = (setting("vault"), setting("memory_store"));
    let target = if choice == "obsidian" || (choice.is_empty() && !vault.is_empty()) {
        vault
    } else {
        memory::database_target(db.path().map(Path::new)?)
    };
    if target.is_empty() {
        return None;
    }
    // Same per-store switch as the app (memory:<sha256>): off there means off here.
    let key = format!("memory:{}", memory::hash(target.as_bytes()));
    let config: serde_json::Value = serde_json::from_str(&setting(&key)).unwrap_or_default();
    let off = config["enabled"] == false || config["useMemory"] == false;
    (!off || config.is_null()).then_some(target)
}

/// (target, where it came from), or None when memory is off or nothing is set up.
pub fn target(store: &Store) -> Result<Option<(String, &'static str)>, String> {
    match store.setting(SETTING)?.as_deref() {
        Some("off") => Ok(None),
        Some(path) => Ok(Some((path.to_string(), "CLI"))),
        None => Ok(desktop_db().filter(|db| db.is_file()).and_then(|db| desktop_target(&db)).map(|t| (t, "app desktop"))),
    }
}

/// Memories for this question, within the CLI's context budget. Errors only mean no memory.
pub async fn recall_for_turn(store: &Store, client: &reqwest::Client, query: &str) -> Option<(String, Vec<VaultHit>)> {
    let (target, _) = target(store).ok()??;
    let chosen = store.setting("memory_embedding_model").ok().flatten();
    let list = recall::recall(&Ollama::with_client(client), store, chosen.as_deref(), &target, query).await.ok()?;
    let (hits, _) = select_hits(&list, BUDGET);
    (!hits.is_empty()).then_some((target, hits))
}

/// After an answer: memories shown count as recalled, `[vault:N]` citations as cited.
pub fn note_usage(store: &Store, target: &str, hits: &[VaultHit], answer: &str) {
    let (recalled, cited) = recall::usage_from_answer(hits, answer);
    if !recalled.is_empty() {
        harness_memory::recall::Index::record_usage(store, target, &recalled, &cited);
    }
}

const NO_STORE: &str = "Bộ nhớ đang tắt hoặc chưa chọn kho. Mở app để chọn, hoặc chạy: open-harness memory use ĐƯỜNG-DẪN-VAULT";

/// `/memory`: the memories in use, as the chat prints them.
pub fn panel(store: &Store) -> Result<Vec<Row>, String> {
    let Some((target, _)) = target(store)? else {
        return Ok(vec![vec![(Tone::Muted, NO_STORE.into())]]);
    };
    let list = memory::list(&target)?;
    let mut rows = Vec::new();
    for record in list.records.iter().filter(|r| r.status == "active") {
        let pin = if record.pinned { "  ghim" } else { "" };
        rows.push(vec![
            (Tone::Muted, format!("{}  ", short(&record.id))),
            (Tone::Bold, record.title.clone()),
            (Tone::Muted, format!(" · {}{pin}", record.category)),
        ]);
        let content: String = record.content.chars().take(160).collect();
        rows.push(vec![(Tone::Plain, format!("          {}", content.replace('\n', " ")))]);
    }
    if rows.is_empty() {
        rows.push(vec![(Tone::Muted, "Chưa có ghi nhớ nào.".into())]);
    } else {
        rows.push(Vec::new());
        rows.push(vec![(Tone::Muted, "/memory show ID xem đủ · /memory forget ID thu hồi".into())]);
    }
    if !list.diagnostics.is_empty() {
        rows.push(vec![(Tone::Orange, format!("{} tệp trong kho bị lỗi, xem trong app.", list.diagnostics.len()))]);
    }
    Ok(rows)
}

/// `/memory show ID`.
pub fn panel_one(store: &Store, id: &str) -> Result<Vec<Row>, String> {
    let record = lookup(store, id)?;
    let state = if record.status == "active" { "" } else { " · đã thu hồi" };
    let mut rows = vec![
        vec![(Tone::Bold, record.title.clone()), (Tone::Muted, format!(" · {}{state}", record.category))],
        vec![(Tone::Muted, format!("{} · cập nhật {}", record.id, record.updated_at))],
        Vec::new(),
    ];
    rows.extend(record.content.lines().map(|line| vec![(Tone::Plain, line.to_string())]));
    Ok(rows)
}

pub fn lookup(store: &Store, id: &str) -> Result<MemoryRecord, String> {
    find(&target(store)?.ok_or(NO_STORE)?.0, id)
}

/// Retracts a memory the user confirmed in the chat; returns its title.
pub fn forget(store: &Store, id: &str) -> Result<String, String> {
    let (target, _) = target(store)?.ok_or(NO_STORE)?;
    let record = find(&target, id)?;
    if record.status != "active" {
        return Err("Ghi nhớ này đã được thu hồi.".into());
    }
    retract(&target, &record)?;
    Ok(record.title)
}

fn short(id: &str) -> &str {
    &id[..8.min(id.len())]
}

fn line(record: &MemoryRecord) -> String {
    let pin = if record.pinned { "📌 " } else { "" };
    let content: String = record.content.chars().take(90).collect();
    format!("{}  {pin}{} · {}\n    {}", &record.id[..8.min(record.id.len())], record.title, record.category, content.replace('\n', " "))
}

pub(crate) fn find(target: &str, prefix: &str) -> Result<MemoryRecord, String> {
    let list = memory::list(target)?;
    let mut found = list.records.into_iter().filter(|r| r.id.starts_with(prefix));
    match (found.next(), found.next()) {
        (Some(record), None) if prefix.len() >= 4 => Ok(record),
        (Some(_), Some(_)) => Err("Nhiều ghi nhớ khớp; gõ thêm ký tự của ID.".into()),
        _ => Err("Không tìm thấy ghi nhớ (dùng ít nhất 4 ký tự đầu của ID).".into()),
    }
}

/// Marks a memory retracted; its history stays in the store.
fn retract(target: &str, record: &MemoryRecord) -> Result<(), String> {
    memory::update(target, &record.id, &record.revision, &record.title, &record.category, &record.content, false, "retracted", &[], &format!("cli:{}", uuid::Uuid::new_v4())).map(|_| ())
}

pub async fn command(args: &[&str], root: &Path, client: &reqwest::Client) -> Result<u8, String> {
    let store = Store::open(root)?;
    let need = || -> Result<String, String> {
        target(&store)?.map(|(t, _)| t).ok_or_else(|| "Chưa có kho memory. Mở app desktop để chọn, hoặc: open-harness memory use ĐƯỜNG-DẪN-VAULT".into())
    };
    match args {
        ["--help" | "-h" | "help"] => {
            print!("{HELP}");
            Ok(0)
        }
        [] | ["status"] => {
            match target(&store)? {
                None => println!("Memory: tắt hoặc chưa chọn kho. {}", if store.setting(SETTING)?.as_deref() == Some("off") { "Bật lại: open-harness memory use desktop" } else { "Chọn: open-harness memory use ĐƯỜNG-DẪN" }),
                Some((target, source)) => {
                    let list = memory::list(&target)?;
                    let active = list.records.iter().filter(|r| r.status == "active").count();
                    let shown = if memory::is_database(&target) { "DB của app desktop".to_string() } else { target.clone() };
                    println!("Kho: {shown} (theo {source})");
                    println!("Ghi nhớ đang dùng: {active}{}", if list.diagnostics.is_empty() { String::new() } else { format!(" · {} tệp lỗi", list.diagnostics.len()) });
                    let embedding = recall::embedding_model(&Ollama::with_client(client), store.setting("memory_embedding_model")?.as_deref()).await;
                    println!("Tìm theo nghĩa: {}", embedding.map_or("tắt (chưa có model embedding)".into(), |m| format!("bật · {m}")));
                }
            }
            Ok(0)
        }
        ["list"] => {
            let list = memory::list(&need()?)?;
            let active: Vec<_> = list.records.iter().filter(|r| r.status == "active").collect();
            if active.is_empty() {
                println!("Chưa có ghi nhớ nào.");
            }
            for record in active {
                println!("{}", line(record));
            }
            Ok(0)
        }
        ["search", query @ ..] if !query.is_empty() => {
            let target = need()?;
            let query = query.join(" ");
            let chosen = store.setting("memory_embedding_model")?;
            let list = recall::recall(&Ollama::with_client(client), &store, chosen.as_deref(), &target, &query).await?;
            let (hits, truncated) = select_hits(&list, BUDGET);
            if hits.is_empty() {
                println!("Không có ghi nhớ liên quan.");
            }
            for (index, hit) in hits.iter().enumerate() {
                println!("[vault:{}] {}\n    {}", index + 1, hit.title, hit.excerpt.chars().take(120).collect::<String>());
            }
            if truncated {
                println!("… còn ghi nhớ khác nhưng vượt ngân sách context.");
            }
            Ok(0)
        }
        ["show", id] => {
            let record = find(&need()?, id)?;
            println!("{} · {} · {}{}", record.title, record.category, record.status, if record.pinned { " · ghim" } else { "" });
            println!("ID: {}\nCập nhật: {}\n\n{}", record.id, record.updated_at, record.content);
            Ok(0)
        }
        ["forget", id] | ["forget", id, "--yes"] => {
            let target = need()?;
            let record = find(&target, id)?;
            if record.status != "active" {
                return Err("Ghi nhớ này đã được thu hồi.".into());
            }
            println!("Thu hồi: {} · {}", record.title, record.content.chars().take(80).collect::<String>());
            if args.len() == 2 && !crate::privacy::confirm("Tiếp tục?")? {
                return Ok(1);
            }
            retract(&target, &record)?;
            println!("Đã thu hồi. Lịch sử của ghi nhớ vẫn được giữ trong kho.");
            Ok(0)
        }
        ["use", "off"] => {
            store.set_setting(SETTING, Some("off"))?;
            println!("CLI không dùng memory nữa.");
            Ok(0)
        }
        ["use", "desktop"] => {
            store.set_setting(SETTING, None)?;
            println!("CLI dùng kho memory của app desktop.");
            Ok(0)
        }
        ["use", path] => {
            let target = if memory::is_database(path) { path.to_string() } else { harness_memory::vault::validate_vault_path(path)? };
            memory::list(&target).map_err(|e| format!("Không mở được kho memory: {e}"))?;
            store.set_setting(SETTING, Some(&target))?;
            println!("CLI dùng kho: {target}");
            Ok(0)
        }
        ["proposals"] => {
            let list = store.proposals()?;
            if list.is_empty() {
                println!("Không có đề xuất nào.");
            }
            for p in list {
                println!("{}  {} · {} · từ {}\n    {}", &p.id[..8], p.title, p.category, p.source, p.content.chars().take(200).collect::<String>().replace('\n', " "));
            }
            Ok(0)
        }
        ["accept", id] => {
            let record = accept(&store, &need()?, id)?;
            println!("Đã thêm ghi nhớ {} · {}.", &record.id[..8], record.title);
            Ok(0)
        }
        ["reject", id] => {
            let p = proposal(&store, id)?;
            store.drop_proposal(&p.id)?;
            println!("Đã bỏ đề xuất {}.", p.title);
            Ok(0)
        }
        _ => Err(format!("Lệnh memory không hợp lệ.\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forget_finds_by_id_prefix_and_retracts() {
        let dir = std::env::temp_dir().join(format!("oh-cli-vault-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let vault = harness_memory::vault::validate_vault_path(dir.to_str().unwrap()).unwrap();
        memory::initialize(&vault).unwrap();
        let source = memory::MemorySource { session_id: "s".into(), message_id: "m".into(), quote: "Tôi dùng Rust".into() };
        let made = memory::create(&vault, "Ngôn ngữ", "preference", "Tôi dùng Rust", &[source], "op-1").unwrap().record;
        assert!(find(&vault, &made.id[..2]).is_err(), "too short");
        let record = find(&vault, &made.id[..6]).unwrap();
        retract(&vault, &record).unwrap();
        assert_eq!(memory::read(&vault, &made.id).unwrap().status, "retracted");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn follows_the_desktop_choice_and_its_off_switch() {
        let dir = std::env::temp_dir().join(format!("oh-cli-memory-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("harness.sqlite3");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        assert_eq!(desktop_target(&db), Some(memory::database_target(&db)));
        conn.execute("INSERT INTO settings VALUES('vault', ?1)", ["C:\\Vault"]).unwrap();
        assert_eq!(desktop_target(&db).as_deref(), Some("C:\\Vault"));
        let key = format!("memory:{}", memory::hash("C:\\Vault".as_bytes()));
        conn.execute("INSERT INTO settings VALUES(?1, '{\"enabled\":true,\"useMemory\":false,\"autoMemory\":true}')", [&key]).unwrap();
        assert_eq!(desktop_target(&db), None);
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }
}
