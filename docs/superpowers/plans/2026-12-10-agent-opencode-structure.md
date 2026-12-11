# Tái cấu trúc Agent theo khung opencode — kế hoạch triển khai

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tách `agent.rs` và phần Agent của `runtime.rs` thành các module theo khung opencode (agent cấu hình, tool registry, luật quyền, vòng lặp session + guards), rồi tách nốt `runtime.rs` thành thư mục, **không đổi hành vi**.

**Architecture:** `src-tauri/src/agent/` gồm `tool/` (trait `Tool` + `Registry`), `permission.rs` (luật allow/ask/deny, luật cuối thắng), `agents.rs` (agent `agent`/`chat`), `session.rs` (vòng lặp) và `guards/` (luật cho model nhỏ cắm vào 4 điểm móc). `runtime.rs` thành `runtime/` (commands, turn, stream, compaction). Mọi bước chỉ di chuyển/bọc mã cũ; test cũ là lưới an toàn.

**Tech Stack:** Rust 2021, Tauri v2, reqwest, serde_json, tokio; Ollama `/api/chat`.

**Spec:** `docs/superpowers/specs/2026-12-10-agent-opencode-structure-design.md`

## Global Constraints

- Hành vi người dùng thấy giữ nguyên: cùng công cụ, cùng thứ tự công cụ gửi model, cùng prompt, cùng sự kiện UI (`agent_step`, `text_delta`, `text_reset`, usage) và thứ tự của chúng, cùng luồng xin phép.
- Không bỏ hay làm yếu luật nào cho model nhỏ; mỗi luật mang theo chú thích "vì sao" hiện có.
- Không thêm crate mới. Không đổi frontend, `storage.rs`, tên lệnh Tauri.
- Không chép mã opencode; ghi nguồn "khung theo anomalyco/opencode (MIT), không chép mã" ở đầu `agent/mod.rs`.
- `odysseus/` chỉ đọc. Commit cục bộ sau mỗi task trên nhánh `refactor/agent-opencode`, **không có dòng Co-Authored-By**, không push khi người dùng chưa yêu cầu.
- Lệnh kiểm tra chuẩn (chạy trong `src-tauri/`): `cargo test --no-default-features --lib` → `test result: ok`, số test đạt ≥ số trước task, 0 failed.

## Review Focus

1. **Bấm "Tiếp tục" (`continue_turn`)**: lượt tiếp với `steps` đã có không được gọi lại quyết định ý định, `current_time`, `recent_context` hay tìm trước. → Test `session_skips_setup_when_steps_exist` (Task 5).
2. **Người dùng từ chối xin phép**: công cụ bị từ chối → vòng sau không có công cụ, các lệnh rủi ro tiếp theo trong cùng vòng cũng không chạy. → Smoke với `APPROVE=0` (Task 5, Step 6).
3. **Đường dẫn ngoài thư mục làm việc** cho `read_file`/`write_file`/`delete_file`: vẫn bị chặn trước khi xin phép. → Test `file_tools_reject_paths_outside_workspace` (Task 2).
4. **`browser_open` không có URL** (mở theo số [i]) vẫn phải hỏi; có URL thì không hỏi. → Test `browser_open_asks_only_without_url` (Task 3).
5. **Huỷ lượt giữa chừng (`cancel_turn`)** vẫn dừng vòng lặp như trước (session dùng cùng `ActiveRun`/kiểm tra huỷ của `stream_chat`). → Kiểm bằng mắt trong app ở Task 8 (không tự động hoá được).

---

### Task 0: Nhánh làm việc

- [ ] **Step 1:** `git switch feat/agent-embedding && git switch -c refactor/agent-opencode` (trong `D:\Project\Lim-Harness`). Spec và plan này đi theo nhánh: `git add docs/superpowers && git commit -m "docs: agent refactor spec and plan"`.
- [ ] **Step 2:** Ghi số test gốc: `cargo test --no-default-features --lib` → ghi lại "N passed" (kỳ vọng 71).

