# App desktop: dữ liệu, bộ nhớ và giao diện

## Lõi Ollama và bộ nhớ

Mở Ollama tại `127.0.0.1:11434`, tải một model, rồi chạy `npm run tauri dev`. Trong Cài đặt, tải lại danh sách và chọn model đã cài. Browser tại localhost:1420 chỉ xem frontend, không có native IPC để chạy lõi.

- Hội thoại thật streaming qua Ollama; nút dừng hủy request, giữ phần đã nhận. Có timeout, giới hạn context và xử lý lỗi.
- SQLite `harness.sqlite3` trong thư mục app data `dev.lim.harness` lưu phiên, tin nhắn và trạng thái lượt. Lượt chưa kết thúc khi đóng app được khôi phục thành interrupted.
- Dữ liệu phiên cũ trong WebView được chuyển một lần khi kho native rỗng; assistant từ bản UI thử được gắn nguồn riêng và không gửi model. Browser preview và WebView có localStorage riêng.
- **Kho bộ nhớ** (Cài đặt → Kho bộ nhớ, chung cho cả app): **Tự động** (vault Obsidian nếu đã kết nối, nếu không thì DB của app), **DB của app** (bảng `memories` trong `harness.sqlite3`, bật sẵn gọi lại và tự nhớ từ phiên đầu, không cần cài gì) hoặc **Obsidian**. Hai kho độc lập; nút **Sao chép Obsidian → DB / DB → Obsidian** chép các ghi nhớ đang dùng sang kho kia (chạy lại không chép trùng). **Xem cấu trúc DB** hiện lược đồ (bảng, cột, khoá chính/ngoại, index, số dòng), sơ đồ quan hệ và dữ liệu bộ nhớ của kho đang dùng. **Reset dữ liệu DB** (xác nhận hai bước) xoá mọi phiên, tin nhắn, ghi nhớ trong DB và job đang chờ, giữ cài đặt, không đụng vault Obsidian; trước khi xoá app sao lưu cả file thành `harness-backup-<giờ UTC>.sqlite3` cạnh `harness.sqlite3`, rồi tải lại.
- Chọn vault trong Cài đặt. Bật **Bộ nhớ cho vault** để tự ghi memory vào `LimMemory/` sau hội thoại; có thêm/sửa/ghim/quên, nguồn/lịch sử và tùy chọn dùng/tự ghi nhớ độc lập. Ghi chú ngoài thư mục này vẫn chỉ đọc. Chi tiết: [Memory v1](memory-v1.md). Mục **Cài đặt → Bộ nhớ Obsidian** có hàng **Ứng dụng Obsidian**: **Kiểm tra** tìm Obsidian trên máy (thư mục cài mặc định hoặc chương trình đăng ký liên kết `obsidian://`), **Cài** cài Obsidian cho người dùng hiện tại qua WinGet (`Obsidian.Obsidian`), **Mở Obsidian** mở ứng dụng lần đầu để nó đăng ký vault.
- Context mặc định 4K, chọn được 4K–128K theo mức tối đa model hỗ trợ (đọc từ Ollama). Ngân sách tính theo token ước lượng (~3 byte/token). Khi hội thoại vượt 75% chỗ trống, model tự tóm tắt các lượt cũ (auto-compact); có nút "Thu gọn ngay". Transcript gốc vẫn được giữ.
- Một giới hạn output dùng chung cho suy nghĩ và trả lời; hết giới hạn thì tin dừng ở trạng thái "đã dừng" với nút **Tiếp tục** (model Qwen suy nghĩ tiếp đúng mạch cũ).
- Giao diện có tiếng Việt và tiếng Anh, đổi bằng nút ở cuối sidebar (chữ trong `src/data/en.json`, thông báo từ lõi và plugin trong `src/data/en-core.json`; thông báo chưa có bản dịch hiện tiếng Việt). Kiểm tra bằng `npm run test:i18n`.
- Cookbook chia model theo nhóm Vision, Audio, Thinking, Tools, Embedding và ghi tag khả năng dưới từng model.
- Cookbook có tab Active/Launch/Download/Dependencies/Settings và bảng model compact. Đọc cấu hình Windows, gợi ý theo RAM/VRAM, tìm/lọc/sắp xếp catalog và model đã cài. Download tải tag Ollama và báo tiến độ từng layer; Launch nạp/xác nhận trước khi chọn cho chat. Có ngắt yêu cầu và giải phóng model. [Hướng dẫn Cookbook](cookbook.md).
- Catalog kèm app có 67 tag từ 20 family, metadata registry đã xác minh và cache/cập nhật online. Bảng đánh giá Auto/RAM/GPU, FIT SCORE phù hợp bộ nhớ và SPEED quan sát từ lượt chat khi có dữ liệu. [Nguồn và công thức](model-catalog.md). `npm run catalog:refresh` thu thập snapshot metadata mới, không tải weights.

