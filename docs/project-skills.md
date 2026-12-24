# Agent và skill của dự án

Một thư mục dự án có thể mang theo hai thứ, dùng được ở cả app và CLI:

- **Skill:** `.agents/skills/<tên>/SKILL.md`, theo định dạng mở Agent Skills. Model chỉ thấy tên và mô tả, và đọc toàn văn một skill bằng công cụ `skill` khi cần. Model chạy trên máy hay bỏ qua bước này, nên khi yêu cầu nêu tên skill hoặc trùng cụm từ với mô tả của đúng một skill, app và CLI tự đọc skill đó trước khi hỏi model.
- **Agent:** `.openharness/agents/*.json`, cùng định dạng với agent của app và của plugin ([plugins.md](plugins.md#agent-agents)). Chúng hiện trong ô chọn chế độ với nhãn **· dự án**, chỉ khi thư mục đó đang được chọn.

## Dùng thế nào

- **App:** chọn Agent hoặc Code và một thư mục. Dưới ô nhập có dòng "Dự án có 1 agent và 2 skill, chưa được dùng — xem và quyết định". Mở từng mục để đọc rồi chọn **Tin và dùng** hoặc **Không dùng**. Dòng này cũng hiện ở Chat nếu dự án có agent.
- **CLI:** `/project` in nội dung, `/project on` để dùng, `/project off` để bỏ. `/agent` liệt kê agent, `/agent ID` để chọn, `/agent off` để thôi. Ngoài TUI: `open-harness project [on|off]` và `open-harness run --agent ID "prompt"`.

App và CLI dùng chung lựa chọn, tách riêng với lựa chọn cho [AGENTS.md](project-rules.md).

## Viết skill

~~~markdown
---
name: release-notes
description: Dùng khi viết ghi chú phát hành cho một phiên bản.
---
Mở đầu bằng số phiên bản và ngày. Chia thành Mới, Sửa lỗi, Lưu ý.
~~~

- `name` phải trùng tên thư mục: chữ thường, số và dấu gạch nối. `description` tối đa 1.024 ký tự; viết rõ **khi nào** cần dùng, vì model chỉ dựa vào đó để chọn.
- Các khoá khác của định dạng (`license`, `metadata`…) được bỏ qua. `allowed-tools` cũng vậy: skill không được cấp quyền gì.
- Tệp kèm theo trong thư mục skill không tự nạp. Model đọc chúng bằng công cụ đọc tệp, chạy script thì hỏi như mọi lệnh khác.

## Viết agent

~~~json
{
  "id": "review",
  "name": "Review",
  "description": "Chỉ đọc mã và nhận xét.",
  "base": "code",
  "instructions": "Chỉ đọc mã và nhận xét.",
  "tools": ["list_dir", "read_file", "glob", "grep", "skill"],
  "permission": [{ "action": "edit", "effect": "deny" }]
}
~~~

- `id` gồm chữ thường, số và gạch dưới, tối đa 48 ký tự, khác `chat`, `agent`, `code`.
- Có `tools` thì phải ghi thêm `skill` nếu muốn agent đọc skill.
- Trong CLI, agent thu hẹp chế độ Plan hoặc Build đang chọn. Tên tool vẫn viết như trong app: `list_dir`/`glob` là xem danh sách tệp, `grep` là tìm, `edit`/`write_file` là đề xuất sửa, `run_command` là chạy tác vụ đã đăng ký. `turnMinutes`, `memory` và `guards` không có tác dụng trong CLI.

## An toàn

- Repo tải về có thể chứa chỉ dẫn xấu, nên chưa duyệt thì không agent hay skill nào có tác dụng. Lựa chọn đi kèm mã băm của toàn bộ nội dung dùng được: sửa, thêm hoặc bớt một tệp thì ngừng dùng và hỏi lại. Đã chọn "Không dùng" thì giữ nguyên.
- Agent chỉ thu hẹp base: luật `allow` không bỏ được bước hỏi duyệt, tool và số vòng không vượt base. Định dạng không có khoá nào cho bộ lọc riêng tư; tệp có khoá lạ bị từ chối. Id trong app có tiền tố riêng nên không thay được agent có sẵn hay của plugin.
- Nếu agent đang chọn không còn được dùng, app và CLI dừng lượt và báo lỗi, không chạy tiếp bằng chế độ gốc vốn ít hạn chế hơn.
- Chỉ đọc trong thư mục dự án, không đi qua liên kết. Ký tự ẩn bị bỏ trước khi hiện cho bạn và trước khi đưa cho model.
- Mã băm chỉ gồm `SKILL.md` và tệp agent, không gồm tệp kèm theo của skill.
- Với model online, mọi nội dung này đi qua bộ lọc riêng tư như phần còn lại.

Lựa chọn nằm trong `%LOCALAPPDATA%\OpenHarness\project-extras.json`.

## Giới hạn

- Tối đa 32 skill và 8 agent, mỗi tệp 64 KB; phần `instructions` của agent tối đa 4.000 byte. Tệp hỏng được nêu tên kèm lý do, các tệp khác vẫn dùng được.
- Danh sách skill chiếm tối đa một phần sáu chỗ trống của context và không quá 1.500 byte trong app; trong CLI là 1.500 byte với model trên máy, 6.000 byte với model online. Mỗi mô tả bị cắt ở 240 byte. Skill không đủ chỗ thì model không được giới thiệu, và cửa sổ xem cho biết điều đó.
- Một skill dài được đọc thành nhiều phần.
- Chat không có thư mục làm việc nên không đọc skill.
- Chưa đo model nhỏ gọi `skill` đúng lúc tới mức nào.
