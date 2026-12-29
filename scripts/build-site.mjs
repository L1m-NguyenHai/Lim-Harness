// Builds the public website in site/: one page with the downloads and the plugins, in English and Vietnamese.
// Plain static HTML with relative links, so it works on GitHub Pages under a sub-path or from a folder.
//
//   node scripts/build-site.mjs      (needs no npm packages)
//
// Sources: this file (text and markup), site/releases.json (what is published), plugins/*/plugin.json
// and src/data/en-core.json (plugin names and descriptions). Styles are in site/assets/site.css.
// Run it again after changing any of them; scripts/check-site.mjs fails when the pages are stale.
// See docs/website.md.
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const site = join(root, "site");
export const REPO = "https://github.com/L1m-NguyenHai/Open-Harness";
export const PAGES = "https://l1m-nguyenhai.github.io/Open-Harness/";
/** The names the release workflow gives its files. */
export const ASSETS = [
  "OpenHarness-Setup-x64.exe",
  "open-harness-cli-windows-x64.zip",
  "OpenHarness-Android.apk",
  "open-harness-server-windows-x64.zip",
  "open-harness-server-linux-x64.tar.gz",
  "SHA256SUMS.txt",
];
export const downloadUrl = (name) => `${REPO}/releases/latest/download/${name}`;

const esc = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const json = (path) => JSON.parse(readFileSync(join(root, path), "utf8"));
const blob = (path) => `${REPO}/blob/main/${path}`;

/** {"version": "0.1.0", "assets": ["name", {"name": "...", "sha256": "..."}]} */
export function readReleases(data = json("site/releases.json")) {
  const assets = new Map((data.assets ?? []).map((a) => (typeof a === "string" ? [a, {}] : [a.name, a])));
  for (const name of assets.keys()) if (!ASSETS.includes(name)) throw new Error(`site/releases.json: unknown file ${name}`);
  if (assets.size && !data.version) throw new Error("site/releases.json: assets need a version");
  return { version: data.version ?? null, assets };
}

/* ---- Small drawings ---- */

const LOGO = `<svg class="logo" viewBox="0 0 32 32" fill="none" stroke-width="2.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><g stroke="var(--logo)"><path d="M12 3.7a12.9 12.9 0 1 0 8 0"/><path d="M5.5 8.5C8.6 6 12 7.6 12 11.4v1.3c0 2.4 1.6 3.3 4 3.3s4 .9 4 3.3v1.3c0 3.8 3.4 5.4 6.5 2.9"/><path d="M26.5 8.5C23.4 6 20 7.6 20 11.4v1.3c0 2.4-1.6 3.3-4 3.3s-4 .9-4 3.3v1.3c0 3.8-3.4 5.4-6.5 2.9"/></g><path d="M12 19.3c0-2.4 1.6-3.3 4-3.3s4-.9 4-3.3" stroke="var(--warm)"/></svg>`;
// Drawn like the plugin icons in plugins/*/icon.svg.
const icon = (fill, lines) => `<svg class="icon" viewBox="0 0 32 32" aria-hidden="true"><rect width="32" height="32" rx="8" fill="${fill}"/><g fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${lines}</g></svg>`;
const ICONS = {
  desktop: icon("#4650d2", '<rect x="6" y="7.500" width="20" height="13" rx="2"/><path d="M12 25h8M16 20.500V25"/>'),
  terminal: icon("#24262c", '<path d="m8 11 5 5-5 5M16 21.500h8"/>'),
  mobile: icon("#b8500f", '<rect x="10" y="5.500" width="12" height="21" rx="2.500"/><path d="M15 22.500h2"/>'),
  server: icon("#0b7a75", '<rect x="6.500" y="6.500" width="19" height="8" rx="2"/><rect x="6.500" y="17.500" width="19" height="8" rx="2"/><path d="M11 10.500h.01M11 21.500h.01M16 10.500h5M16 21.500h5"/>'),
};
const CARET = `<svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="m2.500 4.500 3.500 3.500 3.500-3.500" fill="none" stroke="currentColor" stroke-width="1.500"/></svg>`;

// "Mầm" waiting for an approval, from crates/harness-cli/src/tui/mascot.rs.
const MASCOT = [" o   o   o ", "oo bbbbb oo", " obbbbbbbo ", "  bbwbwbb  ", "  booooob  ", "  sbbbbbs  ", "   sssss   "];
const PIXEL = { b: "#66adfa", s: "#376eb1", o: "#ffa368", w: "#e2f3ff" };
const mascot = `<svg class="mascot" viewBox="0 0 11 7" shape-rendering="crispEdges" aria-hidden="true">${MASCOT.flatMap((row, y) => [...row].map((c, x) => (PIXEL[c] ? `<rect x="${x}" y="${y}" width="1" height="1" fill="${PIXEL[c]}"/>` : ""))).join("")}</svg>`;

const phone = (x, y) => `<g transform="translate(${x} ${y})"><rect width="38" height="70" rx="8" class="dev"/><rect x="7" y="13" width="18" height="6" rx="3" class="q"/><path d="M7 28h24M7 35h24M7 42h15" class="a"/><path d="M15 62h8" class="a"/></g>`;
const laptop = (x, y) => `<g transform="translate(${x} ${y})"><rect x="9" width="82" height="54" rx="6" class="dev"/><path d="M0 60h100" class="base"/><path d="M27 1v52" class="edge"/><rect x="58" y="10" width="24" height="6" rx="3" class="q"/><path d="M35 26h46M35 33h46M35 40h28" class="a"/></g>`;

