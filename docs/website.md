# Website tải về

Mã ở `site/`: trang tải về và trang plugin, mỗi trang có bản tiếng Anh (`site/`, `site/plugins/`) và tiếng Việt (`site/vi/`, `site/vi/plugins/`). Đây là HTML tĩnh, link tương đối, không gọi gì ra ngoài, nên chạy được trên GitHub Pages dưới `/Lim-Harness/` hoặc mở thẳng từ thư mục.

```powershell
npm run build:site    # sinh lại HTML
npm run test:site     # kiểm tra
```

Hai lệnh chỉ cần Node, không cần `npm ci`.

| Muốn sửa | Ở đâu |
| --- | --- |
| Chữ và bố cục | `scripts/build-site.mjs`; mỗi câu viết hai ngôn ngữ cạnh nhau: `t("English", "Tiếng Việt")` |
| Giao diện | `site/assets/site.css` (màu theo `src/tokens.css`) |
| Bản phát hành | `site/releases.json` |
| Plugin | `plugins/<id>/plugin.json`, xem [plugins.md](plugins.md#trang-plugin-trên-website) |

Không sửa tay các tệp `.html`: `test:site` báo lỗi khi chúng khác với bản script sinh ra.

## Khi có bản phát hành

Ghi phiên bản và các tệp **đã có thật** trong bản phát hành vào `site/releases.json`, rồi chạy `build:site`:

```json
{
  "version": "0.1.0",
  "assets": [
    { "name": "OpenHarness-Setup-x64.exe", "sha256": "..." },
    "SHA256SUMS.txt"
  ]
}
```

- Mỗi mục là tên tệp, hoặc `{ "name", "sha256" }`. `sha256` không bắt buộc; hiện chỉ mã của bộ cài Windows được in trên trang.
- Tên hợp lệ: `OpenHarness-Setup-x64.exe`, `open-harness-cli-windows-x64.zip`, `OpenHarness-Android.apk`, `open-harness-server-windows-x64.zip`, `open-harness-server-linux-x64.tar.gz`, `SHA256SUMS.txt`. Tên khác làm script dừng.
- Tệp chưa có trong danh sách: nút ghi "Chưa phát hành" và dẫn tới cách build hoặc tài liệu, không có link tải hỏng.
- Trang đọc `releases.json` lúc **build**, không đọc trong trình duyệt. Workflow đưa trang lên GitHub Pages phải chạy `node scripts/build-site.mjs` sau khi sửa tệp này.
- Link tải trỏ tới `releases/latest/download/<tên>`, nên bản mới nhất trên GitHub không được là bản nháp hay pre-release.

## Ngôn ngữ, phông chữ, hình

- Trang gốc là tiếng Anh. Trình duyệt tiếng Việt được chuyển sang `vi/`; lựa chọn của người đọc được nhớ trong `localStorage`. Tắt JavaScript thì vẫn đọc, tải và đổi ngôn ngữ được, chỉ không tự chuyển và không có nút chép.
- Phông Geist và Geist Mono lấy từ `@fontsource-variable`, giấy phép SIL OFL 1.1 ở `site/assets/fonts/LICENSE-*.txt`.
- Hình app và thẻ Desktop cắt từ ảnh chụp thật trong `docs/images/`. Thẻ Terminal vẽ lại bằng HTML theo `crates/harness-cli/src/tui.rs`. Thẻ Mobile là **hình minh hoạ** theo [server.md](server.md); thay bằng ảnh chụp thật khi giao diện điện thoại xong.
- Vạch liền là nội dung ở trên máy, vạch đứt là nội dung gửi online, giống ký hiệu trong CLI.
