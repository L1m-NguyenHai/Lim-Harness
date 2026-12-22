// Builds the diagram panel's script (src/panel.ts and mermaid) into one classic script, panel.js,
// that the sandboxed panel page loads from its own package, and NOTICES.txt with its licenses.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const here = fileURLToPath(new URL(".", import.meta.url));
const mermaid = fileURLToPath(new URL("../../node_modules/mermaid/", import.meta.url));
const { version } = JSON.parse(readFileSync(`${mermaid}package.json`, "utf8")) as { version: string };
const license = readFileSync(`${mermaid}LICENSE`, "utf8");

const NOTICE = `/*! Diagram panel of Open Harness. Bundles mermaid ${version} — Copyright (c) 2014 - 2026
 * Knut Sveidqvist — MIT License. Full texts, with mermaid's own notices: NOTICES.txt */`;

export default defineConfig({
  root: here,
  publicDir: false,
  // After minification, which drops comments.
  plugins: [{
    name: "license-notice",
    generateBundle(_, bundle) {
      for (const file of Object.values(bundle)) if (file.type === "chunk") file.code = `${NOTICE}\n${file.code}`;
      this.emitFile({ type: "asset", fileName: "NOTICES.txt", source: `mermaid ${version}\n\n${license}\n\n${readFileSync(`${mermaid}THIRD_PARTY_NOTICES`, "utf8")}` });
    },
  }],
  build: {
    outDir: here,
    emptyOutDir: false,
    copyPublicDir: false,
    lib: { entry: `${here}src/panel.ts`, formats: ["iife"], name: "DiagramPanel", fileName: () => "panel.js" },
    rolldownOptions: { output: { codeSplitting: false } },
    minify: true,
    sourcemap: false,
  },
});
