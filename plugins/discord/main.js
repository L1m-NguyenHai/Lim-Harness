// Discord plugin for Open Harness (Plugin API v1).
//
// Tools: read and send in a text channel (bot token, 2,000-character limit, no pings).
// Listener: a two-way bot on Discord's Gateway v10. People mention it, message it
// privately, use slash commands (/ask, /reset, /model, /status) or press buttons under an
// answer; a mention in a channel opens a thread for the conversation. Answers come from
// host.chat: the person's model, chat only, masked by the privacy filter when online.
// The model runs on a host thread (host.chat.start) so heartbeats and the 3-second
// interaction deadline are kept while it thinks.

const API = "https://discord.com/api/v10";
const GATEWAY = "wss://gateway.discord.gg";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";
const MESSAGE_CONTENT_FLAGS = (1 << 18) | (1 << 19);
const INTENTS = { GUILDS: 1 << 0, GUILD_MESSAGES: 1 << 9, DIRECT_MESSAGES: 1 << 12, MESSAGE_CONTENT: 1 << 15 };
const FATAL = {
  4004: "Bot token không hợp lệ. Nhập lại token trong cài đặt plugin.",
  4010: "Shard không hợp lệ.",
  4011: "Bot ở quá nhiều máy chủ, cần sharding (chưa hỗ trợ).",
  4012: "Phiên bản Gateway không hợp lệ.",
  4013: "Intents không hợp lệ.",
};
const LIMIT = 1900;
const MAX_QUESTION = 4000;
const MAX_QUEUE = 20;
const MAX_JOBS = 2;
const COMMANDS_VERSION = 1;
const THREAD_TYPES = [10, 11, 12];
const DEFAULT_MODEL = "model đang chọn trong Open Harness";

const COMMANDS = [
  {
    name: "ask",
    description: "Hỏi Open Harness",
    type: 1,
    contexts: [0, 1],
    options: [{ type: 3, name: "question", description: "Câu hỏi", required: true, max_length: MAX_QUESTION }],
  },
  { name: "reset", description: "Xoá ngữ cảnh hội thoại ở kênh này", type: 1, contexts: [0, 1] },
  {
    name: "model",
    description: "Xem hoặc đổi model trả lời",
    type: 1,
    contexts: [0, 1],
    options: [{ type: 3, name: "name", description: "Ví dụ qwen3:8b hoặc opencode:big-pickle", required: false, max_length: 200 }],
  },
  { name: "status", description: "Trạng thái bot Open Harness", type: 1, contexts: [0, 1] },
];

const digits = (value) => typeof value === "string" && /^[0-9]{15,22}$/.test(value);
const clip = (text, limit) => (text.length > limit ? text.slice(0, limit) : text);
const ids = (value) => String(value || "").split(/[\s,;]+/).filter(digits);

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

// Interaction and webhook paths carry a token: never put it in a message or log.
const safePath = (path) => path.split("?")[0].replace(/\/[A-Za-z0-9_.-]{40,}/g, "/…");

/** REST call for the bot: errors name the call and Discord's message; one short 429 retry. */
function rest(method, path, body) {
  const options = { method, headers: { Authorization: "Bot " + token() } };
  if (body !== undefined) {
    options.headers["Content-Type"] = "application/json";
    options.body = JSON.stringify(body);
  }
  for (let attempt = 0; ; attempt++) {
    let response;
    try {
      response = host.http.fetch(API + path, options);
    } catch (error) {
      // Mostly DNS or the network hiccuping; the listener retries, so keep the line short.
      throw Object.assign(new Error(`Chưa nối được Discord (${method} ${safePath(path)}).`), { network: true });
    }
    let data = null;
    try {
      data = response.body ? JSON.parse(response.body) : null;
    } catch {
      data = null;
    }
    if (response.status === 429 && attempt === 0) {
      const wait = Math.ceil(Number((data && data.retry_after) || 1) * 1000);
      if (wait <= 5000) {
        host.sleep(wait);
        continue;
      }
    }
    if (!response.ok) {
      const reason = (data && data.message) || `HTTP ${response.status}`;
      const error = new Error(`Discord ${method} ${safePath(path)}: ${reason}`);
      error.status = response.status;
      throw error;
    }
    return data;
  }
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
  const listener = host.config.get("listener");
  const result = account ? { connected: true, account } : { connected: false };
  if (listener) result.listener = listener;
  return result;
}

