// Jira Cloud plugin for Open Harness (Plugin API v1).
// Ported from the built-in connector: 3LO through a person-run relay
// (tools/jira-oauth-relay), issue read with ADF to text, comments as ADF.

const ATLASSIAN = "https://api.atlassian.com";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";

const validId = (value) => typeof value === "string" && /^[A-Za-z0-9_-]{1,160}$/.test(value);
const nowSeconds = () => Math.floor(Date.now() / 1000);
const clip = (text, limit) => (text.length > limit ? text.slice(0, limit) : text);

function parseTokens(value, oldRefresh) {
  if (!value || !value.access_token) throw new Error("Relay Jira không trả access token.");
  if (!(value.expires_in > 0)) throw new Error("Token Jira thiếu thời hạn.");
  return {
    access: value.access_token,
    refresh: value.refresh_token || oldRefresh || null,
    expires: nowSeconds() + value.expires_in,
  };
}

function session() {
  const raw = host.secrets.get("session");
  if (!raw) throw new Error("Hãy đăng nhập Jira trong cài đặt plugin.");
  let current = JSON.parse(raw);
  if (current.expires && current.expires <= nowSeconds() + 45) {
    if (!current.refresh) throw new Error("Phiên Jira hết hạn. Hãy đăng nhập lại.");
    const value = host.oauth.relayPost({ setting: "relay", path: "/oauth/refresh", body: { refreshToken: current.refresh } });
    current = parseTokens(value, current.refresh);
    host.secrets.set("session", JSON.stringify(current));
  }
  return current;
}

const auth = (access) => ({ Authorization: "Bearer " + (access || session().access) });
const api = (path, options = {}) => host.http.json(ATLASSIAN + path, { ...options, headers: { ...auth(), ...(options.headers || {}) } });
const base = (site) => `/ex/jira/${site}/rest/api/3`;

function sites(access) {
  const list = host.http.json(`${ATLASSIAN}/oauth/token/accessible-resources`, { headers: auth(access) });
  if (!Array.isArray(list)) throw new Error("Không đọc được danh sách Jira site.");
  return list.filter((site) => validId(site.id));
}

function pickSite(wanted) {
  const list = sites();
  if (!list.length) throw new Error("Chưa có Jira site được cấp quyền.");
  if (!wanted) {
    if (list.length === 1) return list[0];
    throw new Error("Có nhiều Jira site, hãy chọn một: " + list.map((site) => site.name).join(", "));
  }
  const needle = String(wanted).toLowerCase();
  const site = list.find(
    (item) => item.id === wanted || String(item.name).toLowerCase() === needle || String(item.url).toLowerCase().includes(needle),
  );
  if (!site) throw new Error("Tài khoản chưa được cấp quyền với Jira site này.");
  return site;
}

function issueKey(value) {
  const key = String(value || "").toUpperCase();
  if (!/^[A-Z][A-Z0-9_]*-[0-9]+$/.test(key)) throw new Error("Nhập mã issue Jira hiện tại, ví dụ DEMO-123.");
  return key;
}

function issue(site, key) {
  const value = api(`${base(site.id)}/issue/${key}?fields=${encodeURIComponent("summary,description,status,project")}`);
  if (value.key !== key) throw new Error("Issue đã đổi mã. Kiểm tra lại mã issue.");
  return value;
}

function adfText(node, out, depth) {
  if (!node || depth >= 32 || out.length >= 12000) return out;
  if (typeof node.text === "string") out += node.text;
  if (["hardBreak", "paragraph", "heading", "listItem"].includes(node.type)) out += "\n";
  for (const child of Array.isArray(node.content) ? node.content : []) out = adfText(child, out, depth + 1);
  return out;
}

export function status() {
  const account = host.config.get("account");
  return account ? { connected: true, account } : { connected: false };
}

export function action(id) {
  if (id === "disconnect") {
    host.secrets.delete("session");
    host.config.set("account", null);
    return "Đã ngắt kết nối Jira.";
  }
  const tokens = parseTokens(host.oauth.relayLogin({ setting: "relay", callbackPath: "/oauth/jira/callback" }), null);
  const list = sites(tokens.access);
  if (!list.length) throw new Error("Chưa có Jira site được cấp quyền.");
  const me = host.http.json(`${ATLASSIAN}${base(list[0].id)}/myself`, { headers: auth(tokens.access) });
  if (!me.accountId || !me.displayName) throw new Error("Không xác minh được tài khoản Jira.");
  host.secrets.set("session", JSON.stringify(tokens));
  host.config.set("account", me.displayName);
  return `Đã kết nối Jira: ${me.displayName} (${list.map((site) => site.name).join(", ")}).`;
}

export function validate(name, args) {
  if (name !== "jira_comment") return;
  issueKey(args.issue);
  if (typeof args.body !== "string" || !args.body.trim() || args.body.length > 40000) {
    throw new Error("Nhập nội dung bình luận.");
  }
}

export function tool(name, args) {
  if (name === "jira_read") {
    const key = issueKey(args.issue);
    const site = pickSite(args.site);
    const value = issue(site, key);
    const fields = value.fields || {};
    const text = `${value.key} · ${fields.summary || ""}\nTrạng thái: ${(fields.status && fields.status.name) || ""}\n`;
    return clip(adfText(fields.description, text, 0), 12000);
  }
  if (name === "jira_comment") {
    validate(name, args);
    const key = issueKey(args.issue);
    const site = pickSite(args.site);
    const origin = /^https:\/\/[A-Za-z0-9.-]+\.atlassian\.net/.exec(String(site.url || ""));
    if (!origin) throw new Error("Không xác minh được Jira Cloud site của issue.");
    issue(site, key);
    const content = args.body.split("\n").map((line) => ({
      type: "paragraph",
      content: line ? [{ type: "text", text: line }] : [],
    }));
    const comment = api(`${base(site.id)}/issue/${key}/comment`, {
      method: "POST",
      write: true,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ body: { version: 1, type: "doc", content } }),
    });
    if (!comment || !/^[0-9]+$/.test(String(comment.id || ""))) throw new Error(UNKNOWN);
    return { text: `Đã bình luận vào ${key}.`, url: `${origin[0]}/browse/${key}?focusedCommentId=${comment.id}` };
  }
  throw new Error(`Không có tool ${name}.`);
}
