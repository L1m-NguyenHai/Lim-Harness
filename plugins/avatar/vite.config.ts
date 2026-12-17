// Builds the avatar panel's script (src/panel.ts, three.js and three-vrm) into one classic
// script, panel.js, that the sandboxed panel page loads from its own package.
import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));

// The bundled libraries are MIT-licensed; their notices travel with the built file.
const LICENSES = `/*! Avatar panel of Open Harness. Bundles:
 * three.js 0.187.0 — Copyright © 2010-2026 three.js authors — MIT License
 * @pixiv/three-vrm 3.6.1 — Copyright (c) 2019-2026 pixiv Inc. — MIT License
 * Full license texts: https://github.com/mrdoob/three.js/blob/dev/LICENSE,
 * https://github.com/pixiv/three-vrm/blob/dev/LICENSE */`;

export default defineConfig({
  root: here,
  publicDir: false,
  // After minification, which drops comments.
  plugins: [{
    name: "license-notice",
    generateBundle(_, bundle) {
      for (const file of Object.values(bundle)) if (file.type === "chunk") file.code = `${LICENSES}\n${file.code}`;
    },
  }],
  build: {
    outDir: here,
    emptyOutDir: false,
    copyPublicDir: false,
    lib: { entry: `${here}src/panel.ts`, formats: ["iife"], name: "AvatarPanel", fileName: () => "panel.js" },
    minify: true,
    sourcemap: false,
  },
});
