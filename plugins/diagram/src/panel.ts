// Diagram panel: draws the mermaid blocks of the answers. Built to ../panel.js (npm run build:diagram).
//
// It runs in the app's plugin panel sandbox (src-tauri/src/panels.rs): no network, no Tauri. The app
// sends the answer while it streams ("harness:turn") and a block the person opened ("harness:code");
// a drawing is saved through the app ("harness:saveFile"), where the person picks the place.
import mermaid from "mermaid";
import { mermaidBlocks, repair } from "./blocks";

type Message =
  | { type: "harness:hello"; theme: string; language?: string }
  | { type: "harness:theme"; theme: string }
  | { type: "harness:turn"; phase: "start" | "delta" | "end"; text?: string }
  | { type: "harness:code"; language: string; code: string }
  | { type: "harness:saved"; name: string; saved: boolean; error?: string };

const words = {
  vi: {
    empty: "Chưa có sơ đồ.", how: "Nhờ model vẽ, ví dụ \"vẽ lưu đồ đăng nhập\", hoặc bấm nút mở sơ đồ dưới một khối mã mermaid trong câu trả lời.",
    fit: "Vừa khung", source: "Mã", previous: "Sơ đồ trước", next: "Sơ đồ sau", smaller: "Thu nhỏ", larger: "Phóng to",
    stage: "Sơ đồ. Kéo để di chuyển, lăn chuột để phóng to; bàn phím: mũi tên, + và -, 0 để vừa khung.",
    code: "Mã Mermaid của sơ đồ", svg: "Lưu tệp SVG", png: "Lưu tệp PNG", drawing: "Model đang viết sơ đồ…",
    broken: "Mã sơ đồ có lỗi, sửa trong ô Mã hoặc nhờ model sửa:\n", saved: "Đã lưu {0}.", large: "Sơ đồ quá lớn để lưu PNG; hãy lưu SVG.", file: "so-do",
  },
  en: {
    empty: "No diagram yet.", how: "Ask the model for one, such as \"draw a sign-in flowchart\", or select the diagram button under a mermaid code block in an answer.",
    fit: "Fit", source: "Code", previous: "Previous diagram", next: "Next diagram", smaller: "Zoom out", larger: "Zoom in",
    stage: "Diagram. Drag to move, scroll to zoom; keyboard: arrows, + and -, 0 to fit.",
    code: "Mermaid code of the diagram", svg: "Save an SVG file", png: "Save a PNG file", drawing: "The model is writing the diagram…",
    broken: "The diagram's code has an error. Fix it under Code, or ask the model to:\n", saved: "Saved {0}.", large: "The diagram is too large for a PNG; save an SVG instead.", file: "diagram",
  },
};
const KEPT = 30;
const byId = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const stage = byId("stage"), drawing = byId("drawing"), empty = byId("empty"), count = byId("count"), status = byId("status");
const code = byId<HTMLTextAreaElement>("code");
const button = (id: string) => byId<HTMLButtonElement>(id);

let text = words.vi;
let theme = "light";
/** The diagrams of this window, oldest first, and the one on screen. */
let diagrams: string[] = [];
let shown = -1;
/** The answer being written, and how many diagrams there were before it. */
let answer = "", before = 0, live = false;
let view = { x: 0, y: 0, scale: 1 };
let size = { width: 0, height: 0 };
let moved = false;
let drawn = "", serial = 0;

const post = (data: Record<string, unknown>) => window.parent.postMessage(data, "*");

function say(message: string, error = false) {
  status.textContent = message;
  status.hidden = !message;
  status.classList.toggle("error", error);
}

