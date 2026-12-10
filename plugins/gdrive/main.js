// Google Drive plugin for Open Harness (Plugin API v1).
// Ported from the built-in connector: drive.file scope only, files the person picked
// or the plugin created, Google Docs and .md/.txt only.

const DRIVE = "https://www.googleapis.com/drive/v3";
const UPLOAD = "https://www.googleapis.com/upload/drive/v3/files";
const TOKEN_URL = "https://oauth2.googleapis.com/token";
const UNKNOWN = "Chưa rõ kết quả gửi. Kiểm tra đích trước khi gửi lại.";
const DOC = "application/vnd.google-apps.document";

const validId = (value) => typeof value === "string" && /^[A-Za-z0-9_-]{1,160}$/.test(value);
const nowSeconds = () => Math.floor(Date.now() / 1000);

function credentials() {
  const clientId = (host.config.get("clientId") || "").trim();
  const clientSecret = (host.secrets.get("clientSecret") || "").trim();
  if (!clientId || !clientSecret) throw new Error("Nhập OAuth client ID và secret trong cài đặt plugin.");
  return { clientId, clientSecret };
}

function parseTokens(value, oldRefresh) {
  if (!value || String(value.token_type || "").toLowerCase() !== "bearer" || !value.access_token) {
    throw new Error("Google trả loại token không được hỗ trợ.");
  }
  return {
    access: value.access_token,
    refresh: value.refresh_token || oldRefresh || null,
    expires: value.expires_in > 0 ? nowSeconds() + value.expires_in : null,
  };
}

function session() {
  const raw = host.secrets.get("session");
  if (!raw) throw new Error("Hãy đăng nhập Google Drive trong cài đặt plugin.");
  let current = JSON.parse(raw);
  if (current.expires && current.expires <= nowSeconds() + 45) {
    if (!current.refresh) throw new Error("Phiên Google hết hạn. Hãy đăng nhập lại.");
    const { clientId, clientSecret } = credentials();
    const value = host.http.json(TOKEN_URL, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: host.form({ grant_type: "refresh_token", client_id: clientId, client_secret: clientSecret, refresh_token: current.refresh }),
    });
    current = parseTokens(value, current.refresh);
    host.secrets.set("session", JSON.stringify(current));
  }
  return current;
}

const auth = () => ({ Authorization: "Bearer " + session().access });
const get = (path, query) => host.http.json(`${DRIVE}${path}?${host.form(query)}`, { headers: auth() });

function isText(file) {
  const name = String(file.name || "").toLowerCase();
  return (
    file.mimeType === DOC ||
    (["text/plain", "text/markdown", "text/x-markdown", "application/octet-stream"].includes(file.mimeType) &&
      (name.endsWith(".md") || name.endsWith(".txt")))
  );
}

function signIn(picker) {
  const { clientId, clientSecret } = credentials();
  const params = {
    response_type: "code",
    scope: "https://www.googleapis.com/auth/drive.file",
    access_type: "offline",
    prompt: "consent",
    include_granted_scopes: "false",
  };
  if (picker) params.trigger_onepick = "true";
  const reply = host.oauth.pkce({
    authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth",
    tokenUrl: TOKEN_URL,
    clientId,
    clientSecret,
    params,
    keep: ["picked_file_ids"],
  });
  return { tokens: parseTokens(reply.tokens, null), picked: reply.extras && reply.extras.picked_file_ids };
}

function whoAmI(access) {
  const about = host.http.json(`${DRIVE}/about?fields=${encodeURIComponent("user(displayName,emailAddress,permissionId)")}`, {
    headers: { Authorization: "Bearer " + access },
  });
  const user = (about && about.user) || {};
  if (!user.permissionId) throw new Error("Không xác minh được tài khoản Google.");
  return user;
}

export function status() {
  const account = host.config.get("account");
  return account ? { connected: true, account } : { connected: false };
}

