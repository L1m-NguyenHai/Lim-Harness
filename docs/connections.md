# Báo cáo, kết nối và bộ lọc NER

## Demo báo cáo từ Obsidian

1. Trong **Cài đặt**, kết nối vault và chọn thư mục làm việc của phiên.
2. Mở **Module → Báo cáo từ Obsidian**, tìm và chọn tối đa 5 ghi chú.
3. Chọn **Soạn bằng Ollama** hoặc **Tạo từ trích đoạn**. Có thể sửa Markdown và tên tệp trước khi duyệt.
4. Bấm **Xem trước thay đổi** để kiểm tra diff, đường dẫn tệp và liên kết nguồn. **Từ chối** giữ nguyên tệp. Sau khi xem lại, **Cho phép lưu** mới ghi báo cáo. Nếu tệp đã đổi bên ngoài app, hãy xem trước lại.

## Thiết lập kết nối

Mở **Cài đặt → Kết nối** trên bản desktop Windows. Sau khi đăng nhập, chuyển sang **Agent → Nguồn của phiên** và chọn nguồn cần truy cập. Panel chỉ liệt kê dịch vụ đã đăng nhập. Mỗi phiên có một nguồn đang chọn cho từng dịch vụ. **Đọc nguồn đã chọn** hiện dữ liệu trong panel và **Soạn bản nháp** dùng model Ollama đang chọn. Sửa nội dung, xem trước đích và tài khoản rồi chọn **Cho phép** hoặc **Từ chối**. Khi trạng thái là **Cần kiểm tra đích**, hãy kiểm tra bài đăng, bình luận hoặc tệp bên dịch vụ trước khi thử lại.

| Dịch vụ | Cấu hình cần có |
| --- | --- |
| Discord | Tạo bot trong Developer Portal, bật **Message Content Intent** và xin cấp quyền nếu cần. Mời bot vào máy chủ thử nghiệm với **View Channel**, **Read Message History** và **Send Messages** ở một kênh văn bản. Lấy bot token qua Developer Portal. Bật Developer Mode để sao chép ID kênh. |
| Slack | Tạo Slack app, bật **PKCE** và đăng ký chính xác callback **http://localhost:48172/oauth/slack/callback**. Đặt user scopes là **channels:read**, **channels:history**, **chat:write**. Dùng client ID của app. Trong Agent, nhập ID của kênh công khai mà tài khoản đã tham gia. Có thể cần quản trị viên workspace duyệt app. |
| Google Drive | Bật Drive API trong Google Cloud, cấu hình consent screen và tạo OAuth client loại **Desktop app**. Nhập client ID và client secret của desktop client. Chọn Google Docs hoặc tệp **.md** hoặc **.txt** qua Google Picker. App dùng quyền **drive.file** và tạo tệp Markdown mới ở thư mục gốc My Drive sau khi duyệt. |
| Jira Cloud | Tạo ứng dụng OAuth 2.0 (3LO) trong Atlassian Developer Console, thêm các quyền **read:jira-work**, **write:jira-work**, **read:jira-user** và quyền làm mới **offline_access**. Đăng ký callback của relay như bên dưới. Trong Agent, chọn site rồi nhập mã issue, ví dụ **DEMO-123**. |

App lưu token trong Windows Credential Manager. **Ngắt kết nối** xóa credential trên máy và vô hiệu hóa các bản đang đợi duyệt. Thu hồi cấp quyền từ trang quản trị ứng dụng của Slack, Atlassian hoặc Google nếu cần thu hồi trên dịch vụ. Discord quản lý bot token và thành viên máy chủ trong Developer Portal và cài đặt máy chủ.

Tài liệu cấu hình chính thức gồm [Discord](https://docs.discord.com/developers/resources/message), [Slack PKCE](https://docs.slack.dev/authentication/using-pkce/), [Google Picker](https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker) và [Atlassian 3LO](https://developer.atlassian.com/cloud/jira/platform/oauth-2-3lo-apps/).

### Relay OAuth Jira

Chạy một instance Node trên máy chủ do dự án quản lý, phía sau reverse proxy HTTPS. Đăng ký **https://địa-chỉ-relay/oauth/callback** trong Atlassian và cấu hình các biến môi trường trước khi khởi động.

- **JIRA_RELAY_ORIGIN** là origin HTTPS của relay, không có dấu gạch cuối.
- **ATLASSIAN_CLIENT_ID** và **ATLASSIAN_CLIENT_SECRET** lấy từ Atlassian Developer Console.
- **PORT** mặc định là **8787**. Relay lắng nghe tại **127.0.0.1**.
- Khởi động từ thư mục dự án bằng **node tools/jira-oauth-relay/server.mjs**. Proxy các route **/oauth/** tới relay. Tắt log query string và request body cho các route này.
- Nhập **JIRA_RELAY_ORIGIN** trong Open Harness. Relay chỉ giữ kết quả đăng nhập ngắn hạn trong bộ nhớ và trả token một lần cho desktop. App gọi Jira trực tiếp để đọc issue và đăng bình luận.

## NER tiếng Việt

Trong **Cài đặt → Bộ lọc riêng tư**, chọn **Cài NER**, sau đó bật **Dùng NER cho tin gửi ChatGPT**. Cần Python 3.11 x64 và Internet cho lần cài. Model tạm là [NlpHUST Electra ở revision được ghim](https://huggingface.co/NlpHUST/ner-vietnamese-electra-base/tree/0292941f879af923edf4acf5b082b41f7492b352). App tải trọng số SafeTensors và chạy inference local trên CPU. Chọn **Đo trên mẫu tiếng Việt** để xem precision, recall và F1 theo nhãn. Đây là mẫu đánh giá nhỏ của Open Harness.

