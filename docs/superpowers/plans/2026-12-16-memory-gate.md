# Memory Gate Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A model decides whether the user's latest message is worth long-term memory before extraction runs, replacing the keyword filters `worth_remembering` and `question`.

**Architecture:** A new module `src-tauri/src/memory_gate.rs` holds the gate prompt, schema, model choice and HTTP call. The memory worker in `memory_runtime.rs` calls the gate first, through a new `plan` function. A "drop" verdict ends the job with an empty plan. A "keep" verdict runs the existing `extract`. Requests to forget a memory skip the gate.

**Tech Stack:** Rust (Tauri v2), reqwest, serde_json, Ollama `/api/chat` with a JSON-schema `format`.

**Spec:** `docs/superpowers/specs/2026-12-16-memory-gate-design.md`

## Global Constraints

- The gate runs on the job's chat model (`job.model`, the job's `num_ctx`) first. If that fails, it runs on the decision model: setting `decision_model`, else `crate::agent::DECISION_MODEL` (`granite4:3b`), with `num_gpu: 0` and `num_ctx: 2048`.
- No gate request is ever sent to a model for which `crate::privacy::online(model)` is true.
- Every gate request uses `"stream": false`, `"think": false`, `temperature: 0`, `num_predict: 60`, and `format` set to the gate schema.
- Kinds: `preference`, `personal_fact`, `work_decision`, `task_now`, `question`, `small_talk`, `feedback_on_last_turn`, `other`. A message is kept only if `keep == true` and its kind is one of the first three.
- Gate input JSON: `{"earlierTurns":[{"user":…,"assistant":…}], "latestUser":…}`. Use at most 2 earlier turns, each side cut to 300 characters.
- If no model gives a valid verdict, the job fails with an error. Nothing is saved, and there is no keyword fallback.
- Requests to forget a memory (`forget_request(latest user text)`) skip the gate.
- Remove `worth_remembering` and `question`. Keep `secret`, `forget_request`, `same_subject`, the verbatim-quote rule, the latest-turn rule and the rule against recreating retracted memories.
- The extraction category labels (`preference`/`personal`/`work`) are unchanged.
- Branch `feat/memory-gate`, created from `feat/agent-packs`. Commit locally only, with no `Co-Authored-By: Claude` line. Do not stage the existing unstaged change in `src-tauri/src/agent/tests.rs`.

## Review Focus

1. A pasted long message, such as a 20,000-character document, sent to the decision model at `num_ctx 2048`. Expected: the gate input stays bounded (`latestUser` is cut to 1,500 characters) and Ollama does not silently truncate the prompt. Test: `gate_input_is_bounded` in Task 1.
2. The chat model returns HTTP 500 or a model-not-found error. Expected: the decision model is tried next and its verdict is used. Test: `gate_falls_back_to_the_decision_model` in Task 1.
3. A job whose chat model is online (`gpt-4o:cloud`, `chatgpt:…`). Expected: no request goes to it, only to the local decision model. Test: `gate_models_skip_online_models` in Task 1.
4. "Hãy quên ghi chú về trà xanh". Expected: it reaches extraction without a gate call, so retraction still works. Test: `forget_requests_skip_the_gate` in Task 2.
5. A turn is cancelled while the gate call is running. Expected: the job is cancelled the same way it is during extraction, because the gate runs inside the same `tokio::select!`. Covered by wiring `plan` into the existing select in Task 2. Check the existing `foreground_cancels_background_and_waits_for_model_release` test still passes.

---

### Task 1: Gate module

**Files:**
- Create: `src-tauri/src/memory_gate.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod memory_gate;` after `mod memory_runtime;`)
- Test: unit tests inside `src-tauri/src/memory_gate.rs`

