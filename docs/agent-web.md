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

Mọi quyết định về yêu cầu (nối tiếp hay mới, mở trang / tra cứu / thao tác máy / trò chuyện, cần gì, trang web nào, loại nội dung, câu tìm kiếm, có cần thông tin hiện tại không) do một model nhỏ riêng đưa ra trong một lời gọi có ép dạng JSON (Ollama `format`); trong code không còn quy tắc hay danh sách từ để đoán ý. Mặc định là `granite4:3b` (IBM, Apache 2.0, ~2 GB), chạy trên CPU để luôn nằm cạnh model chat (trên GPU 6 GB, để cả hai trên GPU làm Ollama đổi model mỗi lượt, chậm thêm ~7 s); mỗi lượt tốn thêm ~3–4 s. Cài bằng nút **Cài** trong **Cài đặt → Thiết lập** (tải qua Ollama như Cookbook, có tiến độ), hoặc thủ công:

```powershell
ollama pull granite4:3b
```

Khi phiên đã có lượt trước, model quyết định làm hai bước: (1) viết lại tin nhắn thành câu tự đủ nghĩa ("vợ của ông ấy…" → "vợ của Donald Trump…"; yêu cầu mới giữ nguyên), app chỉ nhận câu viết lại nếu nó mượn chữ của lượt trước và phần lớn chữ có trong tin nhắn + lượt trước; (2) quyết định trên câu đó mà không xem lượt trước (xem lượt trước thì granite hay coi câu hỏi thường là "mở trang"). Thêm ~1,5 s cho bước (1). Trình duyệt trong app chỉ được đưa cho model khi quyết định là mở trang; câu hỏi được trả lời từ `web_search` (SearXNG) và `fetch_url`.

Đổi model quyết định bằng cài đặt `decision_model` trong cơ sở dữ liệu của app. Chưa cài model quyết định thì model chat tự ra quyết định với cùng mẫu. App vẫn giữ các chốt an toàn: chặn link bịa, dừng khi đã mở đúng trang, nhắc khi model im lặng, trang web và câu tìm phải lấy từ những gì model quyết định được xem, yêu cầu mới không mang tên chỉ có ở lượt trước.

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
