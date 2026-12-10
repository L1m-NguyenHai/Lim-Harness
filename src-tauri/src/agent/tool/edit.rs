//! edit: replace one exact piece of a file (after anomalyco/opencode's edit tool, MIT; no code
//! copied). The approval card shows the diff, computed before anything is written.

use super::*;
use crate::agent::arg;
use serde_json::Value;
use std::path::Path;

pub(crate) struct Edit;

/// Replaces `old` with `new` in `text`: exactly one match unless `all`. Line endings of `old` and
/// `new` follow the file's, so a CRLF file stays CRLF.
pub(crate) fn apply_edit(text: &str, old: &str, new: &str, all: bool) -> Result<String, String> {
    let crlf = text.contains("\r\n");
    let fit = |s: &str| {
        let s = s.replace("\r\n", "\n");
        if crlf { s.replace('\n', "\r\n") } else { s }
    };
    let (old, new) = (fit(old), fit(new));
    if old.is_empty() {
        return Err("old_string trống; chép nguyên văn đoạn cần thay.".into());
    }
    match text.matches(old.as_str()).count() {
        0 => Err(format!("Không tìm thấy đoạn cần sửa (old_string phải chép nguyên văn, kể cả khoảng trắng đầu dòng). Các dòng gần giống:\n{}", nearby(text, &old))),
        1 => Ok(text.replacen(old.as_str(), &new, 1)),
        _ if all => Ok(text.replace(old.as_str(), &new)),
        n => Err(format!("Đoạn cần sửa xuất hiện {n} chỗ; thêm vài dòng xung quanh cho khác nhau hoặc đặt replace_all=true.")),
    }
}

/// Up to five numbered lines of `text` most like `old`: those containing its first line, else
/// those sharing the most words with it.
fn nearby(text: &str, old: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let first = old.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let words: Vec<&str> = old.split_whitespace().collect();
    let mut picked: Vec<usize> = (0..lines.len()).filter(|&i| !first.is_empty() && lines[i].contains(first)).take(5).collect();
    if picked.is_empty() {
        let mut scored: Vec<(usize, usize)> = lines.iter().enumerate()
            .map(|(i, l)| (l.split_whitespace().filter(|w| words.contains(w)).count(), i))
            .filter(|(score, _)| *score > 0)
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        picked = scored.into_iter().take(5).map(|(_, i)| i).collect();
        picked.sort();
    }
    if picked.is_empty() {
        return "(không có dòng nào gần giống; hãy read_file trước)".into();
    }
    picked.iter().map(|&i| format!("{:>5}│ {}", i + 1, lines[i].trim_end_matches('\r'))).collect::<Vec<_>>().join("\n")
}

/// The changed lines between two texts: common first and last lines dropped, the rest as `- `
/// and `+ ` lines under `@@ dòng N`.
pub(crate) fn line_diff(before: &str, after: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().map(|l| l.trim_end_matches('\r')).collect(), after.lines().map(|l| l.trim_end_matches('\r')).collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out = vec![format!("@@ dòng {}", head + 1)];
    out.extend(a[head..a.len() - tail].iter().map(|l| format!("- {l}")));
    out.extend(b[head..b.len() - tail].iter().map(|l| format!("+ {l}")));
    out.join("\n")
}

fn read_text(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("Không đọc được {}: {e}", file.display()))?;
    if bytes.len() > 1_000_000 {
        return Err("Tệp lớn hơn 1 MB".into());
    }
    String::from_utf8(bytes).map_err(|_| "Tệp không phải văn bản UTF-8".into())
}

/// (current text, text after the edit); a missing file with an empty old_string is created.
fn plan(args: &Value) -> Result<(String, String), String> {
    let file = Path::new(arg(args, "path"));
    let old = args["old_string"].as_str().unwrap_or_default();
    let new = args["new_string"].as_str().ok_or("Thiếu new_string.")?;
    if old.is_empty() {
        if file.exists() {
            return Err(format!("Tệp {} đã có; đặt old_string là đoạn cần thay (đọc tệp trước).", file.display()));
        }
        return Ok((String::new(), new.to_string()));
    }
    let text = read_text(file)?;
    let after = apply_edit(&text, old, new, args["replace_all"].as_bool().unwrap_or(false))?;
    Ok((text, after))
}