**Interfaces:**
- Consumes: `crate::storage::MemoryJob` (`model`, `context_size`, `messages: Vec<Message>` with `role`, `text`); `crate::runtime::Runtime` (`client`, `store.setting`); `crate::privacy::online`; `crate::agent::DECISION_MODEL`.
- Produces:
  - `pub(crate) const KINDS: [&str; 8]`
  - `pub(crate) fn system() -> &'static str`
  - `pub(crate) fn schema() -> serde_json::Value`
  - `pub(crate) fn input(job: &MemoryJob) -> String`: the gate user message, JSON as in Global Constraints. The latest user message is cut to 1,500 characters.
  - `pub(crate) fn models(job: &MemoryJob, decider: &str) -> Vec<(String, serde_json::Value)>`: (model, options) in the order to try.
  - `pub(crate) fn verdict(content: &str) -> Option<bool>`: parses the model's `message.content`. Returns `None` on bad JSON, an unknown kind or extra fields.
  - `pub(crate) async fn keep(runtime: &Runtime, job: &MemoryJob, url: &str) -> Result<bool, String>`: tries `models` in order and returns the first valid verdict. If none is valid, returns `Err("Không phân loại được lời user để lưu bộ nhớ: <last error>")`.

- [ ] **Step 1: Write the failing unit tests**

```rust
#[test]
fn verdict_keeps_only_lasting_kinds() {
    assert_eq!(verdict(r#"{"kind":"preference","keep":true}"#), Some(true));
    assert_eq!(verdict(r#"{"kind":"work_decision","keep":true}"#), Some(true));
    assert_eq!(verdict(r#"{"kind":"task_now","keep":true}"#), Some(false));
    assert_eq!(verdict(r#"{"kind":"personal_fact","keep":false}"#), Some(false));
    assert_eq!(verdict(r#"{"kind":"banana","keep":true}"#), None);
    assert_eq!(verdict(r#"{"kind":"preference"}"#), None);
    assert_eq!(verdict(r#"{"kind":"preference","keep":true,"why":"x"}"#), None);
    assert_eq!(verdict("not json"), None);
}
#[test]
fn gate_models_skip_online_models() {
    let local = job_with("qwen3.5:4b", 8192, &[("đổi qua perfect đi", "")]);
    let order: Vec<String> = models(&local, "granite4:3b").into_iter().map(|(m, _)| m).collect();
    assert_eq!(order, ["qwen3.5:4b", "granite4:3b"]);
    let (_, chat) = &models(&local, "granite4:3b")[0];
    assert_eq!(chat["num_ctx"], 8192);
    let (_, decider) = &models(&local, "granite4:3b")[1];
    assert_eq!((decider["num_ctx"].clone(), decider["num_gpu"].clone()), (json!(2048), json!(0)));
    let online = job_with("gpt-oss:120b-cloud", 8192, &[("tôi ăn chay", "")]);
    assert_eq!(models(&online, "granite4:3b").into_iter().map(|(m, _)| m).collect::<Vec<_>>(), ["granite4:3b"]);
    assert!(models(&online, "qwen3:cloud").is_empty());
    // Same model as chat and decider: asked once.
    assert_eq!(models(&local, "qwen3.5:4b").len(), 1);
}
#[test]
fn gate_input_is_bounded() {
    let long = "a".repeat(20_000);
    let job = job_with("m", 8192, &[("u1", "a1"), ("u2", &long), ("u3", "a3"), (&long, "")]);
    let value: Value = serde_json::from_str(&input(&job)).unwrap();
    assert_eq!(value["latestUser"].as_str().unwrap().chars().count(), 1500);
    let turns = value["earlierTurns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["user"], "u2");
    assert_eq!(turns[0]["assistant"].as_str().unwrap().chars().count(), 300);
    assert_eq!(turns[1]["user"], "u3");
}
```

Each tuple passed to `job_with(model, context_size, turns)` is a (user, assistant) pair. The last pair is the latest turn, and its assistant text is the reply being finished. Build `MemoryJob` with `..` defaults from the struct in `storage.rs:222`.

- [ ] **Step 2: Run, expect a compile failure (module missing)**

Run: `cd src-tauri && cargo test --lib memory_gate`
Expected: FAIL. `memory_gate` / `verdict` not found.

- [ ] **Step 3: Implement `memory_gate.rs` (all signatures above, except `keep`) and register the module**

