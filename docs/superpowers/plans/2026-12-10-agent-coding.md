# Agent coding — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a third agent "code" (Chat / Agent / Code) that reads, searches, edits files and runs PowerShell commands
inside the session workspace, usable with several local models (qwen3.5, qwen2.5-coder, llama3.2, granite4).

**Architecture:** Built on the opencode-style structure of `refactor/agent-opencode`: the agent is an `AgentInfo`
(tools, rules, limits), each new tool is one file in `agent/tool/` registered in `Registry::builtin`, permissions
come from rules, small-model checks are guards. Commands run through `powershell.exe` in a Windows Job Object so
the whole process tree dies on timeout or Stop.

**Tech Stack:** Rust (Tauri v2, tokio, serde_json, regex, walkdir, glob, windows-sys), React/TypeScript, Ollama.

**Spec:** `docs/superpowers/specs/2026-12-10-agent-coding-design.md`

## Global Constraints

- Tests: `cd src-tauri && cargo test --no-default-features --lib` (baseline 83 passed, 19 ignored); frontend
  `npx tsc --noEmit` from the repo root.
- Chat and Agent behave as before: their tools, prompts, sampling, 300 s turn limit, 10 rounds and memory
  extraction do not change. Existing tests stay green unchanged except where a task says to update a call site.
- Every path a file tool touches goes through `harness_core::workspace::workspace_path` (or a resolution of the
  same function) — no tool reads or writes outside the workspace.
- Commands: `powershell.exe -NoProfile -NonInteractive -Command`, working directory = workspace, stdin closed,
  `PYTHONIOENCODING=utf-8`, `PYTHONUTF8=1`, console output encoding UTF-8; timeout default 60 s, maximum 300 s; the
  whole process tree is killed on timeout and when the turn is dropped (Stop / turn limit).
- Code agent: turn limit 15 minutes not counting time waiting for approval; 25 rounds; temperature ≤ 0.3 and no
  `top_p`/`top_k`/`repeat_penalty`; no memory extraction after the turn; vault notes still injected.
- Default rules of the code agent: `("*","*",Allow)`, `("edit","*",Ask)`, `("shell","*",Ask)`.
- `glob`/`grep`/project tree skip exactly: `.git`, `node_modules`, `target`, `dist`, `build`, `.venv`,
  `__pycache__`; links are skipped.
- Vietnamese for tool descriptions, step titles, errors and UI; follow the existing style (short, with an example).
- A model without the "tools" capability in Code: the turn fails at once with
  `Model {model} chưa hỗ trợ gọi công cụ nên không dùng được chế độ Code. Hãy đổi sang model hỗ trợ: {list}.`
  (list = installed models whose `/api/show` capabilities contain "tools"; if none: `… Hãy cài một model hỗ trợ
  gọi công cụ, ví dụ qwen3.5:4b.`).
- Code without a workspace: the turn fails at once with
  `Chế độ Code cần thư mục dự án. Chọn thư mục làm việc trong Cài đặt.`
- Never add a Claude co-author line to commits.

## Review Focus

1. A file with CRLF line endings and Vietnamese text edited by `edit` keeps CRLF, UTF-8 and every other line
   byte-for-byte (test in Task 5).
2. A command that prints without end (e.g. 200 000 lines) returns within the cap with the **tail** kept and does not
   grow memory without bound (test in Task 6).
3. A command that waits for input (`python -c "input()"`) ends at once with an error instead of hanging until the
   timeout (test in Task 6).
4. A workspace path with spaces and Vietnamese letters works for `run_command`, `glob`, `grep` (tests in Tasks 4, 6).
5. Stop during a running command (the future is dropped) kills child **and grandchild** processes (test in Task 6).

---

### Task 1: The code agent and where tools are offered

**Files:**
- Modify: `src-tauri/src/agent/agents.rs`, `src-tauri/src/agent/tool/{mod,clock,web,browser,files}.rs`,
  `src-tauri/src/agent/prompt.rs`, `src-tauri/src/storage.rs`, `src-tauri/src/agent/live_tests.rs` (call site),
  `src-tauri/src/agent/session.rs` (test call sites only)

