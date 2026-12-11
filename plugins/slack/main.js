// Slack plugin for Open Harness (Plugin API v1).
// Ported from the built-in connector: user-token OAuth with PKCE, public channels
// the account has joined, no mentions.

const API = "https://slack.com/api";
const TOKEN_URL = "https://slack.com/api/oauth.v2.access";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra kênh trước khi gửi lại.";

const validId = (value) => typeof value === "string" && /^[A-Za-z0-9_-]{1,160}$/.test(value);
const clip = (text, limit) => (text.length > limit ? text.slice(0, limit) : text);
const nowSeconds = () => Math.floor(Date.now() / 1000);

function clientId() {
  const value = (host.config.get("clientId") || "").trim();
  if (!/^[A-Za-z0-9_.-]{1,250}$/.test(value)) throw new Error("Nhập OAuth client ID của Slack app trong cài đặt plugin.");
  return value;
}

function slackError(value, write) {
  switch (value && value.error) {
    case "not_in_channel":
    case "missing_scope":
    case "channel_not_found":
    case "restricted_action":
      return "Tài khoản Slack thiếu quyền với kênh đã chọn.";
    case "invalid_auth":
    case "token_revoked":
    case "token_expired":
      return "Phiên Slack hết hạn. Hãy đăng nhập lại.";
    case "ratelimited":
      return "Slack đang giới hạn tần suất. Hãy thử lại sau.";
    default:
      return write ? UNKNOWN : "Slack từ chối yêu cầu.";
  }
}

// Slack puts the user token under authed_user when only user scopes are requested.
function parseTokens(value, oldRefresh) {
  if (!value || value.ok !== true) {
    switch (value && value.error) {
      case "invalid_client_id": throw new Error("Slack không nhận diện OAuth client ID.");
      case "bad_redirect_uri": throw new Error("Slack chưa đăng ký đúng callback hoặc chưa bật PKCE.");
      case "invalid_grant":
      case "invalid_code": throw new Error("Mã Slack đã hết hạn. Hãy đăng nhập lại.");
      default: throw new Error("Slack từ chối OAuth. Kiểm tra quyền user và PKCE.");
    }
  }
  const info = value.authed_user && typeof value.authed_user === "object" ? value.authed_user : value;
  const kind = String(info.token_type || "").toLowerCase();
  if (kind !== "user" && kind !== "bearer") throw new Error("Slack trả loại token không được hỗ trợ.");
  if (!info.access_token) throw new Error("Slack không trả access token.");
  return {
    access: info.access_token,
    refresh: info.refresh_token || oldRefresh || null,
    expires: info.expires_in > 0 ? nowSeconds() + info.expires_in : null,
  };
}

function session() {
  const raw = host.secrets.get("session");
  if (!raw) throw new Error("Hãy đăng nhập Slack trong cài đặt plugin.");
  let current = JSON.parse(raw);
  if (current.expires && current.expires <= nowSeconds() + 45) {
    if (!current.refresh) throw new Error("Phiên Slack hết hạn. Hãy đăng nhập lại.");
    const value = host.http.json(TOKEN_URL, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: host.form({ grant_type: "refresh_token", client_id: clientId(), refresh_token: current.refresh }),
    });
    current = parseTokens(value, current.refresh);
    host.secrets.set("session", JSON.stringify(current));
  }
  return current;
}

function call(method, params, write = false) {
  const access = session().access;
  const options = write
    ? {
        method: "POST",
        write: true,
        headers: { Authorization: "Bearer " + access, "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify(params),
      }
    : { headers: { Authorization: "Bearer " + access } };
  const query = write ? "" : "?" + host.form(params);
  const value = host.http.json(`${API}/${method}${query}`, options);
  if (!value || value.ok !== true) throw new Error(slackError(value, write));
  return value;
}

function channel(id) {
  if (!validId(id)) throw new Error("Nhập ID kênh Slack hợp lệ.");
  const info = call("conversations.info", { channel: id }).channel || {};
  if (info.is_channel !== true || info.is_private !== false || info.is_member !== true || info.is_archived === true) {
    throw new Error("Chọn kênh Slack công khai đang hoạt động mà tài khoản đã tham gia.");
  }
  return { id, name: "#" + info.name };
}

function checkText(text) {
  if (typeof text !== "string" || !text.trim() || text.length > 40000) throw new Error("Nhập nội dung tin nhắn.");
  const lower = text.toLowerCase();
  if (["@channel", "@here", "@everyone", "<!", "<@"].some((mention) => lower.includes(mention))) {
    throw new Error("Xóa mention trước khi gửi tin Slack.");
  }
}

export function status() {
  const account = host.config.get("account");
  return account ? { connected: true, account } : { connected: false };
}

export function action(id) {
  if (id === "disconnect") {
    host.secrets.delete("session");
    host.config.set("account", null);
    return "Đã ngắt kết nối Slack.";
  }
  const reply = host.oauth.pkce({
    authorizeUrl: "https://slack.com/oauth/v2/authorize",
    tokenUrl: TOKEN_URL,
    clientId: clientId(),
    params: { scope: "", user_scope: "channels:read,channels:history,chat:write" },
    redirectHost: "localhost",
    port: 48172,
    path: "/oauth/slack/callback",
  });
  const tokens = parseTokens(reply.tokens, null);
  host.secrets.set("session", JSON.stringify(tokens));
  const me = call("auth.test", {});
  if (!me.user_id || me.bot_id) {
    host.secrets.delete("session");
    throw new Error("Slack cần token người dùng, không phải token bot.");
  }
  host.config.set("account", `${me.user} · ${me.team}`);
  return `Đã kết nối Slack: ${me.user} · ${me.team}.`;
}

export function validate(name, args) {
  if (name === "slack_send") checkText(args.text);
}

export function tool(name, args) {
  if (name === "slack_read") {
    const target = channel(args.channel);
    const data = call("conversations.history", { channel: target.id, limit: 15 });
    if (!Array.isArray(data.messages)) throw new Error("Không đọc được tin nhắn Slack.");
    const lines = data.messages
      .slice()
      .reverse()
      .filter((message) => message.text)
      .map((message) => `${message.user || "?"}: ${message.text}`);
    return clip(`${target.name}\n${lines.join("\n") || "(Không có tin nhắn văn bản.)"}`, 12000);
  }
  if (name === "slack_send") {
    checkText(args.text);
    const target = channel(args.channel);
    const message = call(
      "chat.postMessage",
      { channel: target.id, text: args.text, mrkdwn: false, unfurl_links: false, unfurl_media: false },
      true,
    );
    if (!/^[0-9.]+$/.test(message.ts || "")) throw new Error(UNKNOWN);
    return {
      text: `Đã gửi tin tới ${target.name}.`,
      url: `https://app.slack.com/archives/${target.id}/p${message.ts.replace(".", "")}`,
    };
  }
  throw new Error(`Không có tool ${name}.`);
}
