# Bộ lọc cho model online

Mọi nội dung gửi tới một model **không chạy trên máy** đều đi qua một bộ lọc trước. Câu trả lời của model được đổi lại giá trị thật ngay trên máy. Desktop và CLI dùng chung mã (`crates/harness-privacy`), chung bản cài NER và chung cấu hình.

## Model nào là online

| Model | Ví dụ |
|---|---|
| Model ChatGPT trong app | `chatgpt:gpt-5` |
| Model Ollama cloud: tag kết thúc bằng `-cloud` hoặc là `cloud` | `gpt-oss:120b-cloud`, `kimi-k2:cloud` |
| Model gọi qua một địa chỉ không phải máy này | `https://ollama.example.com` |
| Model của nhà cung cấp dùng API key | `openrouter:…`, `opencode:…`, `openai:…` |
| Máy chủ kiểu OpenAI ở máy khác | `remote-server:Qwen/Qwen3-8B` |

Model Ollama chạy trên máy (`127.0.0.1`, `localhost`, `[::1]`) nhận nguyên văn như trước. Máy chủ `local-server:` (vLLM, LM Studio, llama.cpp trên máy này) cũng vậy: tên đó chỉ nhận địa chỉ của máy này, được kiểm tra lại ở mỗi lượt, không đi qua proxy và không theo chuyển hướng. App không biết được nếu chính máy chủ đó chuyển tiếp ra ngoài; khi đó hãy nhập nó ở `remote-server`.

## Bộ lọc làm gì

1. **Tìm giá trị nhạy cảm.**
   - **Mẫu regex**, luôn bật: email, số điện thoại Việt Nam, CCCD/CMND, số thẻ (có kiểm tra Luhn), số tài khoản, biển số xe, ngày sinh, khoá API và JWT, mật khẩu sau từ khoá, khoá riêng PEM, số nhà kèm ngõ/ngách/hẻm/kiệt hoặc phố/đường ("số 12 ngõ 34 phố Kim Mã", "45/6 hẻm 7"), IPv4 nội bộ (10.x, 172.16–31.x, 192.168.x, 100.64–127.x, 169.254.x) và mọi IPv4 sau từ "IP".
   - **NER**, bật khi người dùng muốn. Engine ONNX (mặc định): tên người, địa chỉ, ngày sinh, số định danh, URL riêng tư, tên đăng nhập, định danh mạng (IP…), khoá. Engine Python: tên người, địa danh, tổ chức.
2. **Thay bằng nhãn.** Ví dụ `Lê Văn Tám` thành `[PERSON_1]`, `tam@example.test` thành `[EMAIL_1]`.
   - Trong một phiên, cùng một giá trị luôn nhận cùng một nhãn, kể cả ở lượt sau, nên model vẫn biết ai là ai.
   - Bảng đối chiếu nằm trong bộ nhớ của tiến trình. Nó không được ghi xuống đĩa và không bao giờ được gửi đi.
3. **Lọc toàn bộ request**, không chỉ tin mới: prompt hệ thống, lịch sử, ngữ cảnh memory/vault, trích đoạn tệp, kết quả tool và tham số tool-call.
4. **Khôi phục câu trả lời.** Câu trả lời và tham số tool mà model trả về được đổi nhãn lại thành giá trị thật trước khi hiện, lưu hoặc chạy tool. Khi stream, một nhãn bị cắt giữa hai đoạn (`[EMA` + `IL_1]`) được giữ lại cho tới khi đủ.
5. **Chặn khi không chắc chắn.**
   - Khoá hoặc mật khẩu trong **tin mới của người dùng**: chặn cả lượt. Ở các phần khác (ví dụ kết quả đọc tệp), khoá được che thành `[SECRET_n]`.
   - Ảnh: ảnh gốc không bao giờ được gửi tới model online. Xem mục **Ảnh và model online**.
   - NER đang bật mà runtime lỗi: **không gửi gì**. Tắt NER để gửi chỉ với regex.
6. **Ghi nhật ký.** Mỗi request ghi lúc gửi, model, và loại cùng số lượng đã che. Nhật ký không ghi giá trị thật.

## Ảnh và model online

Bộ lọc chỉ đọc được chữ. Vì vậy, khi gửi ảnh cho model Ollama cloud hoặc model của nhà cung cấp:

1. Một model đọc được ảnh **chạy trên máy** chép lại chữ và tả ngắn phần còn lại của ảnh. Cần cài sẵn một model như vậy.
2. App hiện nội dung đọc được và bản đã che mà model online sẽ nhận. Bạn sửa hoặc xoá phần cần giữ kín rồi mới gửi. Nội dung có khoá hoặc mật khẩu thì không gửi được.
3. Model online chỉ nhận phần chữ đã che. Ảnh vẫn hiện trong cuộc chat trên máy.

Giới hạn: phần tả khuôn mặt, địa điểm hay cảnh trong ảnh là chữ thường, bộ lọc có thể không nhận ra điều riêng tư trong đó, nên hãy đọc kỹ trước khi gửi. Model đọc ảnh cũng có thể đọc sai. Model gói ChatGPT chưa dùng được cách này.

## Những gì không gửi tới model online

Desktop không gửi các tác vụ nền sau tới model online, vì các lời gọi này không qua bước xem lại:
- tự ghi memory;
- gọi model quyết định cho lượt Agent, trừ khi bạn tự bật một model quyết định online (Jev) trong **Cookbook → Phòng thử**. Khi đó app che câu hỏi như với model chat online, không gửi câu có khoá hay mật khẩu, và ghi nhật ký mạng. Lượt này không có trong mục **Xem bản đã gửi ra ngoài**. Trang **Thử JSON** che mọi chữ trong yêu cầu, kể cả tên đáp án, và cho xem bản đã che trước khi gửi;
- soạn bản nháp cho plugin;
- soạn báo cáo.

Nếu model đang chọn chạy online, các tác vụ này báo lỗi hoặc dùng model quyết định chạy trên máy.

## Tìm web, mở trang và plugin

Công cụ tìm kiếm, trang web và dịch vụ của plugin cần văn bản thật, nên không che được như request tới model. Thay vào đó, app kiểm tra trước khi gửi (`crates/harness-privacy/src/egress.rs`):

- **Thứ được kiểm:** giá trị có cấu trúc mà regex bắt được (email, số điện thoại, CCCD, số thẻ, số tài khoản, biển số, ngày sinh, khoá, mật khẩu, số nhà, IP sau từ "IP"). IP nội bộ đứng một mình không bị chặn, vì người ta hay tìm trang quản trị router ("192.168.1.1"). Thêm vào đó là các giá trị bộ lọc đã che trước đó **trong cùng hội thoại** (ví dụ tên đã thành `[PERSON_1]`): model online nhận lại giá trị thật trong tham số tool, nên câu tìm dựng từ đó sẽ mang tên thật ra ngoài. NER không chạy ở đây, vì tên trong câu tìm thường chính là thứ người dùng muốn tìm.
- **URL** được giải mã (`%40`, `+`, mã hoá hai lớp trong tham số chuyển hướng) trước khi kiểm. Phần path bỏ qua các dãy số chỉ trông giống số thẻ, CCCD hay biển số, vì đó thường là ID bài viết hay video.
- **Agent:** `web_search`, `browser_search`, `fetch_url` và `browser_open` (theo `url`) có giá trị như trên thì **không gửi**. Model nhận lỗi và được bảo viết lại; người dùng muốn tìm đúng thông tin đó thì tự tìm trong trình duyệt. Lượt tìm app tự chạy thay model cũng bị kiểm. `browser_type` vẫn hỏi duyệt như cũ, và thẻ duyệt ghi rõ nội dung có thông tin riêng tư.
- **Plugin (`host.http`):** tool chạy không cần hỏi (tool đọc) và bước `validate`, `status` gửi giá trị như trên thì **bị chặn**. Tool đã được duyệt, hành động người dùng bấm và phần chạy nền người dùng bật thì được gửi, vì đó là chủ ý của người dùng. Mọi request đều được ghi vào `plugin-data/<id>/egress.jsonl` (200 dòng gần nhất): lúc gửi, gọi từ đâu, máy chủ, phương thức, số byte, loại giá trị riêng tư, đã gửi hay đã chặn. Không ghi giá trị. Xem trong trang plugin (**Dữ liệu gửi ra ngoài**) hoặc `open-harness plugins egress ID`. Trên CLI chỉ kiểm giá trị có cấu trúc; giá trị đã che trong hội thoại mới được kiểm trên desktop.
- **MCP server đã thêm:** mọi tool đều hỏi duyệt; thẻ duyệt hiện toàn bộ tham số và nêu loại thông tin riêng tư tìm thấy. Mỗi lần gọi được ghi vào cùng nhật ký. Xem [mcp-client.md](mcp-client.md).
- Chưa kiểm: `host.ws` (WebSocket) của plugin và link mở bằng số `[i]` trên trang đang xem.

