// Checks the website in site/ without a browser:
//   the pages match scripts/build-site.mjs; no page, style or script loads anything from another host;
//   every relative link, anchor and link into this repository exists; English and Vietnamese pages have
//   the same structure and no text left in the other language; download links use only the release
//   file names, and a file that is not in releases.json is never linked.
//
//   node scripts/check-site.mjs
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { ASSETS, PAGES, REPO, downloadUrl, readReleases, render } from "./build-site.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const site = join(root, "site");
const problems = [];
const check = (ok, message) => { if (!ok) problems.push(message); };
const text = (path) => readFileSync(path, "utf8").replace(/\r\n/g, "\n");
const files = (dir) => readdirSync(dir).flatMap((name) => (statSync(join(dir, name)).isDirectory() ? files(join(dir, name)) : [join(dir, name)]));
const all = files(site);
const pages = all.filter((f) => f.endsWith(".html"));
const ids = (html) => new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]));

/* The pages are the ones the build script writes. */
const built = render();
for (const [path, html] of Object.entries(built)) {
  check(existsSync(join(site, path)) && text(join(site, path)) === html, `site/${path} is stale: run npm run build:site`);
}
for (const page of pages) check(built[relative(site, page).replaceAll("\\", "/")], `${relative(root, page)} is not written by scripts/build-site.mjs`);