**Interfaces:**
- Produces:
  - `InferenceSettings.code_mode: bool` (serde `codeMode`, default false).
  - `pub struct AgentInfo { id: &'static str, guards: bool, rules: Vec<Rule>, max_rounds: usize, turn_limit: Duration, extract_memory: bool }`
  - `pub fn by_id(id: &str) -> AgentInfo` ("chat" | "agent" | "code"; anything else → chat) and
    `pub fn select(settings: &InferenceSettings) -> AgentInfo` (code_mode → code, else agent_mode → agent, else chat).
  - `Tool::offered(&self, agent: &str, web: bool, workspace: bool) -> bool` (agent id instead of bool).
  - `turn_tools(agent: &str, web: bool, workspace: bool) -> Value`; `Registry::offered(agent: &str, …)`.
  - `pub fn code_instructions(web: bool, workspace: &str) -> String` in `prompt.rs`.
  - `permission::code_defaults() -> Vec<Rule>`.

- [ ] **Step 1: Write the failing tests** in `agents.rs`:

```rust
#[test]
fn code_agent_has_its_tools_rules_and_limits() {
    let code = by_id("code");
    assert_eq!(names(code.tools(false, true)), ["current_time", "list_dir", "read_file", "write_file", "delete_file"]);
    assert_eq!(names(code.tools(true, true)), ["current_time", "web_search", "fetch_url", "list_dir", "read_file", "write_file", "delete_file"]);
    assert!(!code.guards && !code.extract_memory);
    assert_eq!((code.max_rounds, code.turn_limit.as_secs()), (25, 900));
    let agent = by_id("agent");
    assert_eq!((agent.max_rounds, agent.turn_limit.as_secs(), agent.extract_memory), (10, 300, true));
    assert_eq!(permission::evaluate(&code.rules, "shell", "cargo test"), permission::Effect::Ask);
    assert!(code.instructions(false, "D:/x").unwrap().contains("D:/x"));
}

#[test]
fn settings_pick_the_agent() {
    let mut s = crate::storage::InferenceSettings::default();
    assert_eq!(select(&s).id, "chat");
    s.agent_mode = true;
    assert_eq!(select(&s).id, "agent");
    s.code_mode = true;
    assert_eq!(select(&s).id, "code");
}
```
Update existing tests to the new API: `select(true)` → `by_id("agent")`, `select(false)` → `by_id("chat")`,
`turn_tools(true|false, …)` → `turn_tools("agent"|"chat", …)` (`tool/mod.rs`, `live_tests.rs`, `session.rs`
tests); `each_tool_declares_where_it_is_offered` iterates agent ids `["chat","agent","code"]`.

- [ ] **Step 2: Run to verify failure** — `cargo test --no-default-features --lib agents` → compile errors
  (`by_id`, `code_mode` missing).

- [ ] **Step 3: Implement.** `offered` per tool: Clock true; Web `web` (any agent); Browser `agent == "agent" && (…as now)`;
  Files `agent != "chat" && workspace`. `AgentInfo::tools` passes `self.id`; `instructions` returns
  `instructions(..)` for "agent", `code_instructions(..)` for "code", None for chat. Code instructions (Vietnamese, ≤ 6
  sentences): project folder path; relative paths; read before editing; edit with `edit` copying `old_string` exactly
  instead of rewriting the file; run tests/commands with `run_command` to check; edits and commands need approval,
  stop if denied; answer briefly what was done. Limits: chat/agent `max_rounds = crate::agent::MAX_STEPS`,
  `turn_limit = 300 s`, `extract_memory = true`; code 25, 900 s, false.

- [ ] **Step 4: Verify** — `cargo test --no-default-features --lib` → all pass (85 passed).

- [ ] **Step 5: Commit** — `git commit -m "agent: code agent definition"`

---

