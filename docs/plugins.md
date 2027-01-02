# Plugin API v1

Plugin đi kèm app chia hai nhóm:

| ID | Tên | Nhóm | Làm được gì | Cần chuẩn bị |
| --- | --- | --- | --- | --- |
| `roles` | Vai trò | Cơ bản | Bốn chế độ: Review code (chỉ đọc), Dịch thuật, Gia sư, Biên tập. Chỉ có trên desktop | Không |
| `diagram` | Sơ đồ | Cơ bản | Vẽ khối mã Mermaid trong câu trả lời, sửa mã, lưu SVG/PNG. Chỉ có trên desktop | Không |
| `papers` | Tài liệu khoa học | Cơ bản | Tìm bài báo trên Crossref và arXiv, tra DOI, tạo trích dẫn IEEE/APA/BibTeX | Không |
| `github` | GitHub | Cơ bản | Đọc repo, issue, pull request, CI; tạo issue và bình luận sau khi duyệt | Không với repo công khai; token cho repo riêng tư và khi ghi |
| `kev` | Model quyết định Kev | Cơ bản | Model nhỏ chạy trên máy, đọc yêu cầu để chọn việc cho Agent. Bật trong Cookbook → Phòng thử. Chỉ có trên desktop | Tải model 2,7 GB |
| `avatar` | Avatar 3D | Cơ bản | Nhân vật VRM diễn cảm xúc cạnh từng câu trả lời và trong cửa sổ riêng. Có sẵn nhân vật mẫu. Chỉ có trên desktop | Không; tệp `.vrm` là tuỳ chọn |
| `jev` | Jev (online) | Kết nối | Model quyết định của TypeSafe AI; câu hỏi được che trước khi gửi. Chỉ có trên desktop | API key TypeSafe |
| `discord` | Discord | Kết nối | Bot hai chiều, đọc và gửi tin | Bot token |
| `slack` | Slack | Kết nối | Đọc và gửi tin trong kênh công khai | Slack app |
| `gdrive` | Google Drive | Kết nối | Đọc tệp đã chọn, tạo tệp Markdown | OAuth client của Google |
| `jira` | Jira Cloud | Kết nối | Đọc issue, thêm bình luận | Relay OAuth |

Nút **Cài bộ cơ bản** trong cửa sổ Plugin (CLI: `open-harness plugins base`) cài các plugin nhóm Cơ bản còn thiếu. Plugin đã tắt vẫn để tắt.

Các plugin này đi kèm app nhưng **không tự cài**: chúng chỉ có khi người dùng thêm (cửa sổ Plugin → **Cài**; `/plugins` trong CLI; hoặc `open-harness plugins restore ID`), và gỡ, tắt được như plugin của bên thứ ba. Desktop và CLI dùng chung một lõi (`crates/harness-plugins`) và một thư mục plugin, nên giao diện không bắt buộc.

MCP server cũng được thêm và quản lý ở đây như plugin; xem [mcp-client.md](mcp-client.md).

## Dùng plugin

**Desktop:** mở cửa sổ **Plugin**. Danh sách có ô tìm kiếm, bộ lọc **Tất cả / Đang bật / Chưa cài** và nút **Thêm** (import tệp .zip hoặc thư mục). Bấm một plugin để mở trang của nó: công tắc bật/tắt, form cài đặt và nút hành động sinh từ manifest, danh sách tool cho Agent, lịch sử thao tác và nút **Gỡ plugin**. Plugin dựng sẵn đã gỡ vẫn nằm trong nhóm của nó và cài lại được. Báo cáo từ ghi chú vẫn là tính năng tích hợp sẵn, ở cuối cửa sổ.

**CLI:**

~~~powershell
open-harness plugins list
open-harness plugins install .\artifacts\plugins\slack.zip
open-harness plugins remove slack
open-harness plugins restore slack
open-harness plugins base
open-harness plugins disable discord
open-harness plugins config discord set token
open-harness plugins action discord connect
open-harness plugins call discord_read --args '{"channel":"123456789012345678"}'
open-harness plugins listen discord --model qwen3:8b
open-harness plugins audit discord
~~~