/** One server with phones and laptops, drawn wide for large screens and tall for phones. */
function network(t, wide) {
  const rows = [
    t("Models (Ollama or vLLM)", "Model (Ollama hoặc vLLM)"),
    t("Queue, people take turns", "Hàng đợi, chia lượt theo người"),
    t("Accounts and access keys", "Tài khoản và khoá truy cập"),
    t("Phone chats, encrypted", "Chat từ điện thoại, có mã hoá"),
  ];
  const server = (x, y, w, h) => {
    const step = (h - 66) / rows.length;
    return `<g transform="translate(${x} ${y})"><rect width="${w}" height="${h}" rx="10" class="srv"/><text x="20" y="33" class="name">open-harness-server</text>${rows.map((row, i) => `<path d="M0 ${54 + i * step}h${w}" class="edge"/><text x="20" y="${54 + i * step + step / 2 + 5}">${esc(row)}</text>`).join("")}</g>`;
  };
  const phones = t("Phones", "Điện thoại");
  const phonesNote = t("Android app or web page", "App Android hoặc trang web");
  const laptops = t("Laptops", "Laptop");
  const laptopsNote = [t("Desktop app and CLI. Files, commands", "App desktop và CLI. Tệp, lệnh"), t("and plugins stay on each laptop.", "và plugin ở lại trên từng laptop.")];
  if (wide) {
    return `<svg class="net net-wide" viewBox="0 0 1160 430" aria-hidden="true"><g class="wire"><path d="M148 80C300 80 300 190 440 190"/><path d="M234 190h206"/><path d="M148 300C300 300 300 190 440 190"/><path d="M930 75C820 75 840 190 730 190"/><path d="M850 190H730"/><path d="M930 305C820 305 840 190 730 190"/></g>${phone(110, 45)}${phone(196, 155)}${phone(110, 265)}${laptop(930, 45)}${laptop(850, 160)}${laptop(930, 275)}${server(440, 60, 290, 270)}<text x="110" y="378" class="name">${phones}</text><text x="110" y="402">${phonesNote}</text><text x="850" y="378" class="name">${laptops}</text><text x="850" y="402">${laptopsNote[0]}</text><text x="850" y="424">${laptopsNote[1]}</text></svg>`;
  }
  return `<svg class="net net-tall" viewBox="0 0 330 566" aria-hidden="true"><g class="wire"><path d="M59 118C59 160 165 130 165 172"/><path d="M165 118v54"/><path d="M271 118C271 160 165 130 165 172"/><path d="M165 392v44"/><path d="M165 392C165 425 60 405 60 436"/><path d="M165 392C165 425 270 405 270 436"/></g><text x="165" y="16" class="name mid">${phones}</text><text x="165" y="36" class="mid">${phonesNote}</text>${phone(40, 48)}${phone(146, 48)}${phone(252, 48)}${server(25, 172, 280, 220)}<g transform="translate(15 436) scale(.9)">${laptop(0, 0)}</g><g transform="translate(120 436) scale(.9)">${laptop(0, 0)}</g><g transform="translate(225 436) scale(.9)">${laptop(0, 0)}</g><text x="165" y="518" class="name mid">${laptops}</text><text x="165" y="539" class="mid">${laptopsNote[0]}</text><text x="165" y="559" class="mid">${laptopsNote[1]}</text></svg>`;
}

/* ---- Page frame ---- */

const other = { en: "vi", vi: "en" };
const folder = (lang) => (lang === "vi" ? "vi/" : "");

function frame({ lang, t, title, description, body }) {
  const base = lang === "vi" ? "../" : "";
  const canonical = PAGES + folder(lang);
  // English is the root page; a Vietnamese browser goes to vi/ unless the reader chose English.
  const redirect = lang === "en"
    ? `<script>try{var l=localStorage.getItem("oh-lang")}catch(e){}if(!/[?&]lang=en/.test(location.search)&&(l||navigator.language||"").slice(0,2)==="vi")location.replace("vi/index.html"+location.hash)</script>\n`
    : "";
  return `<!DOCTYPE html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
${redirect}<title>${esc(title)}</title>
<meta name="description" content="${esc(description)}">
<meta name="color-scheme" content="light dark">
<meta name="theme-color" content="#eff1f5" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#0e0f14" media="(prefers-color-scheme: dark)">
<link rel="canonical" href="${canonical}">
<link rel="alternate" hreflang="en" href="${PAGES}">
<link rel="alternate" hreflang="vi" href="${PAGES + folder("vi")}">
<link rel="alternate" hreflang="x-default" href="${PAGES}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Open Harness">
<meta property="og:title" content="${esc(title)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:url" content="${canonical}">
<meta property="og:locale" content="${t("en_US", "vi_VN")}">
<meta property="og:image" content="${PAGES}assets/img/og-${lang}.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="${t("Open Harness: AI on a machine you own", "Open Harness: AI chạy trên máy của bạn")}">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="${base}assets/img/logo.svg" type="image/svg+xml">
<link rel="preload" href="${base}assets/fonts/archivo-latin-wdth-normal.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${base}assets/site.css">
<script src="${base}assets/site.js" defer></script>
</head>
<body>
<a class="skip" href="#main">${t("Skip to content", "Tới nội dung chính")}</a>
<header class="top">
  <a class="brand" href="#main">${LOGO}<span>Open Harness</span></a>
  <nav aria-label="${t("Main", "Chính")}">
    <a href="#download">${t("Download", "Tải về")}</a>
    <a href="#plugins">${t("Plugins", "Plugin")}</a>
    <a href="#privacy">${t("Privacy", "Riêng tư")}</a>
    <a href="#install">${t("Install", "Cài đặt")}</a>
  </nav>
  <a class="gh" href="${REPO}">GitHub</a>
  <a class="lang" href="${base}${folder(other[lang])}index.html?lang=${other[lang]}" hreflang="${other[lang]}" lang="${other[lang]}" data-lang="${other[lang]}">${t("Tiếng Việt", "English")}</a>
  <a class="btn" href="#download">${t("Get the app", "Tải app")}</a>
</header>
<main id="main" tabindex="-1">
${body(base)}
</main>
<div class="ruler" aria-hidden="true"><i class="mark"></i><span class="at"></span></div>
<footer class="foot">
  <div>
    <p class="foot-name">${LOGO}<span>Open Harness</span></p>
    <p>${t("A graduation project by Nguyễn Hồng Nguyên Hải and Châu Quang Huy, under the", "Đồ án tốt nghiệp của Nguyễn Hồng Nguyên Hải và Châu Quang Huy, theo")} <a href="${blob("LICENSE")}">${t("MIT licence", "giấy phép MIT")}</a>.</p>
    <p>${t("This site sets no cookies and loads nothing from other sites. Your browser keeps your language choice.", "Trang này không dùng cookie và không tải gì từ trang khác. Trình duyệt của bạn tự nhớ ngôn ngữ đã chọn.")} ${t("Fonts: Geist and Geist Mono", "Phông chữ: Geist và Geist Mono")} (<a href="${base}assets/fonts/LICENSE-geist.txt">SIL OFL 1.1</a>). Archivo: <a href="${base}assets/fonts/LICENSE-archivo.txt">SIL OFL 1.1</a>.</p>
  </div>
    <ul>
      <li><a href="${REPO}">${t("Source code", "Mã nguồn")}</a></li>
      <li><a href="${REPO}/releases">${t("All releases", "Các bản phát hành")}</a></li>
      <li><a href="${blob(t("README.md", "README.vi.md"))}">README</a></li>
      <li><a href="${blob("docs/privacy.md")}">${t("How the privacy filter works", "Bộ lọc riêng tư hoạt động thế nào")}</a></li>
      <li><a href="${REPO}/issues">${t("Report a problem", "Báo lỗi")}</a></li>
    </ul>
</footer>
</body>
</html>
`;
}

