# Open Harness CLI

Open Harness CLI chạy độc lập trên Windows x64. Giải nén ZIP, mở PowerShell hoặc Windows Terminal tại thư mục dự án và chạy đường dẫn tới **open-harness.exe**. CLI dùng các model đã tải trong Ollama trên máy. Chạy **open-harness doctor** để kiểm tra kết nối.

## Làm việc trong repo

- **Nền:** CLI mặc định dùng nền của terminal. Gõ **/theme** để chọn **Tối** hoặc **Sáng** (CLI tự tô nền) hay **Theo terminal**; lựa chọn được lưu cho lần sau. Chạy một lần với `--theme dark|light|auto` cũng được.
- **Plan** là chế độ mặc định. Đặt câu hỏi về mã, dùng **@** để chọn tệp. Chọn **/models** để đổi model và **/sessions** để mở phiên cũ.
- **/mode** chuyển sang Build. Khi đề xuất ghi tệp hoặc chạy kiểm tra, app hiện diff hoặc lệnh thực tế. Cuộn để xem hết, rồi nhấn **Y** để duyệt hoặc **N** để từ chối. **Ctrl+C** dừng lượt đang chạy và giữ phần đã nhận.
- **/new** tạo phiên. Phiên chat nằm chung một kho với Desktop (**%APPDATA%\dev.lim.harness\harness.sqlite3**), nên chat ở bên nào cũng mở và nói tiếp được ở bên kia; phiên từ app có nhãn **app** trong **/sessions**. Model đã chọn, tác vụ và cài đặt của CLI vẫn lưu riêng theo workspace dưới **%LOCALAPPDATA%\OpenHarness\cli**. Có thể mở Desktop cùng lúc với một phiên CLI tương tác; mỗi phiên chỉ chạy một lượt tại một thời điểm.
- Lần đầu mở, CLI chuyển các phiên cũ của nó sang kho chung rồi xoá bản cũ. Khi đặt **OPEN_HARNESS_DATA_DIR** mà không đặt **LIM_HARNESS_DESKTOP_DB**, phiên chat nằm trong **chats.sqlite3** ở thư mục đó, tách khỏi dữ liệu thật.
- **/memory** liệt kê ghi nhớ, **/memory show ID** xem một mục, **/memory forget ID** thu hồi (có hỏi lại). **/privacy** xem những gì đã rời máy, **/privacy local-only on|off** bật hoặc tắt chế độ chỉ chạy trên máy cho cả app. **/rules** xem `AGENTS.md` của dự án, **/rules on|off** cho dùng hoặc bỏ ([chi tiết](project-rules.md)). **/project** và **/agent** làm việc với agent và skill của dự án ([chi tiết](project-skills.md)).
- Vạch trước câu hỏi cho biết nơi model chạy: **▌** liền là trên máy, **┋** đứt là online.
- **--workspace PATH** chọn thư mục khác. **NO_COLOR=1** tắt màu. CLI dùng dấu gạch chéo thông thường cho đường dẫn hiển thị.
- **Mầm**, linh thú ngồi ở mép phải ô nhập, đổi dáng khi Ollama đang chạy và khi có thao tác chờ duyệt. Đặt **OPEN_HARNESS_NO_ANIMATION=1** để giữ hình tĩnh. Terminal nhỏ dùng thanh tiêu đề gọn.
- Chat hiển thị hoạt động như đọc tệp, tìm trong repo và chuẩn bị diff. Khi Ollama gửi phần suy luận, nhấn **F2** để mở hoặc thu gọn bản xem trước của lượt gần nhất. Bản xem trước ở trong bộ nhớ phiên mở và không đi vào đầu ra của lệnh **run**.

## Script và tác vụ

~~~powershell
open-harness models
open-harness run --model 'tên-model' 'Mô tả kiến trúc của repo'
Get-Content -Raw -Encoding utf8 .\prompt.txt | open-harness run --stdin --jsonl
open-harness tasks add test -- (Get-Command cargo.exe).Source test --locked
open-harness tasks list
~~~

Gửi stdin dưới dạng UTF-8. PowerShell 7 dùng UTF-8 mặc định. Trong Windows PowerShell 5.1, đặt **$OutputEncoding = [System.Text.UTF8Encoding]::new($false)** trước khi pipe tiếng Việt. **run** ghi chữ lên stdout, hoặc ghi từng sự kiện JSONL khi dùng **--jsonl**. Nó dùng công cụ chỉ đọc và không lưu lượt chạy vào lịch sử.

Tác vụ dùng đường dẫn tuyệt đối tới **.exe**, chạy ở workspace đã chọn và hết hạn sau 120 giây. Model chỉ chọn tên trong danh sách cậu đã đăng ký. Lệnh build/test chạy với quyền Windows của cậu sau khi duyệt, vì vậy hãy kiểm tra thư mục và đối số khi app xin phép.

## Cookbook model

Cookbook có sẵn trong CLI, không cần plugin, và dùng chung phần lõi với cửa sổ Cookbook của Desktop (`harness-core/src/cookbook.rs`).

