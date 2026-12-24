# Agent, trình duyệt và tìm web (SearXNG)

| Chế độ | Quyền |
|---|---|
| **Chat** | Hội thoại và xem giờ cục bộ. |
| **Chat + Tìm web** | Tra cứu, đọc trang công khai và hiện nguồn dưới câu trả lời. |
| **Agent** | Mở URL có nguồn trong trình duyệt của app. Có thể đọc tệp trong thư mục đã chọn cho hội thoại. |
| **Agent + Tìm web** | Thêm tra cứu web, đọc trang công khai và tìm trong trình duyệt của app. |

Mở **Cài đặt → Thiết lập** để kiểm tra hoặc cài Ollama, SearXNG và model ra quyết định. Trên Windows có WinGet, Ollama có nút cài trong app. **Thư mục làm việc của Agent** nằm ngay bên dưới. Các phiên mới bắt đầu với Chat, Tìm web tắt và chưa có quyền tệp. Phiên Agent cũ giữ quyền tìm web cho đến khi bạn tắt.

Agent cần xác nhận trước mỗi lần ghi hoặc xoá tệp, bấm link theo số, bấm nút hoặc nhập vào trang. Trình duyệt được kiểm tra lại sau khi bạn xác nhận. Terminal đã được gỡ khỏi công cụ Agent trong khi chờ cơ chế cô lập tiến trình.

## Model ra quyết định

Mọi quyết định về yêu cầu (nối tiếp hay mới, mở trang / tra cứu / thao tác máy / trò chuyện, cần gì, trang web nào, loại nội dung, câu tìm kiếm, có cần thông tin hiện tại không) do một model nhỏ riêng đưa ra trong một lời gọi có ép dạng JSON (Ollama `format`); trong code không còn quy tắc hay danh sách từ để đoán ý. Model chat chạy trên máy và từ 7B trở lên thì tự quyết định: nó đọc yêu cầu đúng hơn và đã nằm sẵn trên GPU (bảng số đo ở dưới). Model chat nhỏ hơn hoặc chạy online thì dùng `granite4:3b` (IBM, Apache 2.0, ~2 GB), chạy trên CPU để luôn nằm cạnh model chat (trên GPU 6 GB, để cả hai trên GPU làm Ollama đổi model mỗi lượt, chậm thêm ~7 s); mỗi lượt tốn thêm ~3–4 s. Cài bằng nút **Cài** trong **Cài đặt → Thiết lập** (tải qua Ollama như Cookbook, có tiến độ), hoặc thủ công:

```powershell
ollama pull granite4:3b
```

Khi phiên đã có lượt trước, model quyết định làm hai bước: (1) viết lại tin nhắn thành câu tự đủ nghĩa ("vợ của ông ấy…" → "vợ của Donald Trump…"; yêu cầu mới giữ nguyên), app chỉ nhận câu viết lại nếu nó mượn chữ của lượt trước và phần lớn chữ có trong tin nhắn + lượt trước; (2) quyết định trên câu đó mà không xem lượt trước (xem lượt trước thì granite hay coi câu hỏi thường là "mở trang"). Thêm ~1,5 s cho bước (1). Trình duyệt trong app chỉ được đưa cho model khi quyết định là mở trang; câu hỏi được trả lời từ `web_search` (SearXNG) và `fetch_url`.

Đổi model quyết định bằng cài đặt `decision_model` trong cơ sở dữ liệu của app. Chưa cài model quyết định thì model chat tự ra quyết định với cùng mẫu. App vẫn giữ các chốt an toàn: chặn link bịa, dừng khi đã mở đúng trang, nhắc khi model im lặng, trang web và câu tìm phải lấy từ những gì model quyết định được xem, yêu cầu mới không mang tên chỉ có ở lượt trước.

### Ổ cắm model quyết định và Phòng thử