/* Nothing is loaded from another host. Links (<a>, canonical, Open Graph) are not requests. */
for (const file of all.filter((f) => /\.(html|css|js|svg)$/.test(f))) {
  const name = relative(root, file);
  const body = text(file);
  if (file.endsWith(".html")) {
    for (const [tag] of body.matchAll(/<(?:script|img|source|iframe|video|audio|embed|object|form|input|link|use|image)\b[^>]*>/g)) {
      if (/^<link\b[^>]*rel="(canonical|alternate)"/.test(tag)) continue;
      const url = tag.match(/\s(?:src|srcset|href|data|action|poster)="((?:https?:)?\/\/[^"]*)"/);
      check(!url, `${name}: loads ${url?.[1]}`);
    }
    check(!/<link\b[^>]*rel="(preconnect|dns-prefetch)"/.test(body), `${name}: preconnects to another host`);
  } else if (!file.endsWith(".svg")) {
    check(!/(?:https?:)?\/\/[\w-]+\.[\w.-]+/.test(body.replace(/\/\*[\s\S]*?\*\//g, "")), `${name}: names another host`);
  }
  check(!/@import|\bfetch\(|XMLHttpRequest|sendBeacon|WebSocket|EventSource/.test(body), `${name}: may make a request`);
}

/* Links. */
const inRepo = `${REPO}/`;
const slug = (heading) => heading.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}\s_-]/gu, "").replace(/\s/g, "-");
let links = 0;
for (const page of pages) {
  const name = relative(root, page);
  const html = text(page);
  for (const [, , raw] of html.matchAll(/\s(href|src|srcset)="([^"]*)"/g)) {
    links += 1;
    const url = raw.replace(/&amp;/g, "&");
    if (url.startsWith(PAGES)) {
      check(existsSync(join(site, url.slice(PAGES.length), "index.html")), `${name}: ${url} does not exist`);
    } else if (url.startsWith(inRepo)) {
      const [, path, anchor] = url.slice(inRepo.length).match(/^(?:blob|tree)\/main\/([^#]+)(?:#(.+))?$/) ?? [];
      if (!path) continue;
      const target = join(root, path);
      check(existsSync(target), `${name}: ${path} is not in the repository`);
      if (anchor && existsSync(target)) check([...text(target).matchAll(/^#+ (.+)$/gm)].some((m) => slug(m[1]) === anchor), `${name}: ${path} has no heading #${anchor}`);
    } else if (!/^https?:/.test(url)) {
      check(!url.startsWith("/"), `${name}: ${url} is not relative, so it breaks under /Lim-Harness/`);
      const [path, hash] = url.replace(/\?[^#]*/, "").split("#");
      const target = path ? resolve(dirname(page), path) : page;
      check(existsSync(target) && statSync(target).isFile(), `${name}: ${url} does not exist`);
      if (hash && existsSync(target)) check(ids(text(target)).has(hash), `${name}: nothing has the id ${hash} (${url})`);
    }
  }
}
for (const css of all.filter((f) => f.endsWith(".css"))) {
  for (const [, url] of text(css).matchAll(/url\(([^)]+)\)/g)) check(existsSync(join(dirname(css), url)), `${relative(root, css)}: ${url} does not exist`);
}
for (const image of ["og-en.png", "og-vi.png"]) check(existsSync(join(site, "assets/img", image)), `site/assets/img/${image} is missing`);

/* Languages. */
const VIETNAMESE = /[ăâđêôơưàáảãạằắẳẵặầấẩẫậèéẻẽẹềếểễệìíỉĩịòóỏõọồốổỗộờớởỡợùúủũụừứửữựỳýỷỹỵ]/i;
const shape = (html) => [...html.replace(/<script>.*?<\/script>\n/gs, "").matchAll(/<([a-z][a-z0-9]*)\b/g)].map((m) => m[1]).join(" ");
const strip = (html) => html.replace(/<(script|style|pre|code)\b[\s\S]*?<\/\1>/g, "").replace(/<(\w+)\b[^>]*\slang="\w+"[^>]*>[\s\S]*?<\/\1>/g, (all, tag) => (tag === "html" ? all : ""));
const words = (html) => [
  ...strip(html.slice(html.indexOf("<body"))).split(/<[^>]*>/),
  ...[...html.matchAll(/\s(?:aria-label|alt|content)="([^"]*)"/g)].map((m) => m[1]),
].map((s) => s.replace(/&nbsp;/g, " ").trim()).filter(Boolean);
const same = /^(https?:|width=|light dark|summary_|0912 |SIL OFL|website$|Open Harness)|^[\w .-]+\.(exe|zip|apk|gz|txt)$|^qwen3:8b|^api ⎇|^@@|^[+-]const/;
for (const [en, vi] of [["index.html", "vi/index.html"], ["plugins/index.html", "vi/plugins/index.html"]]) {
  check(shape(built[en]) === shape(built[vi]), `${en} and ${vi} have different elements`);
  check([...ids(built[en])].join() === [...ids(built[vi])].join(), `${en} and ${vi} have different ids`);
  const english = words(built[en]);
  for (const line of english) check(!VIETNAMESE.test(line) || /Nguyễn Hồng Nguyên Hải/.test(line), `${en}: Vietnamese text "${line}"`);
  const seen = new Set(english);
  for (const line of words(built[vi])) check(!(seen.has(line) && line.split(/\s+/).length > 2 && !same.test(line)), `${vi}: not translated: "${line}"`);
}

/* Downloads: with nothing, with one file and with every file released. */
const states = [readReleases(), readReleases({ version: null, assets: [] }), readReleases({ version: "9.9.9", assets: [ASSETS[0]] }), readReleases({ version: "9.9.9", assets: ASSETS.map((name) => ({ name, sha256: "0".repeat(64) })) })];
for (const release of states) {
  for (const [path, html] of Object.entries(render(release))) {
    const linked = new Set([...html.matchAll(/href="([^"]*\/releases\/(?:latest\/)?download\/[^"]*)"/g)].map((m) => m[1]));
    const listed = new Set([...release.assets.keys()].map(downloadUrl));
    for (const url of linked) check(listed.has(url), `${path}: links ${url}, which is not released`);
    if (!path.includes("plugins")) for (const url of listed) check(linked.has(url), `${path}: released but not linked: ${url}`);
  }
}

if (problems.length) {
  console.error([...new Set(problems)].join("\n"));
  process.exit(1);
}
console.log(`Website: ${pages.length} pages, ${links} links and files, ${ASSETS.length} release files checked.`);