- Bỏ VALUE ở `config … set KEY` để nhập ẩn (dùng cho token và secret).
- `plugins call` hỏi **Y/N** trước tool cần duyệt và từ chối chạy khi không có người trả lời trong terminal. Không có tuỳ chọn tự duyệt.
- `plugins listen` chạy phần nền của plugin (bot Discord) ở foreground và in nhật ký từng sự kiện; **Ctrl+C** để dừng. Xem [Plugin chạy nền](#plugin-chạy-nền).
- Windows PowerShell 5.1 làm rơi dấu `"` khi truyền JSON cho exe; dùng PowerShell 7, hoặc escape thành `'{\"channel\":\"…\"}'`.

**Agent:** khi bật Agent (Desktop) hoặc Build (CLI), model thấy tool của các plugin đang bật. Tool có `"approval": true` luôn đi qua thẻ Cho phép/Từ chối của Desktop hoặc màn Y/N của CLI. Lệnh `open-harness run` và chế độ Plan chỉ nhận tool không cần duyệt.

**Lưu trữ:**

| Gì | Ở đâu |
| --- | --- |
| Mã plugin | `%APPDATA%\OpenHarness\plugins\<id>\` |
| Cài đặt thường, trạng thái | `%APPDATA%\OpenHarness\plugin-data\<id>\config.json` |
| Lịch sử thao tác cần duyệt | `%APPDATA%\OpenHarness\plugin-data\<id>\audit.jsonl` (200 mục gần nhất) |
| Bật/tắt, đã gỡ | `%APPDATA%\OpenHarness\plugins\state.json` |
| Token, secret | Windows Credential Manager, `OpenHarness/Plugins/<id>/<key>` |

Biến `OPEN_HARNESS_HOME` đổi thư mục gốc (dùng cho thử nghiệm). Secret vẫn nằm trong Credential Manager. Gỡ plugin xoá mã, cài đặt, lịch sử và mọi secret của plugin đó.

### Tài liệu khoa học

Bật **Agent** rồi hỏi, ví dụ:

- "Tìm 5 bài về speculative decoding từ năm 2024."
- "Tóm tắt bài 10.1038/nature14539."
- "Tạo danh mục IEEE cho 10.1038/nature14539 và arXiv:1706.03762."

| Tool | Làm gì |
| --- | --- |
| `papers_search` | Tìm theo chủ đề, tên bài hoặc tác giả, lọc theo năm. Kết quả lấy xen kẽ từ arXiv (bản thảo) và Crossref (bài đã xuất bản) |
| `papers_get` | Thông tin và tóm tắt của một DOI hoặc mã arXiv. DOI không có ở Crossref (Zenodo, Figshare…) được tra ở DataCite |
| `papers_cite` | Tối đa 10 trích dẫn mỗi lần, kiểu `ieee`, `apa` hoặc `bibtex` |

- Trích dẫn do plugin dựng từ dữ liệu gốc, không do model viết. Bài đã bị rút (retracted) có cảnh báo.
- Dữ liệu do nhà xuất bản khai nên có thể thiếu trường, thiếu tóm tắt hoặc viết hoa khác chuẩn. Nên xem lại trước khi nộp bài.
- Từ khoá tìm được gửi tới Crossref và arXiv. Plugin không gửi tên hay email.

### GitHub

Repo công khai đọc được ngay: "Repo tauri-apps/tauri có issue nào về WebView2?", "PR 26 của owner/repo sửa gì, CI có đạt không?". GitHub cho 60 lượt gọi mỗi giờ khi không có token.

Token cần cho repo riêng tư, tạo issue, bình luận, hoặc khi hết lượt:

1. Mở [github.com/settings/personal-access-tokens](https://github.com/settings/personal-access-tokens), tạo **fine-grained token**, chọn đúng repo cần dùng.
2. Cấp quyền **Contents**, **Pull requests**, **Actions**: Read; **Issues**: Read and write (chỉ cần khi ghi). Bình luận vào pull request cần **Pull requests**: Read and write.
3. Dán vào **Token GitHub** ở trang plugin, bấm **Kiểm tra token**. CLI: `open-harness plugins config github set token`, rồi `open-harness plugins action github check`.

| Tool | Cần duyệt | Làm gì |
| --- | --- | --- |
| `github_repo` | Không | Mô tả, README, danh sách tệp; hoặc nội dung một tệp, thư mục |
| `github_issues` | Không | Tìm hoặc liệt kê issue và pull request |
| `github_read` | Không | Nội dung, bình luận; pull request có thêm tệp đã sửa và kết quả CI |
| `github_ci` | Không | Các lượt GitHub Actions gần nhất, job và bước bị lỗi |
| `github_create_issue`, `github_comment` | Có | Ghi vào repo nêu tên trong thẻ duyệt |

**Chọn model:** trên bộ câu hỏi thử, Qwen3-VL 8B chọn đúng tool 20/20 câu; `granite4:3b` chỉ đúng 12–13/20 và viết sai dấu tiếng Việt khi soạn issue, nên với GitHub hãy dùng model từ 8B. Tài liệu khoa học chạy tốt với cả hai (10/10 và 9–10/10).

**Repo mặc định** chỉ dùng khi đọc. Thao tác ghi luôn phải nêu rõ repo để thẻ duyệt hiện đúng nơi sẽ ghi.

### Bot Discord

Plugin Discord (2.0) có bot hai chiều: người trong Discord hỏi, Open Harness trả lời ngay trong Discord.

- **Mention** bot trong một kênh: bot mở thread từ tin đó và trả lời trong thread. Hỏi tiếp trong thread không cần mention.
- **Nhắn riêng** (DM) cho bot.
- **Slash command:** `/ask`, `/reset` (xoá ngữ cảnh), `/model` (xem hoặc đổi model), `/status`.
- **Nút dưới câu trả lời:** **Trả lời lại**, **Tiếp tục**, **Xoá ngữ cảnh**.

Bot chỉ trò chuyện: không đọc tệp, không chạy tool trên máy. Mặc định chỉ chủ ứng dụng bot được dùng; thêm người qua cài đặt **Người được dùng bot** (ID, cách nhau bằng dấu phẩy) và giới hạn kênh bằng **Kênh được trả lời**. Model online (Ollama `-cloud`, hoặc nhà cung cấp `/connect` khi chạy bằng CLI) nhận câu hỏi đã che dữ liệu nhạy cảm như một lượt chat thường. Mỗi kênh, thread hoặc DM có ngữ cảnh riêng (20 tin gần nhất, trong bộ nhớ, mất khi dừng bot).

Chạy bot: trang plugin Discord trong cửa sổ **Plugin**, mục **Chạy nền** → **Chạy bot**, hoặc `open-harness plugins listen discord`. Bot chỉ trả lời khi app hoặc lệnh đang chạy. Cấu hình bot trong Discord: xem [connections.md](connections.md).

**Nâng cấp từ bản có "Kết nối":** token cũ lưu theo khoá khác, nên cần kết nối lại Discord, Slack, Google Drive và Jira một lần trong cửa sổ Plugin. Hệ bản nháp/duyệt riêng của kết nối được thay bằng thẻ duyệt chung của Agent.

## Viết plugin

### Bắt đầu nhanh

```powershell
open-harness plugins new weather
open-harness plugins validate weather
open-harness plugins pack weather -o weather.zip
open-harness plugins install weather.zip
```

- `new` chép mẫu ở `sdk/plugin/template`, thay id và tiền tố tên tool. Mẫu có một tool đọc (gọi API GitHub công khai) và một tool ghi cần người dùng duyệt.
- Thư mục mới có sẵn `harness-plugin.d.ts` (kiểu của `host` và các hàm export) và `plugin.schema.json`. VS Code dùng hai tệp này để gợi ý và báo lỗi trong `main.js` (`// @ts-check`) và `plugin.json` (`"$schema"`). Kiểm tra kiểu bằng dòng lệnh:
  `npx tsc --noEmit --checkJs --allowJs --target es2022 --module es2022 --lib es2022 main.js`.
- `validate` kiểm tra giống lúc cài: manifest, giới hạn 200 tệp / 5 MB, tệp entry và icon. Ngoài ra nó nạp module trong sandbox, nhưng không chạy hàm nào, để bắt lỗi cú pháp, lời gọi `host` ở cấp module, và hàm `tool`/`action` chưa export dù manifest có khai báo.
- `pack` chạy `validate` rồi nén. Các tệp chỉ dành cho trình soạn thảo (`.d.ts`, `tsconfig.json`, tệp ẩn) và khoá `$schema` không được đưa vào gói.
- `scripts/pack-plugins.ps1` đóng gói các plugin trong `plugins/` bằng chính lệnh `pack`.

Một plugin là một thư mục (hoặc `.zip` chứa thư mục đó) có `plugin.json` và tệp JS ES module. Mã chạy trong sandbox QuickJS nhúng trong app: không có Node, không có hệ thống tệp hay tiến trình, chỉ có `host` bên dưới.

### `plugin.json`

~~~json
{
  "id": "echo",
  "name": "Echo",
  "version": "1.0.0",
  "api": 1,
  "entry": "main.js",
  "description": "Ví dụ tối thiểu.",
  "author": "Tên của cậu",
  "icon": "icon.svg",
  "permissions": { "http": ["https://api.example.com"], "secrets": true, "oauth": false, "llm": false },
  "settings": [
    { "key": "apiKey", "label": "API key", "type": "secret", "required": true, "help": "Lấy trong trang tài khoản." }
  ],
  "actions": [ { "id": "connect", "label": "Kiểm tra kết nối" } ],
  "tools": [
    {
      "name": "echo_say",
      "description": "Gửi một câu tới Example.",
      "parameters": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] },
      "approval": true,
      "title": "Gửi \"{text}\" tới Example"
    }
  ]
}
~~~

