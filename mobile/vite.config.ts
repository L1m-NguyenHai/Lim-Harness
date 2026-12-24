// Builds the phone client into dist-mobile/, which Open Harness Server serves at "/".
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { createFakeServer } from "./dev-server.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
const out = fileURLToPath(new URL("../dist-mobile/", import.meta.url));

/** Writes sw.js after the build, with the exact list of files and a version taken from their contents. */
const serviceWorker = (): Plugin => ({
  name: "service-worker",
  apply: "build",
  writeBundle() {
    const files = readdirSync(out, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile() && entry.name !== "sw.js")
      .map((entry) => relative(out, join(entry.parentPath, entry.name)).replaceAll("\\", "/"))
      // Alphabets the interface does not use are left to the network.
      .filter((name) => !/cyrillic|symbols2/.test(name))
      .sort();
    const source = readFileSync(join(here, "sw.js"), "utf8");
    const hash = createHash("sha256").update(source);
    for (const name of files) hash.update(name).update(readFileSync(join(out, name)));
    const urls = files.map((name) => name === "index.html" ? "/" : `/${name}`);
    writeFileSync(join(out, "sw.js"), source
      .replace('"__VERSION__"', JSON.stringify(hash.digest("hex").slice(0, 16)))
      .replace('["__FILES__"]', JSON.stringify(urls)));
  },
});

/** `npm run dev:mobile` answers /api with the scripted server, so no model is needed. */
const fakeApi = (): Plugin => ({
  name: "fake-api",
  apply: "serve",
  configureServer(server) {
    const fake = createFakeServer();
    server.middlewares.use((request, response, next) => {
      if (request.url?.startsWith("/api/")) void fake.handle(request, response);
      else next();
    });
  },
});

export default defineConfig({
  root: here,
  cacheDir: join(here, ".vite"),
  plugins: [react(), fakeApi(), serviceWorker()],
  clearScreen: false,
  server: { port: 1430, strictPort: true, host: "127.0.0.1", fs: { allow: [fileURLToPath(new URL("../", import.meta.url))] } },
  // Nothing is inlined: the server's policy allows files from its own address only.
  build: { target: ["es2022", "safari16.4"], outDir: out, emptyOutDir: true, assetsInlineLimit: 0, modulePreload: { polyfill: false } },
});