Trang và tên tab lấy từ Chrome, Edge hoặc Brave cũng đi qua bộ lọc này; xem [browser-extension.md](browser-extension.md).

## Đánh giá rò rỉ

Bộ đo canary (giá trị giả đi qua mọi đường gửi tới một máy chủ giả) và kết quả: [leak-eval.md](leak-eval.md).

## Chỉ chạy trên máy và nhật ký kết nối

Một công tắc chung cho app và CLI (`%LOCALAPPDATA%\OpenHarness\network.json`, mã ở `crates/harness-privacy/src/network.rs`). Khi bật, **không gì rời khỏi máy**; mỗi kết nối bị từ chối ngay tại chỗ nó bắt đầu:

| Loại | Ở đâu |
|---|---|
| Model online | Ollama `-cloud`/`:cloud` và endpoint không phải máy này, ChatGPT, OpenCode Zen/OpenAI/OpenRouter, máy chủ `remote-server` (app và CLI) |
| Tìm web, trang web | Tool `web_search`, `fetch_url`, `browser_*`; khung trình duyệt (cả link bấm trong trang). Bật chế độ thì các tab đang mở được đóng |
| Danh mục, tải về | Cookbook đọc ollama.com/Hugging Face, `ollama pull`, AirLLM, cài Ollama, SearXNG, NER Python |
| Đăng nhập | ChatGPT, OAuth của plugin |
| Plugin | `host.http`, `host.ws`, relay OAuth |
| MCP server đã thêm | Không server nào được chạy, vì app không thấy được server gửi gì ra mạng |

App đọc lại công tắc tối đa mỗi giây một lần, nên bật ở app thì CLI đang chạy cũng tuân theo, và ngược lại. Danh mục model vẫn dùng bản cache khi không đọc online được.

Mọi kết nối được làm hoặc bị chặn đều ghi vào `%LOCALAPPDATA%\OpenHarness\outbound.jsonl` (giữ khoảng 1 000 dòng gần nhất): lúc nào, từ app hay CLI, để làm gì, tới máy chủ nào (chỉ host, không có đường dẫn hay tham số), gọi từ đâu, bao nhiêu byte, loại giá trị đã che (model) hoặc tìm thấy (plugin), đã gửi hay đã chặn. **Không ghi nội dung.**

- **Desktop:** Cài đặt → **Kết nối ra ngoài**: công tắc và 50 kết nối gần nhất.
- **CLI:** `open-harness privacy local-only [on|off]`, `open-harness privacy outbound [N]`. Thanh trạng thái TUI hiện `● chỉ trên máy`.

Không tính là ra ngoài: Ollama, SearXNG và máy chủ `local-server` chạy trên máy (`127.0.0.1`), mở link bằng trình duyệt hệ thống (người dùng bấm), MCP server của CLI (nói chuyện qua stdio với agent trên cùng máy; kết quả vẫn qua bộ lọc).

## Dữ liệu lưu trên máy

| Dữ liệu | Ở đâu | Bảo vệ |
|---|---|---|
| Phiên, tin nhắn (của cả app và CLI), ảnh, memory (kho DB), nhật ký lọc của app | `%APPDATA%\dev.lim.harness\harness.sqlite3` | Mã hoá SQLCipher |
| Cài đặt, tác vụ, model đã chọn và nhật ký lọc của CLI | `%LOCALAPPDATA%\OpenHarness\cli\harness.sqlite3` | Mã hoá SQLCipher |
| Memory trong vault Obsidian | `LimMemory/` trong vault | Markdown thường, để Obsidian đọc được. Muốn mã hoá thì dùng BitLocker cho ổ đĩa |
| Nhật ký kết nối, nhật ký plugin | `%LOCALAPPDATA%\OpenHarness\outbound.jsonl`, `plugin-data/` | Không chứa nội dung |
| Khoá API, token plugin, khoá DB | Windows Credential Manager | DPAPI của Windows |

