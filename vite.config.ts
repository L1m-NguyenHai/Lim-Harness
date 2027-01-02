import { fileURLToPath } from "node:url";
import { defineConfig, normalizePath } from "vite";
import react from "@vitejs/plugin-react";

// Large folders the frontend never imports; watching them costs over 1 GB of RAM.
// Anchored to the project root so a checkout inside .claude/worktrees still hot-reloads.
const root = normalizePath(fileURLToPath(new URL(".", import.meta.url)));
const unwatched = [
  ".claude", ".local", "android", "artifacts", "crates/*/target", "dist", "dist-mobile",
  "reports", "research_notes", "target", "training", "video",
].map((dir) => `${root}${dir}/**`);

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Without this, the dependency scan crawls every HTML file in the repo.
  optimizeDeps: { entries: ["index.html"] },
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: { ignored: ["**/src-tauri/**", "**/odysseus/**", "**/.agents/**", ...unwatched] },
  },
  build: { target: "es2022" },
});
