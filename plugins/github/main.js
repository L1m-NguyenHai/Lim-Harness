// GitHub for Open Harness (Plugin API v1).
// Public repositories are read without an account (60 requests an hour for each network address);
// a token the person enters in the settings adds private repositories, writes and a higher limit.

const API = "https://api.github.com";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";
const MAX_BODY = 60000;

const clip = (text, limit) => (text.length > limit ? text.slice(0, limit).trimEnd() + "\n… (đã cắt bớt)" : text);
const day = (iso) => String(iso || "").slice(0, 10);
const line = (text) => String(text || "").replace(/\s+/g, " ").trim();

// ── Requests ────────────────────────────────────────────────────────────────

function minutesLeft(headers) {
  const wait = Number(headers["retry-after"]) || Number(headers["x-ratelimit-reset"]) - Date.now() / 1000;
  return wait > 0 ? Math.max(1, Math.ceil(wait / 60)) : 1;
}

function fail(reply, token, missing) {
  const { status, headers } = reply;
  let message = "";
  try {
    const said = JSON.parse(reply.body);
    // "Validation Failed" says nothing; the reason is in the list.
    message = line(said.errors?.map((error) => error.message).filter(Boolean).join(" ") || said.message);
  } catch { /* not JSON */ }
  if (status === 401) throw new Error("GitHub không nhận token này: token sai hoặc đã hết hạn. Tạo token mới và dán vào cài đặt plugin GitHub, hoặc xoá token để đọc repo công khai.");
  if (status === 429 || (status === 403 && (headers["x-ratelimit-remaining"] === "0" || headers["retry-after"] || /rate limit/i.test(message)))) {
    const advice = token ? "" : " Hoặc thêm token trong cài đặt plugin GitHub để có 5.000 lượt mỗi giờ.";
    throw new Error(`GitHub hết lượt gọi. Thử lại sau khoảng ${minutesLeft(headers)} phút.${advice}`);
  }
  if (status === 403) throw new Error("Token GitHub thiếu quyền cho việc này. Mở token trên GitHub, chọn đúng repo và thêm quyền còn thiếu.");
  if (status === 404) throw new Error(missing + (token ? " Nếu là repo riêng tư, kiểm tra token đã được cấp repo này." : " Nếu là repo riêng tư, thêm token trong cài đặt plugin GitHub."));
  if (status === 410) throw new Error("Repo này đã tắt mục issue, hoặc issue đã bị xoá.");
  if (status === 301 || status === 302 || status === 307 || status === 308) throw new Error("Repo đã đổi tên hoặc chuyển chủ. Dùng tên mới của repo.");
  if (status === 422) throw new Error(`GitHub không nhận yêu cầu này${message ? `: ${message}` : "."}`);
  if (status >= 500) throw new Error(`GitHub đang gặp sự cố (HTTP ${status}). Thử lại sau.`);
  throw new Error(`GitHub trả về HTTP ${status}.`);
}

function request(path, { missing = "Không tìm thấy nội dung này trên GitHub.", accept = "application/vnd.github+json", ...options } = {}) {
  const token = host.secrets.get("token");
  const headers = { Accept: accept, "X-GitHub-Api-Version": "2022-11-28" };
  if (token) headers.Authorization = "Bearer " + token.trim();
  if (options.body) headers["Content-Type"] = "application/json";
  const reply = host.http.fetch(API + path, { ...options, headers });
  if (!reply.ok) {
    if (options.write && reply.status >= 500) throw new Error(UNKNOWN);
    fail(reply, token, missing);
  }
  return reply;
}

function api(path, options) {
  const reply = request(path, options);
  try {
    return JSON.parse(reply.body);
  } catch {
    throw new Error(options?.write ? UNKNOWN : "GitHub trả dữ liệu không đọc được.");
  }
}

// ── Arguments ───────────────────────────────────────────────────────────────