~~~powershell
open-harness cookbook                      # máy, Ollama, model đã tải và model đang nạp
open-harness cookbook list                 # gợi ý model vừa máy; --all để xem cả model không vừa và model embedding
open-harness cookbook load qwen3:4b        # tải nếu thiếu, nạp ở context 8192 và chọn cho workspace
open-harness cookbook pull bge-m3          # chỉ tải
open-harness cookbook unload qwen3:4b      # giải phóng bộ nhớ, giữ tệp
open-harness cookbook remove qwen3:4b      # hỏi y/N; dùng --yes trong script
~~~

- **Trong chat:** bấm **Ctrl+P**, chọn **Cookbook** (hoặc gõ `/cookbook`). Menu liệt kê model vừa máy kèm dung lượng tải và bộ nhớ cần. Enter để tải nếu chưa có, nạp và chuyển phiên chat sang model đó. Tiến độ hiện trong khung chat; **Ctrl+C** dừng, phần đã tải được Ollama giữ lại.
- **Đánh giá vừa máy:** dùng cùng công thức với Desktop, tính ở context 8192 là context CLI dùng khi chat. VRAM và RAM được xét riêng, có chừa dự phòng.
- **Bộ nhớ của model đang nạp** được tính là dùng lại được, vì Ollama giải phóng model đó khi cần chỗ cho model khác. Dòng cuối của `list` ghi rõ đã cộng bao nhiêu.
- **Thứ tự trong `list`:** model có `tools` xếp trước, vì chế độ Build cần gọi công cụ. Model embedding và bản `-text` (model gốc, không chat được) chỉ hiện khi dùng `--all`.
- **Danh mục** là bản đi kèm app (`src/data/model-catalog.json`). CLI chưa tự cập nhật danh mục online như Desktop.
- **Tiến độ tải** tính theo từng layer, như Ollama báo. Ctrl+C dừng CLI; phần đã tải được Ollama giữ lại để tải tiếp.

## Bộ nhớ

CLI dùng chung kho memory với app desktop: vault Obsidian hoặc DB của app, theo lựa chọn trong app. Mỗi lượt chat (TUI và `run`) tìm các ghi nhớ liên quan, theo từ khoá, mức dùng và nghĩa (khi có model embedding như `bge-m3`). Các ghi nhớ này được đặt trước câu hỏi dưới dạng dữ liệu tham khảo, và model trích dẫn bằng `[vault:N]`. Lượt chat ghi lại ghi nhớ nào đã được dùng và được trích dẫn vào DB riêng của CLI. Ghi chú trong vault không bị sửa.

```powershell
open-harness memory status
open-harness memory search "câu hỏi"
open-harness memory list
open-harness memory show ID
open-harness memory forget ID
open-harness memory use D:\Vault
open-harness memory use desktop
open-harness memory use off
```

- `forget` thu hồi ghi nhớ và giữ lại lịch sử của nó.
- `use D:\Vault` chọn một vault riêng cho CLI; `use desktop` quay về theo app; `use off` tắt memory trong CLI.
- CLI chưa tự ghi ghi nhớ mới; việc đó vẫn do app desktop làm. Với model online, khối memory cũng đi qua bộ lọc riêng tư.
- `memory proposals`, `memory accept ID` và `memory reject ID` dùng để duyệt các ghi nhớ mà agent khác đề xuất qua MCP.
- Agent khác (Claude Code, OpenCode…) dùng bộ nhớ này qua `open-harness mcp`; xem [mcp.md](mcp.md).

## Model online và bộ lọc riêng tư

Model Ollama cloud (tag `-cloud`) chạy ngoài máy. Với model này, mỗi request được che dữ liệu nhạy cảm trước khi gửi, còn câu trả lời được đổi lại trên máy. Dòng trạng thái của TUI ghi `online · lọc riêng tư`. Lệnh `open-harness privacy` xem trạng thái, thử bộ lọc, cài và bật NER, và xem nhật ký. Chi tiết ở [privacy.md](privacy.md).

## Nhà cung cấp model (/connect)

Ngoài Ollama, CLI chat được với model của nhà cung cấp khác. Gõ **/connect** trong TUI (hoặc `open-harness connect`), chọn nhà cung cấp:

| Nhà cung cấp | Kết nối | Ghi chú |
| --- | --- | --- |
| ChatGPT | Đăng nhập trên trình duyệt | Cần tài khoản ChatGPT **Plus/Pro** còn hạn; tài khoản Free bị OpenAI từ chối (`invalid_grant`). |
| OpenCode Zen | API key (opencode.ai/console) | Có model miễn phí như Big Pickle. Model Claude/Gemini trên Zen chưa hỗ trợ. |
| OpenAI API | API key | Dùng Responses API. |
| OpenRouter | API key | Model có đuôi `:free` dùng được với key miễn phí. |
| Máy chủ trên máy này (`local-server`) | Địa chỉ, thêm API key nếu máy chủ cần | vLLM, LM Studio, llama.cpp… ở `127.0.0.1`/`localhost`. Không che, dùng được khi bật "chỉ chạy trên máy". |
| Máy chủ khác (`remote-server`) | Địa chỉ, thêm API key nếu máy chủ cần | Máy khác, kể cả trong mạng nội bộ. Luôn che. Ngoài mạng nội bộ cần `https://`. |