### Task 2: Runtime wiring for the code agent

**Files:**
- Modify: `src-tauri/src/runtime/turn.rs`, `src-tauri/src/runtime/mod.rs` (Runtime field), `src-tauri/src/agent/session.rs`,
  `src-tauri/src/agent/agents.rs`

**Interfaces:**
- Consumes: Task 1 `select`, `AgentInfo` fields.
- Produces:
  - `AgentInfo::sampling(&self, options: &mut Value)` — code: remove `top_p`, `top_k`, `repeat_penalty`, set
    `temperature = min(temperature, 0.3)`; others unchanged.
  - `pub(crate) async fn with_turn_limit<F: Future>(limit: Duration, waited: impl Fn() -> Duration, fut: F) -> Option<F::Output>`
    in `runtime/turn.rs`: None when `limit + waited()` has elapsed before `fut` finishes (re-checks `waited()` at
    each deadline).
  - `Runtime.approval_wait: Mutex<HashMap<String, Duration>>` keyed by run id; `PendingApproval` adds the time it
    lived to its run's entry on drop (`PendingApproval { runtime, id, run, started: Instant }`); the turn removes its
    entry when it ends.
  - `pub(crate) async fn tool_models(runtime: &Runtime) -> Vec<String>` — installed models with "tools".

- [ ] **Step 1: Write the failing tests**:

```rust
// agents.rs
#[test]
fn code_sampling_is_steady() {
    let mut o = serde_json::json!({"temperature":0.7,"top_p":0.9,"top_k":40,"repeat_penalty":1.1,"num_ctx":8192});
    by_id("code").sampling(&mut o);
    assert_eq!(o, serde_json::json!({"temperature":0.3,"num_ctx":8192}));
    let mut same = serde_json::json!({"temperature":0.7,"top_p":0.9});
    by_id("agent").sampling(&mut same);
    assert_eq!(same, serde_json::json!({"temperature":0.7,"top_p":0.9}));
}
// runtime/turn.rs
#[test]
fn turn_limit_does_not_count_waiting() {
    use std::time::Duration;
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    let slow = rt.block_on(with_turn_limit(Duration::from_millis(50), || Duration::ZERO, tokio::time::sleep(Duration::from_millis(300))));
    assert!(slow.is_none());
    let waited = rt.block_on(with_turn_limit(Duration::from_millis(50), || Duration::from_millis(400), tokio::time::sleep(Duration::from_millis(150))));
    assert!(waited.is_some());
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test --no-default-features --lib sampling turn_limit` → compile errors.

- [ ] **Step 3: Implement**
  - `turn.rs` `run_turn` (the spawned function around line 246): `let agent = select(&settings)`; replace
    `timeout(300 s, …)` with `with_turn_limit(agent.turn_limit, || waited(run), …)`; message on timeout
    `Lượt chạy vượt quá {N} phút và đã dừng.` (N = 5 for chat/agent — same text as today — 15 for code); pass
    `memory_target` to `finish_turn` only when `agent.extract_memory` (else `None`); remove the run's
    `approval_wait` entry at the end.
  - `generate`: `let agent = select(settings)`; after building `options` call `agent.sampling(&mut options)`; before the
    tools check: code without workspace → Err (Global Constraints text); `agent.id != "chat" && !tools_capable` →
    agent keeps today's message, code uses the Code message with `tool_models`.
  - `session.rs`: workspace when `agent.id != "chat"` (was `settings.agent_mode`); loop bound `agent.max_rounds`
    instead of `MAX_STEPS`.

- [ ] **Step 4: Verify** — full suite passes (87 passed).

- [ ] **Step 5: Commit** — `git commit -m "runtime: code agent limits, sampling and memory"`

---

### Task 3: Lenient arguments for many models

**Files:**
- Modify: `src-tauri/src/agent/repair.rs`, `src-tauri/src/agent/session.rs`, `src-tauri/src/agent/tests.rs`