/** `owner/repo` of a name or link; the default repository when nothing is given. */
function repoOf(args) {
  const given = line(args.repo) || line(host.config.get("repo"));
  if (!given) throw new Error("Chưa biết repo nào. Nêu repo dạng owner/repo, ví dụ tauri-apps/tauri, hoặc đặt Repo mặc định trong cài đặt plugin GitHub.");
  const match = given.replace(/^(?:https?:\/\/)?(?:www\.)?github\.com\//i, "").match(/^([A-Za-z0-9][A-Za-z0-9-]{0,38})\/([A-Za-z0-9._-]{1,100}?)(?:\.git)?(?:[/#?].*)?$/);
  if (!match || /^\.+$/.test(match[2])) throw new Error(`"${given.slice(0, 80)}" không phải tên repo. Viết dạng owner/repo, ví dụ tauri-apps/tauri.`);
  return `${match[1]}/${match[2]}`;
}

function numberOf(args) {
  const number = Number(String(args.number ?? "").replace(/^#/, ""));
  if (!Number.isInteger(number) || number < 1 || number > 1e9) throw new Error("Nhập số của issue hoặc pull request, ví dụ 42.");
  return number;
}

function bodyOf(args, what) {
  const body = typeof args.body === "string" ? args.body.trim() : "";
  if (!body) throw new Error(`Nhập nội dung ${what}.`);
  if (body.length > MAX_BODY) throw new Error(`Nội dung ${what} dài quá ${MAX_BODY} ký tự.`);
  return body;
}

// ── Reading ─────────────────────────────────────────────────────────────────

const noRepo = (repo) => `Không tìm thấy repo ${repo}.`;

function listing(items) {
  const sorted = [...items].sort((a, b) => (a.type === "dir" ? 0 : 1) - (b.type === "dir" ? 0 : 1) || (a.name < b.name ? -1 : 1));
  const names = sorted.slice(0, 80).map((item) => item.name + (item.type === "dir" ? "/" : ""));
  return names.join(", ") + (items.length > 80 ? ` … và ${items.length - 80} mục nữa` : "");
}

function readPath(repo, path, ref) {
  const at = path.split("/").filter((part) => part && part !== ".");
  if (at.includes("..")) throw new Error("Đường dẫn trong repo không hợp lệ.");
  const query = ref ? `?ref=${encodeURIComponent(ref)}` : "";
  const reply = request(`/repos/${repo}/contents/${at.map(encodeURIComponent).join("/")}${query}`, {
    accept: "application/vnd.github.raw+json",
    maxBytes: 200000,
    truncate: true,
    missing: `Không tìm thấy ${at.join("/") || "thư mục gốc"} trong ${repo}${ref ? ` ở ${ref}` : ""}.`,
  });
  const link = `https://github.com/${repo}/blob/${ref ? encodeURIComponent(ref) : "HEAD"}/${at.map(encodeURIComponent).join("/")}`;
  // Files come back raw; a folder is a JSON list, which a .json file is not labelled as.
  if (/^application\/json/.test(reply.headers["content-type"] || "")) {
    try {
      const items = JSON.parse(reply.body);
      if (Array.isArray(items)) return { text: `${repo}/${at.join("/")}\n${listing(items)}`, url: link.replace("/blob/", "/tree/") };
    } catch { /* a folder too large to list whole */ }
    throw new Error("Thư mục này quá lớn để liệt kê. Chọn thư mục con.");
  }
  if (reply.body.includes("\u0000")) throw new Error("Đây là tệp nhị phân, không đọc được dạng chữ.");
  return { text: `${repo}/${at.join("/")}\n\n${clip(reply.body, 14000)}`, url: link };
}

function readRepo(args) {
  const repo = repoOf(args);
  const path = line(args.path), ref = line(args.ref);
  if (path && path !== "/" && path !== ".") return readPath(repo, path, ref);
  const info = api(`/repos/${repo}`, { missing: noRepo(repo) });
  const query = ref ? `?ref=${encodeURIComponent(ref)}` : "";
  const optional = (run) => { try { return run(); } catch { return null; } };
  const files = optional(() => api(`/repos/${repo}/contents${query}`));
  const readme = optional(() => request(`/repos/${repo}/readme${query}`, { accept: "application/vnd.github.raw+json", maxBytes: 60000, truncate: true }).body);
  return {
    text: [
      `${info.full_name}${info.private ? " (riêng tư)" : ""}${info.archived ? " (đã lưu trữ)" : ""}`,
      line(info.description),
      `Ngôn ngữ: ${info.language || "không rõ"} · ${info.stargazers_count} sao · ${info.open_issues_count} issue và PR đang mở · giấy phép: ${info.license?.spdx_id || "không có"}`,
      `Nhánh chính: ${info.default_branch} · cập nhật mã lần cuối ${day(info.pushed_at)}`,
      Array.isArray(files) ? `Tệp: ${listing(files)}` : "",
      readme ? `README:\n${clip(prose(readme), 6000)}` : "Không có README.",
    ].filter(Boolean).join("\n"),
    url: `https://github.com/${repo}`,
  };
}

/** A README without its badges, pictures and HTML tags, which say nothing to a model. */
const prose = (text) => text.replace(/<!--[\s\S]*?-->/g, "").replace(/\[!\[[^\]]*\]\([^)]*\)\]\([^)]*\)|!\[[^\]]*\]\([^)]*\)/g, "")
  .replace(/<\/?(?:img|p|div|a|br|h[1-6]|picture|source|sub|sup|center|span|b|strong|em|i|table|thead|tbody|tr|td|th|details|summary)\b[^>]*>/gi, "").replace(/[ \t]+$/gm, "").replace(/\n{3,}/g, "\n\n").trim();

