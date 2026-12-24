# Dùng MCP server như plugin

Open Harness gọi được tool của MCP server chạy qua stdio (JSON-RPC 2.0, mỗi dòng một thông điệp). Server đã thêm nằm trong cửa sổ **Plugin**, được bật, tắt, gỡ và duyệt như plugin khác. Chiều ngược lại, để agent khác dùng bộ nhớ của Lim: [mcp.md](mcp.md).

## Thêm một server

1. Cửa sổ **Plugin** → **Thêm** → **MCP server…**
2. Đặt tên và dán lệnh chạy trong hướng dẫn của server. Cấu hình kiểu `{"command": "npx", "args": ["-y", "ten-goi"]}` viết thành `npx -y ten-goi`. Đường dẫn có dấu cách đặt trong ngoặc kép; dấu `\` viết như bình thường.
3. Khoá, token đặt ở **Biến môi trường**. App từ chối lệnh có khoá hoặc mật khẩu mà bộ lọc nhận ra, vì lệnh được lưu dạng chữ thường.
4. **Xem lệnh sẽ chạy** hiện đường dẫn đầy đủ của chương trình và từng tham số. Tới đây chưa có gì chạy.
5. **Chạy và đọc tool** chạy lệnh đó một lần rồi dừng lại. Chọn tool cho model, bấm **Thêm server này**. Chưa bấm thì chưa có gì được lưu.

Ví dụ với bộ nhớ của chính Lim: `open-harness mcp`.

Bật **Agent** (desktop) hoặc **Build** (CLI) để model dùng các tool này. CLI dùng chung server đã thêm: `open-harness plugins list|enable|disable|remove|call|audit|egress` chạy với id của nó. Thêm server hiện chỉ làm được trong app desktop.

## Tool

- Tên tool là `mcp<tên server>_<tên tool>`, ví dụ `mcpgithub_create_issue`. Nhờ tiền tố này, tool không trùng với tool có sẵn, plugin khác hay server khác; hai server cùng tên thì server sau có thêm số.
- 8 tool đầu được bật sẵn, tối đa 32 tool cho mỗi server. Model nhỏ dễ chọn sai khi có nhiều tool, nên chỉ bật tool cần dùng. Agent của plugin có thể thu hẹp thêm bằng `tools`.
- **Đọc lại danh sách tool** cập nhật tên, mô tả và tham số. Tool mới luôn ở trạng thái tắt. App không tự cập nhật: model chỉ thấy bản mà người dùng đã xem.
- Mô tả dài hơn 1.000 byte bị cắt. Tool có schema trên 16 KB hoặc tên không có chữ cái Latin, chữ số nào bị bỏ qua và được nêu tên.

## An toàn và riêng tư

MCP server là chương trình bất kỳ, chạy với quyền của người dùng và **không nằm trong sandbox** như plugin JavaScript. App không kiểm soát được server đọc tệp nào hay gửi gì ra mạng. Những gì app làm:

- **Luôn hỏi duyệt.** Mọi tool đều hiện thẻ Cho phép/Từ chối với toàn bộ tham số. `readOnlyHint` và các ghi chú khác do server tự khai nên không được dùng để bỏ bước hỏi.
- **Chỉ chạy lệnh đã xem.** App lưu đường dẫn đầy đủ của chương trình, nên đổi PATH không làm chạy chương trình khác. Gói plugin `.zip` khai báo MCP server bị từ chối.
- **Môi trường riêng.** Server chỉ nhận các biến hệ thống cần để chạy (`PATH`, `APPDATA`, `TEMP`…) và biến người dùng đặt cho nó, không nhận khoá hay token trong môi trường của app.
- **Giá trị biến môi trường** được lưu trong Windows Credential Manager, tối đa 2.000 byte mỗi giá trị. Giá trị dài từ 6 byte bị thay bằng `***` nếu server in ra trong kết quả hoặc lỗi.
- **Tham số** đi qua cùng phép kiểm tra với plugin. Thông tin riêng tư (email, số điện thoại, khoá…, hoặc giá trị đã che trong hội thoại) được nêu trên thẻ duyệt. Mỗi lần gọi được ghi vào **Dữ liệu gửi ra ngoài** với loại thông tin và số byte, không ghi giá trị.
- **Kết quả** được ghi rõ là dữ liệu của server, không phải chỉ dẫn. Model online nhận kết quả đã che như mọi kết quả tool khác ([privacy.md](privacy.md)). `instructions` của server không được đưa vào prompt.
- **Chỉ chạy trên máy:** khi bật, app không chạy MCP server nào, và server đang chạy trong app bị dừng.

## Tiến trình

Server khởi động ở lần gọi đầu tiên và chạy tiếp cho tới khi bị tắt, gỡ, đổi biến môi trường, hoặc app thoát. Thư mục làm việc là `plugin-data\<id>\`, nên tham số là đường dẫn cần viết đầy đủ. Khi dừng, app đóng stdin, chờ tối đa 2 giây rồi kết thúc server và mọi tiến trình con (Job Object của Windows).

| Trường hợp | Xử lý |
| --- | --- |
| Khởi động quá 90 giây, tool chạy quá 120 giây | Dừng server và báo lỗi. Lần gọi sau khởi động lại |
| Server dừng đột ngột | Báo mã thoát và phần cuối của stderr. App không tự gọi lại tool vì chưa rõ kết quả |
| Một thông điệp trên 4 MB | Dừng server và báo lỗi |
| Kết quả trên 64 KB | Cắt bớt; sau đó còn được rút gọn theo context của model |

## Giới hạn

- Chỉ có stdio, chưa có Streamable HTTP. Chỉ dùng tools; resources, prompts, sampling và elicitation chưa có.
- Ảnh và âm thanh trong kết quả không được chuyển cho model.
- Ngoài Windows, app chỉ dừng được chính server, chưa dừng được tiến trình con của nó.
- Mã: `crates/harness-plugins/src/mcp.rs`, giao diện `src/McpServer.tsx`. Client tự viết trên các thư viện đã có, không thêm phụ thuộc.
