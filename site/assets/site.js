// The pages work without this file. It remembers the language, adds copy buttons, closes open menus
// unfolds the section a link points to, follows the scroll and draws the opening picture.
document.querySelector("[data-lang]")?.addEventListener("click", (event) => {
  try { localStorage.setItem("oh-lang", event.currentTarget.dataset.lang); } catch { /* storage is off: ?lang= in the link is enough */ }
});

const vi = document.documentElement.lang === "vi";
if (navigator.clipboard) {
  for (const box of document.querySelectorAll(".code")) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = vi ? "Chép" : "Copy";
    button.addEventListener("click", async () => {
      try { await navigator.clipboard.writeText(box.querySelector("code").textContent); } catch { return; }
      button.textContent = vi ? "Đã chép" : "Copied";
      setTimeout(() => { button.textContent = vi ? "Chép" : "Copy"; }, 1600);
    });
    box.append(button);
  }
}

const menus = [...document.querySelectorAll("details.more")];
const close = (keep) => menus.forEach((menu) => { if (menu !== keep) menu.open = false; });
document.addEventListener("click", (event) => {
  const menu = event.target.closest("details.more");
  close(event.target.closest("a") ? null : menu);
});
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  const open = menus.find((menu) => menu.open);
  if (!open) return;
  if (open.contains(document.activeElement)) open.querySelector("summary").focus();
  close();
});
for (const menu of menus) menu.addEventListener("focusout", (event) => {
  if (event.relatedTarget && !menu.contains(event.relatedTarget)) menu.open = false;
});

const unfold = (hash) => {
  const fold = hash.length > 1 && document.getElementById(hash.slice(1))?.closest("details.fold");
  if (fold) fold.open = true;
};
unfold(location.hash);
document.addEventListener("click", (event) => {
  const link = event.target.closest('a[href^="#"]');
  if (link) unfold(link.hash);
});

/* The switch is on the page twice; both show the same state. */
const switches = [...document.querySelectorAll("input.local-only")];
for (const input of switches) input.addEventListener("change", () => { for (const other of switches) other.checked = input.checked; });

/* Header and ruler follow the section being read. */
const sections = [...document.querySelectorAll("main > section[id]")];
const tabs = [...document.querySelectorAll(".top nav a")];
const ruler = document.querySelector(".ruler");
const label = ruler.querySelector(".at");
const follow = () => {
  const now = sections.findLast((s) => s.getBoundingClientRect().top < innerHeight * 0.4);
  for (const tab of tabs) tab.classList.toggle("on", tab.hash === `#${now?.id}`);
  const part = scrollY / Math.max(1, document.documentElement.scrollHeight - innerHeight);
  ruler.style.setProperty("--y", `${part * (ruler.clientHeight - 2)}px`);
  ruler.style.setProperty("--shift", `${-((scrollY * 0.5) % 100)}px`);
  label.textContent = now ? tabs.find((tab) => tab.hash === `#${now.id}`).textContent : "Open Harness";
  label.classList.toggle("up", part > 0.5);
};
addEventListener("scroll", follow, { passive: true });
addEventListener("resize", follow);
follow();

/* Opening picture. The solid circle is your machine. Private values become labels when they cross it;
   with "Local only" on, they stop there. Dashed circles are outside, like the dashed bar in the CLI. */
const hero = document.querySelector(".hero");
const canvas = hero.querySelector("canvas");
const ctx = canvas.getContext("2d");
const still = matchMedia("(prefers-reduced-motion: reduce)");
const narrow = matchMedia("(max-width: 1099px)");
const WORDS = [
  ["lan.pham@example.com", "[EMAIL_1]"],
  [vi ? "dời họp sang 3 giờ" : "move it to 3 pm"],
  ["0912 345 678", "[PHONE_1]"],
  [vi ? "tóm tắt giúp mình" : "sum this up"],
  ["4111 1111 1111 1111", "[CARD_1]"],
  [vi ? "viết lại đoạn này" : "rewrite this part"],
];
const LANES = [-0.12, Math.PI + 0.3, 0.34, Math.PI - 0.12, -0.42, Math.PI - 0.42];
let W = 0, H = 0, cx = 0, cy = 0, R = 0, tall = false, ink = {}, last = 0, clock = 6, next = 0, count = 0, frame = 0, seen = true;
let moving = [], hits = [];

function measure() {
  const scale = Math.min(devicePixelRatio || 1, 2);
  W = hero.clientWidth; H = hero.clientHeight;
  canvas.width = W * scale; canvas.height = H * scale;
  ctx.setTransform(scale, 0, 0, scale, 0, 0);
  tall = narrow.matches;
  cx = W / 2;
  if (tall) { R = Math.max(W * 0.62, H * 0.5); cy = H - 104 - R; } else { R = Math.min(Math.max(W * 0.36, 410), 450); cy = H / 2; }
  const css = getComputedStyle(document.documentElement);
  for (const name of ["line", "muted", "strong", "accent", "accent-soft", "warm", "warm-text", "warm-soft", "bg"]) ink[name] = css.getPropertyValue(`--${name}`).trim();
}