**Interfaces:**
- Produces: `pub fn lenient_args(args: Value) -> Value` in `repair.rs`: unwraps `{"type":…,"value":X}` → X at the
  top level; renames keys (`file_path`/`filepath`/`file`/`filename` → `path`; `old_text`/`oldText`/`old`/`search` →
  `old_string`; `new_text`/`newText`/`new`/`replace` → `new_string`; `cmd` → `command`) only when the target key is
  absent; numeric strings for `offset`/`limit`/`timeout` → numbers. Session applies it for `agent.id == "code"` right
  after `arguments(&call)`.

- [ ] **Step 1: Write the failing tests** (`agent/tests.rs`):

```rust
#[test]
fn coder_models_calls_are_understood() {
    // qwen2.5-coder:3b on 10/12, as text with the value nested in a schema-like object.
    let calls = crate::agent::calls_from_text(r#"{"name": "read_file", "arguments": {"path": {"type": "string", "value": "calc.py"}}}"#);
    assert_eq!(calls.len(), 1);
    let args = crate::agent::lenient_args(crate::agent::arguments(&calls[0]));
    assert_eq!(args, serde_json::json!({"path": "calc.py"}));
    let renamed = crate::agent::lenient_args(serde_json::json!({"file_path": "a.py", "old_text": "x", "new_text": "y", "limit": "20"}));
    assert_eq!(renamed, serde_json::json!({"path": "a.py", "old_string": "x", "new_string": "y", "limit": 20}));
    let kept = crate::agent::lenient_args(serde_json::json!({"path": "a.py", "file_path": "b.py"}));
    assert_eq!(kept["path"], "a.py");
    assert!(crate::agent::calls_from_text("```json\n{\"name\": \"no_such_tool\", \"arguments\": {}}\n```").is_empty());
    assert_eq!(crate::agent::calls_from_text("<tool_call>{\"name\": \"read_file\", \"arguments\": {\"path\": \"a\"}}</tool_call>").len(), 1);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test --no-default-features --lib coder_models` → `lenient_args` not found.
- [ ] **Step 3: Implement** `lenient_args`; call it in `session.rs` for the code agent.
- [ ] **Step 4: Verify** — full suite passes.
- [ ] **Step 5: Commit** — `git commit -m "agent: accept coder models' argument shapes"`

---

### Task 4: read_file by lines, glob, grep

**Files:**
- Create: `src-tauri/src/agent/tool/code.rs`
- Modify: `src-tauri/src/agent/tool/{mod,files}.rs`, `src-tauri/src/agent/tools_impl.rs`, `src-tauri/src/agent/session.rs`,
  `src-tauri/Cargo.toml` (`walkdir = "2"`, `glob = "0.3"` — already in the lock file)

**Interfaces:**
- Produces:
  - `ToolContext.agent: &'a str`; `crate::agent::run(client, tool, args, cap, workspace, agent: &str)` (all call sites
    pass the agent id; `app_runs` passes `"agent"`).
  - `pub(crate) const SKIPPED_DIRS: [&str; 7]` and `pub(crate) fn walk(root: &Path, dir: &Path) -> impl Iterator<Item = walkdir::DirEntry>`
    (skips SKIPPED_DIRS and links) in `tool/code.rs`.
  - `pub(crate) fn tree(root: &Path, depth: usize, max: usize) -> String` (used by Task 7).
  - Tools `glob { pattern, path? }` and `grep { pattern, path?, include? }`: `permission` "read", `offered` =
    `agent == "code" && workspace`, not `in_workspace` (they resolve `path` themselves with
    `workspace_path(root, "list_dir", path)`). Registered after `delete_file`.
  - `read_file` for agent "code": args `offset` (1-based, default 1), `limit` (default 400); output
    `{path} (dòng {a}–{b} / {total})` then lines `format!("{n:>5}│ {line}")`, then `… còn {k} dòng, đọc tiếp với offset={b+1}`
    when more remain. Other agents: unchanged output. The `read_file` spec gains optional `offset`/`limit` (one spec
    for every agent; only the code agent uses them).

