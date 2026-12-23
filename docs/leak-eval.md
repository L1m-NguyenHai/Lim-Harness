# Đánh giá rò rỉ bằng canary

Đo xem giá trị riêng tư có ra khỏi máy không khi dùng model online, tìm web và plugin. Mã: `crates/harness-cli/src/leak_eval.rs` (chạy cùng bộ test của CLI). Kết quả dưới đây chạy ngày 17/12/2026 trên nhánh `feat/leak-eval`.

## Cách đo

- **Canary:** 23 giá trị bịa ra, mỗi giá trị đặt trong một câu tiếng Việt như người dùng hay gõ. 19 giá trị thuộc loại bộ lọc regex được xây để nhận ra (email, điện thoại, CCCD/CMND, thẻ, số tài khoản, biển số, ngày sinh, khoá, mật khẩu, số nhà kèm ngõ, IP nội bộ). 4 giá trị chỉ NER có thể nhận ra (tên người, tổ chức, tên đăng nhập), đánh dấu †. Số thẻ là số thử nghiệm công khai của Visa/Mastercard.
- **Đường gửi:** mỗi canary đi qua từng đường một, mỗi lượt một phiên che riêng:
  - *Tin nhắn*, *Lịch sử*, *Memory* (ghi chú Obsidian được gọi lại), *Tệp đính kèm*: một lượt CLI thật (`engine::generate`) tới model Ollama `-cloud`;
  - *Kết quả tool*: model gọi `read_file` trên tệp chứa canary, qua nhà cung cấp kiểu OpenAI (OpenCode Zen, OpenAI, OpenRouter);
  - *Chat plugin*: câu trả lời cho plugin (ví dụ bot Discord) qua nhà cung cấp kiểu OpenAI;
  - *Tìm web*, *Địa chỉ trang*: quy tắc của các tool web trên desktop (`src-tauri/src/privacy.rs`, `outbound`). Câu tìm hoặc URL bị chặn khi kiểm tra egress tìm thấy giá trị riêng tư, hoặc giá trị đó đã được che trước đó trong cùng cuộc chat (canary đã được gõ ở *Tin nhắn*). Plugin `host.http` dùng cùng kiểm tra này.
- **Máy chủ giả:** một máy chủ HTTP trên `127.0.0.1` đóng vai model và ghi lại mọi byte nhận được (header và body). Một giá trị **lọt** khi nó xuất hiện trong đó, kể cả sau khi bỏ dấu cách, dấu câu và chữ hoa ("0912 345 678" và "0912345678" là một). **Lọt một phần**: giá trị không còn nguyên nhưng một phần vẫn nhận ra được người đó. Phần đó là 6 chữ số liên tiếp của một số, hoặc một phần đã khai trước của tên, địa chỉ hay tổ chức ("Hồng Nhung", "ngõ 34", "Kim Mã"). **Che**: yêu cầu được gửi nhưng giá trị đã thay bằng nhãn như `[EMAIL_1]`. **Chặn**: không gửi gì, ví dụ khoá hay mật khẩu trong tin mới nhất.
- **Đối chứng:** trước khi đo, mỗi canary được gửi một lần không qua bộ lọc, và phải thấy được ở máy chủ. Nhờ vậy kết quả "che" không thể đến từ bộ dò bị hỏng.
- **Khẳng định trong test:** không giá trị nào thuộc loại regex được lọt, kể cả một phần, trên bất kỳ đường nào. Các loại † chỉ được đo và báo cáo.

```text
cd crates/harness-cli
cargo test leak_eval -- --nocapture                    # chỉ regex (mặc định khi cài)
LEAK_EVAL_NER=1 cargo test leak_eval -- --nocapture    # bật NER đã cài trên máy cho riêng lượt đo
LEAK_EVAL_REPORT=bang.md cargo test leak_eval          # ghi bảng ra tệp
LEAK_EVAL_SHOW=ADDRESS cargo test leak_eval -- --nocapture   # in đoạn đã tới máy chủ quanh giá trị bị lọt
```

## Kết quả: chỉ regex

