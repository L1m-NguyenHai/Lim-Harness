# Agent coding — thiết kế

Ngày: 10/12/2026. Nhánh nền: `refactor/agent-opencode` (cấu trúc agent theo opencode: `agent/agents.rs`,
`agent/tool/`, `agent/permission.rs`, `agent/session.rs`, `agent/guards/`).

## 1. Mục đích

Người dùng muốn Lim Harness làm được việc lập trình nhẹ với model local: đọc và tìm trong mã của một thư mục dự án,
sửa từng đoạn, tạo tệp, chạy lệnh (test, script) rồi sửa tiếp theo kết quả. Cách làm theo bộ công cụ coding của
anomalyco/opencode (read, list, glob, grep, edit, write, bash; MIT; chỉ học cấu trúc, không chép mã).

Người dùng yêu cầu bỏ hết các lần thử "Chế độ Code" trước (Filesystem MCP, Desktop Commander MCP, bản tự viết cũ):
không dùng lại mã hay quyết định của chúng. Lần này xây trên registry/agent/permission vừa làm.

## 2. Mục tiêu, ngoài phạm vi, điều không được xảy ra

**Mục tiêu**
- Agent thứ ba **"code"**, chọn ở ô chọn chế độ cạnh ô nhập: Chat / Agent / Code.
- Công cụ mới trong `agent/tool/`, mỗi công cụ tự khai báo quyền và nơi được dùng (`Tool::offered`):
  `glob`, `grep`, `edit`, `run_command`; `read_file` có thêm số dòng và đọc theo đoạn; dùng lại `list_dir`,
  `write_file`, `delete_file`.
- Thẻ xin phép hiện **diff** cho `edit`, **lệnh và thư mục** cho `run_command`.
- Luật quyền: đọc/tìm chạy luôn; sửa/ghi/xoá và chạy lệnh hỏi trước (mặc định). Luật có sẵn cơ chế
  `allow/ask/deny` theo `(action, resource)` để sau này "luôn cho phép `cargo test*`" mà không đổi mã công cụ.

**Ngoài phạm vi (lần này)**
- MCP, LSP, agent con, todo list, nén hội thoại riêng cho code, công cụ git, nút Hoàn tác, cô lập tiến trình
  (sandbox), nhiều thư mục làm việc trong một phiên, giao diện để sửa luật quyền.

**Không được xảy ra**
- Công cụ tệp (`read_file`, `glob`, `grep`, `edit`, `write_file`, `delete_file`, `list_dir`) đọc/ghi ngoài thư mục làm việc.
  Lệnh của `run_command` chạy trong thư mục làm việc nhưng có thể đụng ra ngoài; lớp bảo vệ là người dùng duyệt từng
  lệnh (người dùng chọn, xem 5.3).
- Lệnh chạy mà người dùng chưa bấm Cho phép (với luật mặc định).
- Hành vi Chat và Agent hiện có thay đổi (smoke 7 câu của Agent và test hiện có vẫn đạt).
- Lệnh treo hoặc tiến trình con còn chạy sau khi hết giờ / người dùng bấm Dừng.

## 3. Ràng buộc

- Windows, PowerShell 5.1 (`powershell.exe -NoProfile -NonInteractive -Command`). Đường dẫn Windows và `/` đều
  phải dùng được.
- **Nhiều model, không riêng qwen** (yêu cầu người dùng): qwen3.5, qwen2.5-coder, llama3.2, granite4 và model
  khác trên Ollama, cỡ 2–14B. Không viết hướng dẫn, mô tả công cụ hay cách sửa lỗi chỉ đúng với một họ model. Xem 5.7.
- Mọi đường dẫn đi qua `harness_core::workspace::workspace_path` (đã chặn `..`, đường dẫn tuyệt đối ngoài thư
  mục, link).
- Không thêm thư viện cần tải mới nếu đã có thứ tương đương trong cây phụ thuộc: `walkdir`, `glob`, `regex` đã có
  trong `Cargo.lock` (đưa lên phụ thuộc trực tiếp). `tokio` có feature `process`; `windows-sys` có Job Object
  (đang dùng để tắt SearXNG theo app) để dừng cả cây tiến trình.
- Kết quả công cụ có giới hạn kích thước (`ToolContext::cap`), cắt có ghi chú.
- Tiếng Việt cho mô tả công cụ, tiêu đề bước và lỗi, như các công cụ hiện có.

## 4. Các hướng đã cân nhắc

