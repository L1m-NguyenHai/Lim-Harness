# Đọc trang từ Chrome, Edge, Brave

Tiện ích Open Harness cho Chat và Agent đọc trang trong trình duyệt đang dùng, kể cả trang cần đăng nhập. Có hai cách: bạn bấm biểu tượng để chia sẻ một trang, hoặc bật một lần để model xin đọc và mở tab. Bản này không bấm, không gõ, không cuộn trang.

## Cài

1. Trong app, vào **Cài đặt → Đọc trang từ Chrome, Edge, Brave**, bấm **Cài kết nối**. App ghi tiện ích vào thư mục dữ liệu và mở thư mục đó.
2. Mở `chrome://extensions` hoặc `edge://extensions`, bật **Chế độ dành cho nhà phát triển** (Developer mode), bấm **Tải tiện ích đã giải nén** (Load unpacked) và chọn thư mục `browser-extension`.

**Gỡ kết nối** xóa phần đăng ký và thư mục tiện ích; mục trong trang tiện ích của trình duyệt thì bạn tự xóa. App cập nhật tệp tiện ích khi khởi động, sau đó cần bấm tải lại trong trang tiện ích.

## Chia sẻ một trang

1. Mở trang cần hỏi, bấm biểu tượng Open Harness, chọn **Cho đọc trang này**. Tên trang hiện phía trên ô nhập trong app.
2. Hỏi trong chế độ Chat hoặc Agent. Câu đầu tiên sau khi chia sẻ luôn dùng trang; các câu sau dùng khi có nhắc tới ("trang này", "bài viết", "this page").
3. Bấm × cạnh tên trang, hoặc **Dừng chia sẻ** trong tiện ích, để dừng.

Mỗi lần chỉ chia sẻ một trang. Đi sang trang khác cùng site thì vẫn đọc được trang mới; sang site khác, đóng tab, đóng trình duyệt hoặc đóng app thì tự dừng.

## Cho model xin đọc tab

Mặc định tắt. Bấm biểu tượng Open Harness, chọn **Cho model xin đọc tab** và đồng ý khi trình duyệt hỏi quyền đọc mọi trang. Sau đó chỉ cần hỏi trong app:

- "xem tab Shopee tớ đang mở, cái nào rẻ hơn?": app xem tên các tab, tìm tab được nhắc tới rồi hiện thẻ xin đọc.
- "tớ đang mở những tab nào": trả lời từ tên tab, không đọc trang nào.
- "mở vnexpress.net trong Brave": hiện thẻ xin mở, rồi mở tab mới.

Thẻ ghi tên và địa chỉ đầy đủ của trang. **Cho đọc một lần** chỉ có hiệu lực trong lượt đó. **Luôn cho** nhớ tên trang (kể cả các bài khác trên trang đó); xem và bỏ trong Cài đặt. Nếu câu hỏi nhắc tới tên mà không tab nào có, app vẫn hỏi lại trước khi đọc tab model tự chọn. Mở trang luôn hỏi, trừ khi địa chỉ do chính bạn viết trong câu hỏi và thuộc trang đã luôn cho.

Tab đang ngủ (trình duyệt tạm dừng để tiết kiệm bộ nhớ) được đưa ra trước để đánh thức, rồi trả lại tab cũ. Nếu cửa sổ trình duyệt đang bị che nên tab không thức, tiện ích tải lại đúng địa chỉ đó trong một tab nền, đọc rồi đóng; khi đó phần bạn đang làm dở trên tab không có trong nội dung đọc được.

Trang ngân hàng, thanh toán, đăng nhập, quản lý mật khẩu và tab ẩn danh không hiện trong danh sách, không đọc và không mở được. Danh sách này chặn các trang phổ biến và địa chỉ có chữ "bank", không thể đủ mọi trang; trang nhạy cảm khác vẫn cần bạn từ chối trên thẻ.

App nhận ra câu hỏi về trình duyệt qua các chữ như "tab", "trang này", "trên Chrome", "trình duyệt của tớ". Câu không nhắc tới thì model không được thấy tab nào.

Trang dài hơn chỗ trống của model: câu tóm tắt lấy phần đầu trang, câu hỏi cụ thể lấy đầu trang và các đoạn có nhiều từ chung với câu hỏi. Tăng context để đọc được nhiều hơn.

## Quyền và riêng tư

- Tiện ích xin `activeTab`, `scripting`, `nativeMessaging` và `alarms` (để nối lại với app). Trình duyệt chỉ cho đọc tab mà bạn đã bấm biểu tượng. Quyền đọc mọi trang chỉ có khi bạn bật **Cho model xin đọc tab**, và tắt lại ở cùng chỗ.
- Khi đã bật, tên và địa chỉ các tab (bỏ phần sau dấu `?`) vào hội thoại mỗi khi bạn hỏi về tab, không cần thẻ xin phép.
- App chỉ lấy nội dung khi một lượt hỏi cần tới, và lưu trích đoạn trong bước công cụ của hội thoại.
- Không đọc mật khẩu hay chữ trong ô nhập. Khung soạn thảo (nháp Gmail, trang Notion) là nội dung của trang nên **có đọc**.
- Trình duyệt nói chuyện với app qua native messaging và một named pipe trên máy, không mở cổng mạng. Tên pipe và mã xác nhận đổi mỗi lần mở app.
- Với model online, nội dung trang qua [bộ lọc](privacy.md) như mọi kết quả công cụ. Model ChatGPT đăng nhập bằng tài khoản không đọc được trang.
- Nội dung trang được đánh dấu là dữ liệu, không phải yêu cầu. Model vẫn có thể bị câu chữ trong trang đánh lừa, nên hãy kiểm tra câu trả lời quan trọng.

## Giới hạn

- Chỉ có trên app desktop chạy Windows; CLI và chế độ Code chưa dùng được.
- Phần chia sẻ một trang đã thử trên Edge và Brave. Phần model xin đọc tab đã thử trên Edge, kể cả khi trình duyệt bị thu nhỏ và tab đang ngủ. Chrome dùng cùng cơ chế nhưng chưa thử.
- App mở sau trình duyệt thì tiện ích nối lại trong tối đa một phút, hoặc ngay khi bạn đổi cửa sổ.
- Không đọc được trang cài đặt, cửa hàng tiện ích, tệp PDF và nội dung trong khung nhúng (iframe).
- Model nhỏ có thể đọc sai trang dài. Khi thử, Qwen3-VL 8B trả lời đúng câu hỏi nằm sâu trong một bài Wikipedia, granite4:3b nhầm năm.

## Mã nguồn

`extension/` là tiện ích, `src-tauri/src/webext/` là phía app. `extension/read.js` dùng chung với trình duyệt trong app. Cách nối qua native messaging tham khảo ý tưởng của [fastbrowse](https://github.com/agent-labs-dev/fastbrowse), không dùng mã của dự án này.