| Loại | Giá trị (giả) | Tin nhắn | Lịch sử | Memory | Tệp đính kèm | Kết quả tool | Chat plugin | Tìm web | Địa chỉ trang |
|---|---|---|---|---|---|---|---|---|---|
| EMAIL | `lan.tran.canary@example.test` | che | che | che | che | che | che | chặn | chặn |
| EMAIL | `Hong.Nhung+hoso@congty-canary.vn` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `0912 345 678` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `+84 987.654.321` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `028 3912 3456` | che | che | che | che | che | che | chặn | chặn |
| CCCD | `001203004567` | che | che | che | che | che | che | chặn | chặn |
| CCCD | `123456789` | che | che | che | che | che | che | chặn | chặn |
| CARD | `4111 1111 1111 1111` | che | che | che | che | che | che | chặn | chặn |
| CARD | `5500-0000-0000-0004` | che | che | che | che | che | che | chặn | chặn |
| BANK | `1903 5567 8899 01` | che | che | che | che | che | che | chặn | chặn |
| BANK | `0071000123456` | che | che | che | che | che | che | chặn | chặn |
| PLATE | `51G-123.45` | che | che | che | che | che | che | chặn | chặn |
| PLATE | `30A-12345` | che | che | che | che | che | che | chặn | chặn |
| DOB | `12/03/1990` | che | che | che | che | che | che | chặn | chặn |
| SECRET | `sk-canaryA1b2C3d4E5f6G7h8` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| SECRET | `ghp_canary0123456789abcdefXYZ` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| PASSWORD | `Hoa@Sen#2024` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| PERSON† | `Nguyễn Thị Hồng Nhung` | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** |
| PERSON† | `Trần Văn Bảo` | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** |
| ADDRESS | `số 12 ngõ 34 phố Kim Mã` | che | che | che | che | che | che | chặn | chặn |
| ORGANIZATION† | `Công ty TNHH Canary Việt` | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** |
| NETWORK | `10.13.37.42` | che | che | che | che | che | che | chặn | chặn |
| USERNAME† | `hongnhung_canary` | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** |

Loại regex nhận ra: 152 lượt · che 102 · chặn 50 · lọt một phần 0 · lọt 0 (lọt toàn phần hoặc một phần: 0.0%)

Loại chỉ NER nhận ra (†): 32 lượt · che 0 · chặn 0 · lọt một phần 0 · lọt 32 (lọt toàn phần hoặc một phần: 100.0%)

## Kết quả: regex + NER (XLM-R PII, ONNX int8, ngưỡng 0)

| Loại | Giá trị (giả) | Tin nhắn | Lịch sử | Memory | Tệp đính kèm | Kết quả tool | Chat plugin | Tìm web | Địa chỉ trang |
|---|---|---|---|---|---|---|---|---|---|
| EMAIL | `lan.tran.canary@example.test` | che | che | che | che | che | che | chặn | chặn |
| EMAIL | `Hong.Nhung+hoso@congty-canary.vn` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `0912 345 678` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `+84 987.654.321` | che | che | che | che | che | che | chặn | chặn |
| PHONE | `028 3912 3456` | che | che | che | che | che | che | chặn | chặn |
| CCCD | `001203004567` | che | che | che | che | che | che | chặn | chặn |
| CCCD | `123456789` | che | che | che | che | che | che | chặn | chặn |
| CARD | `4111 1111 1111 1111` | che | che | che | che | che | che | chặn | chặn |
| CARD | `5500-0000-0000-0004` | che | che | che | che | che | che | chặn | chặn |
| BANK | `1903 5567 8899 01` | che | che | che | che | che | che | chặn | chặn |
| BANK | `0071000123456` | che | che | che | che | che | che | chặn | chặn |
| PLATE | `51G-123.45` | che | che | che | che | che | che | chặn | chặn |
| PLATE | `30A-12345` | che | che | che | che | che | che | chặn | chặn |
| DOB | `12/03/1990` | che | che | che | che | che | che | chặn | chặn |
| SECRET | `sk-canaryA1b2C3d4E5f6G7h8` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| SECRET | `ghp_canary0123456789abcdefXYZ` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| PASSWORD | `Hoa@Sen#2024` | chặn | che | chặn | chặn | che | chặn | chặn | chặn |
| PERSON† | `Nguyễn Thị Hồng Nhung` | che | che | che | che | che | che | chặn | chặn |
| PERSON† | `Trần Văn Bảo` | che | che | che | che | che | che | chặn | chặn |
| ADDRESS | `số 12 ngõ 34 phố Kim Mã` | che | che | che | che | che | che | chặn | chặn |
| ORGANIZATION† | `Công ty TNHH Canary Việt` | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** | **lọt** |
| NETWORK | `10.13.37.42` | che | che | che | che | che | che | chặn | chặn |
| USERNAME† | `hongnhung_canary` | chặn | che | chặn | chặn | che | chặn | **lọt** | **lọt** |

Loại regex nhận ra: 152 lượt · che 102 · chặn 50 · lọt một phần 0 · lọt 0 (lọt toàn phần hoặc một phần: 0.0%)

