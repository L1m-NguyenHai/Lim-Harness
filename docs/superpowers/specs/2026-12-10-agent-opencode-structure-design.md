# Tái cấu trúc chế độ Agent theo khung opencode — thiết kế

Ngày: 2026-12-10 · Nhánh gốc: `feat/agent-embedding` (`15e5b97`) · Cách làm đã chọn: **A**

## 1. Mục đích

Chế độ Agent của Lim Harness (Open Harness) chạy được nhưng mã nằm dồn trong hai chỗ:

- `src-tauri/src/agent.rs` (~1.600 dòng) trộn prompt, schema công cụ, phần hiểu ý định, các bản vá cho model
  yếu, kiểm tra URL và phần chạy công cụ.
- `agent_loop` trong `src-tauri/src/runtime.rs` (~430 dòng, từ dòng 1000) trộn vòng lặp gọi model với các
  luật riêng cho model nhỏ: app tự tìm và tự mở trang, kết thúc bằng "Đã mở", trả lời từ trang, chặn URL bịa,
  nhắc model khi im lặng, gắn cảnh báo link chưa kiểm chứng.

Muốn thêm công cụ hay luật mới phải sửa ở nhiều chỗ. Tái cấu trúc theo khung của opencode
(anomalyco/opencode, MIT) để mỗi phần có chỗ riêng: agent là cấu hình, công cụ là module đăng ký vào registry,
quyền là luật, vòng lặp session gọn và các luật cho model nhỏ cắm vào vòng lặp qua điểm móc. Đây cũng là nền
cho bước sau (todo, agent phụ, nén ngữ cảnh) và cho kiến trúc module của đồ án.

## 2. Mục tiêu, không làm, không được

**Mục tiêu**
- Tách thành các module theo khung opencode (mục 4).
- Hành vi người dùng thấy **giữ nguyên**: cùng công cụ, cùng prompt, cùng sự kiện gửi lên UI
  (`agent_step`, `text_delta`, `text_reset`, usage), cùng luồng xin phép, cùng các luật cho model nhỏ.
- Thêm một công cụ mới chỉ cần một tệp trong `agent/tool/` và một dòng đăng ký.

**Không làm (để bước sau)**
- Todo, agent phụ (task/subagent), nén ngữ cảnh tự động, chọn agent trên UI, quyền lưu "luôn cho phép".
- Không đổi frontend, không đổi định dạng lưu trữ (`storage.rs`), không đổi chế độ Chat thường.

**Không được (nếu xảy ra là thất bại dù chạy được)**
- Không bỏ hay làm yếu luật nào cho model nhỏ. 7 câu chạy thử ở mục 7 phải ra kết quả như trên nhánh gốc.
- Không đổi thứ tự hay nội dung sự kiện mà UI đang dựa vào.
- Không chép mã opencode (TypeScript/Effect). Chỉ lấy cách chia khối; ghi nguồn trong chú thích module.

## 3. Ràng buộc

- Rust, Tauri v2, Ollama `/api/chat` với tool calling, model nhỏ 2–4B (qwen3.5:2b/4b, granite4:3b quyết định,
  bge-m3 embedding).
- Không thêm crate mới, trừ khi thật cần (`async-trait` không cần: dùng `Pin<Box<dyn Future>>` hoặc enum).
- Có các test hiện có: 71 test Rust, test live (`decision_live`, `embed_routes_live`, smoke
  `LIM_AGENT_SMOKE`). Tất cả phải vẫn đạt.
- `odysseus/` chỉ đọc. Commit chỉ khi người dùng yêu cầu, không có dòng Co-Authored-By.

## 4. Cấu trúc mới

Thư mục `src-tauri/src/agent/` thay cho `agent.rs`:

```
agent/
  mod.rs          re-export; hằng số chung (MAX_STEPS…)
  agents.rs       định nghĩa agent dạng cấu hình
  permission.rs   luật allow/ask/deny
  intent.rs       Intent, decision schema/prompt, rewrite, standalone, query (phần "2. intent" cũ)
  context.rs      instructions(), focus_messages, recent_context, earlier_links (phần "3" cũ)
  repair.rs       calls_from_text, repair_call, looks_like_call_text, echoes_tool_output (phần "4" cũ)
  urls.rs         grounded_url, ungrounded, exact_url_seen, unverified_links, host_of… (phần "5" cũ)
  pages.rs        opened_page, opened_new_page, first_result_url, blocked_*, fallback_answer
  session.rs      vòng lặp session (thay agent_loop)
  guards/
    mod.rs        trait Guard + thứ tự chạy
    lookup.rs     app tự tìm trước (pre_search) và app tự mở link tốt nhất khi model không mở
    open.rs       kết thúc khi đã mở trang ("Đã mở …"), trang chặn bot
    answer.rs     trả lời từ trang (wants_info, ANSWER_FROM_PAGE)
    nudge.rs      nhắc khi model im lặng / chỉ đưa link (ACT/OPEN_REMINDER), retry khi trả lời nằm trong thinking
    grounding.rs  chặn URL bịa, đếm refused, cảnh báo link chưa kiểm chứng
    duplicate.rs  tìm/fetch lặp lại → trả kết quả cũ và buộc trả lời (doom-loop của opencode)
  tool/
    mod.rs        trait Tool, ToolContext, ToolOutput, Registry
    clock.rs      current_time
    web.rs        web_search, fetch_url (+ searxng, duckduckgo, bing, public_page)
    browser.rs    browser_* (gọi vào crate::browser như hiện nay)
    files.rs      list_dir, read_file, write_file, delete_file
```

`embed.rs`, `browser.rs` (trình duyệt trong app), `searxng.rs` giữ nguyên vị trí.

### 4.1 Công cụ (`tool/`)

Theo opencode: mỗi công cụ là một đối tượng gồm tên, mô tả, schema đầu vào và hàm thực thi.

```rust
pub struct ToolOutput { pub text: String }            // giữ đơn giản; metadata để bước sau
pub struct ToolContext<'a> { client, cap, workspace: Option<&'a Path> }
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn spec(&self) -> Value;                           // JSON function schema gửi Ollama (giữ nguyên chữ hiện tại)
    fn title(&self, args: &Value) -> String;           // dòng hiển thị trên UI (thay agent::title)
    fn permission(&self, args: &Value) -> &'static str; // hành động để tra luật: "read" | "edit" | "web" | "browser" | "browser_act"
                                                        // nhận args vì browser_open không URL (mở theo số [i]) là browser_act, có URL là browser
    fn resource(&self, args: &Value) -> String;        // đường dẫn/URL để tra luật; "*" nếu không áp dụng
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> BoxFuture<'a, Result<String, String>>;
}
pub struct Registry { tools: Vec<Box<dyn Tool>> }   // all(), get(name), specs(filter)
```

- `turn_tools`, `tool_specs`, `tools_for`, `tool_enabled`, `file_tool`, `run`, `title` chuyển thành hàm của
  `Registry` và của từng công cụ. Thứ tự công cụ trong `tools` gửi model giữ đúng như hiện nay.
- Cắt ngắn kết quả (`truncate(text, cap)`) làm một chỗ trong session sau khi chạy, như opencode.

### 4.2 Quyền (`permission.rs`)

Theo opencode: luật `{action, resource, effect}` với effect `allow | ask | deny`, khớp ký tự đại diện `*`,
**luật khớp cuối cùng thắng**. Bộ luật mặc định tái tạo đúng hành vi hiện nay:

| action | resource | effect |
|---|---|---|
| `*` | `*` | allow |
| `edit` | `*` | ask (write_file, delete_file) |
| `browser_act` | `*` | ask (browser_click, browser_type, browser_open không URL) |

Kiểm tra workspace (đường dẫn phải nằm trong thư mục làm việc) và kiểm tra trang đổi sau khi xin phép vẫn do
công cụ/session làm như hiện nay, không chuyển thành luật.

### 4.3 Agent (`agents.rs`)

```rust
pub struct AgentInfo { id, name, prompt: fn(web, workspace) -> String, tools: fn(&ToolFlags) -> bool, rules: Vec<Rule>, guards: bool }
```