function place() {
  drawing.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.scale})`;
}

function fit() {
  if (!size.width) return;
  const { clientWidth: width, clientHeight: height } = stage;
  const scale = Math.min((width - 24) / size.width, (height - 24) / size.height, 1.5);
  view = { scale: Math.max(scale, 0.05), x: 0, y: 0 };
  view.x = (width - size.width * view.scale) / 2;
  view.y = (height - size.height * view.scale) / 2;
  moved = false;
  place();
}

function zoom(factor: number, x = stage.clientWidth / 2, y = stage.clientHeight / 2) {
  const scale = Math.min(8, Math.max(0.05, view.scale * factor));
  view = { scale, x: x - (x - view.x) * (scale / view.scale), y: y - (y - view.y) * (scale / view.scale) };
  moved = true;
  place();
}

function setup() {
  // Mermaid 13 writes labels as plain SVG text, so a saved file opens anywhere and a PNG can be made of it.
  mermaid.initialize({
    startOnLoad: false, securityLevel: "strict", theme: theme === "dark" ? "dark" : "default",
    fontFamily: "\"Segoe UI\", Arial, sans-serif", suppressErrorRendering: true,
  });
}

async function render(source: string): Promise<{ svg: string; width: number; height: number }> {
  const draw = (code: string) => mermaid.render(`diagram-${++serial}`, code);
  const { svg } = await draw(source).catch((error: unknown) => {
    // The error shown is about the code as written, not about the mended one.
    const mended = repair(source);
    if (mended === source) throw error;
    return draw(mended).catch(() => { throw error; });
  });
  const box = svg.match(/viewBox="([\d.\s-]+)"/)?.[1].trim().split(/\s+/).map(Number) ?? [];
  const width = Math.max(1, box[2] || 600), height = Math.max(1, box[3] || 400);
  // A fixed size instead of "100%", so zooming and saving are exact.
  const sized = svg.replace(/^<svg([^>]*)>/, (_, attributes: string) =>
    `<svg${attributes.replace(/\s(width|height)="[^"]*"/g, "")} width="${width}" height="${height}">`);
  return { svg: sized, width, height };
}

function controls() {
  const any = shown >= 0;
  empty.hidden = any;
  drawing.hidden = !any;
  count.textContent = any ? `${shown + 1}/${diagrams.length}` : "";
  button("previous").disabled = shown <= 0;
  button("next").disabled = shown >= diagrams.length - 1;
  for (const id of ["smaller", "larger", "fit", "source", "svg", "png"]) button(id).disabled = !any;
}

let busy = false, again = false;
/** Draws the diagram on screen; calls while it works are folded into one more pass. */
async function draw() {
  if (busy) { again = true; return; }
  busy = true;
  do {
    again = false;
    const source = diagrams[shown];
    controls();
    if (source === undefined) { drawn = ""; drawing.replaceChildren(); say(""); continue; }
    if (document.activeElement !== code) code.value = source;
    const key = `${theme}\n${source}`;
    if (key === drawn) continue;
    // Only the last block of an answer being written may be unfinished.
    const partial = live && shown === diagrams.length - 1 && mermaidBlocks(answer).at(-1)?.done === false;
    try {
      const result = await render(source);
      drawing.innerHTML = result.svg;
      size = result;
      drawn = key;
      say(partial ? text.drawing : "");
      if (!moved) fit();
    } catch (error) {
      document.querySelectorAll(`[id^="ddiagram-"]`).forEach((node) => node.remove());
      if (partial) { say(text.drawing); continue; }
      drawn = "";
      drawing.replaceChildren();
      size = { width: 0, height: 0 };
      say(text.broken + (error instanceof Error ? error.message : String(error)), true);
    }
  } while (again);
  busy = false;
}

function show(index: number) {
  if (index !== shown) moved = false;
  shown = index;
  void draw();
}

function add(source: string) {
  const known = diagrams.indexOf(source);
  if (known >= 0) { show(known); return; }
  diagrams = [...diagrams, source].slice(-KEPT);
  show(diagrams.length - 1);
}

let timer = 0;
function follow() {
  timer = 0;
  const found = mermaidBlocks(answer).map((block) => block.code);
  if (!found.length) return;
  const watching = shown >= before || shown < 0 || shown === before - 1;
  diagrams = [...diagrams.slice(0, before), ...found];
  if (diagrams.length > KEPT) {
    const extra = diagrams.length - KEPT;
    diagrams = diagrams.slice(extra);
    before = Math.max(0, before - extra);
    shown = Math.max(0, shown - extra);
  }
  // Stay on an older diagram the person went back to.
  if (watching) show(diagrams.length - 1); else controls();
}

function turn(phase: "start" | "delta" | "end", delta = "") {
  if (phase === "start") { answer = ""; before = diagrams.length; live = true; }
  if (phase === "delta" && live) {
    answer += delta;
    if (!timer) timer = window.setTimeout(follow, 250);
  }
  if (phase === "end" && live) {
    window.clearTimeout(timer);
    live = false;
    drawn = "";
    follow();
  }
}