- `id`: bắt đầu bằng chữ thường, chỉ gồm chữ thường và số, tối đa 32 ký tự. Tên tool phải bắt đầu bằng `<id>_`.
- `author` và `icon` (tuỳ chọn) hiện trong danh sách plugin. `icon` là đường dẫn tương đối tới tệp `.svg`, `.png`, `.jpg` hoặc `.webp` trong gói, tối đa 256 KB; thiếu hoặc lỗi thì app dùng icon mặc định.
- `category` (tuỳ chọn): `base` hoặc `connect`, nhóm của plugin **đi kèm app**. Plugin tự thêm luôn nằm ở nhóm **Tự thêm**.
- `api`: host hiện hỗ trợ `1`. Trường lạ trong manifest bị từ chối.
- `permissions.http`: danh sách origin **https** được gọi. Mọi URL khác bị chặn; host không tự theo chuyển hướng. Request từ tool không cần duyệt mà mang email, số điện thoại, CCCD, khoá… bị chặn; mọi request được ghi nhật ký (xem [docs/privacy.md](privacy.md#tìm-web-mở-trang-và-plugin)).
- `settings[].type`: `text`, `secret` (cần quyền `secrets`, lưu vào Credential Manager), `url` (chỉ nhận https), `select` (kèm `options`).
- `tools[].approval`: `true` cho mọi thao tác ghi hoặc gửi ra ngoài. `title` là tiêu đề thẻ duyệt; `{tên_tham_số}` được thay bằng giá trị.

### Agent (`agents`)

Plugin có thể thêm **agent**, tức các chế độ trong ô chọn cạnh khung chat, mà không cần viết mã. Mỗi agent dựa trên một **base** của app:

| base | Làm được tối đa |
|---|---|
| `chat` | Trò chuyện; xem giờ; tìm web khi bật Tìm web |
| `agent` | Tìm web, trình duyệt trong app, tệp trong thư mục đã chọn, tool của plugin |
| `code` | Đọc, sửa tệp và chạy lệnh trong thư mục dự án |

Agent chỉ được **thu hẹp** base, không được nới rộng:
- `tools`: chọn một phần các tool mà base có.
- `permission`: thêm luật chặt hơn. Luật `allow` không bỏ được bước hỏi duyệt của base. Tool của plugin dùng action `plugin`, resource là tên tool.
- `maxRounds` và `turnMinutes`: không vượt giới hạn của base.
- `pluginTools: false`: bỏ tool của các plugin đang bật. Chỉ base `agent` có tool plugin; `true` không thêm chúng vào base khác.
- `memory: false`: không ghi memory từ lượt đó.
- `instructions`: lời dặn riêng, được thêm vào sau lời dặn của base. Đây chỉ là lời dặn cho model, không phải ranh giới an toàn: những gì agent được làm do `tools` và `permission` quyết định.

~~~json
"agents": [
  {
    "id": "echo_review",
    "name": "Review",
    "description": "Chỉ đọc mã và nhận xét.",
    "base": "code",
    "instructions": "Chỉ đọc mã và nhận xét; không sửa tệp, không chạy lệnh.",
    "tools": ["list_dir", "read_file", "glob", "grep"],
    "permission": [{ "action": "edit", "effect": "deny" }, { "action": "shell", "effect": "deny" }],
    "maxRounds": 6
  }
]
~~~

- `id` phải bắt đầu bằng `<id>_`, giống tên tool. Mỗi plugin có tối đa 8 agent.
- Plugin chỉ có agent vẫn cần `entry`. Một `main.js` rỗng là đủ.
- Agent của plugin hiện trong ô chọn khi plugin đang bật. Tắt hoặc gỡ plugin thì phiên đang dùng agent đó quay về Chat, Agent hoặc Code theo base.
- Ba agent của app (`chat`, `agent`, `code`) cũng là tệp cùng định dạng, nằm trong `src-tauri/agents/`. Một dự án cũng có thể mang theo agent: [project-skills.md](project-skills.md).

### Model quyết định (`decision`)

Khai một model quyết định để người dùng đặt vào ổ cắm ở **Cookbook → Phòng thử**. Loại model này không viết chữ, chỉ chọn trong các đáp án cho sẵn kèm xác suất.

~~~json
"decision": { "url": "http://127.0.0.1:11434/v1/systemone", "model": "kev:4b-q4_K_M", "key": "api_key" }
~~~

- `url`: địa chỉ nhận định dạng System One, dùng chung cho Ollama (từ 0.35), Ollaya và TypeSafe. Phải là HTTPS, hoặc HTTP trên chính máy này.
- `model`: tên model. Cài đặt có khoá `model` sẽ thay tên này. Cài đặt `device` bằng `GPU` cho model Ollama chạy trên GPU; mặc định chạy CPU.
- `key` (tuỳ chọn): khoá của một cài đặt kiểu `secret`, app gửi dưới dạng Bearer.

App tự gọi model, mã của plugin không thấy câu hỏi. App xem model chạy ở đâu theo địa chỉ và tên model, không theo lời khai của plugin: model online nhận câu đã che, bị chặn khi bật "chỉ chạy trên máy", và mọi lần gọi có trong nhật ký mạng. Tắt, gỡ plugin, hoặc model lỗi thì app dùng lại model mặc định. Chi tiết và số đo: [docs/agent-web.md](agent-web.md#model-ra-quyết-định).

### Các hàm export

~~~js
export function status() { return { connected: true, account: "bot#1234" }; } // tuỳ chọn
export function action(id, ctx) { return "Đã kết nối."; }                    // nút trong UI, `plugins action`
export function validate(name, args, ctx) { /* throw new Error("...") */ }   // tuỳ chọn, chạy trước khi xin duyệt
export function tool(name, args, ctx) { return { text: "Đã gửi.", url: "https://..." }; }
~~~

- `ctx` có `session`, `workspace` và `surface` (`"desktop"` hoặc `"cli"`).
- `tool` trả chuỗi, hoặc `{ text, url }`. Lỗi ném ra (`throw new Error(...)`) được báo nguyên văn cho người dùng và model, nên viết lỗi dễ hiểu.
- Hàm có thể là `async`.

### `host`

| Hàm | Quyền | Ghi chú |
| --- | --- | --- |
| `host.http.fetch(url, {method, headers, body})` | `http` | Trả `{status, ok, headers, body}`. Phản hồi tối đa 512 KB, request 256 KB. |
| `host.http.json(url, options)` | `http` | Như trên nhưng báo lỗi khi status không 2xx và trả JSON đã parse. |
| `host.secrets.get/set/delete(key)` | `secrets` | Chỉ trong phạm vi plugin. |
| `host.config.get/set/all()` | luôn có | Giá trị JSON, lưu trong `config.json`. |
| `host.oauth.pkce({authorizeUrl, tokenUrl, clientId, clientSecret, params, redirectHost, port, path})` | `oauth` | Mở trình duyệt, chờ callback loopback tối đa 180 giây, trả `{status, tokens, extras}`. |
| `host.oauth.relayLogin({setting, callbackPath})` / `relayPost({setting, path, body})` | `oauth` | Đăng nhập qua relay OAuth mà người dùng đã nhập ở setting kiểu `url`. |
| `host.llm.draft({system, prompt})` | `llm` | Soạn bằng model Ollama cục bộ đang chọn. |
| `host.ws.connect(url)` / `send(h, text)` / `recv(h, ms)` / `close(h, code)` | `ws` | WebSocket chỉ văn bản tới origin `wss://` đã khai (`wss://*.example.com` cho mọi subdomain). Tin tối đa 4 MB, gửi tối đa 1 MB. `recv` chờ tối đa 10 giây, trả `{text}`, `{timeout}`, `{closed, code}` hoặc `{stop}`. |
| `host.chat.ask(opts)` / `start(opts)` / `result(id)` | `chat` | Trả lời bằng model của người dùng, chỉ trò chuyện. `opts`: `conversation`, `text`, `regenerate`, `reset`, `model`, `system`. Host giữ 20 tin gần nhất mỗi hội thoại. `start` chạy nền (tối đa 3), `result` trả `{pending}` cho tới khi xong. |
| `host.sleep(ms)`, `host.stopping()` | luôn có | Chờ tối đa 10 giây; trả `true` khi người dùng bấm dừng. |
| `host.openUrl(url)` | luôn có | Desktop mở trình duyệt hệ thống; CLI in URL và thử mở. |
| `host.log(msg)`, `host.uuid()`, `host.form(obj)` | luôn có | `form` mã hoá `application/x-www-form-urlencoded`. |

### Plugin chạy nền

Khai `"listener": {"label": "Chạy bot", "help": "…"}` trong `plugin.json` và export `listen(ctx)`. Người dùng bật/tắt phần này trong cửa sổ Plugin hoặc bằng `open-harness plugins listen ID`. Hàm `listen` chạy trên một luồng riêng tới khi nó trả về, ném lỗi, hoặc thấy yêu cầu dừng (`{stop: true}` từ `host.ws.recv`, `true` từ `host.sleep`/`host.stopping`). Không có giới hạn tổng thời gian, nhưng vòng lặp phải gọi host ít nhất 15 giây một lần; vòng lặp không gọi host bị ngắt. Mỗi lần chạy và dừng được ghi vào lịch sử thao tác.

~~~js
export function listen(ctx) {
  const socket = host.ws.connect("wss://gateway.example.com/");
  for (;;) {
    const event = host.ws.recv(socket, 5000);
    if (event.stop) { host.ws.close(socket, 1000); return "Đã dừng."; }
    if (event.closed) throw new Error(`Mất kết nối (${event.code}).`);
    if (event.text) {
      const answer = host.chat.ask({ conversation: "room-1", text: event.text });
      host.ws.send(socket, answer.text);
    }
  }
}
~~~

Model có thể trả lời chậm; dùng `host.chat.start` rồi hỏi `host.chat.result` trong vòng lặp để vẫn giữ heartbeat của dịch vụ, như plugin Discord.

Giới hạn: mỗi lần gọi chạy tối đa 60 giây (mỗi lần gọi host gia hạn 15 giây; bước OAuth không tính), bộ nhớ 64 MB, gói cài tối đa 200 tệp và 5 MB, không nhận symlink hay đường dẫn `..`.

### Panel

Plugin có thể kèm một trang HTML mà app mở trong cửa sổ nổi, ví dụ plugin `avatar` (nhân vật VRM). Khai báo trong `plugin.json`:

~~~json
"panel": {
  "entry": "panel.html",
  "title": "Avatar",
  "cues": ["happy", "wave"],
  "cueHint": "Dùng [happy] khi vui, [wave] khi chào."
}
~~~

- Trang chạy trong iframe `sandbox="allow-scripts"`, nạp từ `plugin://<id>/` (Windows: `http://plugin.localhost/<id>/`). CSP chỉ cho nạp tệp trong gói của chính plugin: không gọi mạng, không gọi Tauri, không script inline. Đặt mã vào tệp `.js` riêng.
- Tệp phục vụ được: `.html`, `.js`, `.css`, `.json`, ảnh và mô hình 3D (`.vrm`, `.glb`), tối đa 5 MB mỗi tệp. Plugin phải đang bật.
- `languages`: ngôn ngữ của khối mã mà panel hiển thị được, ví dụ `["mermaid"]`. Khối mã đó trong câu trả lời có nút **Mở trong …**; bấm vào thì app mở panel và gửi `harness:code`.
- `cueHint` không kèm `cues`: khi panel đang mở, app thêm nguyên câu này vào hướng dẫn của model, để nói panel đang hiện gì và cần viết thế nào.
- `cues`: chỉ khi panel đang mở, app thêm vào hướng dẫn của model kết thúc câu trả lời bằng một thẻ `[cue]` (kèm `cueHint`, nên nói lúc nào chọn thẻ nào). App ẩn các thẻ này khỏi câu trả lời hiển thị và gửi chúng tới panel. Không áp dụng ở chế độ code.

Panel nói chuyện với app bằng `postMessage` tới `window.parent`; app chỉ nhận tin từ đúng iframe của panel.

| Hướng | Tin | Ý nghĩa |
| --- | --- | --- |
| panel → app | `{type: "harness:ready"}` | Panel sẵn sàng. App trả `harness:hello`. |
| app → panel | `{type: "harness:hello", id, theme, language, file?, clips?}` | `theme`: `light` hoặc `dark`; `language`: `vi` hoặc `en`. `file`, `clips`: xem [Panel nhân vật](#panel-nhân-vật). Đổi giao diện thì có `harness:theme`. |
| app → panel | `{type: "harness:turn", phase, text?}` | `phase`: `start`, `delta` (đoạn chữ mới, đã bỏ thẻ cue), `end`. |
| app → panel | `{type: "harness:cue", cue}` | Model vừa viết `[cue]`. Mỗi thẻ gửi một lần. |
| app → panel | `{type: "harness:code", language, code}` | Người dùng mở một khối mã trong câu trả lời. |
| panel → app | `{type: "harness:saveFile", name, data}` | Mở hộp lưu tệp; `data` là base64, tối đa 20 MB, đuôi `svg`, `png`, `txt`, `md`, `json` hoặc `csv`. Mỗi lúc một hộp. |
| app → panel | `{type: "harness:saved", name, saved, error?}` | `saved: false` khi người dùng huỷ. Panel không biết tệp nằm ở đâu. |
| panel → app | `{type: "harness:pickFile", key, extensions}` | Mở hộp chọn tệp của hệ điều hành (tối đa 8 đuôi, không dấu chấm). App nhớ tệp đã chọn theo `key` và trả `harness:file`. |
| panel → app | `{type: "harness:loadFile", key}` | Đọc lại tệp đã chọn cho `key`. |
| app → panel | `{type: "harness:file", key, data, error?}` | `data` là `ArrayBuffer`, hoặc `null` khi chưa chọn hay đã huỷ. Tối đa 256 MB. |

`key` gồm chữ, số, `-`, `_`, tối đa 32 ký tự. Panel không đọc được tệp nào khác trên máy.

### Panel nhân vật

Người dùng tạo nhân vật (tên, tính cách, lời chào) ở trang **Nhân vật** rồi chọn plugin diễn nhân vật đó. Plugin nào khai báo `panel.character` thì có trong danh sách; phần lõi không biết gì về loại mô hình, nên thêm một loại mới chỉ cần thêm plugin.

~~~json
"panel": {
  "entry": "panel.html",
  "title": "Avatar",
  "cues": ["happy", "sad", "wave"],
  "character": { "extensions": ["vrm"], "sample": true }
}
~~~

- `extensions`: đuôi tệp mô hình panel đọc được. `sample`: gói có sẵn nhân vật mẫu, dùng khi người dùng chưa chọn tệp.
- App nạp panel trong một iframe ẩn (cùng luật sandbox và CSP) và xin mỗi cue một lần. Panel trả một ảnh chứa mọi khung hình của vòng lặp 2 giây; app lưu ảnh và phát cạnh câu trả lời. Vì thế khung chat không phải chạy 3D.
- Khi có nhân vật được chọn, model được biết các cue dù cửa sổ của panel đang đóng.

| Hướng | Tin | Ý nghĩa |
| --- | --- | --- |
| app → panel | `harness:hello` có `file`, `clips: true` | Chế độ dựng hình. Panel xin tệp `file` bằng `harness:loadFile`; `data: null` nghĩa là dùng nhân vật mẫu. Trong cửa sổ thường, `file` cũng là `key` của mô hình cần diễn. |
| panel → app | `{type: "harness:loaded", ok, error?}` | Đã nạp mô hình, hoặc lý do không nạp được. |
| app → panel | `{type: "harness:clip", cue, size, columns, rows}` | Dựng một cue: `columns × rows` khung hình vuông cạnh `size`, xếp từ trái sang phải, trên xuống dưới, nền trong suốt, khung cuối nối liền khung đầu. |
| panel → app | `{type: "harness:clip", cue, data, error?}` | `data` là `ArrayBuffer` WebP hoặc PNG, tối đa 3 MB. App kiểm tra định dạng trước khi dùng. |

`sdk/character/clip.ts` lo phần gửi nhận, `sdk/character/effects.ts` vẽ các dấu kiểu manga (má hồng, trái tim, giọt nước…). Cue `neutral` luôn được xin dù không khai báo.

Plugin `avatar` dựng `panel.js` từ `plugins/avatar/src/panel.ts` (three.js và @pixiv/three-vrm, giấy phép MIT, ghi ở đầu tệp): `npm run build:avatar`.

Plugin `diagram` dựng `panel.js` và `NOTICES.txt` từ `plugins/diagram/src/` (mermaid, MIT): `npm run build:diagram`. Dựng lại sau khi sửa `src/` hoặc đổi phiên bản mermaid.

### Tiêu chuẩn plugin đi kèm

Một plugin chỉ được đưa vào app khi đạt đủ các mục sau. Phần tự kiểm tra được nằm trong test `bundled_plugins_meet_the_shipping_rules` và `npm run test:i18n`.

1. Nhóm Cơ bản dùng được ngay sau khi cài: không có cài đặt bắt buộc, không đăng nhập. Nhóm Kết nối có hành động `connect` để thử kết nối.
2. Quyền khai báo khớp với quyền mã thật sự dùng.
3. Có icon, tác giả, mô tả, bản tiếng Anh cho mọi chữ hiển thị và một dòng trong bảng ở đầu trang này.
4. Mọi tool ghi hoặc gửi ra ngoài có `"approval": true` và tiêu đề nói rõ sắp làm gì.
5. Lỗi nói được cách xử lý: thiếu mạng, sai token, hết lượt gọi, đang bật "chỉ chạy trên máy".
6. Có test với dịch vụ giả, gồm trường hợp lỗi.
7. Tool hoặc hướng dẫn cho model đã thử với một model chạy trên máy.

### Đóng gói và cài thử

~~~powershell
powershell -NoProfile -File .\scripts\pack-plugins.ps1   # plugins\* -> artifacts\plugins\*.zip
open-harness plugins install .\artifacts\plugins\echo.zip
~~~

Plugin dựng sẵn nằm trong `plugins/` của repo và được nhúng vào app. App không tự cài chúng; khi người dùng đã cài, app cập nhật chúng khi phiên bản trong app đổi. Plugin đã gỡ không tự cài lại.

### Trang plugin trên website

Mục Plugin trên [trang web](../site/index.html) (bản tiếng Việt ở `site/vi/`) liệt kê các plugin đi kèm: làm gì, cần gì, kết nối tới đâu, có hỏi duyệt không. Tên, mô tả, phiên bản và địa chỉ lấy từ `plugins/<id>/plugin.json`; bản tiếng Anh lấy từ `src/data/en-core.json`. Khi thêm, bớt hoặc đổi phiên bản plugin: sửa `PLUGIN_NOTES` trong `scripts/build-site.mjs` nếu cần, chép icon vào `site/assets/icons/<id>.svg`, rồi chạy `npm run build:site` và `npm run test:site`. Plugin nằm sẵn trong app nên trang không có tệp .zip để tải riêng. Xem [website.md](website.md).