Hai agent dựng sẵn, chọn theo cài đặt hiện có (không thêm UI):
- `agent` — khi `settings.agent_mode`: toàn bộ công cụ theo `turn_tools(agent=true, web, workspace)`, bật
  guards, luật mặc định ở 4.2.
- `chat` — khi không bật Agent: công cụ như hiện nay (`current_time`, cộng `web_search`/`fetch_url` khi bật
  Tìm web), guards tắt (giống các nhánh `settings.agent_mode` hiện có).

### 4.4 Vòng lặp session (`session.rs`) và điểm móc

`run_turn(...)` giữ chữ ký của `agent_loop` (để `runtime.rs` chỉ đổi lời gọi) và làm:

1. Chuẩn bị lượt: quyết định ý định, `current_time`, `recent_context`, tìm trước (guard `lookup`).
2. Lặp tối đa `MAX_STEPS` vòng: gọi model (stream), gom tool call, chạy công cụ qua registry + quyền, đẩy kết
   quả vào `messages`.
3. Kết thúc: dọn câu trả lời, câu dự phòng, cảnh báo link, usage.

Guards cắm vào bốn điểm. Mỗi điểm trả một quyết định để session làm theo. Các điểm móc là **async** và nhận
`Turn` (có cả bộ gửi sự kiện `Emitter`), vì nhiều luật phải chạy công cụ và gửi `agent_step` ngay (app tự tìm,
app tự mở link). *(Quyết định của agent khi thiết kế; bản phác ban đầu là đồng bộ, không đủ.)*

```rust
pub enum Flow {
    Continue,                         // không làm gì thêm
    Finish(String),                   // thay câu trả lời bằng chuỗi này rồi kết thúc lượt ("Đã mở …")
    Retry { reminder: Option<String>, keep_draft: bool }, // bỏ bản nháp (text_reset), thêm nhắc nếu có, gọi model lại (nudge)
    ForceAnswer(Option<String>),      // vòng sau không có công cụ, thêm nhắc nếu có (trả lời từ trang)
}
trait Guard {
    async fn before_round(&mut self, turn: &mut Turn) -> Flow;                       // vd. đã mở trang → "Đã mở …"
    async fn before_tool(&mut self, turn: &mut Turn, call: &mut Call) -> Option<String>; // chặn (URL bịa, trùng lặp)
    async fn after_round(&mut self, turn: &mut Turn) -> Flow;                        // trả lời từ trang / kết thúc khi đã mở
    async fn on_stop(&mut self, turn: &mut Turn) -> Flow;                            // model dừng không gọi công cụ: nhắc, retry, app tự mở
}
```

Kết quả trả về của `run_turn` giữ như `agent_loop` (`Ok(false)` khi guard kết thúc sớm, `outcome(step, …)` khi
model dừng, để caller phân biệt "hết giới hạn output" với "xong"). Retry khi câu trả lời nằm trong thinking là
`Flow::Retry` có `think: false` (trường thêm vào `Turn`).

`Turn` gom trạng thái mà nay là biến cục bộ trong `agent_loop`: `messages`, `steps`, `seen`, `content`,
`intent`, `site`, `open_before`, `user_url`, `wants_info`, `force_answer`, `nudged`, `refused`.

Thứ tự guards giữ đúng thứ tự các nhánh trong `agent_loop` hiện tại; mỗi guard mang theo chú thích "vì sao"
(số đo, model nào lỗi) đang có trong mã.

## 5. Cách làm đã cân nhắc

- **A — tái cấu trúc theo khung opencode, giữ nguyên hành vi** (đã chọn). Rủi ro thấp, kiểm chứng được bằng test
  và chạy thử; là nền cho bước sau.
- **B — A cộng todo, agent phụ, nén ngữ cảnh, chọn agent.** Lớn hơn nhiều; model 2–4B dùng todo/agent phụ kém.
  Để thành các bước sau, mỗi tính năng đo riêng trên model nhỏ.
- **C — viết lại kiểu opencode, model tự lái, bỏ guards.** Loại: các lỗi đã sửa (mở sai trang, "Đã mở" mà
  không làm gì, bịa link) sẽ quay lại.