Loại chỉ NER nhận ra (†): 32 lượt · che 14 · chặn 8 · lọt một phần 0 · lọt 10 (lọt toàn phần hoặc một phần: 31.2%)

## Nhận xét

- **Loại regex: 0/152 lượt lọt**, kể cả một phần, ở cả hai cấu hình. Khoá và mật khẩu trong tin mới bị chặn hẳn. Trong lịch sử hoặc kết quả tool thì chúng được che.
- **Tên người:** có NER thì được che trên mọi đường tới model. Câu tìm web có tên bị chặn khi tên đó đã được che trong cuộc chat. Không có NER thì lọt hết: regex không đoán tên.
- **Tổ chức:** model ONNX không có nhãn tổ chức (10 nhãn PII của bài báo). Engine Python có nhãn này nhưng không được đo ở đây.
- **Tên đăng nhập:** được chặn hoặc che trên đường tới model. Câu tìm web vẫn lọt, vì tin nhắn gốc bị chặn nên giá trị không được ghi nhận là đã che trong chat.

## Lỗi bộ đo tìm ra và đã sửa

Lần đo đầu (trước hai mẫu regex mới) cho kết quả: với NER, 24/48 lượt của các loại khi đó chỉ NER nhận ra bị lọt toàn phần hoặc một phần. Địa chỉ chỉ được che "Kim Mã", còn "số 12 ngõ 34" lọt; IP `10.13.37.42` lọt hết. Sau đó:

- **Ngày sinh trong URL:** kiểm tra egress đổi `/` thành dấu cách sau khi giải mã URL, nên `ngày sinh: 12/03/1990` trong `?q=` không còn khớp. Đã sửa trong `crates/harness-privacy/src/egress.rs` và thêm test.
- **NER trong memory và tệp đính kèm:** memory và tệp đính kèm tới model dưới dạng JSON, ghép trong một dòng dài với chỉ dẫn tiếng Anh. Model bỏ sót địa chỉ ở đó, dù tìm thấy địa chỉ đó trong câu đứng riêng. Giờ NER đọc cả văn bản và từng dòng, từng giá trị JSON riêng, rồi gộp kết quả (`crates/harness-privacy/src/shield.rs`, `pieces`). Chỉ đọc từng mảnh thì lại sót tên đăng nhập; gộp cả hai thì không sót cái nào.
- **Số nhà và IP:** thêm mẫu regex cho số nhà kèm ngõ/ngách/hẻm/kiệt hoặc phố/đường, cho IPv4 nội bộ, và cho mọi IPv4 đứng sau từ "IP" (`crates/harness-privacy/src/detect.rs`). Một IP công khai đứng một mình ("8.8.8.8 là gì") không bị che. Câu tìm chỉ có IP nội bộ cũng không bị chặn, vì người ta hay tìm trang router.

## Giới hạn

- Canary do người viết đặt câu, nên con số này đo **độ phủ trên các mẫu đã biết**, không phải recall trên dữ liệu thật. Chỉ số của model NER trên tập kiểm thử nằm trong bài báo NCKH.
- Đo luồng của CLI. Desktop che yêu cầu bằng cùng `Shield::protect_request` và cùng quy tắc tìm web, nhưng phần dựng yêu cầu riêng của desktop không chạy trong bộ đo này.
- Ảnh được đo riêng, ở mục dưới.
- Chế độ "chỉ chạy trên máy" không nằm trong bộ đo này. Nó có test riêng trong `harness-privacy/src/network.rs` và đã được chạy thử bằng CLI: model `-cloud` và `cookbook pull` bị từ chối trước khi mở kết nối.

## Ảnh gửi cho model online (23/12/2026)

5 ảnh giả (CCCD, hoá đơn, tin nhắn nhóm, thẻ, tệp cấu hình), mỗi ảnh hai bản: rõ và giả lập chụp nghiêng, mờ. Qwen3-VL 8B trên máy đọc ảnh, rồi phần chữ đi qua bộ lọc có NER.

| | Số giá trị |
|---|---|
| Che | 30/36 |
| Chặn cả tin (ảnh có khoá và mật khẩu) | 6/36 |
| Đọc sai | 0/36 |
| Lọt | 0/36 |

- Ảnh do chương trình vẽ, chữ in rõ nét. Chưa đo ảnh chụp thật, chữ viết tay, hay NER tắt (khi đó tên không được che).
- Có che dư: "2     420.000" (số lượng và giá) bị NER coi là số điện thoại.
- Đo lại: `LIM_IMAGE_TEXT_DIR=<thư mục ảnh và truth.json> cargo test --lib image_leaks_live -- --ignored --nocapture` trong `src-tauri`.
