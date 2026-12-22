# Quy tắc dự án (AGENTS.md)

Nếu thư mục làm việc có tệp `AGENTS.md` ở gốc, Agent, Code và CLI có thể làm theo nó. Đây là quy ước nhiều công cụ khác cũng đọc, nên tệp có sẵn trong repo dùng được ngay.

## Dùng thế nào

- **App:** chọn Agent hoặc Code và một thư mục. Dưới ô nhập có dòng "Dự án có AGENTS.md, chưa được dùng — xem và quyết định". Đọc nội dung rồi chọn **Tin và dùng** hoặc **Không dùng**.
- **CLI:** `/rules` in nội dung, `/rules on` để dùng, `/rules off` để bỏ. Ngoài TUI: `open-harness rules [on|off]`.

App và CLI dùng chung lựa chọn. Chế độ Chat không có thư mục làm việc nên không đọc tệp này.

## An toàn

- Repo tải về có thể chứa chỉ dẫn xấu, nên chưa duyệt thì không có gì trong tệp được đưa sẵn vào chỉ dẫn. Model vẫn có thể tự mở tệp bằng công cụ đọc, như mọi tệp khác trong thư mục.
- Lựa chọn đi kèm mã băm của nội dung. Tệp đổi thì app ngừng dùng và hỏi lại. Đã chọn "Không dùng" thì giữ nguyên.
- Ký tự ẩn (khoảng trắng không độ rộng, đảo chiều chữ…) bị bỏ, nên phần bạn đọc đúng là phần model nhận.
- Quy tắc chỉ là chỉ dẫn. Quyền của công cụ nằm trong mã, nên ghi tệp và chạy lệnh vẫn hỏi như trước.
- Với model online, nội dung này đi qua bộ lọc riêng tư như phần còn lại.

Lựa chọn nằm trong `%LOCALAPPDATA%\OpenHarness\project-rules.json`.

## Giới hạn

- Chỉ đọc `AGENTS.md` ở gốc thư mục, tối đa 64 KB, không đọc qua liên kết.
- Trong app, quy tắc chiếm tối đa một phần ba chỗ trống của context (và không quá 16.000 byte). Trong CLI là 4.000 byte với model trên máy, 16.000 byte với model online. Phần dư bị cắt ở cuối dòng, và cửa sổ xem cho biết dùng được bao nhiêu phần trăm. Nên viết ngắn, điều quan trọng để trước.

## Model có làm theo không

Đo ngày 23/12/2026 với một `AGENTS.md` mẫu gồm ba quy tắc kiểm tra được, sáu câu hỏi, mỗi câu một lần:

| Model | Nơi chạy | Câu kết (6) | Tên hàm (3) | Commit (2) |
| --- | --- | --- | --- | --- |
| Qwen3-VL 8B | CLI, chưa cho dùng | 0 | 0 | 0 |
| Qwen3-VL 8B | CLI | 6 | 3 | 2 |
| Qwen3-VL 8B | App, Code và Agent | 6 | 3 | 2 |
| granite4:3b | CLI, chưa cho dùng | 0 | 0 | 0 |
| granite4:3b | CLI | 1 | 3 | 2 |

Bộ câu nhỏ và do nhóm tự viết, nên số này chỉ cho biết tính năng có tác dụng, không phải benchmark. Model 3B hay bỏ sót.

Vị trí đặt quy tắc quan trọng: trong app, khi quy tắc nằm ở system prompt, model 8B đặt đúng tên hàm 0/3 lần ở mỗi chế độ. Với cùng một yêu cầu gửi lại 8 lần, đặt ở system prompt đúng 3/8, đặt ngay sau câu hỏi đúng 8/8. Vì vậy model trên máy nhận quy tắc ngay sau câu hỏi, còn model online nhận trong system prompt. Chưa đo với model online.