| Hướng | Ưu | Nhược |
|---|---|---|
| **A. Tự viết công cụ trong registry** (chọn) | Không cần Node/npm; tự chỉnh mô tả/lỗi cho model nhỏ; khớp registry, permission, guard vừa xây | Tự viết ~5 công cụ |
| B. Dùng MCP server có sẵn (Desktop Commander) | Nhiều công cụ sẵn | Cần Node/npm; khó chỉnh cho model nhỏ; đi ngược registry; người dùng đã bỏ |
| C. Kết hợp (tệp tự viết, lệnh qua MCP) | — | Vẫn cần Node chỉ cho một công cụ |

Người dùng chọn **A**.

**Chạy lệnh:** hai cách — (1) mọi lệnh chạy bằng PowerShell trong thư mục làm việc, có giờ hạn, **lần nào cũng
hỏi** (cách opencode); (2) danh sách lệnh cho phép, không qua shell. **Người dùng chọn (1)**, kèm: giới hạn đường dẫn
chỉ áp dụng cho công cụ tệp; với lệnh, lớp bảo vệ là duyệt từng lệnh, thẻ xin phép cảnh báo khi lệnh có đường dẫn
tuyệt đối hoặc `..`. Luật quyền cho phép sau này đặt allow/deny theo mẫu lệnh.

## 5. Thiết kế

### 5.1 Agent "code" (`agent/agents.rs`)
- `AgentInfo` có thêm agent `code`: không bật các guard dành cho mở trang (`nudge` theo mở trang, `lookup`,
  `answer`, `open`), không gọi model ra quyết định ý định, không tìm trước. Guard chung `duplicate`, `grounding`
  vẫn chạy.
- Hướng dẫn riêng (system prompt tiếng Việt, ngắn): làm việc trong thư mục dự án; đọc trước khi sửa; sửa bằng
  `edit` (đoạn cũ chép nguyên văn), không viết lại cả tệp; chạy test/lệnh để kiểm tra; trả lời ngắn điều đã làm.
- Công cụ được dùng: `current_time`, `list_dir`, `glob`, `grep`, `read_file`, `edit`, `write_file`, `delete_file`,
  `run_command`; thêm `web_search`, `fetch_url` khi bật Tìm web. Không có công cụ trình duyệt.
- **Thời gian và số vòng** *(quyết định của agent)*: hiện mọi lượt bị dừng cứng sau 300 giây
  (`runtime/turn.rs`) và tối đa 10 vòng model (`MAX_STEPS`). Một lượt code (đọc → sửa → chờ cho phép → chạy test →
  sửa lại) dễ vượt cả hai. Agent code: giới hạn lượt 30 phút (ban đầu 15 phút; đo 10/12: qwen3.5:4b viết trang GREEN LEAF 3 tệp mất 1.120 giây), **không tính thời gian chờ người dùng bấm cho phép**;
  tối đa 25 vòng; mỗi lệnh lấy `min(timeout, thời gian lượt còn lại)`. Chat/Agent giữ 300 giây và 10 vòng —
  giới hạn đặt trong `AgentInfo`.
- Cần thư mục làm việc: nếu chưa chọn, lượt Code trả lời ngay bằng hướng dẫn chọn thư mục (không gọi model).
- `Tool::offered(agent, web, workspace)` hiện nhận `agent: bool`; đổi thành nhận agent id (`"chat"|"agent"|"code"`)
  để mỗi công cụ nói mình thuộc agent nào. `turn_tools_matches_old_filter` giữ nguyên kết quả cho chat/agent.

### 5.2 Công cụ (`agent/tool/`)
Đặt trong `tool/code.rs` (glob, grep), `tool/edit.rs` (edit), `tool/shell.rs` (run_command); `files.rs` mở rộng
`read_file`.

| Công cụ | Tham số | Hành vi | Quyền (action) |
|---|---|---|---|
| `read_file` | `path`, `offset?` (dòng bắt đầu, 1), `limit?` (số dòng, mặc định 400) | Ở agent code: trả các dòng kèm số dòng (`  12│ …`); cho biết tổng số dòng và còn bao nhiêu. Ở agent cũ: giữ nguyên đầu ra hiện tại | `read` |
| `glob` | `pattern` (vd `**/*.py`), `path?` | Danh sách tệp khớp, tương đối với thư mục làm việc, tối đa 200, sắp theo thời gian sửa mới nhất | `read` |
| `grep` | `pattern` (regex), `path?`, `include?` (glob) | Các dòng khớp `tệp:số dòng: nội dung`, tối đa 100 dòng | `read` |
| `edit` | `path`, `old_string`, `new_string`, `replace_all?` | Thay `old_string` bằng `new_string`; lỗi nếu không thấy hoặc thấy nhiều lần mà không có `replace_all`; `old_string` rỗng + tệp chưa có = tạo tệp | `edit` |
| `write_file` | như hiện có | Giữ nguyên | `edit` |
| `run_command` | `command`, `timeout?` (giây, mặc định 60, tối đa 300) | PowerShell trong thư mục làm việc; trả mã thoát + stdout/stderr (UTF-8), cắt theo `cap` giữ phần cuối | `shell` |

