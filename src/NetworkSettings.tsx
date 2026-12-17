import { invoke } from "@tauri-apps/api/core";
import { Globe, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import "./plugins.css";

/** One line of the shared outbound log (harness_privacy::network): never the content. */
type Entry = { at: number; surface: string; purpose: string | null; target: string; via: string; bytes: number; kinds: string[]; outcome: "sent" | "blocked" };
type State = { localOnly: boolean; log: Entry[] };

const purposes: Record<string, string> = {
  model: "Model online", search: "Tìm web", page: "Trang web", catalog: "Danh mục model",
  download: "Tải về", sign_in: "Đăng nhập", plugin: "Plugin",
};
const when = new Intl.DateTimeFormat("vi-VN", { dateStyle: "short", timeStyle: "medium" });

/** "Local only" switch and the latest connections to other machines, shared with the CLI. */
export function NetworkSettings({ available, visible }: { available: boolean; visible: boolean }) {
  const [state, setState] = useState<State>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try { setState(await invoke<State>("network_state", { limit: 50 })); setError(""); }
    catch (reason) { setError(String(reason)); }
  }, []);

  useEffect(() => {
    if (available && visible) void load();
  }, [available, visible, load]);

  async function toggle(on: boolean) {
    setBusy(true);
    try { await invoke("set_local_only", { on }); await load(); }
    catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }

  const blocked = state?.log.filter((entry) => entry.outcome === "blocked").length ?? 0;
  return <section className="settings-section connection-settings">
    <h2><Globe size={17} aria-hidden="true" /> Kết nối ra ngoài</h2>
    <label className="network-switch">
      <input type="checkbox" checked={state?.localOnly ?? false} disabled={!available || busy || !state} onChange={(event) => void toggle(event.target.checked)} />
      <span><strong>Chỉ chạy trên máy</strong> · không gì rời khỏi máy này</span>
    </label>
    <p>Khi bật: model online (Ollama <code>-cloud</code>, ChatGPT, OpenRouter…), tìm web, đọc trang và trình duyệt, danh mục và tải model, đăng nhập và mọi kết nối của plugin đều bị từ chối. Các tab trình duyệt đang mở được đóng. Dùng chung với CLI (<code>open-harness privacy local-only on|off</code>).</p>
    <div className="connection-actions">
      <span className="plugin-muted">Nhật ký ghi lúc kết nối, từ app nào, để làm gì, tới máy chủ nào, bao nhiêu byte và loại thông tin đã che; không ghi nội dung.{blocked > 0 ? ` ${blocked} lần chặn gần đây.` : ""}</span>
      <button type="button" className="secondary-button" disabled={!available} onClick={() => void load()}><RefreshCw size={14} aria-hidden="true" /> Làm mới</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {state && state.log.length === 0 && <p className="plugin-muted">Chưa có kết nối ra ngoài nào.</p>}
    {state && state.log.length > 0 && <ul className="connection-audit network-log">
      {state.log.map((entry, index) => <li key={`${entry.at}-${index}`} className={entry.outcome === "blocked" ? "blocked" : undefined}>
        <span>{when.format(new Date(entry.at * 1000))} · {entry.surface === "cli" ? "CLI" : "App"} · {entry.outcome === "blocked" ? "Đã chặn" : "Đã gửi"}</span>
        <span>{purposes[entry.purpose ?? ""] ?? "Khác"} · {entry.target}{entry.bytes > 0 ? ` · ${entry.bytes.toLocaleString("vi-VN")} byte` : ""}</span>
        {(entry.via || entry.kinds.length > 0) && <small>{entry.via}{entry.kinds.length > 0 ? ` · đã che/có: ${entry.kinds.join(", ")}` : ""}</small>}
      </li>)}
    </ul>}
  </section>;
}