Model quyết định là một ổ cắm (`src-tauri/src/decision/`): plugin khai một model có định dạng System One, người dùng bật nó trong **Cookbook → Phòng thử**. Loại model này chỉ chọn đáp án kèm xác suất, không viết chữ, nên phần việc chia như sau:

| Việc | Ai làm khi đã cắm model khác |
| --- | --- |
| Chọn việc, loại nội dung, có cần tin mới không | Model trong ổ cắm |
| Viết câu tìm kiếm, tên trang web; viết lại câu nối tiếp | Model trò chuyện đang chọn; `granite4:3b` nếu model đó chạy online |
| Trò chuyện, dịch, làm với tệp | Không cần viết gì thêm nếu là câu đầu phiên |

`granite4:3b` không tham gia vì Ollama mặc định chỉ giữ ba model cùng lúc: model trò chuyện, model quyết định và `bge-m3`. Thử với model thứ tư thì model trò chuyện bị đẩy ra giữa lượt và mất hơn một phút để nạp lại (máy 16 GB RAM).

Plugin bị tắt, bị gỡ hoặc model lỗi thì app dùng cách mặc định ở trên, không cần chỉnh gì.

**Thử JSON** (Phòng thử → Thử JSON) gửi nội dung và câu hỏi tuỳ ý tới một hay nhiều model quyết định, gồm model của plugin và mọi model quyết định đã tải trong Ollama. Có ba kiểu câu hỏi, dùng biểu mẫu hoặc sửa thẳng JSON:

| Kiểu | `type` | `criteria` | Trả về |
| --- | --- | --- | --- |
| Chọn một đáp án | `choice` | Tên và mô tả của 2–26 đáp án | Đáp án và xác suất từng đáp án |
| Có hay không | `noul` | Không bắt buộc: nghĩa của `false`, `true` | Xác suất của "có" |
| Chấm điểm | `score` | 2–10 mức, từ thấp lên cao | Điểm trung bình theo xác suất, từ 0 đến số mức trừ 1 |

JSON gửi đi giữ đúng thứ tự người dùng viết. Với model online, app hiện bản đã che trước, bấm **Gửi bản này** mới gửi. Nội dung thử không được lưu. Granite không có ở đây vì không nhận định dạng này.

Số đo ngày 23/12/2026 (RTX 5070, 84 câu trong `cases.json`, đa số tiếng Việt):

| Model | Chọn đúng việc | Mỗi câu trên GPU | Mỗi câu trên CPU |
| --- | --- | --- | --- |
| `granite4:3b` (khi model chat dưới 7B hoặc online) | 66/84 | 0,34 s | 4–5 s |
| Qwen3-VL 8B, model chat (24/12) | 77/84 | 0,57 s | chưa đo |
| `qwen3.5:9b`, model chat (24/12) | 82/84 | 0,81 s | chưa đo |
| `kev:4b-q4_K_M` | 82/84 | 0,08 s | 1,7 s |

Trên 52 câu đầu, `kev:0.8b-q8_0` đúng 41 và `laya:322m-multilingual` đúng 24–29, nên không dùng làm mặc định của plugin. Cách đặt câu hỏi cho Kev (tiếng Anh, đúng 52/52; tiếng Việt 49/52) được chọn trên 52 câu này; 32 câu còn lại viết sau để kiểm tra, Kev đúng 30 và granite đúng 23. Bộ câu do nhóm tự viết, nên đây là so sánh giữa các model trong app, không phải điểm chuẩn chung. Jev chưa được đo vì cần API key.

Ollama không nhận kích thước context trong lời gọi quyết định, còn Kev mặc định mở 73.728 token (6,6 GB VRAM). App tạo một bản cùng tệp gốc với context 2.048 (8.192 cho yêu cầu dài trên 3.000 byte), tên `openharness-…`, không tốn thêm dung lượng đáng kể và không hiện trong danh sách model. Gỡ plugin không xoá các bản này; xoá bằng `ollama rm`.

## Quy tắc dự án

