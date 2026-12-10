//! Code agent: an existing file is read in this turn before it is edited or overwritten. Small
//! models guess a file's content and write edits that do not match (opencode also requires a
//! read before an edit).

use super::*;

pub(crate) struct ReadFirst;

impl Guard for ReadFirst {
    fn before_tool<'a>(&'a mut self, turn: &'a mut Turn<'_>, tool: &'a str, args: &'a Value) -> GuardFuture<'a, Check> {
        Box::pin(async move {
            if !matches!(tool, "edit" | "write_file") {
                return Check::Run;
            }
            let Some(root) = turn.workspace.as_deref() else { return Check::Run };
            let path = crate::agent::arg(args, "path");
            // Only a file that exists needs reading; a new one is created from nothing.
            let Ok(file) = crate::agent::workspace_path(root, "read_file", path) else { return Check::Run };
            let file = file.display().to_string().to_lowercase();
            let read = turn.steps.iter().any(|step| step["tool"] == "read_file" && step["status"] == "done"
                && step["args"]["path"].as_str().is_some_and(|p| p.to_lowercase() == file));
            if read {
                Check::Run
            } else {
                Check::Block(format!("Đọc tệp {path} bằng read_file trước khi sửa, rồi chép nguyên văn đoạn cần thay vào old_string."))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(root: &std::path::Path, steps: Vec<Value>, tool: &str, path: &str) -> Check {
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content) = (0u64, String::new());
        let mut turn = Turn {
            channel: &channel, run: "r", session: "s", sequence: &mut sequence, content: &mut content,
            client: reqwest::Client::new(), cap: 2000, question: "sửa lỗi hàm add".into(),
            web_search: false, thinks: false, messages: vec![], steps, seen: String::new(),
            intent: Default::default(), site: String::new(), user_url: None, open_before: vec![],
            wants_info: false, force_answer: false, nudged: false, refused: 0, workspace: Some(root.to_path_buf()),
        };
        let args = json!({"path": path, "old_string": "a - b", "new_string": "a + b"});
        tauri::async_runtime::block_on(ReadFirst.before_tool(&mut turn, tool, &args))
    }

    #[test]
    fn code_edits_need_a_read_first() {
        let base = std::env::temp_dir().join(format!("lim-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/a.py"), "a - b\n").unwrap();
        let root = crate::agent::workspace_root(base.to_str().unwrap()).unwrap();
        assert!(matches!(check(&root, vec![], "edit", "src/a.py"), Check::Block(reason) if reason.contains("read_file")));
        assert!(matches!(check(&root, vec![], "write_file", r"src\a.py"), Check::Block(_)));
        // A done read of that file (stored with the resolved path, as the session does).
        let read = json!({"tool": "read_file", "status": "done", "args": {"path": root.join("src").join("a.py").display().to_string()}});
        assert!(matches!(check(&root, vec![read.clone()], "edit", "src/a.py"), Check::Run));
        let failed = json!({"tool": "read_file", "status": "error", "args": read["args"].clone()});
        assert!(matches!(check(&root, vec![failed], "edit", "src/a.py"), Check::Block(_)));
        // New files need no read.
        assert!(matches!(check(&root, vec![], "edit", "src/new.py"), Check::Run));
        assert!(matches!(check(&root, vec![], "read_file", "src/a.py"), Check::Run));
        let _ = std::fs::remove_dir_all(base);
    }
}
