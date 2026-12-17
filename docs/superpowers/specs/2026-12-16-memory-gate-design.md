# Bộ nhớ dài hạn: model quyết định câu nào đáng nhớ

Ngày: 2026-12-16 · Kích thước: thay đổi nhỏ · Trạng thái: đã duyệt (16/12)

## Mục đích

Bộ nhớ dài hạn (vault Obsidian `LimMemory/facts/` hoặc bảng `memories` trong SQLite) đang lưu rác.
Lịch sử vault có 65 ghi chú, gần như tất cả là lệnh tức thời hoặc lời chào: "Mở bài Adele", "Chào",
"Đồng hồ đếm ngược". Bộ lọc từ khoá viết tay (`worth_remembering`, `question` trong
`src-tauri/src/memory_runtime.rs`) không theo kịp cách nói. Sau lần sửa ngày 11/12, ngày 15/12 vẫn
lọt "đổi qua perfect đi" thành sở thích "Thích Adele Perfect". Người dùng muốn model quyết định câu
nào đáng nhớ, thay cho từ khoá.

## Mục tiêu / không làm / thất bại nếu

- Mục tiêu: chỉ lưu sở thích hoặc thói quen, thông tin lâu dài về người dùng, quyết định công việc.
  Lệnh làm ngay, câu hỏi, lời chào và phản hồi về lượt vừa rồi không được lưu.
- Không làm: đổi bộ loại sở thích / cá nhân / công việc, sắp xếp lại thư mục Obsidian, đổi cách
  tìm lại ghi chú.
- Thất bại nếu: câu đáng nhớ rõ ràng ("từ giờ trả lời ngắn gọn") bị bỏ; yêu cầu quên ghi chú bị
  chặn; gửi lời user tới model online.

## Các cách đã xét

- **A. Bước gác cổng riêng trước bước trích xuất (đã chọn).** Ban đầu định dùng model quyết định trước; sau khi thử thì đổi thành model chat trước (xem mục 2). Model nhỏ chỉ trả lời "giữ hay bỏ",
  chạy trước bước trích xuất. Prompt ngắn, làm một việc, và đa số lượt dừng ở đây nên đỡ một lần gọi
  trích xuất.
- B. Thêm trường "loại câu" vào bước trích xuất. Không thêm lần gọi, nhưng chính model đó vừa tạo
  vừa tự chấm ghi chú.
- C. Như A nhưng dùng model chat. Chậm hơn với mọi lượt, và model chat đã hay nhầm việc này.

## Thiết kế

1. Thêm hàm `gate(runtime, job) -> Result<bool, String>` trong `memory_runtime.rs`. Hàm này chạy
   trong worker trước `extract`. Nếu kết quả là `false`, job hoàn tất với plan rỗng
   (`operations: []`) và không gọi trích xuất.
2. Model gác cổng (đề xuất ngày 16/12 sau khi so 4 model; người dùng giao cho agent chọn):
   - Thử trước model chat của job (`job.model`) với `num_ctx` của job. Model này đã nằm sẵn trên
     GPU sau lượt chat, nên không phải nạp lại.
   - Nếu model chat là model online (`crate::privacy::online`) hoặc lỗi, dùng model quyết định:
     setting `decision_model`, mặc định `granite4:3b`, chạy CPU (`num_gpu: 0`), `temperature 0`,
     `num_ctx 4096` (đổi từ 2048 sau review: tiếng Việt tốn nhiều token hơn số ký tự). Câu trả lời
     cho một prompt đã chạm giới hạn cửa sổ (`prompt_eval_count`) bị coi là không hợp lệ.
   - Không bao giờ gọi model online.
   - Cả hai đều `think: false`, `temperature 0`, `num_predict` khoảng 60.