- `system()`: use the prompt from the spike, `C:\Users\Huy\AppData\Local\Temp\claude\s\085376514978\scratchpad\gate\gate3.py` (the `SYSTEM` string after its two added rules). Add one example to `preference`: "Khi tôi hỏi về code thì cho ví dụ cụ thể". Add one to `feedback_on_last_turn`: "Dài quá, tóm ngắn hơn".
- `schema()`: `{"type":"object","additionalProperties":false,"required":["kind","keep"],"properties":{"kind":{"type":"string","enum":KINDS},"keep":{"type":"boolean"}}}`.
- `models()`:
  - Chat model options: `{"temperature":0,"num_ctx":job.context_size,"num_predict":60}`.
  - Decider options: `{"temperature":0,"num_ctx":2048,"num_predict":60,"num_gpu":0}`.
  - Drop online models and duplicates.

- [ ] **Step 4: Run, expect pass**

Run: `cd src-tauri && cargo test --lib memory_gate`
Expected: 3 passed.

- [ ] **Step 5: Write the failing HTTP tests for `keep`**

Add `fn mock_many(replies: Vec<(u16, Value)>) -> (String, JoinHandle<Vec<Value>>)` to the test module of `memory_gate.rs`. It answers one request per reply, in order, with that status and body, then returns the request bodies. Each reply body is an Ollama frame such as `{"done":true,"message":{"content":"{\"kind\":\"task_now\",\"keep\":false}"}}`. Set the `decision_model` setting to `"decider-model"` through a runtime built the way the memory_runtime `Fixture` builds one (temp dir + `Store::open`).

```rust
#[tokio::test]
async fn gate_asks_the_chat_model_first() {
    // job model "test-model", reply keep → Ok(true), exactly 1 request, request["model"]=="test-model",
    // request["think"]==false, request["format"]==schema(), request["options"]["num_predict"]==60
}
#[tokio::test]
async fn gate_falls_back_to_the_decision_model() {
    // replies: (500, {"error":"boom"}), then (200, keep) → Ok(true); 2 requests; second model "decider-model"
    // replies: (200, content "not json"), then (200, drop) → Ok(false)
}
#[tokio::test]
async fn gate_fails_when_no_model_answers() {
    // replies: (500,…), (500,…) → Err starting with "Không phân loại được lời user để lưu bộ nhớ"
}
```

- [ ] **Step 6: Run, expect failure**

Run: `cd src-tauri && cargo test --lib memory_gate`
Expected: FAIL. `keep` not found.

- [ ] **Step 7: Implement `keep(runtime, job, url)`**

- Read the decider from the `decision_model` setting, empty → `crate::agent::DECISION_MODEL`.
- For each `models()` entry, POST the body described in Global Constraints with a 90 s timeout. Any non-success status, transport error or `verdict == None` goes on to the next model.

- [ ] **Step 8: Run, expect pass**

Run: `cd src-tauri && cargo test --lib memory_gate`
Expected: 6 passed.

- [ ] **Step 9: Commit**

```bash
git add src-tauri/src/memory_gate.rs src-tauri/src/lib.rs docs/superpowers/specs/2026-12-16-memory-gate-design.md docs/superpowers/plans/2026-12-16-memory-gate.md
git commit -m "memory: a model decides whether a message is worth remembering"
```

### Task 2: Wire the gate into the worker and remove the keyword filters

**Files:**
- Modify: `src-tauri/src/memory_runtime.rs`. The worker extraction call is near line 1108. `worth_remembering`/`question` are near lines 591–633. The retain in `validate_extraction` is near line 661. The test `greetings_questions_and_one_off_tasks_are_not_remembered` is near line 1552.

**Interfaces:**
- Consumes: `crate::memory_gate::keep(runtime, job, url) -> Result<bool, String>` (Task 1).
- Produces: `async fn plan(runtime: &Runtime, job: &MemoryJob, url: &str) -> Result<Extraction, String>`. If the latest user text is a forget request, call `extract_from_url` directly. Else, if `keep` returns false, return `Extraction { operations: vec![] }`. Else call `extract_from_url`.

- [ ] **Step 1: Write the failing tests in the `memory_runtime` test module**