const code = (text) => `<div class="code"><pre tabindex="0"><code>${esc(text)}</code></pre></div>`;

/** The strip on top of each section. It stays under the header while the section is read. */
const bar = (name, note) => `<p class="bar"><b>${name}</b><span>${note}</span></p>`;

/** One cell: icon, name, what it does, facts, links. `tint` is the icon's colour. A download has a tag strip and a picture on top; a plugin has neither. */
const item = ({ id, tint, tag, side, art, shot = "", name, note = "", text, facts, links }) => `<article class="item${tag ? "" : " plug"}" id="${id}" style="--tint:${tint}">
      ${tag ? `<p class="tags"><b>${tag}</b><span>${side}</span></p>\n      ` : ""}${shot}${art}
      <h3>${name}${note}</h3>
      <p>${text}</p>
      <dl>${facts.map(([dt, dd]) => `<div><dt>${dt}</dt><dd>${dd}</dd></div>`).join("")}</dl>
      ${links}
    </article>`;

/* ---- Downloads ---- */

/** The button and its menu. A file that is not published is never linked: the button says so and leads to the source. */
function download(t, release, { files, build, buildLabel, install, name }) {
  const upper = (text) => text[0].toUpperCase() + text.slice(1);
  const ready = files.filter((f) => release.assets.has(f.name));
  const main = ready[0]
    ? `<a class="btn" href="${downloadUrl(ready[0].name)}">${t("Download", "Tải")} ${ready[0].label}</a>`
    : `<a class="btn" href="${build}"><small>${t("Not released yet", "Chưa phát hành")}</small>${upper(buildLabel)}</a>`;
  const items = files.map((f) => (release.assets.has(f.name)
    ? `<li><a href="${downloadUrl(f.name)}">${upper(f.label)}<small>${f.name}</small></a></li>`
    : `<li><span>${upper(f.label)}<small>${t("Not released yet", "Chưa phát hành")}</small></span></li>`));
  if (release.assets.has("SHA256SUMS.txt")) items.push(`<li><a href="${downloadUrl("SHA256SUMS.txt")}">${t("SHA-256 checksums", "Mã kiểm tra SHA-256")}<small>SHA256SUMS.txt</small></a></li>`);
  items.push(`<li><a href="#${install}">${t("How to install", "Cách cài")}</a></li>`);
  if (ready.length) items.push(`<li><a href="${build}">${upper(buildLabel)}</a></li>`);
  items.push(`<li><a href="${REPO}/releases">${t("All releases", "Các bản phát hành")}</a></li>`);
  return `<div class="get">${main}<details class="more"><summary aria-label="${t(`Other choices for ${name}`, `Lựa chọn khác cho ${name}`)}">${CARET}</summary><ul>${items.join("")}</ul></details></div>`;
}

