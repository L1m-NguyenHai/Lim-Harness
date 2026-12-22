// Jev, TypeSafe AI's hosted decision model. The model is declared in plugin.json (`decision`) and
// the app asks it, after masking the message. This file only checks the key.

export function action(id) {
  if (id !== "connect") throw new Error(`Không có thao tác ${id}.`);
  const key = (host.secrets.get("api_key") || "").trim();
  if (!key) throw new Error("Nhập API key TypeSafe trước.");
  const reply = host.http.fetch("https://api.typesafe.ai/v1/models", { headers: { Authorization: "Bearer " + key } });
  if (reply.status === 401 || reply.status === 403) throw new Error("TypeSafe không nhận API key này. Tạo key mới ở console.typesafe.ai/keys rồi dán lại.");
  if (reply.status === 429) throw new Error("TypeSafe hết lượt gọi. Thử lại sau ít phút.");
  if (!reply.ok) throw new Error(`TypeSafe trả về HTTP ${reply.status}. Thử lại sau.`);
  return "API key dùng được. Bật Jev trong Cookbook → Phòng thử.";
}

export function status() {
  return { connected: Boolean(host.secrets.get("api_key")) };
}