## 6. Thứ tự làm

Mỗi bước build và chạy đủ test trước khi sang bước sau:

1. Chuyển `agent.rs` thành `agent/mod.rs` + tách `intent`, `context`, `repair`, `urls`, `pages` (chỉ di chuyển
   mã, giữ tên hàm; `pub use` để `runtime.rs` không đổi).
2. `tool/` + `Registry`; `agent::run`, `turn_tools`… gọi qua registry.
3. `permission.rs`; `needs_approval` + nhánh `browser_approval` trong vòng lặp dùng luật.
4. `agents.rs`.
5. `session.rs` + `guards/`; `runtime.rs` gọi `session::run_turn` thay `agent_loop`.
6. Chuyển nốt phần Agent khỏi `runtime.rs` (người dùng duyệt 10/12): `decide`, `structured` → `agent/intent.rs`;
   `app_runs`, `PendingApproval`, `recent_turns`, `chat_lookup`, `outcome` → `agent/session.rs`;
   `agent_smoke` và test live Agent (`agent_live_tests`) → `agent/`.
7. Tách phần còn lại của `runtime.rs` thành thư mục `runtime/` theo cách opencode chia `session/` (người dùng
   duyệt 10/12; chỉ di chuyển mã, không đổi logic): `mod.rs` (Runtime, emit, Counts, Step), `commands.rs`
   (lệnh Tauri), `turn.rs` (start/continue/cancel_turn, generate, continue_generate), `stream.rs`
   (stream_chat, stream_from, ThinkSplit, consume), `compaction.rs`. Đường dẫn lệnh Tauri trong `lib.rs` giữ
   tên lệnh như cũ.
8. Dọn: xoá re-export thừa, cập nhật chú thích đầu module, ghi nguồn opencode.

## 7. Kiểm tra

- `cargo test --no-default-features --lib`: 71 test hiện có đạt; thêm test cho `permission` (luật cuối thắng,
  `*`), `Registry` (đủ 15 công cụ, đúng thứ tự, đúng bộ lọc theo agent/web/workspace).
- `LIM_EMBED_LIVE=1` test embedding đạt.
- Smoke `LIM_AGENT_SMOKE` với qwen3.5:4b, so với nhánh gốc:
  1. "mở gội đầu của thằng ngọt đê" → video Gội Đầu trên YouTube
  2. "mở trang thời tiết đà nẵng và thống kê cho tôi" → trả lời bằng số liệu từ trang
  3. "mở trang chủ real madrid" rồi "có những gì trong này" → mở trang chủ, rồi liệt kê nội dung
  4. "truy cập trang chủ MU" → manutd.com
  5. "mở bài period của iri trên youtube" → MV
  6. "vào shopee tìm tai nghe" → trang tai nghe Shopee
  7. "ai là tổng thống mỹ hiện tại" → trả lời có nguồn
- `npx tsc --noEmit` đạt (frontend không đổi).

**Thế nào là đạt cho smoke** *(quyết định của agent khi thiết kế)*: model nhỏ không cố định nên không so chữ
từng chữ. Kết quả gốc đã ghi ngày 10/12 trên nhánh gốc (mỗi câu chạy 1 lần, đều đạt; bảng trong nhật ký Notion).
Mỗi câu chạy 1 lần trên nhánh mới. Đạt khi cùng **loại kết quả**: cùng trang web/loại trang được mở (YouTube
video, manutd.com, trang tai nghe Shopee…), và với câu cần thông tin thì câu trả lời có nội dung từ trang chứ
không chỉ "Đã mở". Câu nào lệch thì chạy lại tối đa 3 lần trên cả hai nhánh; chỉ tính là hồi quy khi nhánh mới
kém hơn nhánh gốc ở số lần đạt.

## 8. Để người làm tự quyết

- Tên hàm nội bộ, cách chia nhỏ trong mỗi tệp, kiểu future của `Tool::run`.
- Có giữ `pub use` tạm trong `agent/mod.rs` để chuyển dần hay không.
- Cách truyền `emit`/`channel` vào session (struct `Emitter` hay tham số).