export function action(id) {
  if (id === "disconnect") {
    host.secrets.delete("token");
    host.config.set("account", null);
    host.config.set("listener", null);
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

// ───────────────────────────── Bot ─────────────────────────────

/** Splits an answer into Discord-sized messages at line breaks, keeping code fences open. */
export function chunks(text, limit = LIMIT) {
  const out = [];
  let current = "";
  let fence = null;
  const push = (line) => {
    const closing = fence ? "\n```" : "";
    if (current && current.length + 1 + line.length + closing.length > limit) {
      out.push(current + closing);
      current = fence || "";
    }
    current = current ? current + "\n" + line : line;
    const trimmed = line.trim();
    if (trimmed.startsWith("```")) fence = fence ? null : trimmed;
  };
  for (let line of String(text).split("\n")) {
    while (line.length > limit - 40) {
      push(line.slice(0, limit - 40));
      line = line.slice(limit - 40);
    }
    push(line);
  }
  if (current.trim()) out.push(current);
  return out.length ? out : ["(trống)"];
}

function buttons(conversation) {
  return [
    {
      type: 1,
      components: [
        { type: 2, style: 2, label: "Trả lời lại", custom_id: `oh:regen:${conversation}` },
        { type: 2, style: 2, label: "Tiếp tục", custom_id: `oh:more:${conversation}` },
        { type: 2, style: 4, label: "Xoá ngữ cảnh", custom_id: `oh:reset:${conversation}` },
      ],
    },
  ];
}

const NO_PINGS = { parse: [], replied_user: false };

function setListener(state, phase, error) {
  host.config.set("listener", {
    state: phase,
    bot: state.me ? state.me.username : null,
    guilds: state.guilds.size,
    since: state.since,
    error: error || null,
  });
}

function currentModel() {
  const value = String(host.config.get("model") || "").trim();
  return value || undefined;
}

function rememberThread(state, id) {
  state.threads.add(id);
  const list = [...state.threads].slice(-300);
  state.threads = new Set(list);
  host.config.set("threads", list);
}

function channelInfo(state, id) {
  if (state.channels.has(id)) return state.channels.get(id);
  let info = null;
  try {
    const data = rest("GET", `/channels/${id}`);
    info = { type: data.type, parent: data.parent_id || null };
  } catch (error) {
    host.log(`Không đọc được kênh ${id}: ${error.message}`);
  }
  if (state.channels.size > 500) state.channels.clear();
  state.channels.set(id, info);
  return info;
}

function allowedUser(state, id) {
  const list = ids(host.config.get("allowedUsers"));
  return (list.length ? list : state.owners).includes(id);
}

function allowedChannel(state, id) {
  const list = ids(host.config.get("allowedChannels"));
  if (!list.length || list.includes(id)) return true;
  const info = channelInfo(state, id);
  return Boolean(info && info.parent && list.includes(info.parent));
}

function typing(channelId) {
  try {
    rest("POST", `/channels/${channelId}/typing`);
  } catch {
    // Typing is a nicety.
  }
}

function threadName(text) {
  const first = text.split("\n")[0].trim();
  return clip(first || "Hỏi Open Harness", 80);
}

function clean(state, content) {
  return String(content || "")
    .replaceAll(`<@${state.me.id}>`, "")
    .replaceAll(`<@!${state.me.id}>`, "")
    .trim();
}

function enqueue(state, work) {
  if (state.queue.length >= MAX_QUEUE) {
    send(work.deliver, ["Bot đang bận trả lời nhiều câu hỏi, cậu thử lại sau nhé."], null);
    return;
  }
  state.queue.push(work);
}

/** Posts `parts` to a channel (replying to a message) or to an interaction. */
function send(deliver, parts, components) {
  parts.forEach((content, index) => {
    const last = index === parts.length - 1;
    const body = { content, allowed_mentions: NO_PINGS };
    if (last && components) body.components = components;
    if (deliver.kind === "interaction") {
      if (index === 0) rest("PATCH", `/webhooks/${deliver.app}/${deliver.token}/messages/@original`, body);
      else rest("POST", `/webhooks/${deliver.app}/${deliver.token}`, body);
    } else {
      if (index === 0 && deliver.reply) body.message_reference = { message_id: deliver.reply, fail_if_not_exists: false };
      rest("POST", `/channels/${deliver.channel}/messages`, body);
    }
  });
}

function deliver(job, answer) {
  if (answer.error) {
    send(job.deliver, [clip(`⚠️ ${answer.error}`, LIMIT)], buttons(job.conversation));
    host.log(`→ lỗi khi trả lời ${job.where}: ${answer.error}`);
    return;
  }
  const parts = chunks(answer.text);
  parts[parts.length - 1] += `\n-# ${clip(answer.model || "model", 80)}`;
  send(job.deliver, parts, buttons(job.conversation));
  host.log(`→ trả lời ${job.where} (${answer.text.length} ký tự, ${parts.length} tin, ${answer.model})`);
}

/** Collects finished answers and starts queued questions, one at a time per conversation. */
function pump(state) {
  for (const job of state.jobs.slice()) {
    const answer = host.chat.result(job.id);
    if (answer.pending) {
      if (job.deliver.kind === "channel" && Date.now() - job.typed > 8000) {
        typing(job.deliver.channel);
        job.typed = Date.now();
      }
      continue;
    }
    state.jobs.splice(state.jobs.indexOf(job), 1);
    state.busy.delete(job.conversation);
    try {
      deliver(job, answer);
    } catch (error) {
      host.log(`Không gửi được câu trả lời: ${error.message}`);
    }
  }
  while (state.jobs.length < MAX_JOBS) {
    const index = state.queue.findIndex((work) => !state.busy.has(work.conversation));
    if (index < 0) break;
    const work = state.queue.splice(index, 1)[0];
    let id;
    try {
      id = host.chat.start({ conversation: work.conversation, model: currentModel(), ...work.ask });
    } catch (error) {
      try {
        deliver(work, { error: error.message });
      } catch (sendError) {
        host.log(`Không gửi được thông báo lỗi: ${sendError.message}`);
      }
      continue;
    }
    if (work.deliver.kind === "channel") typing(work.deliver.channel);
    state.busy.add(work.conversation);
    state.jobs.push({ ...work, id, typed: Date.now() });
  }
}

function onMessage(state, message) {
  if (!message || !message.author || message.author.bot || message.webhook_id) return;
  if (message.type !== 0 && message.type !== 19) return;
  const direct = !message.guild_id;
  const content = String(message.content || "");
  const mentioned =
    (message.mentions || []).some((user) => user.id === state.me.id) ||
    content.includes(`<@${state.me.id}>`) ||
    content.includes(`<@!${state.me.id}>`);
  const ours = state.threads.has(message.channel_id);
  if (!direct && !mentioned && !ours) return;
  if (!allowedUser(state, message.author.id)) {
    host.log(`Bỏ qua tin của người chưa được phép (${message.author.id}).`);
    return;
  }
  if (!direct && !allowedChannel(state, message.channel_id)) return;
  const text = clean(state, content);
  let target = message.channel_id;
  let reply = message.id;
  const answerHere = (words) => send({ kind: "channel", channel: target, reply }, [words], null);
  if (!text) {
    if (mentioned || direct) {
      answerHere(state.noContent && !direct ? "Bot chưa đọc được nội dung tin: bật Message Content Intent trong Developer Portal." : "Cậu muốn hỏi gì?");
    }
    return;
  }
  if (text.length > MAX_QUESTION) {
    answerHere(`Câu hỏi dài quá, tối đa ${MAX_QUESTION} ký tự.`);
    return;
  }
  if (!direct && !ours) {
    const info = channelInfo(state, message.channel_id);
    if (info && (info.type === 0 || info.type === 5)) {
      try {
        const thread = rest("POST", `/channels/${message.channel_id}/messages/${message.id}/threads`, {
          name: threadName(text),
          auto_archive_duration: 1440,
        });
        target = thread.id;
        reply = null;
        rememberThread(state, thread.id);
      } catch (error) {
        host.log(`Không mở được thread, trả lời ngay trong kênh: ${error.message}`);
      }
    }
  }
  const where = direct ? "tin riêng" : target === message.channel_id ? `kênh ${target}` : `thread ${target}`;
  host.log(`← ${where} từ ${message.author.username} (${text.length} ký tự)`);
  enqueue(state, { conversation: target, where, ask: { text }, deliver: { kind: "channel", channel: target, reply } });
}

function statusText(state) {
  const lines = [
    `Bot **${state.me.username}** đang chạy ở ${state.guilds.size} máy chủ.`,
    `Model: ${currentModel() || DEFAULT_MODEL}.`,
    `Đang trả lời: ${state.jobs.length}, đang chờ: ${state.queue.length}.`,
  ];
  if (state.noContent) lines.push("Chưa bật Message Content Intent: bot chỉ trả lời khi được mention, nhắn riêng hoặc dùng /ask.");
  return lines.join("\n");
}

function onInteraction(state, interaction) {
  const user = (interaction.member && interaction.member.user) || interaction.user;
  const respond = (type, data) => rest("POST", `/interactions/${interaction.id}/${interaction.token}/callback`, data ? { type, data } : { type });
  const privately = (content) => respond(4, { content, flags: 64, allowed_mentions: NO_PINGS });
  if (!user || !allowedUser(state, user.id)) {
    privately("Cậu chưa có quyền dùng bot này. Chủ bot thêm ID của cậu vào cài đặt plugin.");
    return;
  }
  if (interaction.guild_id && !allowedChannel(state, interaction.channel_id)) {
    privately("Bot không trả lời ở kênh này.");
    return;
  }
  const deliver = { kind: "interaction", app: interaction.application_id, token: interaction.token };
  const where = interaction.guild_id ? `kênh ${interaction.channel_id}` : "tin riêng";
  if (interaction.type === 2) {
    const data = interaction.data || {};
    const option = (name) => ((data.options || []).find((item) => item.name === name) || {}).value;
    if (data.name === "ask") {
      const question = String(option("question") || "").trim();
      if (!question || question.length > MAX_QUESTION) {
        privately(`Câu hỏi cần từ 1 đến ${MAX_QUESTION} ký tự.`);
        return;
      }
      respond(5);
      host.log(`← /ask ở ${where} từ ${user.username} (${question.length} ký tự)`);
      enqueue(state, { conversation: interaction.channel_id, where, ask: { text: question }, deliver });
    } else if (data.name === "reset") {
      host.chat.ask({ conversation: interaction.channel_id, reset: true });
      privately("Đã xoá ngữ cảnh hội thoại ở đây.");
    } else if (data.name === "model") {
      const name = String(option("name") || "").trim();
      if (!name) {
        privately(`Model hiện tại: ${currentModel() || DEFAULT_MODEL}.`);
      } else if (name.length > 200 || !/^[\w.:/@+-]+$/.test(name)) {
        privately("Tên model không hợp lệ.");
      } else {
        host.config.set("model", name);
        host.log(`Model đổi sang ${name} bởi ${user.username}.`);
        privately(`Đã chuyển sang ${name}. Câu hỏi tiếp theo dùng model này.`);
      }
    } else if (data.name === "status") {
      privately(statusText(state));
    } else {
      privately("Lệnh không còn được hỗ trợ.");
    }
    return;
  }
  if (interaction.type === 3) {
    const [prefix, kind, conversation] = String((interaction.data && interaction.data.custom_id) || "").split(":");
    if (prefix !== "oh" || !digits(conversation)) {
      privately("Nút này không còn dùng được.");
      return;
    }
    if (kind === "reset") {
      host.chat.ask({ conversation, reset: true });
      privately("Đã xoá ngữ cảnh. Câu hỏi tiếp theo bắt đầu cuộc trò chuyện mới.");
      return;
    }
    if (kind === "regen" || kind === "more") {
      respond(5);
      host.log(`← nút ${kind === "regen" ? "Trả lời lại" : "Tiếp tục"} ở ${where} từ ${user.username}`);
      const ask = kind === "regen" ? { regenerate: true } : { text: "Tiếp tục." };
      enqueue(state, { conversation, where, ask, deliver });
      return;
    }
    privately("Nút này không còn dùng được.");
  }
}

function registerCommands(state) {
  const key = `${state.app}:${COMMANDS_VERSION}`;
  if (host.config.get("commands") === key) return;
  rest("PUT", `/applications/${state.app}/commands`, COMMANDS);
  host.config.set("commands", key);
  host.log("Đã đăng ký slash command /ask, /reset, /model, /status.");
}

function dispatch(state, type, data) {
  if (type === "READY") {
    state.session = data.session_id;
    state.resumeUrl = data.resume_gateway_url || null;
    state.me = data.user;
    state.app = (data.application && data.application.id) || state.app;
    state.guilds = new Set((data.guilds || []).map((guild) => guild.id));
    state.failures = 0;
    try {
      registerCommands(state);
    } catch (error) {
      host.log(`Không đăng ký được slash command: ${error.message}`);
    }
    setListener(state, "running");
    host.log(`Bot ${state.me.username} đã sẵn sàng.`);
  } else if (type === "RESUMED") {
    state.failures = 0;
    setListener(state, "running");
    host.log("Đã nối lại phiên Gateway.");
  } else if (type === "GUILD_CREATE") {
    state.guilds.add(data.id);
  } else if (type === "GUILD_DELETE" && !data.unavailable) {
    state.guilds.delete(data.id);
  } else if (type === "THREAD_DELETE" && state.threads.has(data.id)) {
    state.threads.delete(data.id);
    host.config.set("threads", [...state.threads]);
  } else if (type === "MESSAGE_CREATE") {
    onMessage(state, data);
  } else if (type === "INTERACTION_CREATE") {
    onInteraction(state, data);
  }
}

function gatewayUrl(state) {
  if (state.session && state.resumeUrl) return state.resumeUrl;
  try {
    const info = rest("GET", "/gateway/bot");
    if (info && typeof info.url === "string" && /^wss:\/\/[a-z0-9.-]+\.discord\.gg\/?$/.test(info.url)) return info.url;
  } catch (error) {
    if (error.status === 401) throw Object.assign(new Error(FATAL[4004]), { fatal: true });
    host.log(`Không lấy được địa chỉ Gateway, dùng mặc định: ${error.message}`);
  }
  return GATEWAY;
}

/** One Gateway connection. Returns "stop" or "again" (reconnect, resuming if possible). */
function connection(state) {
  const url = gatewayUrl(state).replace(/\/?$/, "/") + "?v=10&encoding=json";
  const socket = host.ws.connect(url);
  const sendOp = (op, d) => host.ws.send(socket, JSON.stringify({ op, d }));
  let interval = 0;
  let nextBeat = Infinity;
  let acked = true;
  let startAt = 0;
  const start = () => {
    if (state.session) {
      sendOp(6, { token: token(), session_id: state.session, seq: state.seq });
    } else {
      sendOp(2, {
        token: token(),
        intents: state.intents,
        properties: { os: "windows", browser: "open-harness", device: "open-harness" },
      });
    }
  };
  for (;;) {
    const now = Date.now();
    if (now >= nextBeat) {
      if (!acked) {
        host.log("Gateway không phản hồi heartbeat; kết nối lại.");
        host.ws.close(socket, 4000);
        return "again";
      }
      sendOp(1, state.seq);
      acked = false;
      nextBeat = now + interval;
    }
    if (startAt && now >= startAt) {
      startAt = 0;
      start();
    }
    pump(state);
    const busy = state.jobs.length || state.queue.length;
    const wait = Math.max(1, Math.min(nextBeat - Date.now(), startAt ? startAt - Date.now() : Infinity, busy ? 300 : 5000));
    const event = host.ws.recv(socket, wait);
    if (event.stop) {
      host.ws.close(socket, 1000);
      return "stop";
    }
    if (event.timeout) continue;
    if (event.closed) return closed(state, event.code);
    let payload;
    try {
      payload = JSON.parse(event.text);
    } catch {
      continue;
    }
    if (payload.s !== null && payload.s !== undefined) state.seq = payload.s;
    if (payload.op === 10) {
      interval = payload.d.heartbeat_interval;
      nextBeat = Date.now() + Math.floor(interval * Math.random());
      start();
    } else if (payload.op === 11) {
      acked = true;
    } else if (payload.op === 1) {
      sendOp(1, state.seq);
    } else if (payload.op === 7) {
      host.ws.close(socket, 4000);
      return "again";
    } else if (payload.op === 9) {
      if (!payload.d) {
        state.session = null;
        state.seq = null;
        state.resumeUrl = null;
      }
      startAt = Date.now() + 1000 + Math.floor(Math.random() * 4000);
    } else if (payload.op === 0) {
      try {
        dispatch(state, payload.t, payload.d);
      } catch (error) {
        host.log(`Lỗi khi xử lý ${payload.t}: ${error.message}`);
      }
    }
  }
}

function closed(state, code) {
  if (FATAL[code]) throw Object.assign(new Error(FATAL[code]), { fatal: true });
  if (code === 4014) {
    if (!(state.intents & INTENTS.MESSAGE_CONTENT)) {
      throw Object.assign(new Error("Discord từ chối intents của bot."), { fatal: true });
    }
    state.intents &= ~INTENTS.MESSAGE_CONTENT;
    state.noContent = true;
    host.log("Message Content Intent chưa bật: bot chỉ trả lời khi được mention, nhắn riêng hoặc dùng /ask.");
  }
  if (code === 4007 || code === 4009 || code === 4014 || code === 1000) {
    state.session = null;
    state.seq = null;
    state.resumeUrl = null;
  }
  host.log(`Gateway đóng kết nối (mã ${code}).`);
  return "again";
}

/** Waits up to `ms`, ten seconds at a time; true when the person asked to stop. */
function pause(ms) {
  for (let left = ms; left > 0; left -= 10000) {
    if (host.sleep(Math.min(left, 10000))) return true;
  }
  return false;
}

function prepare() {
  const me = rest("GET", "/users/@me");
  if (!me || me.bot !== true) throw new Error("Discord yêu cầu bot token của ứng dụng.");
  const application = rest("GET", "/applications/@me");
  const owners = [];
  if (application.owner && digits(application.owner.id)) owners.push(application.owner.id);
  if (application.team) {
    if (digits(application.team.owner_user_id)) owners.push(application.team.owner_user_id);
    for (const member of application.team.members || []) {
      if (member.user && digits(member.user.id)) owners.push(member.user.id);
    }
  }
  const state = {
    me,
    app: application.id,
    owners,
    session: null,
    resumeUrl: null,
    seq: null,
    intents: INTENTS.GUILDS | INTENTS.GUILD_MESSAGES | INTENTS.DIRECT_MESSAGES | INTENTS.MESSAGE_CONTENT,
    noContent: false,
    threads: new Set((host.config.get("threads") || []).filter(digits)),
    channels: new Map(),
    guilds: new Set(),
    queue: [],
    jobs: [],
    busy: new Set(),
    failures: 0,
    since: Date.now(),
  };
  if (((application.flags || 0) & MESSAGE_CONTENT_FLAGS) === 0) {
    state.intents &= ~INTENTS.MESSAGE_CONTENT;
    state.noContent = true;
    host.log("Message Content Intent chưa bật: bot chỉ trả lời khi được mention, nhắn riêng hoặc dùng /ask.");
  }
  if (!ids(host.config.get("allowedUsers")).length) {
    host.log(owners.length ? "Chỉ chủ ứng dụng bot được dùng bot (đặt allowedUsers để thêm người)." : "Chưa xác định được chủ bot: đặt allowedUsers trong cài đặt plugin.");
  }
  host.config.set("account", me.username);
  return state;
}

export function listen() {
  let state;
  for (let failures = 0; !state; failures++) {
    try {
      state = prepare();
    } catch (error) {
      // A wrong token or missing setting will not fix itself; the network may.
      if (!error.network) {
        host.config.set("listener", { state: "error", error: error.message, since: Date.now() });
        throw error;
      }
      const wait = Math.min(30000, 2000 * 2 ** Math.min(failures, 4));
      host.log(`Chưa nối được Discord, thử lại sau ${Math.round(wait / 1000)} giây…`);
      host.config.set("listener", { state: "connecting", error: error.message, since: Date.now() });
      if (pause(wait)) {
        host.config.set("listener", { state: "stopped", since: Date.now() });
        return "Đã dừng bot.";
      }
    }
  }
  setListener(state, "connecting");
  for (;;) {
    let result;
    try {
      result = connection(state);
    } catch (error) {
      if (error.fatal) {
        setListener(state, "error", error.message);
        throw error;
      }
      host.log(`Mất kết nối Gateway: ${error.message}`);
      result = "again";
    }
    if (result === "stop") {
      setListener(state, "stopped");
      return "Đã dừng bot.";
    }
    state.failures += 1;
    setListener(state, "connecting");
    const wait = Math.min(30000, 1000 * 2 ** Math.min(state.failures - 1, 5));
    host.log(`Kết nối lại sau ${Math.round(wait / 1000)} giây…`);
    if (pause(wait)) {
      setListener(state, "stopped");
      return "Đã dừng bot.";
    }
  }
}