Agent và Code làm theo `AGENTS.md` trong thư mục làm việc, sau khi bạn xem và cho dùng: [project-rules.md](project-rules.md). Dự án cũng có thể mang theo agent và skill riêng: [project-skills.md](project-skills.md).

## Trình duyệt trong app

Nút hình quả địa cầu trên thanh trên cùng mở trình duyệt bên cạnh khung chat (tab, quay lại/tiến tới/tải lại, ô địa chỉ hoặc từ khóa). Mỗi tab là một WebView2 thật nằm trong cửa sổ app (`src-tauri/src/browser.rs`), nên trang hiển thị như Edge và đăng nhập được giữ trong hồ sơ của app. Khi Agent mở trang, khung trình duyệt tự hiện. Mỗi thao tác trả cho model nội dung chữ của trang và danh sách phần tử tương tác đánh số `[i]`, model dùng số đó để bấm/nhập. URL dùng với browser_open hoặc fetch_url phải đến từ lời người dùng hoặc kết quả công cụ. Mở link theo số cần xác nhận vì trang xử lý thao tác như một lần bấm. Trình duyệt tạm ẩn khi một cửa sổ (Cookbook, Bộ nhớ, Cài đặt…) đang mở, vì trang native luôn vẽ đè lên giao diện. Tối đa 8 tab.

Danh sách phần tử của trang xếp ô nhập chữ và link nội dung (tiêu đề kết quả Google, link trong bài Wikipedia) lên đầu, giao diện trang sau, link về chính trang đang xem cuối cùng; phần tử đã cuộn qua xuống cuối nên mỗi lần cuộn hiện phần tử mới; link trùng địa chỉ bị gộp; chuỗi số dài (biểu đồ) rút thành "…". Trang chặn bot/captcha (`/verify/`, `captcha`, `/sorry/`…) không tính là đã mở: lượt kết thúc với lời nhắc người dùng tự xác minh trong trình duyệt. Người dùng đưa URL và nhờ mở thì app mở ngay URL đó trước khi gọi model. Trang đã mở sẵn trước lượt không tính là trang mới ("mở bài khác" không dừng ở bài đang phát).

Khi người dùng nhờ mở một trang, lượt kết thúc ngay khi trang đó đã mở (trang thật, không phải trang tìm kiếm, đúng trang web nếu có) với câu "Đã mở **…**". Khi bật Tìm web, app có thể tìm kết quả để mở trang nếu model chưa thực hiện. Khi tắt, Agent cần URL do bạn đưa hoặc đã có trong kết quả công cụ.

Chạy thử cả lượt Agent trong app thật (bản debug): đặt `LIM_AGENT_SMOKE` là tệp kết quả, `LIM_AGENT_SMOKE_PROMPTS="câu 1|câu 2"` (cùng một phiên) và tuỳ chọn `LIM_AGENT_MODEL`; app chạy từng câu với trình duyệt và model thật, từ chối mọi thao tác cần duyệt, rồi ghi các bước và câu trả lời vào tệp. Nên đặt thêm `LIM_HARNESS_TEST_DATA` để không ghi vào dữ liệu thật.

Kiểm tra nhanh không cần model (bản debug): đặt `LIM_BROWSER_SMOKE` là đường dẫn tệp kết quả rồi chạy app; app tự mở example.com, tìm Google, mở Wikipedia ở tab mới, cuộn, chuyển tab, bấm phần tử và ghi những gì model sẽ thấy vào tệp đó.

## Cài SearXNG (khuyến nghị, một lần mỗi máy)

DuckDuckGo/Bing hay chặn truy vấn tự động, nên Agent ưu tiên một SearXNG chạy trên máy (gộp kết quả Google, Brave…; miễn phí, không cần API key). Không cần Docker hay WSL. Cần Git và **Python 3.10+ cài từ python.org** (không dùng bản Microsoft Store vì nó chuyển hướng venv vào AppData).