const stateOf = (item) => (item.pull_request?.merged_at || item.merged ? "đã gộp" : item.state === "open" ? (item.draft ? "bản nháp" : "đang mở") : "đã đóng");
const labels = (item) => (item.labels?.length ? ` [${item.labels.map((label) => label.name || label).join(", ")}]` : "");

function listIssues(args) {
  const repo = repoOf(args);
  const type = ["pr", "all"].includes(args.type) ? args.type : "issue";
  const state = ["closed", "all"].includes(args.state) ? args.state : "open";
  // Qualifiers in the words could widen the search to other repositories.
  const words = line(args.query).replace(/\b(?:repo|org|user|is|type|state):\S*/gi, " ").replace(/\s+/g, " ").trim().slice(0, 150);
  const query = [words, `repo:${repo}`, type === "all" ? "" : `is:${type}`, state === "all" ? "" : `is:${state}`].filter(Boolean).join(" ");
  // GitHub answers 422 to a search in a repository it does not show.
  let found;
  try {
    found = api(`/search/issues?q=${encodeURIComponent(query)}&per_page=15${words ? "" : "&sort=created&order=desc"}`);
  } catch (error) {
    if (/cannot be searched/i.test(error.message)) throw new Error(`${noRepo(repo)} Kiểm tra tên repo; repo riêng tư cần token trong cài đặt plugin GitHub.`);
    throw error;
  }
  const what = { issue: "issue", pr: "pull request", all: "issue hoặc pull request" }[type];
  if (!found.items?.length) return `${repo}: không có ${what} nào${words ? ` khớp "${words}"` : ""}${state === "open" ? " đang mở" : state === "closed" ? " đã đóng" : ""}.`;
  const rows = found.items.map((item) => `#${item.number} ${line(item.title)}${labels(item)}\n  ${item.pull_request ? "PR" : "Issue"} ${stateOf(item)} · ${item.user?.login || "?"} · ${day(item.created_at)} · ${item.comments} bình luận`);
  return { text: `${repo}: ${found.total_count} kết quả, hiện ${rows.length}\n${rows.join("\n")}`, url: `https://github.com/${repo}/issues?q=${encodeURIComponent(query.replace(`repo:${repo}`, "").replace(/\s+/g, " ").trim())}` };
}

const RESULTS = { success: "đạt", failure: "LỖI", cancelled: "đã huỷ", skipped: "bỏ qua", timed_out: "LỖI: quá giờ", neutral: "không tính", action_required: "chờ duyệt", startup_failure: "LỖI: không khởi chạy được", stale: "quá hạn" };
const result = (run) => (run.status === "completed" ? RESULTS[run.conclusion] || run.conclusion : run.status === "in_progress" ? "đang chạy" : "đang chờ");
const broken = (run) => ["failure", "timed_out", "startup_failure"].includes(run.conclusion);

function readIssue(args) {
  const repo = repoOf(args), number = numberOf(args);
  const item = api(`/repos/${repo}/issues/${number}`, { missing: `Không tìm thấy #${number} trong ${repo}.` });
  const out = [];
  let state = stateOf(item);
  if (item.pull_request) {
    const pull = api(`/repos/${repo}/pulls/${number}`);
    state = stateOf(pull);
    out.push(`Nhánh ${pull.head?.ref} → ${pull.base?.ref} · ${pull.commits} commit · ${pull.changed_files} tệp · +${pull.additions} −${pull.deletions}`);
    const files = api(`/repos/${repo}/pulls/${number}/files?per_page=40`);
    out.push(`Tệp đã sửa: ${files.map((file) => `${file.filename} (+${file.additions} −${file.deletions})`).join(", ")}${pull.changed_files > files.length ? ` … và ${pull.changed_files - files.length} tệp nữa` : ""}`);
    // The token may lack the permission for checks: the rest is still worth showing.
    try {
      const checks = api(`/repos/${repo}/commits/${pull.head.sha}/check-runs?per_page=50`).check_runs || [];
      const bad = checks.filter(broken);
      const running = checks.filter((check) => check.status !== "completed").length;
      out.push(!checks.length ? "CI: không có lượt kiểm tra nào." : `CI: ${checks.length} kiểm tra, ${bad.length} lỗi, ${running} đang chạy${bad.length ? ` · lỗi: ${bad.map((check) => check.name).join(", ")}` : ""}`);
    } catch (error) {
      out.push(`CI: chưa đọc được. ${error.message}`);
    }
  }
  out.unshift(`${item.pull_request ? "Pull request" : "Issue"} #${number} · ${line(item.title)}${labels(item)}`, `Trạng thái: ${state} · ${item.user?.login || "?"} tạo ngày ${day(item.created_at)}`);
  out.push(`Nội dung:\n${clip(item.body?.trim() || "(trống)", 7000)}`);
  if (item.comments) {
    // The last page holds the newest comments.
    const page = Math.ceil(item.comments / 20);
    const comments = api(`/repos/${repo}/issues/${number}/comments?per_page=20&page=${page}`);
    out.push(`Bình luận (${comments.length} mới nhất trong ${item.comments}):`);
    for (const comment of comments) out.push(`— ${comment.user?.login || "?"}, ${day(comment.created_at)}: ${clip((comment.body || "").trim(), 900)}`);
  }
  return { text: clip(out.join("\n"), 16000), url: `https://github.com/${repo}/${item.pull_request ? "pull" : "issues"}/${number}` };
}