- [ ] **Step 1: Write the failing tests** (`tool/code.rs`), in a temp workspace named `"dự án có dấu cách"` containing
  `src/a.py` (`def add(a, b):\n    return a - b\n`), `src/b.py` (`print(add(1, 2))\n`), `node_modules/x.py`,
  `.git/config`, `bin.dat` (bytes with `\0`):

```rust
#[test]
fn glob_finds_files_and_skips_junk() {
    // "*.py" (no slash) matches the file name at any depth; "src/*.py" is relative to the workspace.
    assert_eq!(sorted(glob_in(&root, "*.py")), ["src/a.py", "src/b.py"]);
    assert_eq!(sorted(glob_in(&root, "src/*.py")), ["src/a.py", "src/b.py"]);
    assert!(glob_in(&root, "../*").is_err() || glob_in(&root, "../*").unwrap().is_empty());
}
#[test]
fn grep_reports_file_and_line() {
    let out = run_tool(&root, "grep", json!({"pattern": "add\\("})).unwrap();
    assert!(out.contains("src/b.py:1: print(add(1, 2))"));
    assert!(!out.contains("node_modules") && !out.contains("bin.dat"));
    assert!(run_tool(&root, "grep", json!({"pattern": "add(", "include": "*.py"})).unwrap().contains("src/b.py:1"), "an invalid regex is searched literally");
    assert!(run_tool(&root, "grep", json!({"pattern": "x", "path": "../"})).is_err());
}
#[test]
fn code_reads_files_by_lines() {
    let out = run_tool_as(&root, "code", "read_file", json!({"path": "src/a.py", "offset": 2, "limit": 1})).unwrap();
    assert!(out.contains("(dòng 2–2 / 2)") && out.contains("    2│     return a - b"));
    let agent = run_tool_as(&root, "agent", "read_file", json!({"path": "src/a.py"})).unwrap();
    assert!(agent.starts_with("Nội dung ") && !agent.contains('│'));
}
```
(`run_tool_as` resolves `path` with `workspace_path` like the session does for `in_workspace` tools, then calls
`Registry::builtin().run`; `glob_in`/`sorted` are test helpers in the same module.)

- [ ] **Step 2: Run to verify failure** — compile errors (`glob`, `grep`, `ToolContext.agent`).
- [ ] **Step 3: Implement.** glob: `glob::Pattern` with `MatchOptions { require_literal_separator: true, .. }` on
  `/`-separated relative paths; pattern without `/` → match file name; sort by modified time (newest first), max 200,
  output one relative path per line or `Không có tệp nào khớp {pattern}.`. grep: `regex::Regex` (smart case: `(?i)` when
  the pattern has no uppercase), invalid → `regex::escape`; skip files > 1 MB or with `\0` in the first 8 KB; output
  `{rel}:{line}: {text ≤ 200 chars}`, max 100 lines, then `… còn {k} dòng khớp`. Titles: `Tìm tệp: {pattern}`,
  `Tìm trong mã: {pattern}`.
- [ ] **Step 4: Verify** — full suite passes; update `registry_keeps_tool_order` with `glob`, `grep` appended.
- [ ] **Step 5: Commit** — `git commit -m "agent: glob, grep and line reads for the code agent"`

---

### Task 5: edit, with a diff in the approval card

**Files:**
- Create: `src-tauri/src/agent/tool/edit.rs`
- Modify: `src-tauri/src/agent/tool/mod.rs`, `src-tauri/src/agent/session.rs`, `crates/harness-core/src/workspace.rs`

**Interfaces:**
- Produces:
  - `Tool::prepare(&self, args: &Value, workspace: Option<&Path>) -> Result<Value, String>` (default `Ok(Value::Null)`):
    called by the session after path resolution and before the permission check; `Err` blocks the call (no
    approval asked), an object is merged into `args` for the approval card (like `page` today).
  - Tool `edit { path, old_string, new_string, replace_all? }`: `permission` "edit", `resource` = path,
    `in_workspace` true, `offered` = `agent == "code" && workspace`. Registered after `read_file`.
  - `pub(crate) fn apply_edit(text: &str, old: &str, new: &str, all: bool) -> Result<String, String>` and
    `pub(crate) fn line_diff(before: &str, after: &str) -> String` in `edit.rs`.
  - `workspace_path` accepts a missing last component for `"edit"` as for `"write_file"`.