function home(lang, t, release) {
  const fromSource = t("build from source", "build từ mã nguồn");
  const readDocs = t("read the docs", "đọc tài liệu");
  const quickStart = `${blob(t("README.md", "README.vi.md"))}#${t("quick-start", "bắt-đầu-nhanh")}`;

  return (base) => {
    const desktop = `<div class="shot shot-desktop" role="img" aria-label="${t("The desktop app: an answer from a model on this machine, and the Diagrams window with the flowchart it drew.", "App desktop: câu trả lời của model chạy trên máy, và cửa sổ Sơ đồ với lưu đồ model vừa vẽ.")}">
        <img class="chat" src="${base}assets/img/card-chat-${lang}.webp" width="1000" height="721" alt="">
        <img class="diagram" src="${base}assets/img/card-diagram-${lang}.webp" width="640" height="853" alt="">
      </div>`;

    // The CLI's own words are Vietnamese in both languages, as in crates/harness-cli/src/tui.rs.
    const terminal = `<div class="shot shot-term" role="img" aria-label="${t("The command line tool: it proposes a one-line change and waits for Y or N.", "Công cụ dòng lệnh: đề xuất sửa một dòng và chờ bấm Y hoặc N.")}"><div aria-hidden="true">
        <p class="tbar"><span><i class="blue">◆</i> <b>Open Harness</b></span><span class="mute">api ⎇ main</span></p>
        <p class="said"><b>${t("Allow three login tries, not five", "Cho nhập sai 3 lần thôi, không phải 5")}</b></p>
        <div class="ask"><p lang="vi"><b>Sửa src/auth/limit.rs</b></p><p class="mute">@@ -4,2 +4,2 @@</p><p class="red">-const MAX_TRIES: u32 = 5;</p><p class="green">+const MAX_TRIES: u32 = 3;</p></div>
        ${mascot}
        <p class="ask keys" lang="vi"><b class="orange">Y</b> duyệt&nbsp;&nbsp; <b class="orange">N</b> từ chối</p>
      </div></div>`;

    const mobile = `<div class="shot shot-phone" role="img" aria-label="${t("The phone client: a short reply from the company server, and a second question waiting in the queue.", "Trên điện thoại: câu trả lời ngắn từ máy chủ công ty, và câu hỏi thứ hai đang chờ trong hàng đợi.")}"><div class="phone" aria-hidden="true">
        <p class="ph-top">${LOGO}<span>${t("Moving the meeting", "Dời lịch họp")}</span></p>
        <p class="me">${t("Tell Minh the meeting moves to 3 pm, same room.", "Nhắn Minh cuộc họp dời sang 3 giờ chiều, phòng cũ.")}</p>
        <p class="it">${t("Hi Minh, our meeting moves to 3 pm today. The room stays the same.", "Chào Minh, cuộc họp hôm nay dời sang 3 giờ chiều, vẫn ở phòng cũ nhé.")}</p>
        <p class="me">${t("A bit more formal", "Trang trọng hơn chút")}</p>
        <p class="wait"><i></i>${t("Waiting, 1 ahead of you", "Đang chờ, còn 1 người phía trước")}</p>
        <p class="type">${t("Message", "Nhắn tin")}</p>
      </div></div>`;

    const server = `<div class="shot shot-net">${network(t, true)}</div>`;

    const products = [
      {
        id: "desktop", name: "Desktop", tint: "#4650d2", shot: desktop, tag: t("App", "App"),
        text: t("Chats, works with your files and the web, and picks models that fit your PC.", "Trò chuyện, làm việc với tệp và web, gợi ý model vừa với máy bạn."),
        runs: t("Windows 10 and 11.", "Windows 10 và 11."),
        needs: t("Ollama, which runs the models.", "Ollama, phần mềm chạy model."),
        files: [{ name: "OpenHarness-Setup-x64.exe", label: t("for Windows (.exe)", "cho Windows (.exe)") }], build: quickStart, buildLabel: fromSource,
      },
      {
        id: "terminal", name: "Terminal", tint: "#24262c", shot: terminal, tag: t("Command line", "Dòng lệnh"),
        text: t("Reads your project from the command line, and shows every edit or command before you approve it.", "Đọc dự án ngay từ dòng lệnh, và cho xem từng chỗ sửa hay từng lệnh để bạn duyệt trước."),
        runs: "Windows.",
        needs: t("Ollama and one model.", "Ollama và một model."),
        files: [{ name: "open-harness-cli-windows-x64.zip", label: t("for Windows (.zip)", "cho Windows (.zip)") }], build: `${blob("docs/cli.md")}#build-zip`, buildLabel: fromSource,
      },
      {
        id: "mobile", name: "Mobile", tint: "#b8500f", shot: mobile, tag: t("Phone", "Điện thoại"),
        text: t("Chats with the models on your company's server from a phone.", "Trò chuyện từ điện thoại với model trên máy chủ của công ty."),
        runs: t("Android app. On iPhone, a page on the Home Screen.", "App Android. Trên iPhone là trang web thêm vào Màn hình chính."),
        needs: t("A company server and a join code.", "Máy chủ của công ty và mã tham gia."),
        files: [{ name: "OpenHarness-Android.apk", label: t("for Android (.apk)", "cho Android (.apk)") }], build: blob("docs/server.md"), buildLabel: readDocs,
      },
      {
        id: "server", name: "Server", tint: "#0b7a75", shot: server, tag: t("Company", "Công ty"),
        text: t("For a company. One machine runs the models, and everyone else connects from a laptop or a phone.", "Cho công ty. Một máy chạy model, mọi người kết nối vào từ laptop hoặc điện thoại."),
        runs: t("Windows or Linux.", "Windows hoặc Linux."),
        needs: t("Ollama or vLLM, and an HTTPS certificate.", "Ollama hoặc vLLM, và chứng chỉ HTTPS."),
        files: [{ name: "open-harness-server-windows-x64.zip", label: t("for Windows (.zip)", "cho Windows (.zip)") }, { name: "open-harness-server-linux-x64.tar.gz", label: t("for Linux (.tar.gz)", "cho Linux (.tar.gz)") }], build: blob("docs/server.md"), buildLabel: readDocs,
      },
    ].map((p) => item({
      id: p.id, tint: p.tint, tag: p.tag, side: p.files.length > 1 ? "Windows, Linux" : p.id === "mobile" ? "Android, iPhone" : "Windows", shot: p.shot, art: ICONS[p.id], name: p.name, text: p.text,
      note: release.version ? ` <span class="ver">${esc(release.version)}</span>` : "",
      facts: [
        [t("Runs on", "Chạy trên"), p.runs],
        [t("You need", "Cần có"), p.needs],
        [t("File", "Tệp"), p.files.map((f) => `<code>${f.name}</code>`).join("<br>")],
      ],
      links: download(t, release, { ...p, install: `install-${p.id}` }),
    })).join("\n    ");

    const status = release.version
      ? `${t("Current version:", "Bản hiện tại:")} ${esc(release.version)}. <a href="${REPO}/releases">${t("See what changed", "Xem thay đổi")}</a>`
      : `${t("There is no release yet. You can", "Hiện chưa có bản phát hành. Bạn có thể")} <a href="${quickStart}">${t("build the desktop app and the CLI from source", "build app desktop và CLI từ mã nguồn")}</a> ${t("today.", "ngay bây giờ.")}`;

    const facts = [
      [t("Searches are checked too", "Câu tìm web cũng được kiểm tra"), t("Agent does not send a web search that contains an email, a phone number, a card number or a key.", "Agent không gửi câu tìm web có email, số điện thoại, số thẻ hoặc khoá.")],
      [t("Passwords and keys are stopped", "Mật khẩu và khoá bị chặn"), t("A new message that contains one is not sent to an online model at all.", "Tin nhắn mới có mật khẩu hoặc khoá sẽ không được gửi tới model online.")],
      [t("You can compare", "Bạn so sánh được"), t("Under an answer from an online model, “See what was sent out” puts your text next to what left the machine.", "Dưới câu trả lời của model online, mục “Xem bản đã gửi ra ngoài” đặt tin nhắn của bạn cạnh bản đã rời máy.")],
      [t("A log of every connection", "Nhật ký mọi kết nối"), t("It lists when, what for, which address, how many bytes and what was masked. It never stores the text itself.", "Ghi lúc nào, để làm gì, tới địa chỉ nào, bao nhiêu byte và đã che loại gì. Nhật ký không lưu nội dung.")],
      [t("Encrypted on disk", "Mã hoá trên ổ đĩa"), t("Chats are stored with SQLCipher. The key is in Windows Credential Manager; if you lose it, the chats are lost too.", "Chat được lưu bằng SQLCipher. Khoá nằm trong Windows Credential Manager; mất khoá là mất luôn chat đã lưu.")],
      [t("What masking can miss", "Bộ lọc có thể bỏ sót"), `${t("Names of people and organisations are masked only when you turn on name recognition, and it can miss some.", "Tên người và tổ chức chỉ được che khi bạn bật nhận diện tên, và vẫn có thể sót.")} <a href="${blob("docs/leak-eval.md")}">${t("Our leak test lists the cases that got through", "Bài đo rò rỉ liệt kê các trường hợp đã lọt")}</a>.`],
    ].map(([h, p]) => `<div><dt>${h}</dt><dd>${p}</dd></div>`).join("");

    const hash = release.assets.get("OpenHarness-Setup-x64.exe")?.sha256;
    return `<section class="hero" aria-labelledby="headline">
  <canvas aria-hidden="true"></canvas>
  <div class="hero-text">
    <h1 id="headline">${t("AI on a machine you own", "AI chạy trên máy của bạn")}</h1>
    <p class="lead">${t("Open Harness chats, works with your files and code, and searches the web with models on your PC or your company's server. Pick an online model and it masks emails, phone numbers and card numbers first.", "Open Harness trò chuyện, làm việc với tệp và mã nguồn, tra web bằng model trên máy bạn hoặc máy chủ công ty. Chọn model online thì email, số điện thoại và số thẻ được che trước khi gửi.")}</p>
    <p class="actions"><a class="btn" href="#download">${t("Download", "Tải về")}</a> <a class="btn ghost" href="#plugins">${t("See the plugins", "Xem plugin")}</a></p>
    <p class="status">${status}</p>
  </div>
  <label class="switch"><input type="checkbox" role="switch" class="local-only"><span class="track" aria-hidden="true"></span><span><b>${t("Local only", "Chỉ chạy trên máy")}</b> <span class="when-on">${t("Off: masked text can go out", "Đang tắt: nội dung đã che được gửi ra")}</span><span class="when-off">${t("On: nothing leaves the circle", "Đang bật: không gì ra khỏi vòng")}</span></span></label>
</section>

<section id="download" class="block" aria-labelledby="download-h">
  ${bar(t("Download", "Tải về"), release.version ? esc(release.version) : t("Not released yet", "Chưa phát hành"))}
  <div class="head"><h2 id="download-h">${t("Pick where you work", "Chọn nơi bạn làm việc")}</h2></div>
  <div class="items four">
    ${products}
  </div>
  <details class="fold" id="server-how"><summary><h3>${t("How the company server works, and who can see what", "Máy chủ công ty hoạt động thế nào, ai xem được gì")}</h3>${CARET}</summary>
    <div class="net-box" role="img" aria-label="${t("Phones and laptops connect to one server inside the company. The server holds the models, the queue, the accounts and the phone chats. Files, commands and plugins stay on each laptop.", "Điện thoại và laptop kết nối tới một máy chủ trong công ty. Máy chủ giữ model, hàng đợi, tài khoản và chat từ điện thoại. Tệp, lệnh và plugin ở lại trên từng laptop.")}">${network(t, true)}${network(t, false)}</div>
  <div class="tell">
    <h4>${t("What to tell the people who use it", "Điều cần nói rõ với người dùng")}</h4>
    <ul>
      <li>${t("Phone chats are kept on the server. They are encrypted on disk, but whoever runs the server can technically read them.", "Chat từ điện thoại được lưu trên máy chủ. Dữ liệu trên ổ đĩa có mã hoá, nhưng người vận hành máy chủ vẫn có thể đọc được về mặt kỹ thuật.")}</li>
      <li>${t("The activity log records who, when, which model and how many tokens. It does not record questions or answers.", "Nhật ký hoạt động ghi ai, lúc nào, model nào và bao nhiêu token. Không ghi câu hỏi hay câu trả lời.")}</li>
      <li>${t("The server does not call hosted models such as ChatGPT. Web search goes out only for a message where it is turned on.", "Máy chủ không gọi model thuê ngoài như ChatGPT. Tìm web chỉ chạy với tin nhắn có bật tìm web.")}</li>
    </ul>
  </div>
  </details>
</section>

${pluginSection(lang, t, base)}

<section id="privacy" class="block" aria-labelledby="privacy-h">
  ${bar(t("Privacy", "Riêng tư"), t("Checked on your machine", "Kiểm tra ngay trên máy"))}
  <div class="head"><h2 id="privacy-h">${t("What leaves your machine", "Thứ gì rời khỏi máy bạn")}</h2>
  <p class="intro">${t("With a local model, the chat stays on your machine; if web search is on, the search words go out. With an online model, the text is checked on your machine first, and values it recognises are replaced by labels. The answer comes back with the labels, and your machine puts the real values back.", "Dùng model trên máy thì nội dung chat ở lại trên máy; nếu bật tìm web thì từ khoá tìm được gửi đi. Dùng model online thì nội dung được kiểm tra ngay trên máy trước, giá trị nhận ra được sẽ đổi thành nhãn. Câu trả lời quay về với các nhãn đó, và máy bạn đổi lại thành giá trị thật.")}</p></div>
  <div class="demo">
    <label class="switch"><input type="checkbox" role="switch" class="local-only"><span class="track" aria-hidden="true"></span><span><b>${t("Local only", "Chỉ chạy trên máy")}</b> ${t("Try it here. In the app, this switch blocks every outside connection, for the CLI too.", "Bật thử xem. Trong app, công tắc này chặn mọi kết nối ra ngoài, cả với CLI.")}</span></label>
    <div class="sides">
      <div class="side here"><h3>${t("On your machine", "Trên máy bạn")}</h3><p>${t("Email", "Gửi mail cho")} <mark>lan.pham@example.com</mark> ${t("or call", "hoặc gọi")} <mark>0912 345 678</mark></p></div>
      <div class="side out"><h3>${t("What the online model receives", "Model online nhận được")}</h3><p class="when-on">${t("Email", "Gửi mail cho")} <mark>[EMAIL_1]</mark> ${t("or call", "hoặc gọi")} <mark>[PHONE_1]</mark></p><p class="when-off">${t("Nothing. The request was refused on your machine.", "Không có gì. Yêu cầu bị từ chối ngay trên máy bạn.")}</p></div>
    </div>
    <p class="log" role="status"><span><b>${t("Log", "Nhật ký")}</b></span><span>openrouter.ai</span><span>${t("1 email and 1 phone number masked", "đã che 1 email và 1 số điện thoại")}</span><span class="when-on">${t("sent", "đã gửi")}</span><span class="when-off">${t("blocked", "đã chặn")}</span></p>
  </div>
  <dl class="facts">${facts}</dl>
</section>

<section id="install" class="block" aria-labelledby="install-h">
  ${bar(t("Install", "Cài đặt"), "Windows, Linux, Android, iPhone")}
  <div class="install"><div class="head"><h2 id="install-h">${t("How to install", "Cách cài")}</h2>
  ${release.version ? "" : `<p class="intro">${t("The steps for downloaded files apply once the first release is out. Until then, build the desktop app and the CLI from source.", "Các bước dùng tệp tải về áp dụng khi có bản phát hành đầu tiên. Trước lúc đó, hãy build app desktop và CLI từ mã nguồn.")}</p>`}</div>
  <div class="guides">
    <details class="fold" id="install-desktop" open><summary><h3>Desktop</h3>${CARET}</summary><div class="steps">
      <ol>
        <li>${t("Install", "Cài")} <a href="https://ollama.com/download/windows">Ollama</a>${t(", which runs the models.", ", phần mềm chạy model.")}</li>
        <li>${t("Run", "Chạy")} <code>OpenHarness-Setup-x64.exe</code>. ${t("The installer is not signed, so Windows SmartScreen may warn you.", "Bộ cài chưa được ký số nên Windows SmartScreen có thể cảnh báo.")} <a href="#checksum">${t("Check the file", "Kiểm tra tệp")}</a> ${t("first, then choose More info, Run anyway.", "trước, rồi chọn More info, Run anyway.")}</li>
        <li>${t("In the app, open Cookbook, then Get models, and download one that fits your PC.", "Trong app, mở Cookbook, vào Tải model và tải một model vừa với máy.")}</li>
      </ol>
      <h4>${t("From source", "Từ mã nguồn")}</h4>
      <p>${t("You need Node.js, Git, Rust, Visual Studio Build Tools and Strawberry Perl. The script tells you what is missing.", "Cần Node.js, Git, Rust, Visual Studio Build Tools và Strawberry Perl. Script sẽ báo máy còn thiếu gì.")}</p>
      ${code(`git clone ${REPO}.git\ncd Open-Harness\npowershell -NoProfile -ExecutionPolicy Bypass -File .\\start.ps1`)}
    </div></details>
    <details class="fold" id="install-terminal"><summary><h3>Terminal</h3>${CARET}</summary><div class="steps">
      <ol>
        <li>${t("Install", "Cài")} <a href="https://ollama.com/download/windows">Ollama</a> ${t("and download a model.", "và tải một model.")}</li>
        <li>${t("Unzip", "Giải nén")} <code>open-harness-cli-windows-x64.zip</code> ${t("and add the folder to your PATH.", "rồi thêm thư mục đó vào PATH.")}</li>
        <li>${t("Open a terminal in your project folder, check the connection, then start.", "Mở terminal tại thư mục dự án, kiểm tra kết nối rồi bắt đầu.")}</li>
      </ol>
      ${code("open-harness doctor\nopen-harness")}
      <p>${t("The CLI's menus are in Vietnamese for now. You can chat in any language your model knows.", "Menu của CLI hiện chỉ có tiếng Việt. Bạn chat bằng ngôn ngữ nào model hiểu cũng được.")}</p>
      <h4>${t("From source", "Từ mã nguồn")}</h4>
      ${code("powershell -NoProfile -ExecutionPolicy Bypass -File .\\scripts\\build-cli.ps1")}
    </div></details>
    <details class="fold" id="install-mobile"><summary><h3>Mobile</h3>${CARET}</summary><div class="steps">
      <p>${t("Your company needs a running server. Ask whoever runs it for the address and a join code.", "Công ty bạn cần có máy chủ đang chạy. Hỏi người quản trị địa chỉ và mã tham gia.")}</p>
      <h4>Android</h4>
      <ol>
        <li>${t("Download", "Tải")} <code>OpenHarness-Android.apk</code> ${t("and allow your browser to install it.", "và cho phép trình duyệt cài tệp này.")}</li>
        <li>${t("Enter the server's address and the join code, then choose your own password.", "Nhập địa chỉ máy chủ và mã tham gia, rồi tự đặt mật khẩu.")}</li>
      </ol>
      <h4>iPhone</h4>
      <ol>
        <li>${t("Open the server's address in Safari.", "Mở địa chỉ máy chủ trong Safari.")}</li>
        <li>${t("Tap Share, then Add to Home Screen.", "Bấm Chia sẻ, rồi Thêm vào MH chính.")}</li>
        <li>${t("Open it from the Home Screen and enter the join code.", "Mở từ Màn hình chính và nhập mã tham gia.")}</li>
      </ol>
    </div></details>
    <details class="fold" id="install-server"><summary><h3>Server</h3>${CARET}</summary><div class="steps">
      <ol>
        <li>${t("Set up Ollama or vLLM on the company's own network, then unpack the server.", "Cài Ollama hoặc vLLM trong mạng của công ty, rồi giải nén máy chủ.")}</li>
        <li>${t("Start it with a certificate. Without one it only accepts connections from the same machine, unless a proxy in front handles HTTPS.", "Chạy kèm chứng chỉ. Không có chứng chỉ thì chỉ nhận kết nối từ chính máy đó, trừ khi có proxy phía trước lo HTTPS.")}</li>
        <li>${t("Add each person. The command prints a join code that works for 24 hours.", "Thêm từng người. Lệnh in ra mã tham gia, dùng được trong 24 giờ.")}</li>
      </ol>
      ${code("open-harness-server serve --listen 0.0.0.0:8740 --cert cert.pem --key key.pem\nopen-harness-server user add lan")}
      <p>${t("On laptops, add the server in the desktop app or CLI as an OpenAI-compatible server on another machine, with a personal access key.", "Trên laptop, thêm máy chủ vào app desktop hoặc CLI dưới dạng máy chủ kiểu OpenAI ở máy khác, kèm khoá truy cập cá nhân.")} <a href="${blob("docs/server.md")}">${t("Server guide", "Tài liệu máy chủ")}</a></p>
    </div></details>
  </div></div>
  <section id="checksum" class="sum" aria-labelledby="gc">
    <div><h3 id="gc">${t("Check a downloaded file", "Kiểm tra tệp đã tải")}</h3>
    <p>${t("Run this in the folder with the file, and compare the result with the line for that file in", "Chạy lệnh này tại thư mục chứa tệp, rồi so kết quả với dòng của tệp đó trong")} ${release.assets.has("SHA256SUMS.txt") ? `<a href="${downloadUrl("SHA256SUMS.txt")}">SHA256SUMS.txt</a>` : "<code>SHA256SUMS.txt</code>"} ${t("on the release page. If they differ, delete the file.", "ở trang phát hành. Nếu khác nhau, hãy xoá tệp.")}</p>${hash ? `<p><code class="hash">${esc(hash)}</code></p>` : ""}</div>
    ${code("Get-FileHash .\\OpenHarness-Setup-x64.exe -Algorithm SHA256")}
  </section>
</section>`;
  };
}