Turn the existing `mock` into a wrapper over a new `mock_many(Vec<Value>) -> (String, JoinHandle<Vec<Value>>)` that serves several 200 replies in order. Existing callers keep `mock`.

```rust
#[tokio::test]
async fn a_dropped_message_is_not_extracted() {
    // enqueue "đổi qua perfect đi"; mock_many([gate frame {"kind":"task_now","keep":false}])
    // plan(...) → operations empty; exactly 1 request, and it carries gate schema (format.properties.kind exists)
}
#[tokio::test]
async fn a_kept_message_is_extracted() {
    // enqueue "Tôi thích trà xanh"; mock_many([gate keep preference, extraction wire(&operation(&job))])
    // plan(...) → 1 operation; 2 requests; second has options.num_predict == 1024
}
#[tokio::test]
async fn forget_requests_skip_the_gate() {
    // create memory "Đồ uống yêu thích"/"Tôi thích trà xanh"; enqueue "Hãy quên ghi chú về trà xanh";
    // mock_many([extraction frame with operations: []]) → Ok; exactly 1 request and it is the extraction one
    // (format.properties.operations exists)
}
```

Delete `greetings_questions_and_one_off_tasks_are_not_remembered`. It tests the removed keyword filter; the gate tests and the live test in Task 3 replace it.

- [ ] **Step 2: Run, expect failure**

Run: `cd src-tauri && cargo test --lib memory_runtime`
Expected: FAIL. `plan` not found.

- [ ] **Step 3: Implement `plan`, use it in the worker, remove the filters**

- In the worker, replace `extract(&runtime,&job)` inside the existing `tokio::select!` with `plan(&runtime,&job,"http://127.0.0.1:11434/api/chat")`. The resulting plan, including an empty one, is saved with `save_memory_plan` as before.
- Delete `worth_remembering`, `question`, and the `retain` that calls `worth_remembering` in `validate_extraction`.
- If `unicode_normalization` is now unused in this file, drop only that `use`.

- [ ] **Step 4: Run the whole crate suite**

Run: `cd src-tauri && cargo test --lib`
Expected: all pass (146 before this plan, minus 1 deleted, plus 9 new = 154), 23 ignored, 0 warnings.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/memory_runtime.rs
git commit -m "memory: the gate replaces the keyword filters before extraction"
```

### Task 3: Live sentence sets

**Files:**
- Modify: `src-tauri/src/memory_gate.rs` (test module)

**Interfaces:**
- Consumes: `system()`, `schema()`, `input()`, `verdict()` from Task 1.

- [ ] **Step 1: Write the live test**

Add `#[tokio::test] #[ignore = "Requires local Ollama; LIM_GATE_MODEL (default qwen3.5:4b)"] async fn gate_live_sentence_sets()`.
- Use the `DROP`, `KEEP` and `CONTEXT` lists of all three spike scripts (`gate.py`, `gate2.py`, `gate3.py`): 113 cases.
- Ask the model at `http://127.0.0.1:11434/api/chat` with the Task 1 body.
- Print one line per case (`OK`/`SAI`, expected, kind, sentence) and a total.
- Assert there are zero wrong cases.
- Read `LIM_GATE_CPU=1` to add `num_gpu: 0`.

- [ ] **Step 2: Run with the chat model**

Before running: check `curl localhost:11434/api/ps` and `nvidia-smi`, and that no game is running.
Run: `cd src-tauri && LIM_GATE_MODEL=qwen3.5:4b cargo test --lib gate_live -- --ignored --nocapture`
Expected: 113/113. If any case fails, adjust only `system()`. Re-run Task 1's unit tests and the live test until it passes, or report the cases that remain.

- [ ] **Step 3: Run with the decision model on CPU**

Run: `cd src-tauri && LIM_GATE_MODEL=granite4:3b LIM_GATE_CPU=1 cargo test --lib gate_live -- --ignored --nocapture`
Expected: report the count. The fallback model is not required to reach 113/113; record its misses.
Afterwards, unload the models this step loaded with `keep_alive: 0`.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/memory_gate.rs
git commit -m "memory: live sentence sets for the gate"
```
