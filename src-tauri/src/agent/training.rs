//! The contract between the app and `training/` (ignored by default). `training/harness.py` runs
//! the Code agent where the app cannot (Kaggle, Linux): the prompts and tool schemas it sends come
//! from `export_contract`, and `replay_tools` runs recorded calls with the real tools, so
//! `training/check_parity.py` can compare the results.
use crate::agent::agents::by_id;
use crate::agent::{file_tool, guards, relative_header, tool, workspace_path, workspace_root};
use serde_json::{json, Value};

/// LIM_TRAINING_CONTRACT=<file> cargo test --lib export_contract -- --ignored
#[test]
#[ignore = "Writes training/contract.json"]
fn export_contract() {
    let output = std::env::var("LIM_TRAINING_CONTRACT").expect("LIM_TRAINING_CONTRACT");
    let code = by_id("code");
    // The folder is written as Rust's {:?}; training/harness.py escapes its own folder the same way.
    let instructions = code.instructions(false, "WORKSPACE").unwrap();
    assert_eq!(instructions.matches("\"WORKSPACE\"").count(), 1);
    let avatar: Value = serde_json::from_str(include_str!("../../../plugins/avatar/plugin.json")).unwrap();
    let panel = &avatar["panel"];
    let cues: Vec<String> = serde_json::from_value(panel["cues"].clone()).unwrap();
    let contract = json!({
        "system_prompt": crate::storage::DEFAULT_SYSTEM_PROMPT,
        "code_instructions": instructions,
        "code_tools": code.tools(false, true, false, false),
        "chat_tools": by_id("chat").tools(false, false, false, false),
        "max_rounds": code.max_rounds,
        "files_reminder": crate::agent::FILES_REMINDER,
        "cues": cues,
        "feeling_prompt": crate::panels::feeling_prompt(panel["title"].as_str().unwrap(), &cues, panel["cueHint"].as_str().unwrap()),
    });
    std::fs::write(output, serde_json::to_string_pretty(&contract).unwrap() + "\n").unwrap();
}

/// Runs the calls of LIM_TRAINING_CASES (`[{"files": {path: text}, "calls": [{"tool", "args"}]}]`)
/// as the session does and writes what the model would read to LIM_TRAINING_RESULTS.
#[test]
#[ignore = "Used by training/check_parity.py"]
fn replay_tools() {
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(std::env::var("LIM_TRAINING_CASES").unwrap()).unwrap()).unwrap();
    let client = reqwest::Client::new();
    let mut results = Vec::new();
    for case in &cases {
        let dir = std::env::temp_dir().join(format!("lim-training-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for (path, text) in case["files"].as_object().unwrap() {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text.as_str().unwrap()).unwrap();
        }
        let root = workspace_root(dir.to_str().unwrap()).unwrap();
        let mut outputs = vec![json!(tool::code::tree(&root, 2, 100))];
        for call in case["calls"].as_array().unwrap() {
            let name = call["tool"].as_str().unwrap();
            let mut args = crate::agent::lenient_args(call["args"].clone());
            let found = tool::Registry::builtin().get(name).unwrap();
            let ready = if file_tool(name) {
                workspace_path(&root, name, args["path"].as_str().unwrap_or_default()).map(|p| args["path"] = json!(p.display().to_string()))
            } else {
                Ok(())
            };
            let result = ready.and_then(|()| found.prepare(&args, Some(&root))).and_then(|_| {
                let ctx = tool::ToolContext { client: &client, cap: case["cap"].as_u64().unwrap() as usize, workspace: Some(&root), agent: "code" };
                tauri::async_runtime::block_on(tool::Registry::builtin().run(name, &args, &ctx))
            });
            outputs.push(json!(relative_header(&root, &result.unwrap_or_else(|error| format!("Lỗi: {error}")))));
        }
        let blocks: Vec<usize> = case["answers"].as_array().into_iter().flatten().map(|a| guards::longest_block(a.as_str().unwrap())).collect();
        results.push(json!({"outputs": outputs, "blocks": blocks}));
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::write(std::env::var("LIM_TRAINING_RESULTS").unwrap(), serde_json::to_string_pretty(&results).unwrap()).unwrap();
}