- [ ] **Step 1: Write the failing tests** (`edit.rs`):

```rust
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
}
#[test]
fn edit_creates_a_file_from_empty_old_string_and_prepares_a_diff() { /* temp workspace: edit with old_string ""
    on new.py creates it; on an existing file with old_string "" → Err "đã có"; prepare() on a.py returns
    {"diff": "@@ dòng 2\n- …\n+ …"} without changing the file */ }
```

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement.** Matching: normalize `\r\n`→`\n` in `old`/`new`; if the file has `\r\n`, search/replace with
  their `\r\n` forms. Not found → `Không tìm thấy đoạn cần sửa trong {path}. Các dòng gần giống:\n{≤5 numbered lines}`
  (lines containing the first non-empty trimmed line of `old`, else most shared words); more than one without
  `replace_all` → `Đoạn cần sửa xuất hiện {n} chỗ; thêm vài dòng xung quanh cho khác nhau hoặc đặt replace_all=true.`
  Write with the existing `files::write_file`. `line_diff`: common leading/trailing lines removed, rest shown as `- `/`+ `
  lines under `@@ dòng {first changed line}`. Session: call `prepare` (merge object into `args`); title `Sửa tệp: {path}`.
- [ ] **Step 4: Verify** — full suite passes; `each_tool_declares_where_it_is_offered` in-workspace list gains `edit`.
- [ ] **Step 5: Commit** — `git commit -m "agent: edit tool with diff preview"`

---

### Task 6: run_command

**Files:**
- Create: `src-tauri/src/agent/tool/shell.rs`
- Modify: `src-tauri/src/agent/tool/mod.rs`, `src-tauri/src/searxng.rs` (only if `job` needs `pub(crate)` items exposed)

**Interfaces:**
- Consumes: `crate::searxng::job::{create, assign, close}` (Windows), Task 5 `Tool::prepare`.
- Produces: tool `run_command { command, timeout? }`: `permission` "shell", `resource` = command, `offered` =
  `agent == "code" && workspace`; `prepare` → `{"cwd": <workspace>, "warning": "Lệnh có đường dẫn ra ngoài thư mục dự án"}`
  (warning only when `reaches_outside(command)`), or `Err` for an empty command or the file-name hint.
  `pub(crate) fn reaches_outside(command: &str) -> bool`; `pub(crate) async fn run_command(root: &Path, command: &str, timeout: Duration, cap: usize) -> Result<String, String>`.

- [ ] **Step 1: Write the failing tests** (`shell.rs`, temp workspace `"lệnh có dấu cách"`):

