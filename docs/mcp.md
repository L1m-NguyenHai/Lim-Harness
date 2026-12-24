# Lim Harness làm MCP server

`open-harness mcp` chạy một MCP server qua stdio (JSON-RPC 2.0, mỗi dòng một thông điệp). Nhờ đó các agent khác như Claude Code hay OpenCode dùng được bộ nhớ của Lim. Chiều ngược lại, để Lim dùng tool của MCP server khác: [mcp-client.md](mcp-client.md). Server đọc cùng kho memory với CLI: kho của app desktop, hoặc kho đã chọn bằng `open-harness memory use`.

```powershell
open-harness mcp
open-harness mcp --allow-write
open-harness mcp --no-private
```

## Tool

| Tool | Có khi | Việc làm |
| --- | --- | --- |
| `memory_search` | luôn có | Tìm ghi nhớ liên quan (theo từ khoá, mức dùng, và theo nghĩa khi có model embedding), trả tiêu đề, id và trích đoạn. |
| `memory_read` | luôn có | Đọc đầy đủ một ghi nhớ theo id (ít nhất 4 ký tự đầu). |
| `cookbook_status` | luôn có | Phiên bản Ollama, model đã cài và model đang nạp. |
| `memory_write` | `--allow-write` | Đề xuất một ghi nhớ mới (`title`, `category`: preference/personal/work, `content`). |

- **Chỉ đọc là mặc định.** Không có `--allow-write` thì `memory_write` không xuất hiện trong `tools/list`, và gọi thẳng sẽ bị từ chối.
- **`memory_write` không ghi vào kho.** Đề xuất nằm trong hàng chờ của DB CLI cho tới khi người dùng duyệt:

  ```powershell
  open-harness memory proposals
  open-harness memory accept ID
  open-harness memory reject ID
  ```

  Ghi nhớ đã có không bao giờ bị sửa. Đề xuất chứa khoá hoặc mật khẩu, hoặc trùng một ghi nhớ đã có, bị từ chối ngay.

## Riêng tư

Agent bên ngoài được coi như một model online. Mọi kết quả tool đi qua bộ lọc riêng tư ([privacy.md](privacy.md)): regex luôn chạy, NER chạy khi đã bật. Email, số điện thoại, tên (khi có NER)… được thay bằng nhãn như `[EMAIL_1]`. Trong cùng một lần chạy server, một giá trị luôn mang cùng một nhãn. `privacy log` ghi số lượng đã che theo loại với model `mcp`, không ghi giá trị. Nếu NER đang bật mà lỗi, tool trả lỗi thay vì gửi bản chưa che. `--no-private` tắt bộ lọc; chỉ dùng khi agent cũng chạy hoàn toàn trên máy.

## Cấu hình agent

Cần `open-harness` trong PATH, hoặc ghi đường dẫn đầy đủ tới `open-harness.exe`.

**Claude Code:**

```powershell
claude mcp add lim -- open-harness mcp
```

Hoặc thêm vào `.mcp.json` của dự án:

```json
{ "mcpServers": { "lim": { "command": "open-harness", "args": ["mcp"] } } }
```

**OpenCode**, trong `opencode.json`:

```json
{ "mcp": { "lim": { "type": "local", "command": ["open-harness", "mcp"], "enabled": true } } }
```

## Giới hạn

- Chỉ có transport stdio, chưa có HTTP.
- Chưa có resources hay prompts, chỉ có tools.
- Đã kiểm tra bằng test giao thức và bằng cách gửi JSON-RPC thật qua stdio. Chưa thử nối với Claude Code hay OpenCode thật.
