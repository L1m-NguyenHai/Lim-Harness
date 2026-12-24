// Draws the app icons in mobile/public/ from docs/images/logo.svg with an installed Chromium
// browser. Run again only when the logo changes:
//   node mobile/make-icons.mjs "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const browser = process.argv[2];
if (!browser) throw new Error("Give the path of Edge, Chrome or Chromium.");
const logo = await readFile(new URL("../docs/images/logo.svg", import.meta.url), "utf8");
const work = await mkdtemp(join(tmpdir(), "oh-icons-"));
const child = spawn(browser, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${work}`, "--no-first-run", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
try {
  const address = await new Promise((resolve, reject) => {
    let log = "";
    child.stderr.on("data", (data) => { log += data; const found = /ws:\/\/\S+/.exec(log); if (found) resolve(found[0]); });
    child.on("exit", () => reject(new Error(log)));
  });
  const [page] = (await (await fetch(`http://${new URL(address).host}/json`)).json()).filter((target) => target.type === "page");
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve) => { socket.onopen = resolve; });
  // The mark takes `share` of the side; a round corner of 0 leaves the shaping to the phone.
  const draw = async (side, share, corner) => {
    const code = `(async () => {
      const image = new Image();
      image.src = "data:image/svg+xml;base64," + btoa(${JSON.stringify(logo)}.replace(/width="\\d+" height="\\d+"/, 'width="1024" height="1024"'));
      await image.decode();
      const canvas = Object.assign(document.createElement("canvas"), { width: ${side}, height: ${side} });
      const c = canvas.getContext("2d");
      c.fillStyle = "#ffffff"; c.beginPath(); c.roundRect(0, 0, ${side}, ${side}, ${side * corner}); c.fill();
      const size = ${side * share}, edge = (${side} - size) / 2;
      c.imageSmoothingQuality = "high"; c.drawImage(image, edge, edge, size, size);
      return canvas.toDataURL("image/png").split(",")[1];
    })()`;
    const reply = new Promise((resolve) => { socket.onmessage = (event) => resolve(JSON.parse(event.data)); });
    socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: code, awaitPromise: true, returnByValue: true } }));
    return Buffer.from((await reply).result.result.value, "base64");
  };
  for (const [name, side, share, corner] of [["icon-192", 192, 0.78, 0.22], ["icon-512", 512, 0.78, 0.22], ["icon-maskable-512", 512, 0.6, 0], ["apple-touch-icon", 180, 0.72, 0]]) {
    await writeFile(new URL(`public/${name}.png`, import.meta.url), await draw(side, share, corner));
  }
  const closed = new Promise((resolve) => child.on("exit", resolve));
  socket.send(JSON.stringify({ id: 2, method: "Browser.close" }));
  await closed;
} finally {
  child.kill();
  await rm(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
console.log("Icons written to mobile/public/");