## Giao diện hiện tại

- Hội thoại, tạo/chuyển phiên, tìm phiên và ghi chú, đính kèm tệp .txt/.md, sao chép tin nhắn.
- Tạo/sửa ghi chú cục bộ, soạn báo cáo từ Obsidian và duyệt thay đổi Markdown, cấu hình Ollama/context/vault và sáng/tối.
- Bố cục lấy cảm hứng từ Odysseus: sidebar thu gọn, lịch sử phiên ngay bên trái, chat rộng và composer gọn. Điều hướng gồm Hội thoại, Bộ nhớ, Cookbook, Plugin và Cài đặt.
- Cookbook, Bộ nhớ, Plugin và Cài đặt mở thành trang lấp đầy vùng làm việc, mỗi lần một trang; chọn Hội thoại để về chat. Nút **Tách thành cửa sổ** biến trang thành cửa sổ nổi (kéo, đổi kích thước, thu gọn về dock, phóng to) và **Đưa về trang** làm ngược lại. Đóng trang hoặc cửa sổ không hủy công việc nền.
- Logo hình học riêng dùng trong UI, favicon và icon Tauri; vector gốc tại `public/logo.svg` và `public/app-icon.svg`.
- Ghi chú cục bộ và tùy chọn giao diện dùng localStorage; hội thoại native có SQLite làm nguồn chính.
- Chọn **Chat** hoặc **Agent** ở ô soạn tin. **Tìm web** là tuỳ chọn riêng của hội thoại và dùng được ở cả hai chế độ. **Agent → Nguồn của phiên** đọc nguồn từ dịch vụ đã kết nối và xin duyệt từng thao tác gửi.

Đã kiểm tra với `qwen3.5:2b` qua Ollama trên Windows. Model nhỏ có thể trả lời sai hoặc bỏ qua chỉ dẫn; app luôn hiện các bước công cụ và cảnh báo khi câu trả lời chưa có nguồn web.

Memory v1 đã có fixture native với Ollama thật và vault tổng hợp để kiểm tra hàng đợi, ghi Markdown, recall giữa hai phiên và nguồn được lưu. Chưa xác nhận vault cá nhân hoặc CRUD bằng chuột trên desktop; chất lượng extraction/citation phụ thuộc model. Xem giới hạn trong [Memory v1](memory-v1.md).

Thiết kế: `design-system/lim-harness/MASTER.md`. Quy tắc agent: `AGENTS.md`. Tiến độ: [Notion](https://app.notion.com/p/3f7cf6346c8581e0be15fda0adceca12).

## Tham số chạy model

Chat có panel inference + system prompt bên phải, ẩn/mở từ thanh tiêu đề. Mọi thông số (context, temperature, top P/K, repeat penalty, seed, system prompt, giới hạn output, tự thu gọn, Agent) lưu **riêng cho từng phiên** trong SQLite khi nhấn **Áp dụng**; phiên mới bắt đầu từ mặc định. Lượt đang chạy giữ cấu hình lúc gửi. Xem [inference-panel.md](inference-panel.md) cho phạm vi tham số và ngân sách context.