- `glob`/`grep` bỏ qua `.git`, `node_modules`, `target`, `dist`, `build`, `.venv`, `__pycache__` và tệp nhị
  phân; không đọc `.gitignore` (lần này).
- `edit` so khớp: chuẩn hoá xuống dòng `\r\n`/`\n` khi tìm, giữ kiểu xuống dòng của tệp khi ghi.
- `run_command`: biến môi trường `PYTHONIOENCODING=utf-8`, `[Console]::OutputEncoding` UTF-8; chạy trong Job
  Object; hết giờ hoặc lượt bị huỷ thì dừng cả cây tiến trình và báo "đã dừng sau N giây". Không nhận lệnh rỗng.
- `resource` của `edit`/`write_file`/`delete_file` là đường dẫn; của `run_command` là chính lệnh.

### 5.3 Quyền (`agent/permission.rs`)
- Luật mặc định của agent code: `("*","*",Allow)`, `("edit","*",Ask)`, `("shell","*",Ask)`.
- Thẻ xin phép (`AgentSteps.tsx`): `edit` hiện diff từng dòng (`-` cam, `+` xanh) tính trước khi ghi;
  `run_command` hiện lệnh và thư mục, kèm dòng cảnh báo "Lệnh có đường dẫn ra ngoài thư mục dự án" khi lệnh chứa
  đường dẫn tuyệt đối (`C:\`, `\\máy\thư-mục`, `~`, `$env:`) hoặc `..` — chỉ cảnh báo, không chặn; `write_file` giữ như hiện tại
  (nội dung).

### 5.4 Guard riêng cho code (`agent/guards/`)
- **`read_before_edit`** (agent code): `edit`/`write_file` vào một tệp **đã tồn tại** mà trong lượt này chưa đọc
  (`read_file`) thì bị chặn với lỗi "Đọc tệp trước khi sửa" — model nhỏ hay đoán nội dung (opencode cũng buộc
  đọc trước khi sửa).
- Các guard khác để sau khi đo bằng smoke.

### 5.5 Bối cảnh đầu lượt (agent code)
- Bước "Xem thư mục dự án" do app chạy (như `current_time` ở agent): cây thư mục làm việc tối đa 2 cấp, 100 mục,
  bỏ các thư mục ở 5.2. *Đề xuất của agent:* model nhỏ ít tự khám phá.

### 5.6 Giao diện
- Ô chọn chế độ: thêm `Code`. Cài đặt phiên lưu agent đã chọn (trường mới, ví dụ `agent: "chat"|"agent"|"code"`;
  `agent_mode` cũ đọc được → `agent`). Placeholder ô nhập ở Code: "Giao việc lập trình trong thư mục dự án…".
- Ở Code, dòng thư mục làm việc hiện ngay dưới ô nhập (dùng lại `AgentWorkspace`).

### 5.7 Nhiều model (`agent/model.rs`, mới)

Thử ngày 10/12 với hai yêu cầu "Đọc tệp calc.py giúp tôi" và "chạy test bằng pytest", có công cụ `read_file` và
`run_command`:

| Model | Kết quả |
|---|---|
| qwen3.5:4b, granite4:3b | gọi đúng công cụ chuẩn, đúng tham số |
| llama3.2:3b | gọi công cụ chuẩn nhưng chọn sai: đọc tệp bằng `run_command "calc.py"` |
| qwen2.5-coder:3b | không gọi công cụ chuẩn; viết JSON vào câu trả lời, tham số lồng sai `{"path":{"type":"string","value":"calc.py"}}` |

Thiết kế (áp dụng cho agent code; Chat/Agent không đổi):
- **Hồ sơ model** `ModelProfile` lấy từ `/api/show` (capabilities, family) — không theo tên cố định:
  `native_tools` (có "tools"), `thinks` (có "thinking"). Từ đó quyết định cách gửi công cụ và có bật think hay không.
- **Đọc lời gọi công cụ trong văn bản:** khi model không trả `tool_calls` mà câu trả lời là JSON
  `{"name": <tên công cụ có thật>, "arguments"|"parameters": {...}}` — trần, trong khối ```` ```json ````, hoặc trong thẻ
  `<tool_call>` — app coi đó là lời gọi công cụ, chạy như bình thường và bỏ đoạn JSON khỏi câu trả lời. Tên không có
  thật thì để nguyên là văn bản.
- **Tham số dễ dãi, chung cho mọi công cụ code:** gỡ dạng lồng `{"type":..,"value":X}` → `X`; tên khoá gần đúng
  (`file_path`/`filepath`/`file` → `path`, `old_text`/`oldText`/`search` → `old_string`, `new_text`/`replace` →
  `new_string`, `cmd` → `command`); số dạng chuỗi → số. Bảng ánh xạ nằm ở một chỗ.
- **Lỗi chỉ đường:** lỗi công cụ nói công cụ đúng cần dùng. Ví dụ `run_command` mà lệnh chỉ là tên một tệp có trong
  thư mục → "Muốn xem nội dung tệp thì dùng read_file với path=…"; `edit` không thấy đoạn cũ → kèm vài dòng gần
  giống nhất của tệp.
- **Mẫu lấy mẫu (sampling):** ở agent code bỏ `repeat_penalty`, `top_k`, `top_p` của cài đặt chung và giới hạn
  `temperature ≤ 0.3` — mã lệnh lặp lại từ khoá nhiều nên phạt lặp làm hỏng lời gọi công cụ. *Đề xuất của agent;
  đo lại bằng smoke trên nhiều model.*
- **Model không có "tools"** (người dùng chọn): không chạy lượt Code; trả lời ngay "Model {tên} chưa hỗ trợ gọi
  công cụ nên không dùng được chế độ Code. Hãy đổi sang model hỗ trợ: …" kèm tên các model đã cài có "tools" (nếu
  có). Phần đọc lời gọi JSON trong văn bản chỉ dành cho model có "tools" nhưng viết lời gọi thành văn bản
  (qwen2.5-coder).

