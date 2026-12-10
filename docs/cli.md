# Open Harness CLI

Open Harness CLI chạy độc lập trên Windows x64. Giải nén ZIP, mở PowerShell hoặc Windows Terminal tại thư mục dự án và chạy đường dẫn tới **open-harness.exe**. CLI dùng các model đã tải trong Ollama trên máy. Chạy **open-harness doctor** để kiểm tra kết nối.

## Làm việc trong repo

- **Plan** là chế độ mặc định. Đặt câu hỏi về mã, dùng **@** để chọn tệp. Chọn **/models** để đổi model và **/sessions** để mở phiên cũ.
- **/mode** chuyển sang Build. Khi đề xuất ghi tệp hoặc chạy kiểm tra, app hiện diff hoặc lệnh thực tế. Cuộn để xem hết, rồi nhấn **Y** để duyệt hoặc **N** để từ chối. **Ctrl+C** dừng lượt đang chạy và giữ phần đã nhận.
- **/new** tạo phiên. Phiên và model được lưu riêng theo workspace dưới **%LOCALAPPDATA%\OpenHarness\cli**. Có thể mở Desktop cùng lúc với một phiên CLI tương tác.
- **--workspace PATH** chọn thư mục khác. **NO_COLOR=1** tắt màu. CLI dùng dấu gạch chéo thông thường cho đường dẫn hiển thị.
- **Mầm**, linh thú ở góc trái, đổi dáng khi Ollama đang chạy và khi có thao tác chờ duyệt. Đặt **OPEN_HARNESS_NO_ANIMATION=1** để giữ hình tĩnh. Terminal nhỏ dùng thanh tiêu đề gọn.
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

## Plugin

CLI dùng chung plugin với Desktop: `open-harness plugins list|install|remove|restore|enable|disable|config|action|call|audit`. Trong Build, model thấy tool của plugin đang bật và tool gửi ra ngoài đi qua màn duyệt Y/N; Plan và **run** chỉ có tool đọc. Xem [Plugin API](plugins.md).

## Build ZIP

Từ thư mục repo, chạy **powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-cli.ps1**. Cần Rust MSVC và Microsoft C++ Build Tools để build. ZIP được tạo trong **artifacts/open-harness-cli/**.

Chạy **python scripts/check-cli-tui.py PATH_TO_EXE --samples 20** để kiểm tra qua Windows ConPTY với workspace và hồ sơ giả lập. Phép đo khung hình đầu gồm thời gian bắt đầu tiến trình và dữ liệu terminal đến bộ đọc, được chạy riêng với thời gian sinh chữ của Ollama.

