//! glob and grep for the code agent (after anomalyco/opencode's glob/grep tools, MIT; no code
//! copied), plus the project tree shown at the start of a code turn.

use super::*;
use crate::agent::{arg, workspace_path};
use harness_core::workspace::is_link;
use serde_json::Value;
use std::{fs, path::Path};

/// Folders glob, grep and the project tree never enter.
pub(crate) const SKIPPED_DIRS: [&str; 7] = [".git", "node_modules", "target", "dist", "build", ".venv", "__pycache__"];

fn skipped(entry: &walkdir::DirEntry) -> bool {
    let link = fs::symlink_metadata(entry.path()).is_ok_and(|m| is_link(&m));
    link || (entry.file_type().is_dir() && entry.depth() > 0 && SKIPPED_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()))
}

/// Every file and folder under `dir`, without the skipped folders and links.
pub(crate) fn walk(dir: &Path) -> impl Iterator<Item = walkdir::DirEntry> {
    walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_entry(|e| !skipped(e)).filter_map(Result::ok)
}

/// `path` relative to `root` with `/` separators.
fn relative(root: &Path, path: &Path) -> String {
    let text = path.strip_prefix(root).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    // A file searched on its own is named by its file name.
    if text.is_empty() { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { text }
}

/// The project folder `depth` levels deep, at most `max` entries, folders ending in `/`.
pub(crate) fn tree(root: &Path, depth: usize, max: usize) -> String {
    let entries: Vec<String> = walk(root)
        .filter(|e| e.depth() > 0 && e.depth() <= depth)
        .map(|e| format!("{}{}{}", "  ".repeat(e.depth() - 1), e.file_name().to_string_lossy(), if e.file_type().is_dir() { "/" } else { "" }))
        .collect();
    let more = entries.len().saturating_sub(max);
    let mut text = format!("Các tệp trong thư mục dự án:\n{}", entries.into_iter().take(max).collect::<Vec<_>>().join("\n"));
    if more > 0 {
        text.push_str(&format!("\n… còn {more} mục"));
    }
    text
}

/// A pattern without `/` matches the file name at any depth ("*.py"); with `/`, the path below the
/// searched folder ("src/*.py", "**/*.rs").
fn matches(pattern: &glob::Pattern, path: &str) -> bool {
    let options = glob::MatchOptions { case_sensitive: false, require_literal_separator: true, require_literal_leading_dot: false };
    if pattern.as_str().contains('/') {
        pattern.matches_with(path, options)
    } else {
        pattern.matches_with(path.rsplit('/').next().unwrap_or(path), options)
    }
}

/// The folder or file `path` names inside the workspace (the workspace when empty).
fn folder(args: &Value, ctx: &ToolContext<'_>) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let root = ctx.workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?;
    let path = arg(args, "path");
    // A file is searched too (qwen3.5:4b passed path=calc.py to grep).
    let target = workspace_path(root, "list_dir", path).or_else(|_| workspace_path(root, "read_file", path))?;
    Ok((root.to_path_buf(), target))
}

pub(crate) struct Code(pub &'static str);

impl Tool for Code {
    fn name(&self) -> &'static str { self.0 }
    fn spec(&self) -> Value {
        match self.0 {
            "glob" => function("glob", "Tìm tệp theo mẫu tên trong thư mục dự án, ví dụ pattern=\"*.py\" hoặc \"src/**/*.ts\".",
                json!({"pattern":{"type":"string","description":"Mẫu tên tệp, ví dụ *.py"},"path":{"type":"string","description":"Thư mục con để tìm; để trống là cả dự án"}}), &["pattern"]),
            _ => function("grep", "Tìm dòng chứa một đoạn chữ hoặc regex trong các tệp của dự án; trả về tệp:dòng: nội dung.",
                json!({"pattern":{"type":"string","description":"Chữ hoặc regex cần tìm, ví dụ def add"},"path":{"type":"string","description":"Thư mục con; để trống là cả dự án"},"include":{"type":"string","description":"Chỉ tìm trong tệp khớp mẫu, ví dụ *.py"}}), &["pattern"]),
        }
    }
    fn title(&self, args: &Value) -> String {
        format!("{}: {}", if self.0 == "glob" { "Tìm tệp" } else { "Tìm trong mã" }, arg(args, "pattern"))
    }
    fn permission(&self, _args: &Value) -> &'static str { "read" }
    fn resource(&self, args: &Value) -> String { arg(args, "path").to_string() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool {
        agent == "code" && workspace
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let (root, dir) = folder(args, ctx)?;
            let text = if self.0 == "glob" { glob_files(&root, &dir, arg(args, "pattern"))? } else { grep_files(&root, &dir, arg(args, "pattern"), arg(args, "include"))? };
            Ok(crate::agent::truncate(&text, ctx.cap))
        })
    }
}

/// Files under `dir` matching `pattern`, named relative to the project `root`.
fn glob_files(root: &Path, dir: &Path, pattern: &str) -> Result<String, String> {
    if pattern.is_empty() {
        return Err("Thiếu pattern, ví dụ *.py".into());
    }
    let compiled = glob::Pattern::new(pattern.trim_start_matches("./")).map_err(|e| format!("Mẫu {pattern} không hợp lệ: {e}"))?;
    let mut found: Vec<(std::time::SystemTime, String)> = walk(dir)
        .filter(|e| e.file_type().is_file())
        .filter(|e| matches(&compiled, &relative(dir, e.path())))
        .map(|e| (e.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH), relative(root, e.path())))
        .collect();
    if found.is_empty() {
        return Ok(format!("Không có tệp nào khớp {pattern}."));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let more = found.len().saturating_sub(200);
    let mut text = found.into_iter().take(200).map(|(_, p)| p).collect::<Vec<_>>().join("\n");
    if more > 0 {
        text.push_str(&format!("\n… còn {more} tệp"));
    }
    Ok(text)
}

/// Lines under `dir` matching `pattern`, as `file:line: text` with files relative to `root`.
fn grep_files(root: &Path, dir: &Path, pattern: &str, include: &str) -> Result<String, String> {
    if pattern.is_empty() {
        return Err("Thiếu pattern cần tìm.".into());
    }
    // Smart case; a pattern that is not a valid regex is searched as plain text ("add(").
    let case = if pattern.chars().any(char::is_uppercase) { "" } else { "(?i)" };
    let regex = regex::Regex::new(&format!("{case}{pattern}")).or_else(|_| regex::Regex::new(&format!("{case}{}", regex::escape(pattern)))).map_err(|e| e.to_string())?;
    let include = if include.is_empty() { None } else { Some(glob::Pattern::new(include).map_err(|e| format!("Mẫu {include} không hợp lệ: {e}"))?) };
    let (mut lines, mut more) = (Vec::new(), 0usize);
    for entry in walk(dir).filter(|e| e.file_type().is_file()) {
        let path = relative(root, entry.path());
        if include.as_ref().is_some_and(|p| !matches(p, &relative(dir, entry.path()))) || entry.metadata().map_or(true, |m| m.len() > 1_000_000) {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else { continue };
        if bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else { continue };
        for (number, line) in text.lines().enumerate() {
            if regex.is_match(line) {
                if lines.len() < 100 {
                    lines.push(format!("{path}:{}: {}", number + 1, line.trim().chars().take(200).collect::<String>()));
                } else {
                    more += 1;
                }
            }
        }
    }
    if lines.is_empty() {
        return Ok(format!("Không có dòng nào khớp {pattern}."));
    }
    let mut text = lines.join("\n");
    if more > 0 {
        text.push_str(&format!("\n… còn {more} dòng khớp"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool::{Registry, ToolContext};
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};

    /// A workspace with spaces and Vietnamese letters in its name, and folders to skip.
    fn workspace() -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("lim-code-{}", uuid::Uuid::new_v4()));
        let dir = base.join("dự án có dấu cách");
        for (path, text) in [
            ("src/a.py", "def add(a, b):\n    return a - b\n"),
            ("src/b.py", "print(add(1, 2))\n"),
            ("src/deep/deeper/deep.py", "x = 1\n"),
            ("node_modules/x.py", "add(\n"),
            (".git/config", "add(\n"),
        ] {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        std::fs::write(dir.join("bin.dat"), b"add(\0\0").unwrap();
        (base, crate::agent::workspace_root(dir.to_str().unwrap()).unwrap())
    }

    /// Runs a tool as the session does: `path` of workspace tools resolved first.
    fn run_as(root: &Path, agent: &str, tool: &str, mut args: Value) -> Result<String, String> {
        if Registry::builtin().get(tool).is_some_and(|t| t.in_workspace()) {
            let path = crate::agent::workspace_path(root, tool, args["path"].as_str().unwrap_or_default())?;
            args["path"] = json!(path.display().to_string());
        }
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 6000, workspace: Some(root), agent };
        tauri::async_runtime::block_on(Registry::builtin().run(tool, &args, &ctx))
    }

    fn globbed(root: &Path, pattern: &str) -> Vec<String> {
        let out = run_as(root, "code", "glob", json!({"pattern": pattern})).unwrap();
        let mut found: Vec<String> = out.lines().filter(|l| !l.starts_with("Không có")).map(String::from).collect();
        found.sort();
        found
    }

    #[test]
    fn glob_finds_files_and_skips_junk() {
        let (base, root) = workspace();
        // "*.py" (no slash) matches the file name at any depth; "src/*.py" one folder only.
        assert_eq!(globbed(&root, "*.py"), ["src/a.py", "src/b.py", "src/deep/deeper/deep.py"]);
        assert_eq!(globbed(&root, "src/*.py"), ["src/a.py", "src/b.py"]);
        assert_eq!(globbed(&root, "**/*.py").len(), 3);
        assert!(globbed(&root, "../*").is_empty());
        assert!(run_as(&root, "code", "glob", json!({"pattern": "*", "path": ".."})).is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn grep_reports_file_and_line() {
        let (base, root) = workspace();
        let out = run_as(&root, "code", "grep", json!({"pattern": r"add\("})).unwrap();
        assert!(out.contains("src/b.py:1: print(add(1, 2))") && out.contains("src/a.py:1: def add(a, b):"), "{out}");
        assert!(!out.contains("node_modules") && !out.contains("bin.dat") && !out.contains(".git"), "{out}");
        // An invalid regex is searched as plain text.
        assert!(run_as(&root, "code", "grep", json!({"pattern": "add(", "include": "*.py"})).unwrap().contains("src/b.py:1"));
        assert!(!run_as(&root, "code", "grep", json!({"pattern": "add", "include": "b.py"})).unwrap().contains("a.py"));
        assert!(run_as(&root, "code", "grep", json!({"pattern": "x", "path": "../"})).is_err());
        // A file or a sub-folder as `path` (qwen3.5:4b passed path=calc.py); paths stay relative
        // to the project, so they can be read as given.
        assert!(run_as(&root, "code", "grep", json!({"pattern": "return", "path": "src/a.py"})).unwrap().contains("src/a.py:2: return a - b"));
        assert!(run_as(&root, "code", "grep", json!({"pattern": "print", "path": "src"})).unwrap().contains("src/b.py:1:"));
        assert_eq!(run_as(&root, "code", "glob", json!({"pattern": "a.py", "path": "src"})).unwrap(), "src/a.py");
        assert_eq!(run_as(&root, "code", "glob", json!({"pattern": "*.py", "path": "src/a.py"})).unwrap(), "src/a.py");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn code_reads_files_by_lines() {
        let (base, root) = workspace();
        let out = run_as(&root, "code", "read_file", json!({"path": "src/a.py", "offset": 2, "limit": 1})).unwrap();
        // Numbers without padding (padded numbers were copied as indentation), paths relative to
        // the project folder.
        assert!(out.starts_with("src/a.py (dòng 2–2 / 2)") && out.lines().any(|l| l == "2│     return a - b"), "{out}");
        let first = run_as(&root, "code", "read_file", json!({"path": "src/a.py", "limit": 1})).unwrap();
        assert!(first.contains("còn 1 dòng") && first.contains("offset=2"), "{first}");
        let agent = run_as(&root, "agent", "read_file", json!({"path": "src/a.py"})).unwrap();
        assert!(agent.starts_with("Nội dung ") && !agent.contains('│'));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn tree_lists_two_levels_and_skips_junk() {
        let (base, root) = workspace();
        let t = tree(&root, 2, 100);
        assert!(t.contains("src/") && t.contains("  a.py") && t.contains("  deep/") && t.contains("bin.dat"), "{t}");
        assert!(!t.contains("node_modules") && !t.contains(".git") && !t.contains("deep.py"), "{t}");
        assert!(t.starts_with("Các tệp trong thư mục dự án:"), "{t}");
        let _ = std::fs::remove_dir_all(base);
    }
}