Cách nhanh: **Cài đặt → Thiết lập → SearXNG → Cài**. App kiểm tra Git/Python trước (thiếu thì báo cần cài gì), chạy đúng script bên dưới, hiện từng dòng tiến độ rồi tự bật SearXNG cùng vòng đời app. Cách thủ công:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\setup-searxng.ps1
```

Script tải mã nguồn chính thức `searxng/searxng`, tạo venv và cài thư viện trong `.local/` (đã gitignore):

- `.local/searxng-src/` — mã nguồn SearXNG (chỉ phần cần để chạy).
- `.local/searxng-venv/` — môi trường Python riêng.
- `.local/searxng-settings.yml` — chỉ nghe `127.0.0.1:8888`, bật JSON, tắt limiter, khóa bí mật ngẫu nhiên (không commit).

Chạy lại script để cập nhật SearXNG; file settings đã có được giữ nguyên. Thêm `-Start` để bật ngay sau khi cài (bản bật tay này không bị app tắt).

## Vòng đời

- **Mở app → SearXNG tự bật** (nếu đã cài). Nếu cổng 8888 đã có SearXNG khác, app chỉ dùng, không quản lý.
- **Đóng app → SearXNG tự tắt**, kể cả khi app bị dừng đột ngột: các tiến trình nằm trong Job Object của Windows và kết thúc cùng app.
- Chưa cài SearXNG: Chat và Agent vẫn tìm qua DuckDuckGo/Bing; khi không có nguồn, câu trả lời có cảnh báo "Chưa lấy được nguồn web nào…".
- Dùng SearXNG ở địa chỉ khác: đặt biến môi trường `LIM_SEARXNG_URL` (ví dụ `http://192.168.1.10:8080`) trước khi mở app; instance đó cần bật `formats: [html, json]`.

## Kiểm tra SearXNG có chạy

Trong Windows PowerShell, `curl` là tên gọi tắt của `Invoke-WebRequest`, nên dùng một trong hai lệnh (kết quả `200` = đang chạy):

```powershell
curl.exe -s -o NUL -w "%{http_code}\n" http://127.0.0.1:8888/healthz
```

```powershell
try { (Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8888/healthz -TimeoutSec 3).StatusCode } catch { "SearXNG không chạy" }
```

Thử tìm kiếm qua API JSON mà app dùng:

```powershell
(Invoke-RestMethod "http://127.0.0.1:8888/search?q=thu+do+nuoc+Uc&format=json" -Headers @{ "X-Real-IP" = "127.0.0.1" }).results | Select-Object -First 3 title, url
```

SearXNG chỉ chạy khi app đang mở; đóng app rồi kiểm tra thì "không chạy" là đúng.

## Xử lý sự cố

| Hiện tượng | Cách xử lý |
|---|---|
| Script báo không tìm thấy `py`/`python` | Cài Python 3.10+ từ python.org, mở terminal mới rồi chạy lại |
| App mở nhưng `/healthz` không trả `200` | Kiểm tra `.local/searxng-venv/Scripts/python.exe` có tồn tại; chạy lại script cài |
| Cổng 8888 bị chương trình khác chiếm | Tắt chương trình đó, hoặc chạy SearXNG ở cổng khác và đặt `LIM_SEARXNG_URL` |
| Chạy tay để xem log lỗi (đóng app trước) | Từ thư mục dự án: `cd .local\searxng-src; $env:SEARXNG_SETTINGS_PATH = (Resolve-Path ..\searxng-settings.yml).Path; ..\searxng-venv\Scripts\python.exe -m searx.webapp` |

Ghi chú: SearXNG không hỗ trợ Windows chính thức; script xử lý hai điểm riêng của Windows (bỏ vài tệp mẫu Linux có `:` trong tên, thêm module `pwd` thay thế trong venv). Nếu sau này dùng Docker, chạy image `searxng/searxng` ở cổng 8888 — app không cần đổi gì.