- **Mã hoá:** SQLCipher 4 (AES-256-CBC, HMAC-SHA512 từng trang; WAL cũng được mã hoá). Khoá là 256 bit ngẫu nhiên, sinh lần đầu và cất trong Windows Credential Manager dưới tên `OpenHarness/DatabaseKey`. App và CLI dùng chung khoá này. Windows bảo vệ khoá bằng mật khẩu đăng nhập, nên ổ đĩa bị tháo ra, bản sao lưu, thư mục đồng bộ cloud hay tài khoản Windows khác đều không đọc được DB. Phần mềm độc hại chạy dưới chính tài khoản của người dùng thì vẫn đọc được: mã hoá này không chống được kiểu tấn công đó. Mã ở `crates/harness-store`.
- **DB cũ:** DB chưa mã hoá được chuyển sang bản mã hoá ở lần mở đầu tiên. File cũ được ghi đè bằng số 0 rồi mới xoá.
- **Mất khoá là mất dữ liệu:** khoá không được lưu ở nơi nào khác. Xoá mục `OpenHarness/DatabaseKey` trong Credential Manager thì không mở lại được DB.
- **Xoá:** DB bật `secure_delete`, nên dòng bị xoá được ghi đè ngay trong file. Xoá một phiên thì WAL cũng được dọn. "Reset dữ liệu DB" mặc định **xoá hẳn**: xoá dữ liệu, dựng lại file (`VACUUM`), dọn WAL, và xoá cả các bản sao lưu từ lần reset trước. Bản sao lưu chỉ được tạo khi người dùng chọn, và cũng được mã hoá. Trên SSD, khối dữ liệu cũ có thể còn trong ổ ở mức phần cứng, nhưng đó là dữ liệu đã mã hoá.
- **Bản đã gửi:** với mỗi lượt dùng model online (từ app hoặc CLI), DB giữ yêu cầu cuối cùng đã che và giá trị thật đứng sau từng ký hiệu, để mục **Xem bản đã gửi ra ngoài** dưới câu trả lời so sánh được hai bên. Khoá và mật khẩu không được lưu giá trị. Chỉ giữ 200 lượt gần nhất; xoá phiên hoặc reset DB thì xoá theo. Yêu cầu phụ như thu gọn hội thoại không có ở đây, chỉ có số lượng trong nhật ký lọc.
- **Xem:** Cài đặt → Kho bộ nhớ → cấu trúc DB ghi DB đã mã hoá hay chưa. `open-harness privacy status` ghi trạng thái của DB CLI.

## NER

Có hai engine, chọn trong cài đặt hoặc bằng `open-harness privacy engine onnx|python`. Đổi engine thì NER tắt cho tới khi cài và bật lại.

### Engine ONNX (mặc định)

- **Model:** XLM-R base được tinh chỉnh trong bài báo NCKH (release v1.1, 10 nhãn PII dạng BIO), xuất sang ONNX. Embedding được lượng tử int8; trọng số MatMul được lượng tử 8-bit chỉ trên trọng số (`MatMulNBits`, khối 128). Tệp khoảng 270 MB. Script xuất và kết quả đo nằm trong thư mục làm việc NCKH (`kaggle/onnx_int8_xlmr_v3.py`, `kaggle/RESULTS-v3.md`), chưa đưa vào repo nào.
- **Nhãn được che:**

  | Nhãn của model | Nhãn che |
  |---|---|
  | PERSON_NAME | `PERSON` |
  | PHONE_NUMBER | `PHONE` |
  | EMAIL_ADDRESS | `EMAIL` |
  | POSTAL_ADDRESS | `ADDRESS` |
  | DATE_OF_BIRTH | `DOB` |
  | IDENTIFIER | `ID` |
  | USERNAME | `USERNAME` |
  | NETWORK_IDENTIFIER | `NETWORK` |
  | PRIVATE_URL | `URL` |
  | SECRET | chặn cả tin mới, như khoá bắt bằng regex |

