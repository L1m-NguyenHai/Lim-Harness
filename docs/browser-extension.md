# Đọc trang từ Chrome, Edge

Tiện ích Open Harness cho Chat và Agent đọc một trang bạn chọn trong trình duyệt đang dùng, kể cả trang cần đăng nhập. Bản này chỉ đọc: không bấm, không gõ, không cuộn trang.

## Cài

1. Trong app, vào **Cài đặt → Đọc trang từ Chrome, Edge**, bấm **Cài kết nối**. App ghi tiện ích vào thư mục dữ liệu và mở thư mục đó.
2. Mở `chrome://extensions` hoặc `edge://extensions`, bật **Chế độ dành cho nhà phát triển** (Developer mode), bấm **Tải tiện ích đã giải nén** (Load unpacked) và chọn thư mục `browser-extension`.

**Gỡ kết nối** xóa phần đăng ký và thư mục tiện ích; mục trong trang tiện ích của trình duyệt thì bạn tự xóa. App cập nhật tệp tiện ích khi khởi động, sau đó cần bấm tải lại trong trang tiện ích.

## Dùng

1. Mở trang cần hỏi, bấm biểu tượng Open Harness, chọn **Cho đọc trang này**. Tên trang hiện phía trên ô nhập trong app.
2. Hỏi trong chế độ Chat hoặc Agent. Câu đầu tiên sau khi chia sẻ luôn dùng trang; các câu sau dùng khi có nhắc tới ("trang này", "bài viết", "this page").
3. Bấm × cạnh tên trang, hoặc **Dừng chia sẻ** trong tiện ích, để dừng.

Mỗi lần chỉ chia sẻ một trang. Đi sang trang khác cùng site thì vẫn đọc được trang mới; sang site khác, đóng tab, đóng trình duyệt hoặc đóng app thì tự dừng.

Trang dài hơn chỗ trống của model: câu tóm tắt lấy phần đầu trang, câu hỏi cụ thể lấy đầu trang và các đoạn có nhiều từ chung với câu hỏi. Tăng context để đọc được nhiều hơn.

## Quyền và riêng tư

- Tiện ích chỉ xin `activeTab`, `scripting` và `nativeMessaging`. Trình duyệt chỉ cho đọc tab mà bạn đã bấm biểu tượng.
- App chỉ lấy nội dung khi một lượt hỏi cần tới, và lưu trích đoạn trong bước công cụ của hội thoại.
- Không đọc mật khẩu hay chữ trong ô nhập. Khung soạn thảo (nháp Gmail, trang Notion) là nội dung của trang nên **có đọc**.
- Trình duyệt nói chuyện với app qua native messaging và một named pipe trên máy, không mở cổng mạng. Tên pipe và mã xác nhận đổi mỗi lần mở app.
- Với model online, nội dung trang qua [bộ lọc](privacy.md) như mọi kết quả công cụ. Model ChatGPT đăng nhập bằng tài khoản không đọc được trang.
- Nội dung trang được đánh dấu là dữ liệu, không phải yêu cầu. Model vẫn có thể bị câu chữ trong trang đánh lừa, nên hãy kiểm tra câu trả lời quan trọng.

## Giới hạn

- Chỉ có trên app desktop chạy Windows; CLI và chế độ Code chưa dùng được.
- Đã thử trên Edge; Chrome dùng cùng cơ chế nhưng chưa thử.
- Không đọc được trang cài đặt, cửa hàng tiện ích, tệp PDF và nội dung trong khung nhúng (iframe).
- Model nhỏ có thể đọc sai trang dài. Khi thử, Qwen3-VL 8B trả lời đúng câu hỏi nằm sâu trong một bài Wikipedia, granite4:3b nhầm năm.

## Mã nguồn

`extension/` là tiện ích, `src-tauri/src/webext/` là phía app. `extension/read.js` dùng chung với trình duyệt trong app. Cách nối qua native messaging tham khảo ý tưởng của [fastbrowse](https://github.com/agent-labs-dev/fastbrowse), không dùng mã của dự án này.