function readCi(args) {
  const repo = repoOf(args), branch = line(args.branch);
  const { workflow_runs: runs = [] } = api(`/repos/${repo}/actions/runs?per_page=8${branch ? `&branch=${encodeURIComponent(branch)}` : ""}`, { missing: noRepo(repo) });
  if (!runs.length) return `${repo}: chưa có lượt CI nào${branch ? ` trên nhánh ${branch}` : ""}.`;
  const out = [`${repo}: ${runs.length} lượt CI gần nhất${branch ? ` trên nhánh ${branch}` : ""}`];
  for (const run of runs) out.push(`- ${result(run)} · ${run.name} #${run.run_number} · ${run.head_branch} · ${line(run.display_title)} · ${day(run.created_at)}`);
  const failed = runs.find(broken);
  if (failed) {
    const { jobs = [] } = api(`/repos/${repo}/actions/runs/${failed.id}/jobs?per_page=50`);
    out.push(`Lượt lỗi gần nhất (${failed.name} #${failed.run_number}):`);
    for (const job of jobs.filter(broken)) {
      const steps = (job.steps || []).filter(broken).map((step) => step.name);
      out.push(`- Job ${job.name}${steps.length ? `: lỗi ở bước ${steps.join(", ")}` : ""}`);
    }
    out.push(`Nhật ký: https://github.com/${repo}/actions/runs/${failed.id}`);
  }
  return { text: out.join("\n"), url: `https://github.com/${repo}/actions` };
}

// ── Writing ─────────────────────────────────────────────────────────────────

function write(path, payload, missing) {
  const made = api(path, { method: "POST", write: true, body: JSON.stringify(payload), missing });
  if (!/^https:\/\/github\.com\//.test(made?.html_url || "")) throw new Error(UNKNOWN);
  return made;
}

/** Checks everything that can be checked before the person is asked. */
export function validate(name, args) {
  if (name !== "github_create_issue" && name !== "github_comment") return;
  // The approval card names the repository from the arguments: a default may not hide behind it.
  if (!line(args.repo)) {
    const usual = line(host.config.get("repo"));
    throw new Error(`Nêu rõ repo sẽ ghi vào, dạng owner/repo.${usual ? ` Repo mặc định là ${usual}.` : ""}`);
  }
  repoOf(args);
  if (name === "github_comment") {
    numberOf(args);
    bodyOf(args, "bình luận");
  } else {
    const title = line(args.title);
    if (!title || title.length > 256) throw new Error("Tiêu đề issue cần từ 1 đến 256 ký tự.");
    bodyOf(args, "issue");
  }
  if (!host.secrets.get("token")) throw new Error("Tạo issue và bình luận cần token GitHub. Mở cài đặt plugin GitHub, dán token có quyền Issues: Read and write. Không dán token vào khung chat.");
}

export function action(id) {
  if (id !== "check") throw new Error(`Không có thao tác ${id}.`);
  const token = host.secrets.get("token");
  const { rate } = api("/rate_limit");
  const left = `Còn ${rate.remaining}/${rate.limit} lượt gọi trong giờ này.`;
  if (!token) return `Chưa có token: chỉ đọc được repo công khai. ${left}`;
  return `Token dùng được, thuộc tài khoản ${api("/user").login}. ${left}`;
}

export function tool(name, args) {
  if (name === "github_repo") return readRepo(args);
  if (name === "github_issues") return listIssues(args);
  if (name === "github_read") return readIssue(args);
  if (name === "github_ci") return readCi(args);
  if (name === "github_create_issue") {
    validate(name, args);
    const repo = repoOf(args);
    const made = write(`/repos/${repo}/issues`, { title: line(args.title), body: bodyOf(args, "issue") }, noRepo(repo));
    return { text: `Đã tạo issue #${made.number} trong ${repo}.`, url: made.html_url };
  }
  if (name === "github_comment") {
    validate(name, args);
    const repo = repoOf(args), number = numberOf(args);
    const made = write(`/repos/${repo}/issues/${number}/comments`, { body: bodyOf(args, "bình luận") }, `Không tìm thấy #${number} trong ${repo}.`);
    return { text: `Đã bình luận vào #${number} của ${repo}.`, url: made.html_url };
  }
  throw new Error(`Không có tool ${name}.`);
}