3. Đầu vào và đầu ra:
   - Đầu vào: lời user mới nhất, kèm tối đa 2 lượt trước, mỗi lượt cắt còn khoảng 300 ký tự, để
     hiểu những câu như "đúng rồi, tôi thích vậy".
   - Đầu ra theo JSON schema: `{"kind": …, "save": bool}`. Trường viết là `save` để đứng sau `kind`, vì serde_json xếp khoá theo bảng chữ cái và model viết theo thứ tự đó.
   - `kind` gồm `preference`, `personal_fact`, `work_decision`, `task_now`, `question`,
     `small_talk`, `feedback_on_last_turn`, `other`.
   - Chỉ giữ khi `save` là true **và** `kind` thuộc 3 loại đầu.
   - Prompt viết tiếng Anh, kèm ví dụ tiếng Việt cho mỗi loại. Prompt có hai quy tắc riêng:
     - Dặn dò cho lần sau ("luôn…", "lần sau…", "từ giờ…", "mỗi khi…", "khi tôi … thì …",
       "đừng … khi") là `preference`, dù viết như câu ra lệnh.
     - Câu hỏi về thế giới ("ai là…") là `question`, không phải `personal_fact`.
   - Prompt nền là bản đã thử ngày 16/12, nằm trong scratchpad `gate/gate*.py`.
4. Lời user là yêu cầu quên (`forget_request`) thì bỏ qua cổng, để luật xoá ghi chú vẫn chạy như cũ.
5. Không model nào trả lời được, hoặc trả JSON sai schema: job lỗi với thông báo rõ ràng, và người
   dùng thử lại được bằng `retry_memory_job` như các lỗi trích xuất khác. Không lưu gì, và không
   quay lại dùng từ khoá.
6. Bỏ `worth_remembering` và `question` cùng phép lọc của chúng trong `validate_extraction`. Giữ
   nguyên các luật an toàn: chặn mật khẩu/token, trích nguyên văn, chỉ lấy lượt mới nhất, luật xoá
   ghi chú, `same_subject` cho cập nhật, và không tạo lại ghi chú đã xoá.
7. Nhãn `category` (sở thích / cá nhân / công việc) vẫn do bước trích xuất đặt như cũ.

## Kiểm tra

- Unit test, dùng server giả như các test hiện có:
  - Cổng trả "bỏ" thì không có lần gọi trích xuất và không ghi chú nào được tạo.
  - Cổng trả "giữ" thì trích xuất chạy.
  - JSON sai thì job lỗi.
  - Yêu cầu quên đi thẳng qua cổng.
  - Model online không được gọi.
- Kết quả thử trước khi làm (16/12, `granite4:3b` chạy CPU, khoảng 0,8 giây/câu):
  - Bộ 1: 40/41. Bộ 2: 41/41.
  - Bộ 3, chưa dùng lần nào: 29/31. Không câu rác nào lọt qua; 2 câu dặn dò cho lần sau bị bỏ sót.
  - So model (bộ 1 / bộ 3): `qwen3.5:4b` 41/41 và 30/31 (0,6 s); `qwen3.5:2b` 40/41 và 31/31
    (0,4 s); `llama3.2:3b` 40/41 và 29/31 (0,3 s). Bộ 2: `qwen3.5:4b` 41/41.
- Test live (`#[ignore]`, cần Ollama và `granite4:3b`) chạy cả ba bộ câu đã thử:
  - Khoảng 20 câu phải bỏ, viết theo kiểu các ghi chú rác trong vault ("mở bài … của …", "đổi qua
    … đi", "chưa thấy mở", "chào", "tóm tắt trang có gì", "gửi hello tới …").
  - Khoảng 10 câu phải giữ ("từ giờ trả lời ngắn gọn", "tôi làm đồ án về harness", "gọi tôi là Huy",
    "tôi bị dị ứng hải sản").
  - Test in bảng kết quả và yêu cầu đúng tất cả. Câu được viết mới, không chép từ lịch sử chat thật.

## Để người làm tự quyết

- Câu chữ của prompt và ví dụ.
- Tên hàm phụ.
- Cách cắt các lượt trước.
