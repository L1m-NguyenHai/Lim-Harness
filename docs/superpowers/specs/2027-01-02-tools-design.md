# Bộ công cụ đầy đủ

Mục tiêu: model chạy trên máy làm được việc dài và việc hằng ngày mà vẫn riêng tư. Ý tưởng tham khảo từ Odysseus; mã, tên và mô tả tự viết (Odysseus dùng AGPL-3.0 từ 09/06/2026, app này dùng MIT).

## Cách làm

- **Đã chọn: lõi trong app, dữ liệu và dịch vụ riêng trong plugin.** Thứ gắn với vòng lặp agent phải ở trong app; thứ còn lại tháo được.
- Bỏ: đưa tất cả vào app (không tháo được), hoặc đưa tất cả vào plugin (plugin không dừng được lượt chạy để hỏi người dùng).

## Đợt 1, trong app, chế độ Code

- `update_todos`: model gửi cả danh sách mỗi lần; app hiện danh sách trong chat. Model định trả lời khi còn việc dở thì được nhắc một lần.
- `ask_user`: một câu hỏi, 2–4 lựa chọn, hoặc người dùng tự gõ. Tối đa 3 câu một lượt. Không trả lời trong 4 phút hoặc bỏ qua thì model tự chọn cách an toàn và nói rõ.
- `run_command` với `background`, và `background_job` để xem hoặc dừng. Vẫn xin phép như lệnh thường. Lệnh mở máy chủ tự chuyển sang chạy nền. Tối đa 4 lệnh; người dùng thấy và dừng được mọi lúc; thoát app thì dừng hết.

## Đợt 2

- Plugin: ghi chú; lịch và nhắc việc. Lưu trên máy.
- Trong app: tìm trong các phiên cũ; tìm, thêm, sửa bộ nhớ (ghi thì xin phép).

## Đợt 3, plugin

- Email: đọc và soạn nháp, người dùng tự gửi. Nghiên cứu sâu. Tạo ảnh.

## Model phụ 0,8B

Cắm vào chỗ model quyết định đã có. Ba câu hỏi: nhóm công cụ nào, có cần suy nghĩ không, nhân vật có cảm xúc gì. Lỗi hoặc không chắc thì app làm như hiện nay. Train sau khi danh sách công cụ ổn định.

## Không làm

Đủ 92 công cụ như Odysseus; tự gửi email; tự đổi cài đặt bảo mật của app.