function base64(bytes: Uint8Array) {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

async function save(kind: "svg" | "png") {
  if (shown < 0) return;
  const name = `${text.file}-${shown + 1}.${kind}`;
  try {
    const { svg, width, height } = await render(diagrams[shown]);
    if (kind === "svg") {
      post({ type: "harness:saveFile", name, data: base64(new TextEncoder().encode(svg)) });
      return;
    }
    // Twice the size, sharp enough for a slide or a report, within what a canvas can hold.
    const scale = Math.min(2, 8000 / Math.max(width, height));
    if (scale < 0.5) { say(text.large, true); return; }
    const image = new Image();
    image.src = `data:image/svg+xml;base64,${base64(new TextEncoder().encode(svg))}`;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = Math.ceil(width * scale);
    canvas.height = Math.ceil(height * scale);
    const paint = canvas.getContext("2d") as CanvasRenderingContext2D;
    paint.fillStyle = getComputedStyle(document.body).backgroundColor;
    paint.fillRect(0, 0, canvas.width, canvas.height);
    paint.drawImage(image, 0, 0, canvas.width, canvas.height);
    post({ type: "harness:saveFile", name, data: canvas.toDataURL("image/png").split(",")[1] });
  } catch (error) {
    say(text.broken + (error instanceof Error ? error.message : String(error)), true);
  }
}

function language(name?: string) {
  text = name === "en" ? words.en : words.vi;
  document.documentElement.lang = name === "en" ? "en" : "vi";
  empty.replaceChildren(...[text.empty, text.how].map((line) => Object.assign(document.createElement("p"), { textContent: line })));
  button("fit").textContent = text.fit;
  button("source").textContent = text.source;
  for (const id of ["previous", "next", "smaller", "larger", "svg", "png"] as const) {
    button(id).title = text[id];
    button(id).setAttribute("aria-label", text[id]);
  }
  stage.setAttribute("aria-label", text.stage);
  code.setAttribute("aria-label", text.code);
}

function look(name: string) {
  theme = name === "dark" ? "dark" : "light";
  document.body.classList.toggle("dark", theme === "dark");
  setup();
  void draw();
}

window.addEventListener("message", (event: MessageEvent<Message>) => {
  if (event.source !== window.parent) return;
  const message = event.data;
  if (message.type === "harness:hello") { language(message.language); look(message.theme); }
  else if (message.type === "harness:theme") look(message.theme);
  else if (message.type === "harness:turn") turn(message.phase, message.text);
  else if (message.type === "harness:code" && message.code.trim()) add(message.code.trim());
  else if (message.type === "harness:saved") {
    if (message.error) say(message.error, true);
    else if (message.saved) say(text.saved.replace("{0}", message.name));
  }
});

button("previous").onclick = () => show(shown - 1);
button("next").onclick = () => show(shown + 1);
button("smaller").onclick = () => zoom(1 / 1.25);
button("larger").onclick = () => zoom(1.25);
button("fit").onclick = fit;
button("svg").onclick = () => void save("svg");
button("png").onclick = () => void save("png");
button("source").onclick = () => {
  code.hidden = !code.hidden;
  button("source").setAttribute("aria-pressed", String(!code.hidden));
  if (!moved) fit();
};
let typing = 0;
code.oninput = () => {
  window.clearTimeout(typing);
  typing = window.setTimeout(() => {
    if (shown < 0) return;
    diagrams[shown] = code.value;
    void draw();
  }, 300);
};
stage.addEventListener("wheel", (event) => {
  event.preventDefault();
  const box = stage.getBoundingClientRect();
  zoom(Math.exp(-event.deltaY / 400), event.clientX - box.left, event.clientY - box.top);
}, { passive: false });
stage.addEventListener("pointerdown", (event) => { stage.setPointerCapture(event.pointerId); stage.classList.add("moving"); });
stage.addEventListener("pointermove", (event) => {
  if (!stage.hasPointerCapture(event.pointerId)) return;
  view.x += event.movementX;
  view.y += event.movementY;
  moved = true;
  place();
});
for (const type of ["pointerup", "pointercancel"] as const) stage.addEventListener(type, () => stage.classList.remove("moving"));
stage.addEventListener("keydown", (event) => {
  const step: Record<string, [number, number]> = { ArrowLeft: [40, 0], ArrowRight: [-40, 0], ArrowUp: [0, 40], ArrowDown: [0, -40] };
  if (step[event.key]) { view.x += step[event.key][0]; view.y += step[event.key][1]; moved = true; place(); }
  else if (event.key === "+" || event.key === "=") zoom(1.25);
  else if (event.key === "-") zoom(1 / 1.25);
  else if (event.key === "0") fit();
  else return;
  event.preventDefault();
});
new ResizeObserver(() => { if (!moved) fit(); }).observe(stage);

language();
setup();
controls();
post({ type: "harness:ready" });