export function action(id) {
  if (id === "disconnect") {
    host.secrets.delete("session");
    host.config.set("account", null);
    host.config.set("permissionId", null);
    return "Đã ngắt kết nối Google Drive.";
  }
  if (id === "connect") {
    const { tokens } = signIn(false);
    const user = whoAmI(tokens.access);
    host.secrets.set("session", JSON.stringify(tokens));
    host.config.set("account", `${user.displayName} · ${user.emailAddress}`);
    host.config.set("permissionId", user.permissionId);
    return `Đã kết nối Google Drive: ${user.emailAddress}.`;
  }
  if (id === "pick") {
    const previous = JSON.parse(host.secrets.get("session") || "null");
    if (!previous) throw new Error("Hãy đăng nhập Google Drive trước.");
    const { tokens, picked } = signIn(true);
    if (!validId(picked || "")) throw new Error("Google chưa trả về tệp đã chọn.");
    if (whoAmI(tokens.access).permissionId !== host.config.get("permissionId")) {
      throw new Error("Hãy chọn tệp bằng tài khoản Google Drive đã kết nối.");
    }
    if (!tokens.refresh) tokens.refresh = previous.refresh;
    host.secrets.set("session", JSON.stringify(tokens));
    const file = get(`/files/${picked}`, { fields: "id,name,mimeType,trashed" });
    if (file.trashed === true || !isText(file)) throw new Error("Chọn Google Docs hoặc tệp .md/.txt còn hoạt động.");
    return `Plugin đã được phép đọc ${file.name} (ID ${file.id}).`;
  }
  throw new Error(`Không có hành động ${id}.`);
}

function checkCreate(args) {
  const filename = args.filename;
  if (
    typeof filename !== "string" ||
    filename.length > 200 ||
    filename.trim() !== filename ||
    !filename.toLowerCase().endsWith(".md") ||
    /[\u0000-\u001f\u007f/\\<>:"|?*]/.test(filename)
  ) {
    throw new Error("Nhập tên tệp .md hợp lệ, ví dụ bao-cao-tuan.md.");
  }
  if (typeof args.content !== "string" || !args.content.trim() || args.content.length > 40000) {
    throw new Error("Nhập nội dung từ 1 đến 40.000 ký tự.");
  }
}

export function validate(name, args) {
  if (name === "gdrive_create") checkCreate(args);
}

export function tool(name, args) {
  if (name === "gdrive_list") {
    const data = get("/files", { q: "trashed = false", fields: "files(id,name,mimeType)", pageSize: 100 });
    const files = (data.files || []).filter(isText).filter((file) => validId(file.id));
    if (!files.length) return "Chưa có tệp nào. Dùng hành động Chọn tệp… trong cài đặt plugin để cho phép đọc một tệp.";
    return files.map((file) => `${file.id}\t${file.name}`).join("\n");
  }
  if (name === "gdrive_read") {
    if (!validId(args.fileId)) throw new Error("ID tệp không hợp lệ.");
    const file = get(`/files/${args.fileId}`, { fields: "name,mimeType,trashed" });
    if (file.trashed === true || !isText(file)) {
      throw new Error("Tệp đã chuyển sang định dạng không được hỗ trợ hoặc vào thùng rác.");
    }
    const url =
      file.mimeType === DOC
        ? `${DRIVE}/files/${args.fileId}/export?mimeType=text%2Fplain`
        : `${DRIVE}/files/${args.fileId}?alt=media`;
    const response = host.http.fetch(url, { headers: auth(), check: true, maxBytes: 24000, truncate: true });
    return `${file.name}\n${response.body}`;
  }
  if (name === "gdrive_create") {
    checkCreate(args);
    const boundary = host.uuid().replace(/-/g, "");
    const metadata = JSON.stringify({ name: args.filename, mimeType: "text/markdown" });
    const body =
      `--${boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n${metadata}\r\n` +
      `--${boundary}\r\nContent-Type: text/markdown; charset=UTF-8\r\n\r\n${args.content}\r\n--${boundary}--\r\n`;
    const file = host.http.json(`${UPLOAD}?uploadType=multipart&fields=id`, {
      method: "POST",
      write: true,
      headers: { ...auth(), "Content-Type": `multipart/related; boundary=${boundary}` },
      body,
    });
    if (!file || !validId(file.id)) throw new Error(UNKNOWN);
    return { text: `Đã tạo ${args.filename} trên My Drive.`, url: `https://drive.google.com/open?id=${file.id}` };
  }
  throw new Error(`Không có tool ${name}.`);
}