### Máy chủ kiểu OpenAI

Dùng được với máy chủ có `/v1/models` và `/v1/chat/completions` (Chat Completions, trả lời dạng stream). Địa chỉ gõ gọn cũng được: `127.0.0.1:8000` thành `http://127.0.0.1:8000/v1`. Trong TUI, gõ địa chỉ, dấu cách, rồi API key nếu cần. Ví dụ với vLLM:

```text
vllm serve Qwen/Qwen3-8B --enable-auto-tool-choice --tool-call-parser hermes --reasoning-parser qwen3
open-harness connect local-server
```

- Agent/Code cần máy chủ nhận tool: vLLM bật hai cờ trên, llama.cpp bật `--jinja`. App tự hỏi thử mỗi model một lần bằng một từ cố định; model không nhận tool vẫn chat được.
- Máy chủ trên máy này mà tự chuyển tiếp ra ngoài (LiteLLM, đường hầm SSH) thì app không biết được: nhập nó ở `remote-server` để nội dung được che.
- Cửa sổ context do máy chủ đặt lúc khởi động. App đọc `max_model_len` của vLLM; với máy chủ không báo số này, chỉnh Context trong Cài đặt cho khớp.
- Chưa có: gửi ảnh thẳng cho máy chủ, chỉnh temperature/top-p, và các việc nền (ghi nhớ tự động, soạn bản nháp, viết lại câu tìm). Các việc nền vẫn chỉ dùng Ollama.

- Key và phiên ChatGPT lưu trong Windows Credential Manager, không ghi ra tệp. Ô nhập key hiện dấu chấm.
- Model ghi dạng `<nhà cung cấp>:<model>`, ví dụ `opencode:big-pickle`. **/models** gộp model Ollama với model của các nhà cung cấp đã kết nối; gõ để lọc.
- Mọi model ngoài máy (tất cả trừ Ollama và `local-server`) đi qua bộ lọc riêng tư như model Ollama cloud, và vẫn dùng được tool.
- Ngoài TUI: `open-harness providers` (danh sách), `providers models ID`, `providers test ID`, `providers logout ID`.
- Desktop có cùng ba nhà cung cấp dùng API key và hai loại máy chủ ở **Cookbook → Gói AI**, dùng chung key với CLI (cùng tên trong Credential Manager): kết nối ở một bên thì bên kia cũng đã kết nối. Model của chúng hiện trong ô chọn model, theo từng nhà cung cấp. Lượt chat đi đường của model online: che dữ liệu, có Agent/Code khi model hỗ trợ tool, ảnh gửi dưới dạng chữ đã che. ChatGPT trên desktop vẫn có luồng đăng nhập và màn duyệt riêng.

## Plugin

Trong giao diện chat, **/plugins** liệt kê plugin đã cài (bật/tắt, gỡ) và plugin dựng sẵn chưa cài (cài); `/plugins install ĐƯỜNG_DẪN` cài từ tệp .zip hoặc thư mục. Plugin có phần chạy nền sinh lệnh `/<id>bot`: **/discordbot** chỉ có khi plugin Discord đã cài và đang bật. Gõ **/discordbot** (hoặc chọn trong Ctrl+P) để bật bot Discord hai chiều chạy nền; dòng trạng thái hiện `bot Discord đang chạy`, nhật ký của bot hiện ở dòng thông báo, gõ lại `/discordbot` để tắt, thoát CLI thì bot dừng. Ngoài giao diện chat: `open-harness plugins listen discord --model qwen3:8b` (Ctrl+C để dừng). Model của bot lấy theo thứ tự: cài đặt **model** của plugin (hoặc `/model` trong Discord), `--model`, rồi model của workspace; dùng được cả model `/connect` như `opencode:big-pickle`. Xem [Bot Discord](plugins.md#bot-discord).

CLI dùng chung plugin với Desktop: `open-harness plugins list|install|remove|restore|enable|disable|config|action|call|audit`. Trong Build, model thấy tool của plugin đang bật và tool gửi ra ngoài đi qua màn duyệt Y/N; Plan và **run** chỉ có tool đọc. Xem [Plugin API](plugins.md).

## Build ZIP

Từ thư mục repo, chạy **powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-cli.ps1**. Cần Rust MSVC và Microsoft C++ Build Tools để build. ZIP được tạo trong **artifacts/open-harness-cli/**.

Chạy **python scripts/check-cli-tui.py PATH_TO_EXE --samples 20** để kiểm tra qua Windows ConPTY với workspace và hồ sơ giả lập. Phép đo khung hình đầu gồm thời gian bắt đầu tiến trình và dữ liệu terminal đến bộ đọc, được chạy riêng với thời gian sinh chữ của Ollama.