/* ---- Plugins ---- */

// What each plugin needs before it works, from the table in docs/plugins.md. `desktop`: no CLI part.
const PLUGIN_NOTES = {
  roles: { desktop: true },
  diagram: { desktop: true },
  papers: {},
  github: { en: "Nothing for public repositories. A token for private ones and for writing.", vi: "Không cần gì với repo công khai. Token cho repo riêng tư và khi ghi." },
  kev: { desktop: true, en: "A 2.7 GB model download.", vi: "Tải model 2,7 GB." },
  avatar: { desktop: true, en: "A .vrm character file.", vi: "Một tệp nhân vật .vrm." },
  jev: { desktop: true, en: "A TypeSafe API key.", vi: "API key của TypeSafe." },
  discord: { en: "A bot token.", vi: "Bot token." },
  slack: { en: "A Slack app.", vi: "Một Slack app." },
  gdrive: { en: "A Google OAuth client.", vi: "OAuth client của Google." },
  jira: { en: "An OAuth relay that you run.", vi: "Một relay OAuth do bạn quản lý." },
};

export function plugins(lang) {
  const english = json("src/data/en-core.json");
  const folders = readdirSync(join(root, "plugins"));
  const missing = [...folders.filter((id) => !PLUGIN_NOTES[id]), ...Object.keys(PLUGIN_NOTES).filter((id) => !folders.includes(id))];
  if (missing.length) throw new Error(`PLUGIN_NOTES in scripts/build-site.mjs does not match plugins/: ${missing.join(", ")}`);
  return Object.entries(PLUGIN_NOTES).map(([id, note]) => {
    const m = json(`plugins/${id}/plugin.json`);
    const say = (text) => {
      if (lang === "vi") return text.replace(/\bcậu\b/g, "bạn");
      const en = english[text] ?? (/[^\x00-\x7f]/.test(text) ? null : text);
      if (!en) throw new Error(`${id}: no English in src/data/en-core.json for "${text}"`);
      return en;
    };
    const tools = m.tools ?? [];
    const hosts = [...(m.permissions?.http ?? []), ...(m.permissions?.ws ?? [])].map((o) => o.replace(/^\w+:\/\//, ""));
    return { id, note, name: say(m.name), text: say(m.description), tint: readFileSync(join(root, `site/assets/icons/${id}.svg`), "utf8").match(/fill="(#\w+)"/)[1], version: m.version, category: m.category, hosts, writes: tools.some((x) => x.approval), tools: tools.length };
  });
}

function pluginSection(lang, t, base) {
  const all = plugins(lang);
  const rows = (category) => all.filter((p) => p.category === category).map((p) => item({
    id: p.id, tint: p.tint, note: ` <span class="ver">${p.version}</span>`,
    art: `<img class="icon" src="${base}assets/icons/${p.id}.svg" width="40" height="40" alt="">`,
    name: esc(p.name), text: esc(p.text),
    facts: [
      [t("You need", "Cần có"), p.note[lang] ?? t("Nothing else.", "Không cần gì thêm.")],
      [t("Connects to", "Kết nối tới"), p.hosts.length ? p.hosts.map((h) => `<code>${esc(h)}</code>`).join(" ") : t("No outside address.", "Không địa chỉ nào bên ngoài.")],
      [t("Approval", "Duyệt"), p.writes ? t("Asks before it writes or sends for Agent.", "Hỏi bạn trước khi ghi hoặc gửi thay Agent.") : p.tools ? t("Only reads.", "Chỉ đọc.") : t("Adds no tools that write or send.", "Không thêm công cụ ghi hay gửi.")],
      [t("Works in", "Dùng trong"), p.note.desktop ? t("Desktop app.", "App desktop.") : t("Desktop app and CLI.", "App desktop và CLI.")],
    ],
    links: `<p class="links">${p.note.desktop ? "" : `<code class="cmd">open-harness plugins restore ${p.id}</code>`}<a href="${REPO}/tree/main/plugins/${p.id}">${t("Source code", "Mã nguồn")}<span class="vh"> ${esc(p.name)}</span></a></p>`,
  })).join("\n    ");
  return `<section id="plugins" class="block" aria-labelledby="plugins-h">
  ${bar(t("Plugins", "Plugin"), t("Eleven, all included", "Mười một plugin, có sẵn"))}
  <div class="head split"><div><h2 id="plugins-h">${t("Add only what you need", "Cần gì thêm nấy")}</h2>
  <p class="intro">${t("These eleven come inside Open Harness, so there is nothing to download here. Open the Plugins window, pick one and choose Install. You can turn it off or remove it at any time.", "Mười một plugin này nằm sẵn trong Open Harness nên không phải tải riêng. Mở cửa sổ Plugin, chọn một plugin rồi bấm Cài. Bạn tắt hoặc gỡ lúc nào cũng được.")}</p></div>
  <ul class="icons">${all.map((p) => `<li><a href="#${p.id}"><img src="${base}assets/icons/${p.id}.svg" width="56" height="56" alt=""><span>${esc(p.name)}</span></a></li>`).join("")}</ul></div>
  <div class="sub"><h3 class="group">${t("Base", "Cơ bản")}</h3>
  <p class="intro">${t("These need no account. “Install base plugins” in the app adds all six, or run", "Không cần tài khoản. Nút “Cài bộ cơ bản” trong app thêm cả sáu, hoặc chạy")} <code>open-harness plugins base</code>.</p></div>
  <div class="items">
    ${rows("base")}
  </div>
  <div class="sub"><h3 class="group">${t("Connections", "Kết nối")}</h3>
  <p class="intro">${t("These use your account at another service.", "Dùng tài khoản của bạn ở dịch vụ khác.")} <a href="${blob("docs/connections.md")}">${t("How to connect each service", "Cách kết nối từng dịch vụ")}</a></p></div>
  <div class="items">
    ${rows("connect")}
    <article class="item own" id="write">
      <h3>${t("Write your own", "Tự viết plugin")}</h3>
      <p>${t("A plugin is a folder with a plugin.json and a JavaScript file. Start from the template, check it, pack it and install the .zip.", "Plugin là một thư mục có plugin.json và một tệp JavaScript. Tạo từ mẫu, kiểm tra, đóng gói rồi cài tệp .zip.")}</p>
      ${code("open-harness plugins new notes\nopen-harness plugins validate notes\nopen-harness plugins pack notes -o notes.zip\nopen-harness plugins install notes.zip")}
  <p><a href="${blob("docs/plugins.md")}">${t("Plugin guide", "Hướng dẫn viết plugin")}</a>${t(" (in Vietnamese)", "")}</p>
    </article>
  </div>
  <div class="sub"><h3 class="group">${t("What a plugin can and cannot do", "Plugin được và không được làm gì")}</h3></div>
  <dl class="facts two">
    <div><dt>${t("It cannot read your files", "Không đọc được tệp của bạn")}</dt><dd>${t("Plugin code runs in a sandbox without access to files, programs or your keys for other plugins.", "Mã plugin chạy trong hộp cách ly, không đụng được tới tệp, chương trình hay khoá của plugin khác.")}</dd></div>
    <div><dt>${t("It connects only where it says", "Chỉ kết nối nơi đã khai báo")}</dt><dd>${t("Every address is listed in the plugin. Requests to any other address are blocked, and each request is logged.", "Mọi địa chỉ đều ghi trong plugin. Yêu cầu tới địa chỉ khác bị chặn, và từng yêu cầu được ghi nhật ký.")}</dd></div>
    <div><dt>${t("It asks before it writes", "Hỏi trước khi ghi")}</dt><dd>${t("When Agent wants to send a message or create something, you see what and where, and choose Allow or Deny.", "Khi Agent muốn gửi tin hay tạo gì đó, bạn thấy rõ gửi gì, đi đâu, rồi chọn Cho phép hoặc Từ chối.")}</dd></div>
    <div><dt>${t("It stops with the local-only switch", "Dừng khi bật chỉ chạy trên máy")}</dt><dd>${t("Turn on Local only and no plugin can reach the network.", "Bật Chỉ chạy trên máy thì không plugin nào ra được mạng.")}</dd></div>
  </dl>
</section>`;
}

/** Every page as {path: html}. */
export function render(release = readReleases()) {
  const out = {};
  for (const lang of ["en", "vi"]) {
    const t = (en, vi) => {
      if (typeof en !== "string" || typeof vi !== "string") throw new Error(`Missing translation: ${en ?? vi}`);
      return lang === "en" ? en : vi;
    };
    out[`${folder(lang)}index.html`] = frame({
      lang, t,
      title: t("Open Harness: AI on a machine you own", "Open Harness: AI chạy trên máy của bạn"),
      description: t("Download Open Harness for Windows, the terminal, Android or your company's server. It runs AI models on your own machine and masks personal data before an online request. Eleven plugins included.", "Tải Open Harness cho Windows, terminal, Android hoặc máy chủ công ty. Chạy model AI trên máy của bạn và che thông tin cá nhân trước khi gửi yêu cầu online. Có sẵn mười một plugin."),
      body: home(lang, t, release),
    });
  }
  return out;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  for (const [path, html] of Object.entries(render())) {
    mkdirSync(dirname(join(site, path)), { recursive: true });
    writeFileSync(join(site, path), html);
    console.log(`site/${path}`);
  }
}