### Task 1: Tách `agent.rs` thành `agent/` (chỉ di chuyển)

**Files:**
- Delete: `src-tauri/src/agent.rs`
- Create: `src-tauri/src/agent/mod.rs`, `prompt.rs` (phần 1: `instructions`, `ACT_REMINDER`, `OPEN_REMINDER`, `MAX_STEPS` ở mod.rs), `intent.rs` (phần 2, dòng 160–445), `context.rs` (phần 3, 446–524), `repair.rs` (phần 4 tới trước `blocked_page`), `pages.rs` (`blocked_page`…`first_result_url`, `asks_for_info`, `ANSWER_FROM_PAGE`), `urls.rs` (phần 5, 690–809), `tools_impl.rs` (phần 6 tạm thời: `run`, `client`, `truncate`, web/fetch/file impl), `tests.rs` (module test dòng 1155–hết)

**Interfaces:**
- Produces: `crate::agent::*` giữ **nguyên mọi tên công khai** nhờ `pub use {prompt::*, intent::*, context::*, repair::*, pages::*, urls::*, tools_impl::*};` trong `mod.rs`. Hàm private dùng chéo giữa module đổi thành `pub(crate)`.

- [ ] **Step 1:** Tạo các tệp, di chuyển nguyên văn theo bảng trên; `tests.rs` mở đầu bằng `use super::*;` và được khai `#[cfg(test)] mod tests;` trong `mod.rs`.
- [ ] **Step 2:** `cargo build --no-default-features` → không lỗi, không cảnh báo mới về unused.
- [ ] **Step 3:** Lệnh kiểm tra chuẩn → N passed (bằng Task 0).
- [ ] **Step 4:** Commit `refactor(agent): split agent.rs into modules`.

### Task 2: Tool registry (`agent/tool/`)

**Files:**
- Create: `src-tauri/src/agent/tool/mod.rs`, `clock.rs`, `web.rs`, `browser.rs`, `files.rs`
- Modify: `agent/tools_impl.rs` (impl web/fetch/file chuyển vào `tool/*`; tệp bị xoá khi rỗng), `agent/prompt.rs` (bỏ `tool_specs`, `function`), `agent/mod.rs`

**Interfaces:**
- Produces (trong `agent/tool/mod.rs`):
  ```rust
  pub type ToolFuture<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
  pub struct ToolContext<'a> { pub client: &'a reqwest::Client, pub cap: usize, pub workspace: Option<&'a Path> }
  pub trait Tool: Send + Sync {
      fn name(&self) -> &'static str;
      fn spec(&self) -> Value;                        // chuỗi mô tả/schema giữ nguyên văn hiện tại
      fn title(&self, args: &Value) -> String;        // nguyên văn nhánh tương ứng của agent::title
      fn permission(&self, args: &Value) -> &'static str; // "time" | "web" | "browser" | "browser_act" | "read" | "edit"
      fn resource(&self, args: &Value) -> String;     // path cho read/edit, url cho web/browser, "*" còn lại
      fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a>;
  }
  pub struct Registry { tools: Vec<Box<dyn Tool>> }
  impl Registry {
      pub fn builtin() -> &'static Registry;           // OnceLock; thứ tự: current_time, web_search, fetch_url, browser_open, browser_search, browser_read, browser_click, browser_type, browser_scroll, browser_back, browser_tabs, list_dir, read_file, write_file, delete_file
      pub fn get(&self, name: &str) -> Option<&dyn Tool>;
      pub fn specs(&self, keep: impl Fn(&str) -> bool) -> Value;
      pub async fn run(&self, name: &str, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String>; // "Công cụ {name} không tồn tại" khi thiếu; truncate(text, cap) cho công cụ không phải browser_* như agent::run hiện nay
  }
  ```