function ring(r, turn, ticks, dash) {
  ctx.setLineDash(dash);
  ctx.lineDashOffset = -turn * r;
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.stroke();
  ctx.setLineDash([]);
  for (let i = 0; i < ticks; i += 1) {
    const a = turn + (i / ticks) * Math.PI * 2;
    ctx.beginPath();
    ctx.moveTo(cx + Math.cos(a) * (r - 5), cy + Math.sin(a) * (r - 5));
    ctx.lineTo(cx + Math.cos(a) * (r + 5), cy + Math.sin(a) * (r + 5));
    ctx.stroke();
  }
}

function word(text, x, y, fore, back, alpha) {
  const w = ctx.measureText(text).width + 12;
  ctx.globalAlpha = alpha;
  ctx.fillStyle = back; ctx.fillRect(x - w / 2, y - 11, w, 22);
  ctx.fillStyle = fore; ctx.fillText(text, x, y + 0.5);
  ctx.globalAlpha = 1;
}

function draw() {
  const local = switches[0]?.checked;
  ctx.clearRect(0, 0, W, H);
  ctx.lineWidth = 1; ctx.strokeStyle = ink.line;
  ring(R * 0.42, clock * 0.05, 12, []);
  ring(R * 0.72, -clock * 0.035, 20, []);
  for (const [i, k] of [1.3, 1.64, 2.04, 2.5].entries()) ring(R * k, clock * (i % 2 ? -0.02 : 0.025), 0, [6, 8]);
  ctx.strokeStyle = local ? "#15803d" : ink.accent;
  ctx.lineWidth = local ? 3 : 1.5;
  ring(R, clock * 0.02, 36, []);
  for (const hit of hits) {
    const age = (clock - hit.at) / 0.9;
    ctx.globalAlpha = 1 - age; ctx.lineWidth = 6; ctx.strokeStyle = hit.stop ? "#15803d" : ink.warm;
    ctx.beginPath(); ctx.arc(cx, cy, R, hit.a - 0.05 - age * 0.16, hit.a + 0.05 + age * 0.16); ctx.stroke();
  }
  ctx.globalAlpha = 1;
  ctx.font = `500 13px ${getComputedStyle(canvas).getPropertyValue("--mono")}`;
  ctx.textAlign = "center"; ctx.textBaseline = "middle";
  for (const m of moving) {
    const out = m.r > R;
    const end = tall ? R + 96 : Math.max(R * 1.5, W / 2 - 60);
    const alpha = m.stopped ? Math.max(0, 1 - (clock - m.stopped) / 1.2) : Math.min(1, (m.r - m.from) / 26, Math.max(0, (end - m.r) / 50));
    const [plain, masked] = m.words;
    word(out && masked ? masked : plain, cx + Math.cos(m.a) * m.r, cy + Math.sin(m.a) * m.r,
      out ? (masked ? ink["warm-text"] : ink.muted) : (masked ? ink.accent : ink.muted),
      out ? (masked ? ink["warm-soft"] : ink.bg) : (masked ? ink["accent-soft"] : ink.bg), alpha);
    m.done = m.stopped ? alpha === 0 : m.r > end;
  }
}

function spawn(r) {
  const spread = Math.min(0.3, 90 / R);
  const a = tall ? Math.PI / 2 + [-spread, spread, 0][count % 3] : LANES[count % LANES.length];
  const from = R - (tall ? 62 : 50);
  moving.push({ a, from, r: r ?? from, words: WORDS[(count + Math.floor(count / WORDS.length)) % WORDS.length] });
  count += 1;
}

function step(time) {
  frame = 0;
  const dt = Math.min(0.05, (time - last) / 1000 || 0);
  last = time; clock += dt;
  if (clock > next) { spawn(); next = clock + (tall ? 2.2 : 1.5); }
  for (const m of moving) {
    if (m.stopped) continue;
    const before = m.r;
    m.r += dt * (tall ? 26 : 38);
    if (before < R - 14 && m.r >= R - 14 && switches[0]?.checked) { m.stopped = clock; hits.push({ a: m.a, at: clock, stop: true }); }
    else if (before <= R && m.r > R && m.words[1]) hits.push({ a: m.a, at: clock });
  }
  hits = hits.filter((hit) => clock - hit.at < 0.9);
  draw();
  moving = moving.filter((m) => !m.done);
  run();
}
const run = () => { if (!frame && seen && !still.matches) frame = requestAnimationFrame(step); };

/* Without motion: one picture, with some words inside and some already masked outside. */
function start() {
  moving = []; hits = []; count = 0; next = clock;
  measure();
  for (const extra of tall ? [70, -30] : [150, -34, 90, 40, -40]) spawn(R + extra);
  draw(); run();
}
start();
document.fonts?.ready.then(draw);
new ResizeObserver(() => { if (hero.clientWidth !== W || hero.clientHeight !== H) start(); }).observe(hero);
new IntersectionObserver(([entry]) => { seen = entry.isIntersecting; run(); }).observe(hero);
still.addEventListener("change", start);
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => { measure(); draw(); });
for (const input of switches) input.addEventListener("change", draw);
