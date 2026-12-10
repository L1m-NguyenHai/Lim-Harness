// Discord plugin for Open Harness (Plugin API v1).
// Ported from the built-in connector: bot-token auth, text channels in a guild only,
// 2,000-character limit and no mention pings.

const API = "https://discord.com/api/v10";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";
const MESSAGE_CONTENT_FLAGS = (1 << 18) | (1 << 19);

const digits = (value) => typeof value === "string" && /^[0-9]{15,22}$/.test(value);
const clip = (text, limit) => (text.length > limit ? text.slice(0, limit) : text);

function token() {
  const value = (host.secrets.get("token") || "").trim();
  if (!value) throw new Error("Nhập bot token Discord trong cài đặt plugin.");
  if (value.length < 20 || value.length > 1024 || !/^[A-Za-z0-9._-]+$/.test(value)) {
    throw new Error("Bot token Discord không hợp lệ.");
  }
  return value;
}

function api(path, options = {}) {
  const headers = { Authorization: "Bot " + token() };
  if (options.body) headers["Content-Type"] = "application/json";
  return host.http.json(API + path, { ...options, headers });
}

function channel(id) {
  if (!digits(id)) throw new Error("Nhập ID kênh Discord gồm 15–22 chữ số.");
  const info = api(`/channels/${id}`);
  if (!digits(info.guild_id) || info.type !== 0) {
    throw new Error("Chọn kênh văn bản thuộc một máy chủ Discord.");
  }
  const guild = api(`/guilds/${info.guild_id}`);
  return { id, name: "#" + info.name, guild: info.guild_id, label: `${guild.name} / #${info.name}` };
}

function checkContent(content) {
  if (typeof content !== "string" || !content.trim() || content.length > 40000) {
    throw new Error("Nhập nội dung tin nhắn.");
  }
  // JS string length counts UTF-16 units, the unit Discord's limit uses.
  if (content.length > 2000) throw new Error("Discord giới hạn nội dung ở 2.000 ký tự.");
}

export function status() {
  const account = host.config.get("account");
  return account ? { connected: true, account } : { connected: false };
}

export function action(id) {
  if (id === "disconnect") {
    host.secrets.delete("token");
    host.config.set("account", null);
    return "Đã ngắt kết nối Discord.";
  }
  const me = api("/users/@me");
  if (me.bot !== true || !digits(me.id)) {
    throw new Error("Discord yêu cầu bot token của ứng dụng đã được mời vào máy chủ.");
  }
  host.config.set("account", me.username);
  return `Đã kết nối bot ${me.username}.`;
}

export function validate(name, args) {
  if (name === "discord_send") checkContent(args.content);
}

export function tool(name, args) {
  if (name === "discord_read") {
    const target = channel(args.channel);
    const application = api("/applications/@me");
    if (((application.flags || 0) & MESSAGE_CONTENT_FLAGS) === 0) {
      throw new Error("Bật Message Content Intent trong Discord Developer Portal và xin cấp quyền nếu Discord yêu cầu.");
    }
    const messages = api(`/channels/${target.id}/messages?limit=15`);
    if (!Array.isArray(messages)) throw new Error("Không đọc được tin nhắn Discord.");
    const lines = messages
      .slice()
      .reverse()
      .filter((message) => message.content)
      .map((message) => `${message.author ? message.author.username : "?"}: ${message.content}`);
    return clip(`${target.label}\n${lines.join("\n") || "(Không có tin nhắn văn bản.)"}`, 12000);
  }
  if (name === "discord_send") {
    checkContent(args.content);
    const target = channel(args.channel);
    const message = api(`/channels/${target.id}/messages`, {
      method: "POST",
      write: true,
      body: JSON.stringify({ content: args.content, allowed_mentions: { parse: [] } }),
    });
    if (!message || !digits(message.id)) throw new Error(UNKNOWN);
    return {
      text: `Đã gửi tin tới ${target.label}.`,
      url: `https://discord.com/channels/${target.guild}/${target.id}/${message.id}`,
    };
  }
  throw new Error(`Không có tool ${name}.`);
}