### 5.8 Bộ nhớ Obsidian ở lượt Code (người dùng chọn)
- Vẫn chèn ghi chú vault và ghi nhớ liên quan vào câu hỏi như mọi lượt.
- **Không** tự trích ghi nhớ sau lượt Code (`memory_runtime::finish_turn`), để lệnh, kết quả test và nội dung tệp
  không vào vault. Chat/Agent giữ nguyên. Cờ đặt trong `AgentInfo` (ví dụ `extract_memory: bool`).

### 5.9 Kiểm tra
- Test đơn vị cho từng công cụ (thư mục tạm): đọc theo đoạn có số dòng; glob/grep bỏ thư mục rác; edit không
  thấy / nhiều chỗ / `replace_all` / CRLF; run_command mã thoát, UTF-8, hết giờ dừng cả cây tiến trình; đường dẫn
  ngoài thư mục bị chặn cho mọi công cụ tệp mới; cảnh báo lệnh có đường dẫn tuyệt đối / `..`;
  model không có "tools" ở Code → thông báo đổi model, không gọi model; lượt Code không trích ghi nhớ; luật mặc định của code hỏi `edit` và `shell`; `read_before_edit`.
- Test chọn agent: `select("code")`, công cụ đúng danh sách; chat/agent không đổi.
- Test đơn vị cho 5.7: đọc lời gọi JSON trần / trong khối json / trong thẻ `<tool_call>`; tên không có thật để
  nguyên; gỡ `{"type","value"}`; ánh xạ tên khoá; lỗi chỉ đường của `run_command` với tên tệp.
- Smoke code chạy **lần lượt trên qwen3.5:4b, qwen2.5-coder:3b, llama3.2:3b, granite4:3b** (các model đang cài; dự án
  Python mẫu trong thư mục tạm, cho phép tự động), ghi kết quả theo từng model — bộ việc:
  1. "chạy test" → chạy lệnh, báo test nào lỗi;
  2. "sửa lỗi hàm add rồi chạy lại test" → `read_file` → `edit` → `run_command` đạt;
  3. "thêm hàm subtract kèm test" → edit/ghi, test đạt;
  4. "tìm chỗ gọi hàm add" → grep, trả lời đúng tệp:dòng;
  5. "tạo tệp hello.py in xin chào rồi chạy" → in đúng tiếng Việt;
  6. từ chối quyền ở bước sửa → không thử lại, trả lời.
  Đo số việc đạt; ghi kết quả, không đặt ngưỡng trước.
- Smoke 7 câu của Agent và 82 test hiện có vẫn đạt.

## 6. Phần để người triển khai quyết định
- Tên trường lưu agent trong cài đặt phiên và cách chuyển dữ liệu cũ.
- Cách tính diff (thuật toán dòng đơn giản là đủ).
- Câu chữ mô tả công cụ và lỗi (tiếng Việt, ngắn, có ví dụ tham số).
- Cách smoke harness chọn agent code (biến môi trường).
