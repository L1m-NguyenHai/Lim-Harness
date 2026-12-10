# Bộ lọc cho model online

Mọi nội dung gửi tới một model **không chạy trên máy** đều đi qua một bộ lọc trước. Câu trả lời của model được đổi lại giá trị thật ngay trên máy. Desktop và CLI dùng chung mã (`crates/harness-privacy`), chung bản cài NER và chung cấu hình.

## Model nào là online

| Model | Ví dụ |
|---|---|
| Model ChatGPT trong app | `chatgpt:gpt-5` |
| Model Ollama cloud: tag kết thúc bằng `-cloud` hoặc là `cloud` | `gpt-oss:120b-cloud`, `kimi-k2:cloud` |
| Model gọi qua một địa chỉ không phải máy này | `https://ollama.example.com` |

Model Ollama chạy trên máy (`127.0.0.1`, `localhost`, `[::1]`) nhận nguyên văn như trước.

## Bộ lọc làm gì

1. **Tìm giá trị nhạy cảm.**
   - **Mẫu regex**, luôn bật: email, số điện thoại Việt Nam, CCCD/CMND, số thẻ (có kiểm tra Luhn), số tài khoản, biển số xe, ngày sinh, khoá API và JWT, mật khẩu sau từ khoá, khoá riêng PEM.
   - **NER**, bật khi người dùng muốn: tên người, địa danh, tổ chức.
2. **Thay bằng nhãn.** Ví dụ `Lê Văn Tám` thành `[PERSON_1]`, `tam@example.test` thành `[EMAIL_1]`.
   - Trong một phiên, cùng một giá trị luôn nhận cùng một nhãn, kể cả ở lượt sau, nên model vẫn biết ai là ai.
   - Bảng đối chiếu nằm trong bộ nhớ của tiến trình. Nó không được ghi xuống đĩa và không bao giờ được gửi đi.
3. **Lọc toàn bộ request**, không chỉ tin mới: prompt hệ thống, lịch sử, ngữ cảnh memory/vault, trích đoạn tệp, kết quả tool và tham số tool-call.
4. **Khôi phục câu trả lời.** Câu trả lời và tham số tool mà model trả về được đổi nhãn lại thành giá trị thật trước khi hiện, lưu hoặc chạy tool. Khi stream, một nhãn bị cắt giữa hai đoạn (`[EMA` + `IL_1]`) được giữ lại cho tới khi đủ.
5. **Chặn khi không chắc chắn.**
   - Khoá hoặc mật khẩu trong **tin mới của người dùng**: chặn cả lượt. Ở các phần khác (ví dụ kết quả đọc tệp), khoá được che thành `[SECRET_n]`.
   - Ảnh: không gửi được tới model online, vì bộ lọc không đọc được ảnh.
   - NER đang bật mà runtime lỗi: **không gửi gì**. Tắt NER để gửi chỉ với regex.
6. **Ghi nhật ký.** Mỗi request ghi lúc gửi, model, và loại cùng số lượng đã che. Nhật ký không ghi giá trị thật.

## Những gì không gửi tới model online

Desktop không gửi các tác vụ nền sau tới model online, vì các lời gọi này không qua bước xem lại:
- tự ghi memory;
- gọi model quyết định cho lượt Agent;
- soạn bản nháp cho plugin;
- soạn báo cáo.

Nếu model đang chọn chạy online, các tác vụ này báo lỗi hoặc dùng model quyết định chạy trên máy.

Plugin gửi dữ liệu tới chính dịch vụ của nó (Discord, Slack, Jira…) bằng `host.http` **không** đi qua bộ lọc, vì nội dung gửi đi là chủ ý của người dùng. Các tool ghi của plugin luôn hỏi duyệt trước.

## NER

- **Model mặc định:** [NlpHUST/ner-vietnamese-electra-base](https://huggingface.co/NlpHUST/ner-vietnamese-electra-base/tree/0292941f879af923edf4acf5b082b41f7492b352) ở revision được ghim. Đây là **model giữ chỗ**.
- **Đổi model:** dùng model token-classification nào có nhãn `PERSON/LOCATION/ORGANIZATION` hoặc `PER/LOC/ORG` cũng được. Đổi model không cần sửa mã; nhãn khác bị bỏ qua.
- **Cách chạy:** một tiến trình Python 3.11 (PyTorch CPU, transformers) chạy offline trong Windows Job Object. Văn bản dài được cắt thành đoạn ≤ 10 000 byte.
- **Ngưỡng tin cậy:** bỏ thực thể có độ tin cậy thấp hơn ngưỡng (0–1).
- **Nơi cài và cấu hình:** `%LOCALAPPDATA%\OpenHarness\privacy-ner\` (gồm `config.json`), dùng chung cho Desktop và CLI.
- **Kết quả đã xử lý:** được nhớ theo phiên, nên lịch sử không bị chạy NER lại mỗi lượt.
- **Đề xuất cho đợt sau:** backend ONNX (crate `ort`) để bỏ phụ thuộc Python. Đây chưa phải phần đã làm.

### Desktop

Vào **Cài đặt → Bộ lọc cho model online**. Ở đây có các thao tác:
- Cài NER.
- Bật NER cho mọi model online.
- Đổi model, revision và ngưỡng tin cậy.
- Đo trên mẫu tiếng Việt.
- Xem các lượt gửi gần đây.

Với ChatGPT, màn xem trước cho biết đã che những loại nào trước khi gửi.

### CLI

```powershell
open-harness privacy status
open-harness privacy test "Anh Lê Văn Tám, mail tam@example.test"
open-harness privacy install
open-harness privacy enable
open-harness privacy model REPO [REVISION]
open-harness privacy threshold 0.6
open-harness privacy log
```

Trong TUI, model online được ghi `online · lọc riêng tư` ở dòng trạng thái. Mỗi lượt hiện loại và số lượng đã che. `run --jsonl` có thêm sự kiện `{"type":"masked",...}`.

## Giới hạn

- Regex và NER không bắt được mọi thông tin riêng tư (ví dụ mô tả gián tiếp, địa chỉ nhà viết tự do). Hãy đọc lại trước khi gửi nội dung nhạy cảm.
- Model online có thể không giữ đúng nhãn (viết sai, dịch nhãn). Khi đó nhãn được hiện nguyên văn.
- NER hiện chỉ có bộ cài cho Windows.