- **Cách chạy:** ONNX Runtime chạy ngay trong tiến trình (crate `ort`, nạp `onnxruntime.dll` lúc chạy, cần bản 1.20 trở lên). Văn bản được tách từ và cắt cửa sổ 510 piece giống cách chấm điểm của bài báo. Model được nạp ở lượt đầu tiên cần dùng.
- **Kết quả đã kiểm tra:** chạy bằng mã Rust với ONNX Runtime 1.32.0 trên hai tập test độc lập của bài báo, F1 là 0,9245 trên `test_fresh` và 0,8889 trên `test_ood` (bản PyTorch fp32: 0,9245 và 0,8919). Trên CPU máy phát triển, trung bình khoảng 0,23 giây/tài liệu (tài liệu dài tới 512 token); một câu ngắn khoảng 50 ms.
- **Cài:** cần một thư mục có `model.int8.onnx`, `tokenizer.json`, `config.json` và `onnxruntime.dll`. Lệnh cài chép các tệp này vào `%LOCALAPPDATA%\OpenHarness\privacy-ner\onnx\` rồi chạy thử. Dùng `onnxruntime.dll` trong gói `onnxruntime-win-x64` từ trang phát hành chính thức của ONNX Runtime; bản 1.17 có sẵn trong Windows không chạy được model này. Nếu thư mục không có DLL, có thể chỉ tới DLL bằng biến môi trường `ORT_DYLIB_PATH`.
- **Giấy phép:** dữ liệu huấn luyện có Meddies (CC-BY-NC-4.0), nên model chỉ dùng phi thương mại.

### Engine Python

- **Model mặc định:** [NlpHUST/ner-vietnamese-electra-base](https://huggingface.co/NlpHUST/ner-vietnamese-electra-base/tree/0292941f879af923edf4acf5b082b41f7492b352) ở revision được ghim.
- **Đổi model:** dùng model token-classification nào có nhãn `PERSON/LOCATION/ORGANIZATION` hoặc `PER/LOC/ORG` cũng được. Đổi model không cần sửa mã; nhãn khác bị bỏ qua.
- **Cách chạy:** một tiến trình Python 3.11 (PyTorch CPU, transformers) chạy offline trong Windows Job Object. Văn bản dài được cắt thành đoạn ≤ 10 000 byte.

### Chung cho hai engine

- **Ngưỡng tin cậy:** bỏ thực thể có độ tin cậy thấp hơn ngưỡng (0–1). Với engine ONNX, độ tin cậy của một thực thể là độ tin cậy của từ kém chắc nhất trong nó.
- **Nơi cài và cấu hình:** `%LOCALAPPDATA%\OpenHarness\privacy-ner\` (gồm `config.json`), dùng chung cho Desktop và CLI.
- **Kết quả đã xử lý:** được nhớ theo phiên, nên lịch sử không bị chạy NER lại mỗi lượt.

### Desktop

Vào **Cài đặt → Bộ lọc cho model online**. Ở đây có các thao tác:
- Chọn engine.
- Cài NER: engine ONNX cài từ đường dẫn thư mục model; engine Python cài venv và tải model.
- Bật NER cho mọi model online.
- Đổi ngưỡng tin cậy; với engine Python thì đổi được cả model và revision.
- Đo trên mẫu tiếng Việt (chỉ engine Python).
- Xem các lượt gửi gần đây.

Với ChatGPT, màn xem trước cho biết đã che những loại nào trước khi gửi.

### CLI

```powershell
open-harness privacy status
open-harness privacy test "Anh Lê Văn Tám, mail tam@example.test"
open-harness privacy engine onnx
open-harness privacy install --from C:\path\to\xlmr-pii-onnx
open-harness privacy enable
open-harness privacy engine python
open-harness privacy install
open-harness privacy model REPO [REVISION]
open-harness privacy threshold 0.6
open-harness privacy log
open-harness privacy local-only on
open-harness privacy outbound
```

Trong TUI, model online được ghi `online · lọc riêng tư` ở dòng trạng thái. Mỗi lượt hiện loại và số lượng đã che. `run --jsonl` có thêm sự kiện `{"type":"masked",...}`.

## Giới hạn

- Regex và NER không bắt được mọi thông tin riêng tư (ví dụ mô tả gián tiếp, địa chỉ nhà không có số và ngõ hay phố, tên tổ chức khi dùng model ONNX). Hãy đọc lại trước khi gửi nội dung nhạy cảm.
- Model online có thể không giữ đúng nhãn (viết sai, dịch nhãn). Khi đó nhãn được hiện nguyên văn.
- Engine ONNX vẫn bỏ sót: F1 theo nhãn trên `test_fresh` thấp nhất ở địa chỉ (khoảng 0,76). Tên đăng nhập và định danh mạng có rất ít mẫu huấn luyện nên ít được bắt. Lỗi khác thường gặp là xác định sai ranh giới thực thể.
- Bộ cài NER Python chỉ có cho Windows.
- Vault Obsidian không được mã hoá. Mã hoá DB không chống được phần mềm chạy dưới chính tài khoản Windows của người dùng.
