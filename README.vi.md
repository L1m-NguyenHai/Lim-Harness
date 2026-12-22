# Open Harness

<p><a href="README.md"><kbd>&nbsp;English&nbsp;</kbd></a> <kbd>&nbsp;<b>Tiếng Việt</b>&nbsp;</kbd></p>

App AI chạy trên máy Windows của bạn, ưu tiên quyền riêng tư và mở rộng bằng plugin. Chat, đọc và sửa mã, tra web và ghi nhớ bằng model Ollama chạy tại chỗ. Khi bạn chọn một model online, thông tin nhạy cảm được che trước khi rời máy.

Có hai cách dùng, chung dữ liệu và plugin: **app desktop** và **CLI** cho Windows Terminal. Giao diện có tiếng Việt và tiếng Anh. Đây là đồ án tốt nghiệp đang phát triển, tên kho là Lim Harness.

![Chat với model chạy trên máy, sơ đồ hiện cạnh câu trả lời](docs/images/chat.png)

**Mục lục:** [Tính năng](#tính-năng) · [Cài và chạy](#cài-và-chạy) · [Dùng lần đầu](#dùng-lần-đầu) · [Quyền riêng tư](#quyền-riêng-tư) · [Plugin](#plugin) · [CLI](#cli) · [Kiến trúc](#kiến-trúc) · [Phát triển](#phát-triển) · [Giới hạn](#giới-hạn-hiện-tại) · [Tài liệu](#tài-liệu)

## Tính năng

| | Làm được gì |
| --- | --- |
| **Chat** | Trả lời theo dòng, dừng và tiếp tục được, đính kèm ảnh và tệp `.txt`, `.md`, `.pdf`, `.docx`. Hội thoại dài được tự tóm tắt để vừa context |
| **Agent** | Đọc tệp trong thư mục bạn chọn, mở và thao tác trang trong trình duyệt của app. Ghi tệp, bấm nút và nhập chữ đều hỏi bạn trước |
| **Code** | Đọc, sửa mã và chạy lệnh trong thư mục dự án; mỗi thay đổi cần bạn duyệt |
| **Đọc trang từ Chrome, Edge** | Tiện ích cho hỏi đáp về trang bạn đang mở. Chỉ đọc, và chỉ trang bạn bấm cho phép |
| **Tìm web** | Dùng SearXNG chạy trên máy, có DuckDuckGo và Bing dự phòng. Câu trả lời kèm nguồn |
| **Bộ nhớ** | Tự rút ghi nhớ từ hội thoại và gọi lại khi cần. Lưu trong database của app hoặc vault Obsidian |
| **Cookbook** | Gợi ý model vừa RAM/VRAM, chia nhóm Vision, Audio, Thinking, Tools, Embedding; tải, nạp và giải phóng model |
| **Model online** | ChatGPT, OpenAI API, OpenRouter, OpenCode Zen và Ollama cloud, luôn qua bộ lọc riêng tư |
| **Plugin** | Mười một plugin đi kèm, cài thêm từ tệp `.zip`, hoặc tự viết bằng JavaScript |

## Cài và chạy

Hiện chưa có bộ cài đặt; bạn chạy từ mã nguồn trên Windows 10 hoặc 11.

### 1. Chuẩn bị

| Cần | Để làm gì |
| --- | --- |
| [Node.js](https://nodejs.org/) 22.18 trở lên, [Git](https://git-scm.com/downloads/win) | Giao diện và script |
| [Rust](https://rustup.rs/) (MSVC) và Visual Studio Build Tools, workload **Desktop development with C++** | Build app |
| [Strawberry Perl](https://strawberryperl.com/) | Build SQLCipher, phần mã hoá database |
| WebView2 Runtime | Cửa sổ app; Windows 11 đã có sẵn |
| [Ollama](https://ollama.com/download/windows) | Chạy model trên máy |

### 2. Tải mã và mở app

```powershell
git clone https://github.com/L1m-NguyenHai/Lim-Harness.git
cd Lim-Harness
powershell -NoProfile -ExecutionPolicy Bypass -File .\start.ps1
```

Script kiểm tra máy còn thiếu gì, cài thư viện theo lockfile rồi mở app. Lần build đầu lâu hơn vì phải biên dịch SQLCipher (thêm khoảng 7 phút).

| Lệnh | Tác dụng |
| --- | --- |
| `.\check.ps1` | Chỉ kiểm tra môi trường |
| `.\start.ps1 -Mode Web` | Chỉ xem giao diện, không có model |
| `.\start.ps1 -Mode Setup` | Chỉ cài thư viện |
| `.\start.ps1 -Mode Build` | Build bản debug |
| `npm run tauri build -- --no-bundle` | Build bản release, ra `src-tauri/target/release/lim-harness.exe` |

Hướng dẫn đầy đủ và cách cùng làm: [docs/getting-started.md](docs/getting-started.md).

## Dùng lần đầu

1. Mở Ollama, rồi mở **Cookbook → Tải model** và tải một model vừa máy.
2. Chọn model ở thanh trên cùng và gửi tin nhắn đầu tiên.
3. Vào **Plugin → Cài bộ cơ bản** để có Vai trò, Sơ đồ, Tài liệu khoa học, GitHub, Avatar 3D và model quyết định Kev.
4. Chọn **Chat**, **Agent**, **Code** hoặc một vai trò ở ô cạnh khung soạn tin. Agent và Code cần bạn chọn thư mục làm việc.
5. Muốn tra web ổn định, cài SearXNG trong **Cài đặt → Thiết lập** (cần Git và Python 3.10 trở lên từ python.org).

Agent dùng thêm một model nhỏ để hiểu yêu cầu, mặc định là `granite4:3b` (khoảng 2 GB); cài ở cùng trang Thiết lập. **Cookbook → Phòng thử** đo model này với các model quyết định khác trên cùng một bộ câu, rồi đổi bằng một nút, và có trang thử JSON để tự đặt câu hỏi; xem [docs/agent-web.md](docs/agent-web.md#model-ra-quyết-định).

![Cookbook gợi ý model theo cấu hình máy](docs/images/cookbook.png)

## Quyền riêng tư

- **Model trên máy:** nội dung chat không rời máy.
- **Model online:** toàn bộ yêu cầu đi qua bộ lọc. Email, số điện thoại, CCCD, số thẻ, số tài khoản, địa chỉ, mật khẩu, khoá API… được thay bằng nhãn như `[EMAIL_1]`, rồi đổi lại thành giá trị thật ngay trên máy. Tin nhắn mới có mật khẩu hoặc khoá thì bị chặn.
- **Xem lại được:** mục **Xem bản đã gửi ra ngoài** dưới câu trả lời so sánh bản gốc với bản đã gửi.
- **Chỉ chạy trên máy:** một công tắc trong **Cài đặt → Kết nối ra ngoài** chặn mọi kết nối ra ngoài, cho cả app và CLI. Trang này cũng liệt kê các kết nối gần nhất.
- **Lưu trữ:** hội thoại được mã hoá bằng SQLCipher; khoá nằm trong Windows Credential Manager. Ghi nhớ trong vault Obsidian là Markdown thường để Obsidian đọc được.

> **Cần biết:** bộ lọc mặc định nhận ra dữ liệu có cấu trúc. **Tên người, tổ chức và tên đăng nhập chỉ được che khi bạn bật nhận diện NER** trong Cài đặt, và NER vẫn có thể bỏ sót.

Trong bài đo ngày 17/12/2026 với giá trị giả, 152 lượt gửi thuộc các loại bộ lọc mặc định hỗ trợ không lọt giá trị nào. Cách đo, bảng kết quả và các trường hợp lọt nằm ở [docs/leak-eval.md](docs/leak-eval.md). Chi tiết bộ lọc: [docs/privacy.md](docs/privacy.md).

## Plugin

![Trang Plugin với nhóm Cơ bản và Kết nối](docs/images/plugins.png)

| Nhóm | Plugin | Làm được gì | Cần chuẩn bị |
| --- | --- | --- | --- |
| Cơ bản | **Vai trò** | Thêm chế độ Review code (chỉ đọc), Dịch thuật, Gia sư, Biên tập | Không; nên dùng model từ 8B |
| Cơ bản | **Sơ đồ** | Vẽ sơ đồ Mermaid trong câu trả lời, sửa mã, lưu SVG/PNG, không cần mạng | Không |
| Cơ bản | **Tài liệu khoa học** | Tìm bài báo trên Crossref và arXiv, tra DOI, tạo trích dẫn IEEE/APA/BibTeX từ dữ liệu gốc | Không |
| Cơ bản | **GitHub** | Đọc repo, issue, pull request, kết quả CI; tạo issue và bình luận sau khi duyệt | Không với repo công khai; token cho repo riêng tư và khi ghi. Nên dùng model từ 8B |
| Cơ bản | **Model quyết định Kev** | Model nhỏ chạy trên máy đọc yêu cầu cho Agent, chính xác và nhanh hơn model mặc định | Tải model 2,7 GB |
| Cơ bản | **Avatar 3D** | Nhân vật đổi biểu cảm theo câu trả lời | Một tệp `.vrm` |
| Kết nối | **Jev (online)** | Model quyết định của TypeSafe AI; câu hỏi được che trước khi gửi | API key TypeSafe |
| Kết nối | **Discord** | Bot trả lời hai chiều, đọc và gửi tin | Bot token |
| Kết nối | **Slack** | Đọc và gửi tin trong kênh công khai | Slack app |
| Kết nối | **Google Drive** | Đọc tệp bạn chọn, tạo tệp Markdown | OAuth client |
| Kết nối | **Jira Cloud** | Đọc issue, thêm bình luận | Relay OAuth |

Vai trò, Sơ đồ, Avatar 3D và hai model quyết định chỉ hoạt động trong app desktop. Không plugin nào tự cài. Mã plugin chạy trong hộp cách ly: chỉ gọi được những địa chỉ đã khai báo và không đọc được tệp trên máy; tool ghi hoặc gửi ra ngoài phải được bạn duyệt.

Tự viết plugin:

```powershell
open-harness plugins new ghichu
open-harness plugins validate .\ghichu
open-harness plugins pack .\ghichu
```

Plugin API, panel, vai trò và tiêu chuẩn plugin đi kèm: [docs/plugins.md](docs/plugins.md). Cách kết nối từng dịch vụ: [docs/connections.md](docs/connections.md).

## CLI

CLI có hai chế độ: **Plan** (chỉ đọc) và **Build** (sửa tệp, chạy tác vụ sau khi bạn duyệt).

```powershell
open-harness                          # mở giao diện chat trong thư mục hiện tại
open-harness doctor                   # kiểm tra kết nối
open-harness cookbook                 # xem máy và gợi ý model
open-harness run --model granite4:3b "Tóm tắt kiến trúc của repo"
open-harness plugins base             # cài các plugin cơ bản còn thiếu
open-harness privacy local-only on    # chặn mọi kết nối ra ngoài
open-harness mcp                      # cho agent khác đọc bộ nhớ qua MCP
```

Build tệp ZIP của CLI:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-cli.ps1
```

Phím tắt, tác vụ và nhà cung cấp model: [docs/cli.md](docs/cli.md). Dùng bộ nhớ từ Claude Code hay OpenCode: [docs/mcp.md](docs/mcp.md).

## Kiến trúc

```mermaid
flowchart TD
  UI["Giao diện desktop<br/>React, TypeScript"] --> APP["App Tauri<br/>src-tauri"]
  CLI["CLI<br/>harness-cli"] --> CORE
  APP --> CORE["harness-core<br/>nhà cung cấp model, Cookbook"]
  APP --> MEM["harness-memory<br/>ghi nhớ"]
  CLI --> MEM
  APP --> PLUG["harness-plugins<br/>hộp cách ly QuickJS"]
  CLI --> PLUG
  APP --> STORE["harness-store<br/>database mã hoá"]
  CLI --> STORE
  CORE --> PRIV["harness-privacy<br/>che dữ liệu, kiểm soát kết nối"]
  PLUG --> PRIV
  CORE --> LOCAL["Ollama trên máy"]
  PRIV --> NET["Model online và dịch vụ ngoài"]
```

| Thư mục | Nội dung |
| --- | --- |
| `src/` | Giao diện React. Bản dịch ở `src/data/en.json` và `en-core.json` |
| `src-tauri/` | App desktop: hội thoại, agent và tool, trình duyệt, panel plugin |
| `crates/` | Phần Rust dùng chung và CLI |
| `plugins/` | Mười một plugin đi kèm |
| `extension/` | Tiện ích cho Chrome và Edge |
| `sdk/plugin/` | Mẫu, kiểu TypeScript và JSON Schema cho người viết plugin |
| `scripts/`, `tools/` | Script kiểm tra, build, cài SearXNG; relay OAuth của Jira |
| `docs/` | Tài liệu |

## Phát triển

```powershell
npm ci
npm run tauri dev
```

Mỗi crate Rust có lockfile riêng, nên test từng cái:

```powershell
cargo test --manifest-path crates/harness-plugins/Cargo.toml
```

| Kiểm tra | Lệnh |
| --- | --- |
| Kiểu dữ liệu và build giao diện | `npm run build` |
| Đủ bản dịch tiếng Anh | `npm run test:i18n` |
| Độ tương phản màu | `npm run test:colors` |
| Plugin Sơ đồ và cầu nối panel | `npm run test:diagram`, `npm run test:panel` |
| Phần còn lại | `test:state`, `test:context`, `test:attachment`, `test:thinking`, `test:model-fit`, `test:sent` |

Test `src-tauri` cần `dist/`, nên chạy `npm run build` trước. CI chạy các kiểm tra này và test của mọi crate cho từng pull request.

Sửa mã panel thì dựng lại tệp đi kèm: `npm run build:diagram` hoặc `npm run build:avatar`.

Làm trên nhánh riêng rồi mở pull request vào `main`. Quy tắc cho agent AI làm việc trong repo: [AGENTS.md](AGENTS.md).

## Giới hạn hiện tại

- Chỉ chạy trên Windows; chưa có bộ cài đặt và chưa ký số.
- Model nhỏ có thể trả lời sai hoặc bỏ qua chỉ dẫn. App hiện từng bước công cụ và cảnh báo khi câu trả lời chưa có nguồn web.
- Ảnh không gửi được tới model online, vì bộ lọc không đọc được ảnh.
- Một số trang chặn trình duyệt tự động hoặc yêu cầu captcha; bạn cần tự xác minh.
- Mất khoá trong Windows Credential Manager là mất hội thoại đã lưu.

## Tài liệu

| Chủ đề | Tệp |
| --- | --- |
| Cài đặt và cùng làm | [getting-started.md](docs/getting-started.md) |
| App desktop: dữ liệu, bộ nhớ, giao diện | [desktop.md](docs/desktop.md) |
| Agent, trình duyệt, SearXNG và xử lý sự cố | [agent-web.md](docs/agent-web.md) |
| Tiện ích đọc trang từ Chrome, Edge | [browser-extension.md](docs/browser-extension.md) |
| Bộ lọc và đánh giá rò rỉ | [privacy.md](docs/privacy.md), [leak-eval.md](docs/leak-eval.md) |
| Plugin và kết nối dịch vụ | [plugins.md](docs/plugins.md), [connections.md](docs/connections.md) |
| CLI và MCP | [cli.md](docs/cli.md), [mcp.md](docs/mcp.md) |
| Cookbook và danh mục model | [cookbook.md](docs/cookbook.md), [model-catalog.md](docs/model-catalog.md) |
| Bộ nhớ | [memory-v1.md](docs/memory-v1.md) |
| Tham số chạy model | [inference-panel.md](docs/inference-panel.md) |

## Nguồn và giấy phép

Bố cục giao diện lấy cảm hứng từ Odysseus; mã của Open Harness được viết riêng. Plugin Sơ đồ đóng gói [Mermaid](https://github.com/mermaid-js/mermaid), plugin Avatar 3D đóng gói three.js và three-vrm, đều theo giấy phép MIT (thông tin nằm trong từng gói).

Mã của Open Harness phát hành theo [giấy phép MIT](LICENSE). Giấy phép này không áp dụng cho các model tải về: mỗi model theo giấy phép riêng, trong đó model NER che thông tin chỉ dùng cho mục đích phi thương mại.