```rust
#[test]
fn reports_exit_code_and_utf8_output() {
    let out = block_on(run_command(&root, "python -c \"print('xin chào')\"; exit 3", secs(30), 4000)).unwrap();
    assert!(out.contains("Mã thoát: 3") && out.contains("xin chào"), "{out}");
}
#[test]
fn input_prompts_do_not_hang() {
    let started = Instant::now();
    let _ = block_on(run_command(&root, "python -c \"input()\"", secs(30), 4000));
    assert!(started.elapsed() < secs(10));
}
#[test]
fn endless_output_keeps_the_tail_within_cap() {
    let out = block_on(run_command(&root, "1..200000 | ForEach-Object { \"dòng $_\" }", secs(60), 3000)).unwrap();
    assert!(out.len() <= 3500 && out.contains("dòng 200000"));
}
#[test]
fn timeout_and_drop_kill_the_process_tree() {
    // The child starts a grandchild, writes its pid, then sleeps.
    let cmd = "$p = Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 60' -PassThru -WindowStyle Hidden; Set-Content pid.txt $p.Id; Start-Sleep 60";
    let out = block_on(run_command(&root, cmd, secs(3), 4000)).unwrap_err();
    assert!(out.contains("dừng sau 3 giây"));
    assert!(!alive(read_pid(&root)));
    // Dropped (Stop button): same.
    let _ = block_on(tokio::time::timeout(secs(3), run_command(&root, cmd, secs(60), 4000)));
    assert!(!alive(read_pid(&root)));
}
#[test]
fn outside_paths_are_flagged_and_file_names_redirected() {
    for c in [r"Get-Content C:\Windows\win.ini", r"cd ..\other", r"type \\server\share\a", "ls ~/x", "echo $env:USERPROFILE"] { assert!(reaches_outside(c), "{c}"); }
    for c in ["python -m unittest", "cargo test", "node a.js"] { assert!(!reaches_outside(c), "{c}"); }
    // run_command "calc.py" (llama3.2:3b reading a file) → hint, before any approval.
    assert!(prepare_in(&root_with("calc.py"), json!({"command": "calc.py"})).unwrap_err().contains("read_file"));
}
```
(`alive(pid)` via `tasklist /FI "PID eq {pid}" /NH`; helpers live in the test module.)

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement.** `tokio::process::Command::new("powershell.exe")` with args `-NoProfile -NonInteractive
  -Command "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; {command}"`,
  `current_dir(root)`, env `PYTHONIOENCODING=utf-8`, `PYTHONUTF8=1`, stdin null, stdout/stderr piped,
  `CREATE_NO_WINDOW`, `kill_on_drop(true)`; assign to a Job Object held by a guard whose `Drop` calls `job::close`
  (KILL_ON_JOB_CLOSE). Read both pipes concurrently into ring buffers keeping the last `cap` bytes each (cut on a
  char boundary). Output `Mã thoát: {code}\n{stdout}` plus `\n--- stderr ---\n{stderr}` when non-empty; `(đã bỏ phần đầu)`
  when cut. Timeout → `Err("Lệnh bị dừng sau {n} giây.")` after the tree is killed. Timeout arg clamped to 1..=300,
  default 60. Title `Chạy lệnh: {command}`. File-name hint: the trimmed command has no spaces, names an existing file in
  the workspace, extension not `.ps1/.bat/.cmd/.exe` → `Err("{name} là tệp, không phải lệnh. Muốn xem nội dung thì dùng read_file với path=\"{name}\"; muốn chạy script Python thì dùng lệnh python {name}.")`.
  Code agent rule `shell` asks (Task 1); the existing `agent_has_no_unrestricted_terminal` test stays green.
- [ ] **Step 4: Verify** — full suite passes.
- [ ] **Step 5: Commit** — `git commit -m "agent: run_command in PowerShell with a job object"`

---

### Task 7: Read before edit, project tree at turn start

**Files:**
- Create: `src-tauri/src/agent/guards/read_first.rs`
- Modify: `src-tauri/src/agent/guards/mod.rs` (`Turn.workspace: Option<PathBuf>`, `all()`), `src-tauri/src/agent/session.rs`,
  `src-tauri/src/agent/prompt.rs` (title `project_tree` → `Xem thư mục dự án`)

**Interfaces:**
- Consumes: Task 4 `tree`, Task 5 `edit`.
- Produces: guard `ReadFirst` in `guards::all` for `agent.id == "code"` (code gets duplicate, grounding, read_first);
  `before_tool` for `edit`/`write_file`: if `workspace_path(root, "read_file", path)` resolves (file exists) and no step
  in `turn.steps` is a done `read_file` whose `args.path` equals that resolved path (case-insensitive on Windows) →
  `Check::Block("Đọc tệp {path} bằng read_file trước khi sửa.")`. Session: for the code agent with no steps yet, push a
  done step `project_tree` (`tree(root, 2, 100)`) and the matching assistant tool_call + tool message, like `current_time`.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test]