- Giữ các hàm cũ làm lớp mỏng gọi registry: `tool_specs()`, `turn_tools(agent, web, workspace)`, `tool_enabled`, `file_tool`, `title(tool, args)`, `run(client, tool, args, cap, workspace)` — chữ ký không đổi.
- `permission()` cho từng công cụ: `current_time`→"time"; `web_search`,`fetch_url`→"web"; `browser_open`→"browser_act" nếu `args["url"]` rỗng, ngược lại "browser"; `browser_click`,`browser_type`→"browser_act"; `browser_*` khác→"browser"; `list_dir`,`read_file`→"read"; `write_file`,`delete_file`→"edit".

- [ ] **Step 1: Viết test thất bại** trong `agent/tool/mod.rs`:
  ```rust
  #[test] fn registry_keeps_tool_order() {
      let names: Vec<&str> = Registry::builtin().tools.iter().map(|t| t.name()).collect();
      assert_eq!(names, ["current_time","web_search","fetch_url","browser_open","browser_search","browser_read","browser_click","browser_type","browser_scroll","browser_back","browser_tabs","list_dir","read_file","write_file","delete_file"]);
  }
  #[test] fn turn_tools_matches_old_filter() {
      // bảng kỳ vọng chép từ turn_tools hiện tại, cho cả 8 tổ hợp (agent, web, workspace)
      let names = |a, w, ws| crate::agent::turn_tools(a, w, ws).as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
      assert_eq!(names(false, false, false), ["current_time"]);
      assert_eq!(names(false, true, false), ["current_time","web_search","fetch_url"]);
      assert_eq!(names(true, false, false), ["current_time","browser_open","browser_read","browser_click","browser_type","browser_scroll","browser_back","browser_tabs"]);
      assert_eq!(names(true, true, true).len(), 15);
  }
  #[test] fn file_tools_reject_paths_outside_workspace() {
      let dir = std::env::temp_dir().join("lim-ws-test"); std::fs::create_dir_all(&dir).unwrap();
      let ctx = ToolContext { client: &reqwest::Client::new(), cap: 2000, workspace: Some(&dir) };
      let out = tauri::async_runtime::block_on(Registry::builtin().run("read_file", &json!({"path":"..\\..\\Windows\\win.ini"}), &ctx));
      assert!(out.is_err());
  }
  ```
  Chạy thử `turn_tools_matches_old_filter` **trên mã Task 1 trước** để chắc bảng kỳ vọng đúng với hành vi cũ (nó phải đạt trước khi đổi).
- [ ] **Step 2:** Chạy `cargo test --no-default-features --lib registry_keeps_tool_order` → FAIL (chưa có `Registry`).
- [ ] **Step 3:** Cài đặt `tool/` theo Interfaces; mỗi tệp một nhóm công cụ (`browser.rs` gọi `crate::browser::run_tool`). Các lớp mỏng ở trên gọi registry.
- [ ] **Step 4:** Lệnh kiểm tra chuẩn → N+3 passed.
- [ ] **Step 5:** Commit `refactor(agent): tool registry`.

### Task 3: Luật quyền (`agent/permission.rs`)