impl Tool for Edit {
    fn name(&self) -> &'static str { "edit" }
    fn spec(&self) -> Value {
        function("edit", "Sửa tệp: thay đoạn old_string (chép nguyên văn từ read_file, không kèm số dòng) bằng new_string. old_string trống thì tạo tệp mới. Cần người dùng cho phép.",
            json!({"path":{"type":"string","description":"Đường dẫn tệp, ví dụ src/calc.py"},"old_string":{"type":"string","description":"Đoạn cũ, chép nguyên văn"},"new_string":{"type":"string","description":"Đoạn mới thay vào"},"replace_all":{"type":"boolean","description":"Thay mọi chỗ khớp"}}),
            &["path", "old_string", "new_string"])
    }
    fn title(&self, args: &Value) -> String { format!("Sửa tệp: {}", arg(args, "path")) }
    fn permission(&self, _args: &Value) -> &'static str { "edit" }
    fn resource(&self, args: &Value) -> String { arg(args, "path").to_string() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool { agent == "code" && workspace }
    fn in_workspace(&self) -> bool { true }
    fn prepare(&self, args: &Value, _workspace: Option<&Path>) -> Result<Value, String> {
        let (before, after) = plan(args)?;
        Ok(json!({"diff": line_diff(&before, &after)}))
    }
    fn run<'a>(&'a self, args: &'a Value, _ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            // Planned again: the file may have changed while the user decided.
            let (before, after) = plan(args)?;
            let file = Path::new(arg(args, "path"));
            super::files::write_file(file, &after)?;
            let verb = if before.is_empty() { "Đã tạo" } else { "Đã sửa" };
            Ok(format!("{verb} {}\n{}", file.display(), crate::agent::truncate(&line_diff(&before, &after), 1_500)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool::{Registry, ToolContext};
    use serde_json::json;

    #[test]
    fn edit_replaces_one_exact_match() {
        assert_eq!(apply_edit("a\nb\nc\n", "b\n", "B\n", false).unwrap(), "a\nB\nc\n");
        assert!(apply_edit("a\nb\n", "x", "y", false).unwrap_err().contains("Không tìm thấy"));
        assert!(apply_edit("b b", "b", "c", false).unwrap_err().contains("2 chỗ"));
        assert_eq!(apply_edit("b b", "b", "c", true).unwrap(), "c c");
    }

    #[test]
    fn edit_keeps_crlf_and_vietnamese() {
        let text = "dòng một\r\ndef add(a, b):\r\n    return a - b\r\nhết\r\n";
        let out = apply_edit(text, "    return a - b\n", "    return a + b\n", false).unwrap();
        assert_eq!(out, "dòng một\r\ndef add(a, b):\r\n    return a + b\r\nhết\r\n");
    }

    #[test]
    fn missing_text_error_shows_nearby_lines() {
        let err = apply_edit("def add(a, b):\n    return a - b\n", "return a-b", "x", false).unwrap_err();
        assert!(err.contains("2│     return a - b"), "{err}");
    }

    #[test]
    fn diff_marks_changed_lines() {
        assert_eq!(line_diff("a\nb\nc\n", "a\nB\nc\n"), "@@ dòng 2\n- b\n+ B");
        assert_eq!(line_diff("", "print(1)\n"), "@@ dòng 1\n+ print(1)");
    }

    #[test]
    fn edit_creates_files_and_prepares_a_diff() {
        let base = std::env::temp_dir().join(format!("lim-edit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("a.py"), "x = 1\ny = 2\n").unwrap();
        let root = crate::agent::workspace_root(base.to_str().unwrap()).unwrap();
        let resolved = |path: &str, old: &str, new: &str| {
            let file = crate::agent::workspace_path(&root, "edit", path).unwrap();
            json!({"path": file.display().to_string(), "old_string": old, "new_string": new})
        };
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 4000, workspace: Some(&root), agent: "code" };
        let run = |args: &serde_json::Value| tauri::async_runtime::block_on(Registry::builtin().run("edit", args, &ctx));
        let tool = Registry::builtin().get("edit").unwrap();
        // The diff is ready before approval, and nothing is written yet.
        let change = resolved("a.py", "y = 2", "y = 3");
        assert_eq!(tool.prepare(&change, Some(&root)).unwrap(), json!({"diff": "@@ dòng 2\n- y = 2\n+ y = 3"}));
        assert_eq!(std::fs::read_to_string(base.join("a.py")).unwrap(), "x = 1\ny = 2\n");
        assert!(tool.prepare(&resolved("a.py", "z = 9", "z"), Some(&root)).is_err(), "a failing edit is blocked before approval");
        run(&change).unwrap();
        assert_eq!(std::fs::read_to_string(base.join("a.py")).unwrap(), "x = 1\ny = 3\n");
        // An empty old_string creates a new file, never overwrites one.
        run(&resolved("new.py", "", "print(1)\n")).unwrap();
        assert_eq!(std::fs::read_to_string(base.join("new.py")).unwrap(), "print(1)\n");
        assert!(run(&resolved("a.py", "", "x")).unwrap_err().contains("đã có"));
        let _ = std::fs::remove_dir_all(base);
    }
}
