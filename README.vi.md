<div align="center">

<img src="docs/images/logo.svg" width="88" alt="Open Harness">

# Open Harness

**Trợ lý AI ưu tiên quyền riêng tư, chạy ngay trên máy Windows của bạn.**

[![CI](https://github.com/L1m-NguyenHai/Open-Harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/L1m-NguyenHai/Open-Harness/actions/workflows/ci.yml)
[![giấy phép MIT](https://img.shields.io/badge/license-MIT-4650d2)](LICENSE)
![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-4650d2)
![Tauri 2, Rust, React](https://img.shields.io/badge/Tauri%202-Rust%20%2B%20React-4650d2)

<a href="README.md"><kbd>&nbsp;English&nbsp;</kbd></a> <kbd>&nbsp;<b>Tiếng Việt</b>&nbsp;</kbd>

[Bắt đầu nhanh](#bắt-đầu-nhanh) · [Quyền riêng tư](#quyền-riêng-tư) · [Plugin](#plugin) · [CLI](#cli) · [Kiến trúc](#kiến-trúc) · [Tài liệu](#tài-liệu)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/chat-dark.vi.png">
  <img src="docs/images/chat.vi.png" alt="Chat với model chạy trên máy, sơ đồ hiện cạnh câu trả lời">
</picture>

</div>

Open Harness trò chuyện, làm việc với tệp và mã nguồn, tra web và ghi nhớ điều quan trọng bằng model [Ollama](https://ollama.com) chạy trên máy bạn. Khi bạn chọn model online, thông tin cá nhân được che trước khi yêu cầu rời máy. Tính năng mới được thêm bằng plugin, và plugin nào cũng gỡ được.

Có **app desktop** và **công cụ dòng lệnh**, dùng chung hội thoại, bộ nhớ và plugin, bằng tiếng Việt và tiếng Anh.

> [!NOTE]
> Open Harness là đồ án tốt nghiệp đang phát triển. Hiện chưa có bộ cài đặt, nên bạn cần build từ mã nguồn.

## Điểm nổi bật

- **Mặc định chạy trên máy.** Hội thoại với model trên máy không rời khỏi máy, và được lưu dưới dạng mã hoá.
- **Che khi dùng online.** ChatGPT, OpenAI, OpenRouter, OpenCode Zen, Ollama cloud và máy chủ kiểu OpenAI ở máy khác đều đi qua một bộ lọc, và bạn xem lại được đúng những gì đã gửi.
- **Agent luôn hỏi trước.** Agent làm việc với tệp và trang web, Code sửa dự án và chạy lệnh. Ghi tệp, bấm nút và chạy lệnh đều cần bạn duyệt.
- **Bộ nhớ của bạn.** Điều đáng nhớ được giữ trong app hoặc thành Markdown trong vault Obsidian.
- **Model vừa với máy.** Cookbook đọc RAM, VRAM và gợi ý model chạy tốt.
- **Mở rộng bằng plugin.** Mười một plugin đi kèm, từ sơ đồ, tài liệu khoa học đến avatar 3D. Tự viết thêm bằng JavaScript.
- **Hỏi về trang đang mở.** Tiện ích cho Chrome, Edge và Brave chỉ chia sẻ tab bạn bấm, hoặc để model xin phép trước khi đọc hay mở một tab.

## Bắt đầu nhanh

Bạn cần Windows 10 hoặc 11 cùng với:

- [Ollama](https://ollama.com/download/windows)
- [Node.js](https://nodejs.org/) 22.18 trở lên và [Git](https://git-scm.com/downloads/win)
- [Rust](https://rustup.rs/) (MSVC) và Visual Studio Build Tools có **Desktop development with C++**
- [Strawberry Perl](https://strawberryperl.com/), để build phần mã hoá database

```powershell
git clone https://github.com/L1m-NguyenHai/Open-Harness.git
cd Open-Harness
powershell -NoProfile -ExecutionPolicy Bypass -File .\start.ps1
```

Script cho biết máy còn thiếu gì, cài thư viện rồi mở app. Lần build đầu lâu hơn các lần sau vài phút.

Sau đó, trong app:

1. Mở **Cookbook → Tải model** và tải một model vừa với máy.
2. Chọn model ở thanh trên cùng rồi gửi tin nhắn đầu tiên.
3. Mở **Plugin → Cài bộ cơ bản** để thêm các plugin cơ bản.

Agent chạy tốt nhất với model gọi được công cụ từ 7B trở lên; `qwen3.5:9b` (6,6 GB) vừa card 12 GB. Nếu model chat nhỏ hơn hoặc chạy online, Agent cần thêm `granite4:3b` (khoảng 2 GB) để hiểu yêu cầu; cài trong **Cài đặt → Thiết lập**. [Hướng dẫn cài đặt](docs/getting-started.md) nói thêm về tìm web, cách build và lỗi thường gặp.

![Cookbook gợi ý model theo cấu hình máy](docs/images/cookbook.vi.png)

## Quyền riêng tư

Với model online, nội dung bạn gửi được kiểm tra ngay trên máy trước:

| Bạn viết | Model online nhận được |
| --- | --- |
| Gửi mail cho `lan.pham@example.com` hoặc gọi `0912 345 678` | Gửi mail cho `[EMAIL_1]` hoặc gọi `[PHONE_1]` |

Câu trả lời quay về với các nhãn đó, và máy bạn đổi lại thành giá trị thật.

- **Tự kiểm tra được.** Mục *Xem bản đã gửi ra ngoài* dưới câu trả lời so sánh tin nhắn của bạn với bản đã rời máy.
- **Ngắt hẳn kết nối.** Một công tắc chặn mọi kết nối ra ngoài, cho cả app và CLI.
- **Mật khẩu và khoá bị chặn,** không chỉ che: tin nhắn mới có mật khẩu hoặc khoá sẽ không được gửi.
- **Lưu trữ có mã hoá** bằng SQLCipher; khoá nằm trong Windows Credential Manager.

Trong bài đo của nhóm với giá trị giả, không yêu cầu nào trong 152 yêu cầu chứa dữ liệu có cấu trúc như email, số điện thoại, số thẻ làm lọt giá trị.

> [!IMPORTANT]
> Tên người, tổ chức và tên đăng nhập chỉ được che khi bạn bật nhận diện tên (NER) trong Cài đặt, và NER vẫn có thể bỏ sót. Các trường hợp bị lọt được liệt kê trong [bài đo rò rỉ](docs/leak-eval.md).

[Bộ lọc hoạt động thế nào](docs/privacy.md)

## Plugin

![Trang Plugin với nhóm Cơ bản và Kết nối](docs/images/plugins.vi.png)

| Plugin | Thêm được gì |
| --- | --- |
| **Vai trò** | Chế độ Review code, Dịch thuật, Gia sư và Biên tập |
| **Sơ đồ** | Sơ đồ Mermaid cạnh khung chat, sửa được, lưu SVG hoặc PNG |
| **Tài liệu khoa học** | Tìm trên Crossref và arXiv, trích dẫn IEEE, APA và BibTeX |
| **GitHub** | Repo, issue, pull request và kết quả CI |
| **Model quyết định Kev** | Model nhỏ chạy trên máy, đọc yêu cầu cho Agent |
| **Avatar 3D** | Nhân vật VRM đổi biểu cảm theo câu trả lời |
| **Jev (online)** | Model quyết định của TypeSafe AI, câu hỏi được che trước khi gửi |
| **Discord, Slack** | Đọc và gửi tin nhắn |
| **Google Drive, Jira Cloud** | Đọc tệp và issue, tạo tệp và bình luận |

Không plugin nào tự cài. Mã plugin chạy trong hộp cách ly, chỉ gọi được địa chỉ đã khai báo, không đọc được tệp của bạn, và phải được bạn duyệt khi ghi hoặc gửi. Vai trò, Sơ đồ, Avatar 3D và các model quyết định chỉ hoạt động trong app desktop.

```powershell
open-harness plugins new ghichu       # tạo plugin của bạn từ mẫu
open-harness plugins validate .\ghichu
open-harness plugins pack .\ghichu
```

[Hướng dẫn plugin](docs/plugins.md) · [Dùng MCP server](docs/mcp-client.md) · [Kết nối dịch vụ](docs/connections.md)

### Chọn model quyết định

Trước khi làm, Agent xác định bạn đang yêu cầu gì. Model chat chạy trên máy từ 7B trở lên tự làm việc này, còn lại thì một model nhỏ làm. Bạn đổi được model nhỏ đó, và đo thử trong **Cookbook → Phòng thử**:

| Model | Chọn đúng việc, trên 84 câu | Thời gian mỗi câu |
| --- | --- | --- |
| `qwen3.5:9b` làm model chat | 82 | 0,8 s, GPU |
| Qwen3-VL 8B làm model chat | 77 | 0,6 s, GPU |
| `granite4:3b` | 66 | 4–5 s, CPU |
| Kev 4B (plugin) | 82 | 1,7 s, CPU |

Bộ câu do nhóm tự viết, phần lớn bằng tiếng Việt, nên đây là so sánh trong app chứ không phải benchmark chung. [Chi tiết](docs/agent-web.md)

## CLI

```powershell
open-harness                          # chat trong thư mục hiện tại
open-harness run --model granite4:3b "Tóm tắt kiến trúc của repo"
open-harness cookbook                 # model vừa với máy
open-harness privacy local-only on    # chặn mọi kết nối ra ngoài
open-harness mcp                      # chia sẻ bộ nhớ cho agent khác qua MCP
```

Chế độ **Plan** chỉ đọc; **Build** sửa tệp và chạy tác vụ sau khi bạn duyệt. Build CLI bằng `.\scripts\build-cli.ps1`. [Hướng dẫn CLI](docs/cli.md) · [MCP](docs/mcp.md)

## Máy chủ và điện thoại

Công ty có thể chạy model trên một máy để mọi người cùng dùng. Điện thoại có client chat riêng, dạng trang web hoặc app Android nhỏ. App desktop và CLI nối vào bằng khoá truy cập cá nhân; tệp, lệnh và việc duyệt vẫn ở trên máy của từng người.

```powershell
cargo build --release --manifest-path crates/harness-server/Cargo.toml
npm run build:mobile                  # client điện thoại, vào dist-mobile
$server = ".\crates\harness-server\target\release\open-harness-server.exe"
& $server check                       # máy chủ model có chạy được không?
& $server user add lan                # in mã tham gia dùng một lần
& $server serve --web dist-mobile --listen 0.0.0.0:8740 --cert cert.pem --key key.pem
```

Mỗi người có một cơ sở dữ liệu mã hoá riêng, và lượt trả lời được chia theo người. Với `qwen3.5:9b` trên RTX 5070, mười người cùng lúc hỏi một câu cần trả lời ba câu đều có câu trả lời trong vòng 10 giây.

> [!IMPORTANT]
> Chat từ điện thoại được lưu trên máy chủ. Người vận hành máy chủ có thể đọc được về mặt kỹ thuật, và client nói rõ điều này với người dùng.

Model chạy bằng Ollama, hoặc bằng vLLM khi đông người hơn; phần vLLM mới đối chiếu với tài liệu và mã nguồn của vLLM, chưa chạy với vLLM thật. [Hướng dẫn máy chủ](docs/server.md) · [Client điện thoại](docs/mobile.md) · [Phát hành](docs/releasing.md)

## Kiến trúc

```mermaid
flowchart LR
  APP["App desktop<br/>Tauri, React"] --> SHARED["Crate Rust dùng chung<br/>model, bộ nhớ, plugin,<br/>lưu trữ mã hoá"]
  CLI["CLI"] --> SHARED
  SHARED --> LOCAL["Ollama<br/>trên máy"]
  SHARED --> PRIV["Bộ lọc riêng tư<br/>che, ghi nhật ký, chặn"]
  PRIV --> NET["Model online<br/>và dịch vụ ngoài"]
```

<details>
<summary><b>Cấu trúc repo</b></summary>

| Thư mục | Nội dung |
| --- | --- |
| `src/` | Giao diện React và bản dịch |
| `src-tauri/` | App desktop: hội thoại, agent, công cụ, trình duyệt, panel plugin |
| `crates/` | CLI và các crate dùng chung: `core` (model, Cookbook), `memory`, `plugins` (hộp cách ly QuickJS), `privacy`, `store` (SQLCipher), `server` |
| `mobile/`, `android/` | Client điện thoại và app Android bọc ngoài |
| `site/` | Trang tải về |
| `deploy/vllm/` | Cấu hình Docker cho vLLM |
| `plugins/` | Plugin đi kèm |
| `extension/` | Tiện ích cho Chrome và Edge |
| `sdk/plugin/` | Mẫu, kiểu và JSON Schema cho người viết plugin |
| `docs/` | Tài liệu |

</details>

<details>
<summary><b>Build và kiểm tra</b></summary>

```powershell
npm ci
npm run tauri dev                     # chạy khi phát triển
npm run build                         # kiểu dữ liệu và giao diện
npm run test:i18n                     # một trong các lệnh test:* trong package.json
cargo test --manifest-path crates/harness-plugins/Cargo.toml
npm run tauri build -- --no-bundle    # bản release
```

Mỗi crate có lockfile riêng và được test riêng. Test `src-tauri` cần chạy `npm run build` trước. CI chạy toàn bộ cho từng pull request.

</details>

## Giới hạn

- App desktop và CLI chỉ chạy trên Windows, bản build chưa ký số. Máy chủ dự kiến chạy được cả trên Linux nhưng chưa build thử ở đó.
- Model nhỏ có thể trả lời sai hoặc bỏ qua chỉ dẫn. App hiện từng bước công cụ và cảnh báo khi câu trả lời không có nguồn web.
- Ảnh không bao giờ được gửi tới model online. Model trên máy đọc ảnh, bạn xem lại phần chữ, rồi chỉ phần chữ đã che được gửi. Model gói ChatGPT chưa nhận ảnh.
- Mất khoá trong Windows Credential Manager là mất hội thoại đã lưu.

## Tài liệu

[Cài đặt](docs/getting-started.md) · [App desktop](docs/desktop.md) · [Agent và web](docs/agent-web.md) · [Tiện ích trình duyệt](docs/browser-extension.md) · [Cookbook](docs/cookbook.md) · [Bộ nhớ](docs/memory-v1.md) · [Tham số model](docs/inference-panel.md)

Mời bạn cùng đóng góp: làm trên nhánh riêng rồi mở pull request vào `main`. Quy tắc cho agent AI làm việc trong repo nằm ở [AGENTS.md](AGENTS.md).

## Giấy phép

[MIT](LICENSE) © 2026 Nguyễn Hồng Nguyên Hải và Châu Quang Huy.

Giấy phép áp dụng cho mã trong repo, không áp dụng cho model bạn tải về; model NER chỉ dùng cho mục đích phi thương mại. Bố cục giao diện lấy cảm hứng từ Odysseus. Plugin Sơ đồ đóng gói [Mermaid](https://github.com/mermaid-js/mermaid), Avatar 3D đóng gói three.js và three-vrm, đều theo MIT.