fn code_edits_need_a_read_first() { /* Turn with workspace containing a.py: edit a.py blocked; after pushing a done
   read_file step for the resolved a.py, Run; edit new.py (missing) Run */ }
#[test]
fn guards_follow_agent() { /* existing test: chat 2, agent 6, + code 3 */ }
#[test]
fn tree_lists_two_levels_and_skips_junk() {
    let t = tree(&root, 2, 100);
    assert!(t.contains("src/") && t.contains("  a.py") && !t.contains("node_modules") && !t.contains("deep.py"));
}
```
- [ ] **Step 2: Run to verify failure.**
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Verify** — full suite passes.
- [ ] **Step 5: Commit** — `git commit -m "agent: read before edit, project tree for code turns"`

---

### Task 8: Frontend — Code mode and approval cards

**Files:**
- Modify: `src/core.ts`, `src/App.tsx`, `src/InferencePanel.tsx`, `src/AgentSteps.tsx`, `src/console.css`

**Interfaces:**
- Consumes: settings field `codeMode`; step args `diff`, `cwd`, `warning`.
- Produces: mode select value `codeMode ? "code" : agentMode ? "agent" : "chat"`; onChange saves
  `{agentMode: v === "agent", codeMode: v === "code"}`; placeholder in Code `Giao việc lập trình trong thư mục dự án…`;
  under the composer in Code a line `Thư mục dự án: {path}` or `Chưa chọn thư mục dự án — chọn trong Cài đặt` (button
  opening Settings); approval card: `edit` shows `args.diff` lines colored (`-` ochre, `+` green, class
  `diff-del`/`diff-add`); `run_command` shows the command, `(thư mục {cwd})` and the warning line with an alert icon;
  icons: `glob`/`grep` Search, `edit` PenLine, `run_command` SquareTerminal.

- [ ] **Step 1:** Implement; `AgentConnections` shows only for agent (unchanged).
- [ ] **Step 2: Verify** — `npx tsc --noEmit` → no errors; `npm run build` → succeeds.
- [ ] **Step 3: Commit** — `git commit -m "ui: Code mode and approval cards with diff and command"`

---

### Task 9: Smoke on several models

**Files:**
- Modify: `src-tauri/src/agent/smoke.rs`

**Interfaces:**
- Produces: env `LIM_AGENT_SMOKE_AGENT=code` (sets `code_mode`, `web_search=false`), `LIM_AGENT_SMOKE_WORKSPACE=<dir>`,
  `LIM_AGENT_SMOKE_APPROVE=1` (approve instead of deny); the log lists each step's args `command`/`path`.

- [ ] **Step 1:** Implement the env options; `cargo test --no-default-features --lib` still passes; `cargo build --no-default-features`.
- [ ] **Step 2:** Sample project in the scratchpad (fresh copy per model): `calc.py` (`add` returns `a - b`, `multiply`
  correct), `test_calc.py` (unittest for add and multiply). Prompts in one session:
  1. `chạy test bằng python -m unittest` 2. `sửa lỗi hàm add rồi chạy lại test` 3. `thêm hàm subtract vào calc.py kèm test rồi chạy test`
  4. `hàm add được gọi ở những đâu?` 5. `tạo tệp hello.py in ra "xin chào" rồi chạy nó`.
  Then a separate run with `LIM_AGENT_SMOKE_APPROVE=0` and prompt 2 (denial → no retry).
- [ ] **Step 3:** Run for qwen3.5:4b, qwen2.5-coder:3b, llama3.2:3b, granite4:3b (only when the user is not running
  turns). Judge each task from the log and the files: tests pass at the end, `add` fixed via `edit`, subtract + test
  added and green, grep answer names `test_calc.py`, hello.py prints `xin chào`. Record per model; no threshold.
- [ ] **Step 4:** Fix what the runs show (each fix with a failing unit test first), re-run the affected model.
- [ ] **Step 5: Commit** — `git commit -m "agent: code smoke options"`; results go to Notion.