**Files:**
- Create: `src-tauri/src/agent/permission.rs`
- Modify: `agent/mod.rs`; `runtime.rs` trong `agent_loop` (khối tính `browser_approval`/`approval`, quanh dòng 1320–1330)

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Copy, PartialEq, Debug)] pub enum Effect { Allow, Ask, Deny }
  #[derive(Clone, Debug)] pub struct Rule { pub action: String, pub resource: String, pub effect: Effect }
  pub fn rule(action: &str, resource: &str, effect: Effect) -> Rule;
  pub fn evaluate(rules: &[Rule], action: &str, resource: &str) -> Effect; // luật khớp CUỐI thắng; không khớp → Ask
  pub fn defaults() -> Vec<Rule>; // [("*","*",Allow), ("edit","*",Ask), ("browser_act","*",Ask)]
  fn wildcard(pattern: &str, text: &str) -> bool; // '*' khớp chuỗi bất kỳ (kể cả rỗng), còn lại so khớp nguyên văn, không phân biệt hoa thường
  ```
- `needs_approval(tool)` bị thay bằng `evaluate(&rules, tool.permission(&args), &tool.resource(&args)) == Ask`. `Deny` → bước bị chặn với lỗi `"Thao tác này bị chặn theo luật quyền."`. Điều kiện `browser_target` (phải có trang đang mở) giữ nguyên, chỉ còn áp cho hành động `browser_act`.

- [ ] **Step 1: Test thất bại:**
  ```rust
  #[test] fn last_matching_rule_wins() {
      let rules = vec![rule("*","*",Effect::Allow), rule("edit","*",Effect::Ask), rule("edit","*.md",Effect::Allow)];
      assert_eq!(evaluate(&rules, "edit", "notes/a.md"), Effect::Allow);
      assert_eq!(evaluate(&rules, "edit", "a.rs"), Effect::Ask);
      assert_eq!(evaluate(&rules, "read", "a.rs"), Effect::Allow);
      assert_eq!(evaluate(&[], "read", "x"), Effect::Ask);
  }
  #[test] fn defaults_ask_like_before() {
      let r = defaults(); let reg = crate::agent::tool::Registry::builtin();
      let ask = |name: &str, args: Value| { let t = reg.get(name).unwrap(); evaluate(&r, t.permission(&args), &t.resource(&args)) == Effect::Ask };
      for name in ["write_file","delete_file","browser_click","browser_type"] { assert!(ask(name, json!({"path":"a.txt","index":1}))); }
      for name in ["read_file","list_dir","web_search","fetch_url","browser_read","current_time"] { assert!(!ask(name, json!({"path":"a.txt","query":"x","url":"https://a.vn"}))); }
  }
  #[test] fn browser_open_asks_only_without_url() { /* ask(browser_open, {}) == true; ask(browser_open, {"url":"https://a.vn"}) == false */ }
  ```
- [ ] **Step 2:** Chạy 3 test → FAIL.
- [ ] **Step 3:** Cài đặt `permission.rs`; đổi khối xin phép trong `agent_loop` dùng `evaluate(&crate::agent::permission::defaults(), …)`; xoá `needs_approval`.
- [ ] **Step 4:** Lệnh kiểm tra chuẩn → N+6 passed.
- [ ] **Step 5:** Commit `refactor(agent): permission rules`.

### Task 4: Agent dạng cấu hình (`agent/agents.rs`)

**Files:**
- Create: `src-tauri/src/agent/agents.rs`
- Modify: `runtime.rs` dòng ~659–661 (`instructions`) và ~777–782 (`turn_tools`, gọi `agent_loop`)

**Interfaces:**
- Produces:
  ```rust
  pub struct AgentInfo { pub id: &'static str, pub guards: bool, pub rules: Vec<Rule> }
  pub fn select(agent_mode: bool) -> AgentInfo; // true → id "agent", guards true; false → id "chat", guards false; rules = permission::defaults()
  impl AgentInfo {
      pub fn tools(&self, web: bool, workspace: bool) -> Value;           // = turn_tools(self.id == "agent", web, workspace)
      pub fn instructions(&self, web: bool, workspace: &str) -> Option<String>; // "agent" → Some(instructions(web, workspace)); "chat" → None (runtime giữ nhánh hiện tại)
  }
  ```
- Mọi chỗ `settings.agent_mode` **bên trong vòng lặp Agent** (19 chỗ) đọc `agent.guards` ở Task 5; Task 4 chỉ thay hai call site trên.

- [ ] **Step 1: Test thất bại:** `select(false).tools(true,false)` có đúng `["current_time","web_search","fetch_url"]`; `select(true).tools(true,true)` có 15 công cụ; `select(false).instructions(true,"") == None`; `select(true).guards`.
- [ ] **Step 2:** Chạy → FAIL. **Step 3:** Cài đặt, thay hai call site. **Step 4:** Lệnh kiểm tra chuẩn → N+7 passed.
- [ ] **Step 5:** Commit `refactor(agent): agent definitions`.

### Task 5: Vòng lặp session + guards

**Files:**
- Create: `src-tauri/src/agent/session.rs`, `agent/guards/{mod.rs,lookup.rs,open.rs,answer.rs,nudge.rs,grounding.rs,duplicate.rs}`
- Modify: `runtime.rs` — xoá thân `agent_loop` (1000–1428), call site dòng ~782 gọi `crate::agent::session::run_turn`; các hàm runtime mà session cần (`emit`, `stream_chat`, `Step`, `Counts`, `outcome`, `app_runs`, `decide`, `recent_turns`, `chat_lookup`, `PendingApproval`, `Runtime`, `InferenceSettings`) đổi thành `pub(crate)`.

**Interfaces:**
- Produces:
  ```rust
  // session.rs — cùng tham số với agent_loop hiện tại, thêm `agent: &AgentInfo` sau `settings`
  pub(crate) async fn run_turn(runtime: &Runtime, session: &str, run: &str, model: &str, messages: Vec<Value>, options: Value, tools: Value, question: &str, context_size: usize, settings: &InferenceSettings, agent: &AgentInfo, info: Option<&Value>, assistant: &mut Message, channel: &Channel<Value>, sequence: &mut u64, content: &mut String, thinking: &mut String, metrics: &mut Option<ChatMetrics>) -> Result<bool, String>;
  pub(crate) struct Turn<'a> { /* biến cục bộ hiện có của agent_loop: messages, steps, seen, intent, site, open_before, user_url, wants_info, force_answer, nudged, refused, thinks, cap, client, workspace, before, total_output, counts; cộng emitter: runtime, channel, run, session, sequence, content, thinking, metrics, assistant */ }
  pub(crate) fn needs_setup(steps: &[Value], agent: &AgentInfo) -> bool; // agent.guards && steps.is_empty()

  // guards/mod.rs
  pub(crate) enum Flow { Continue, Finish(String), Retry { reminder: Option<String>, keep_draft: bool, think_off: bool }, ForceAnswer(Option<String>) }
  pub(crate) trait Guard: Send {
      fn before_round<'a>(&'a mut self, turn: &'a mut Turn<'_>, round: usize) -> BoxFuture<'a, Flow>;
      fn before_tool<'a>(&'a mut self, turn: &'a mut Turn<'_>, tool: &'a str, args: &'a mut Value) -> BoxFuture<'a, Option<String>>; // Some(lỗi) = chặn
      fn after_round<'a>(&'a mut self, turn: &'a mut Turn<'_>) -> BoxFuture<'a, Flow>;
      fn on_stop<'a>(&'a mut self, turn: &'a mut Turn<'_>, calls_empty: bool, step_done: bool) -> BoxFuture<'a, Flow>;
  }
  pub(crate) fn all(agent: &AgentInfo) -> Vec<Box<dyn Guard>>; // rỗng khi !agent.guards; thứ tự: duplicate, grounding, nudge, lookup, answer, open
  ```
  (Mỗi phương thức có mặc định trả `Continue`/`None`; dùng `Box::pin(async {...})`.)
- Bảng chuyển nhánh `agent_loop` → guard (giữ nguyên thứ tự thực thi gốc; khi hai guard cùng trả Flow khác `Continue` ở một điểm, cái đứng trước trong `all()` thắng, đúng như `if/else` gốc):

  | Nhánh gốc (runtime.rs, nhánh `feat/agent-embedding`) | Guard · điểm móc |
  |---|---|
  | quyết định ý định, đổi kind homepage/media, `focus_messages`, `current_time`, `recent_context`, tìm trước, mở URL người dùng đưa (1035–1135) | `session` phần chuẩn bị, chỉ khi `needs_setup` |
  | `round == 0` đã mở → "Đã mở"/trang chặn bot (1145–1158) | `open` · before_round |
  | nhắc khi im lặng/chỉ đưa link (1185–1197) | `nudge` · on_stop → `Retry{reminder, keep_draft: !silent}` |
  | trả lời nằm trong thinking → hỏi lại `think:false` (1199–1207) | `nudge` · on_stop → `Retry{think_off:true}` |
  | app tự tìm + tự mở link tốt nhất; nếu `wants_info` thì `ForceAnswer(ANSWER_FROM_PAGE)` (1213–1250) | `lookup` · on_stop |
  | xoá câu trả lời rỗng/dán lại read-out, câu dự phòng, cảnh báo link chưa kiểm chứng (1252–1280) | `session` phần kết thúc (không phải guard: luôn chạy như gốc, theo `agent.guards` ở chỗ gốc có `settings.agent_mode`) |
  | công cụ không khả dụng / `repair_call` (1284–1293) | `session` (không phải luật model nhỏ riêng) |
  | tìm/fetch trùng → trả kết quả cũ + `force_answer` (1294–1299) | `duplicate` · before_tool (trả Some(kết quả cũ) và đặt `turn.force_answer`) |
  | chặn URL bịa, `refused += 1` (1309–1313) | `grounding` · before_tool |
  | đường dẫn workspace (1301–1308) | công cụ `files` (`Tool::run`) + session (gắn path tuyệt đối vào args để hiển thị) |
  | `wants_info` sau vòng → `ForceAnswer` (1383–1390) | `answer` · after_round |
  | `refused >= 2` tự mở; đã mở → "Đã mở" (1391–1412) | `open` · after_round |

- [ ] **Step 1: Test thất bại** trong `session.rs`:
  ```rust
  #[test] fn session_skips_setup_when_steps_exist() {
      let agent = crate::agent::agents::select(true);
      assert!(needs_setup(&[], &agent));
      assert!(!needs_setup(&[json!({"tool":"current_time"})], &agent));
      assert!(!needs_setup(&[], &crate::agent::agents::select(false)));
  }
  #[test] fn guards_follow_agent() { assert!(crate::agent::guards::all(&select(false)).is_empty()); assert_eq!(crate::agent::guards::all(&select(true)).len(), 6); }
  ```
- [ ] **Step 2:** Chạy → FAIL.
- [ ] **Step 3:** Viết `session.rs` + `guards/` theo bảng; chuyển nguyên văn các khối và chú thích của chúng. `runtime.rs` gọi `run_turn`.
- [ ] **Step 4:** Lệnh kiểm tra chuẩn → N+9 passed; `LIM_EMBED_LIVE=1 cargo test --no-default-features --lib embed` → ok.
- [ ] **Step 5: Smoke** (`cargo build --no-default-features`, rồi script `agent-suite.sh` trong scratchpad, `MODEL=qwen3.5:4b`): chạy 7 câu ở spec mục 7 (câu 3 là hai lượt `mở trang chủ real madrid|có những gì trong này`). Đạt theo tiêu chí "cùng loại kết quả" ở spec; lệch → chạy lại tối đa 3 lần cả hai nhánh.
- [ ] **Step 6: Smoke từ chối:** `APPROVE=0 MODEL=qwen3.5:4b agent-suite.sh deny "mở google rồi bấm vào ô tìm kiếm"` → bước browser_click/type có trạng thái `denied`, sau đó không còn bước công cụ nào, lượt có câu trả lời.
- [ ] **Step 7:** Commit `refactor(agent): session loop with guards`.

### Task 6: Chuyển nốt phần Agent khỏi `runtime.rs`

**Files:**
- Modify: `runtime.rs` (xoá các hàm dưới), `agent/intent.rs` (+`decide`, `structured`), `agent/session.rs` (+`app_runs`, `PendingApproval`, `recent_turns`, `chat_lookup`, `outcome`), Create: `agent/smoke.rs` (+`agent_smoke`), `agent/live_tests.rs` (module `agent_live_tests`)
- Modify: `lib.rs` nếu gọi `runtime::agent_smoke` → `agent::smoke::agent_smoke`

**Interfaces:**
- Consumes: `Runtime`, `model_show`, `OLLAMA`, `InferenceSettings` thành `pub(crate)`.
- Produces: `crate::agent::decide(runtime, model, thinks, context_size, question, history) -> Option<Intent>` (chữ ký không đổi); `chat_lookup` vẫn dùng được từ `generate` của chế độ Chat qua `crate::agent::session::chat_lookup`.

- [ ] **Step 1:** Di chuyển; test `chat_lookup_uses_the_user_question_and_detects_direct_links` đi theo hàm.
- [ ] **Step 2:** Lệnh kiểm tra chuẩn → N+9 passed. `cargo test --no-default-features --lib -- --ignored --list` vẫn liệt kê các test live Agent.
- [ ] **Step 3:** Smoke câu 1 và câu 3 (Task 5 Step 5) → đạt.
- [ ] **Step 4:** Commit `refactor: move agent pieces out of runtime`.

### Task 7: Tách `runtime.rs` thành `runtime/`

**Files:**
- Delete: `src-tauri/src/runtime.rs`; Create: `src-tauri/src/runtime/mod.rs` (`Runtime`, `ActiveRun`, `Counts`, `Step`, `emit`, `input_budget`, `summary_*`, `model_show`, `context_limit`), `commands.rs` (các `#[tauri::command]` quản lý session/cài đặt/model/vault/`agent_setup_status`/`resolve_approval`/`model_context`), `turn.rs` (`start_turn`, `continue_turn`, `cancel_turn`, `conversation`, `bounded_history`, `generate`, `continue_generate`, `completed`), `stream.rs` (`ThinkSplit`, `stream_chat`, `stream_from`, `raw_frame`, `chatml_thinking`, `clamp_context`, `consume`), `compaction.rs` (`compact*`, `needs_compaction`, `compactable`); các module test đi theo hàm chúng kiểm tra.
- Modify: `lib.rs` — `invoke_handler` dùng `runtime::commands::…`/`runtime::turn::…` hoặc `pub use` trong `runtime/mod.rs` để giữ đường dẫn `runtime::tên_lệnh`. Tên lệnh không đổi.

