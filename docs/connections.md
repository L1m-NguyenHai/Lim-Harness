# Báo cáo, kết nối và bộ lọc NER

## Demo báo cáo từ Obsidian

1. Trong **Cài đặt**, kết nối vault và chọn thư mục làm việc của phiên.
2. Mở **Plugin → Tích hợp sẵn · Báo cáo từ ghi chú**, tìm và chọn tối đa 5 ghi chú.
3. Chọn **Soạn bằng Ollama** hoặc **Tạo từ trích đoạn**. Có thể sửa Markdown và tên tệp trước khi duyệt.
4. Bấm **Xem trước thay đổi** để kiểm tra diff, đường dẫn tệp và liên kết nguồn. **Từ chối** giữ nguyên tệp. Sau khi xem lại, **Cho phép lưu** mới ghi báo cáo. Nếu tệp đã đổi bên ngoài app, hãy xem trước lại.

## Thiết lập kết nối

Discord, Slack, Google Drive và Jira giờ là plugin (xem [Plugin API](plugins.md)). Mở cửa sổ **Plugin**, mở plugin cần dùng, điền cài đặt rồi bấm **Lưu cài đặt** và hành động **Kết nối**/**Kiểm tra kết nối**. CLI làm cùng việc bằng `open-harness plugins config` và `open-harness plugins action`. Khi bật Agent, model dùng tool đọc của plugin; gửi tin, bình luận hoặc tạo tệp luôn hiện thẻ **Cho phép/Từ chối**. Khi một thao tác báo **Cần kiểm tra đích**, hãy kiểm tra bên dịch vụ trước khi thử lại.

| Dịch vụ | Cấu hình cần có |
| --- | --- |
| Discord | Tạo bot trong Developer Portal, bật **Message Content Intent** và xin cấp quyền nếu cần. Mời bot vào máy chủ bằng link OAuth2 có scope **bot** và **applications.commands**, với quyền **View Channel**, **Read Message History**, **Send Messages**, **Create Public Threads** và **Send Messages in Threads**. Lấy bot token qua Developer Portal. Bật Developer Mode để sao chép ID kênh và ID người dùng. Để chạy bot hai chiều, xem [Bot Discord](plugins.md#bot-discord). |
| Slack | Tạo Slack app, bật **PKCE** và đăng ký chính xác callback **http://localhost:48172/oauth/slack/callback**. Đặt user scopes là **channels:read**, **channels:history**, **chat:write**. Dùng client ID của app. Trong Agent, nhập ID của kênh công khai mà tài khoản đã tham gia. Có thể cần quản trị viên workspace duyệt app. |
| GitHub | Repo công khai không cần cấu hình. Repo riêng tư, tạo issue và bình luận cần fine-grained token; các bước ở [plugins.md](plugins.md#github). |
| Google Drive | Bật Drive API trong Google Cloud, cấu hình consent screen và tạo OAuth client loại **Desktop app**. Nhập client ID và client secret của desktop client. Chọn Google Docs hoặc tệp **.md** hoặc **.txt** qua Google Picker. App dùng quyền **drive.file** và tạo tệp Markdown mới ở thư mục gốc My Drive sau khi duyệt. |
| Jira Cloud | Tạo ứng dụng OAuth 2.0 (3LO) trong Atlassian Developer Console, thêm các quyền **read:jira-work**, **write:jira-work**, **read:jira-user** và quyền làm mới **offline_access**. Đăng ký callback của relay như bên dưới. Trong Agent, chọn site rồi nhập mã issue, ví dụ **DEMO-123**. |

App lưu token trong Windows Credential Manager. **Ngắt kết nối** hoặc **Gỡ plugin** xóa credential trên máy. Thu hồi cấp quyền từ trang quản trị ứng dụng của Slack, Atlassian hoặc Google nếu cần thu hồi trên dịch vụ. Discord quản lý bot token và thành viên máy chủ trong Developer Portal và cài đặt máy chủ.

Tài liệu cấu hình chính thức gồm [Discord](https://docs.discord.com/developers/resources/message), [Slack PKCE](https://docs.slack.dev/authentication/using-pkce/), [Google Picker](https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker) và [Atlassian 3LO](https://developer.atlassian.com/cloud/jira/platform/oauth-2-3lo-apps/).

### Relay OAuth Jira

Chạy một instance Node trên máy chủ do dự án quản lý, phía sau reverse proxy HTTPS. Đăng ký **https://địa-chỉ-relay/oauth/callback** trong Atlassian và cấu hình các biến môi trường trước khi khởi động.

- **JIRA_RELAY_ORIGIN** là origin HTTPS của relay, không có dấu gạch cuối.
- **ATLASSIAN_CLIENT_ID** và **ATLASSIAN_CLIENT_SECRET** lấy từ Atlassian Developer Console.
- **PORT** mặc định là **8787**. Relay lắng nghe tại **127.0.0.1**.
- Khởi động từ thư mục dự án bằng **node tools/jira-oauth-relay/server.mjs**. Proxy các route **/oauth/** tới relay. Tắt log query string và request body cho các route này.
- Nhập **JIRA_RELAY_ORIGIN** vào cài đặt **Relay OAuth** của plugin Jira. Relay chỉ giữ kết quả đăng nhập ngắn hạn trong bộ nhớ và trả token một lần cho desktop. App gọi Jira trực tiếp để đọc issue và đăng bình luận.

## NER tiếng Việt

NER là một phần của bộ lọc cho mọi model online (ChatGPT, Ollama `-cloud`); xem [privacy.md](privacy.md). Trong **Cài đặt → Bộ lọc cho model online**, chọn **Cài NER**, sau đó bật **Dùng NER cho mọi model online**. Cần Python 3.11 x64 và Internet cho lần cài. Model mặc định là [NlpHUST Electra ở revision được ghim](https://huggingface.co/NlpHUST/ner-vietnamese-electra-base/tree/0292941f879af923edf4acf5b082b41f7492b352), là model giữ chỗ và thay được. App tải trọng số SafeTensors và chạy inference local trên CPU. Chọn **Đo trên mẫu tiếng Việt** để xem precision, recall và F1 theo nhãn trên mẫu nhỏ của Open Harness.
