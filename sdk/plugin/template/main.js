// @ts-check
/// <reference path="../harness-plugin.d.ts" />
// Example plugin for Open Harness (Plugin API v1). Start a new one with:
//   open-harness plugins new <id>
// then: open-harness plugins validate <dir>, plugins pack <dir>, plugins install <zip>.

const API = "https://api.github.com";

/** @param {string} repo */
function fullName(repo) {
  const value = String(repo || "").trim();
  const owner = host.config.get("owner");
  const name = value.includes("/") ? value : owner ? `${owner}/${value}` : "";
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(name)) {
    throw new Error("Nhập repo dạng chủ/tên, hoặc đặt chủ repo mặc định trong cài đặt.");
  }
  return name;
}

/** @type {StatusExport} */
export function status() {
  const notes = host.config.get("notes") || [];
  return { connected: true, notes: notes.length };
}

/** @type {ActionExport} */
export function action(id) {
  if (id !== "connect") throw new Error("Hành động không hỗ trợ: " + id);
  const meta = host.http.json(API + "/rate_limit", { headers: { Accept: "application/vnd.github+json" } });
  return `Kết nối được GitHub. Còn ${meta.rate.remaining} lượt gọi trong giờ này.`;
}

/** @type {ValidateExport} */
export function validate(name, args) {
  if (name === "example_note" && (!args.text || String(args.text).length > 500)) {
    throw new Error("Ghi chú cần từ 1 đến 500 ký tự.");
  }
}

/** @type {ToolExport} */
export function tool(name, args) {
  if (name === "example_repo") {
    const repo = fullName(args.repo);
    const info = host.http.json(`${API}/repos/${repo}`, { headers: { Accept: "application/vnd.github+json" } });
    return {
      text: `${info.full_name}: ${info.description || "(không có mô tả)"} · ${info.stargazers_count} sao · nhánh ${info.default_branch}`,
      url: info.html_url,
    };
  }
  if (name === "example_note") {
    const notes = host.config.get("notes") || [];
    notes.push({ text: String(args.text), at: new Date().toISOString() });
    host.config.set("notes", notes.slice(-50));
    return `Đã lưu ghi chú (${notes.length} ghi chú).`;
  }
  throw new Error("Tool không có trong plugin: " + name);
}