- [ ] **Step 1:** Di chuyển nguyên văn; `pub(crate)` khi cần.
- [ ] **Step 2:** `cargo build --no-default-features` + lệnh kiểm tra chuẩn → N+9 passed; `npx tsc --noEmit -p .` (thư mục gốc) → không lỗi.
- [ ] **Step 3:** Mở app (`start.ps1`), gửi một tin Chat thường và một lượt Agent ("mở bài period của iri trên youtube") → cả hai chạy; bấm dừng giữa lượt → dừng (Review Focus 5).
- [ ] **Step 4:** Commit `refactor(runtime): split into modules`.

### Task 8: Dọn và chốt

- [ ] **Step 1:** Xoá các lớp mỏng không còn ai gọi (`tool_specs`, `needs_approval`… — `cargo build` báo dead code); đầu `agent/mod.rs` mô tả cấu trúc + dòng nguồn opencode; đầu `runtime/mod.rs` mô tả các tệp.
- [ ] **Step 2:** Lệnh kiểm tra chuẩn, test embedding live, smoke đủ 7 câu → đạt.
- [ ] **Step 3:** Commit `refactor: tidy agent and runtime modules`.
- [ ] **Step 4:** Cập nhật Notion (nhật ký, việc tiếp theo) theo AGENTS.md.
