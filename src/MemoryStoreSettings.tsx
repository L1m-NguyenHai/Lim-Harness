import { useState } from "react";
import { core, type MemoryStoreStatus } from "./core";
import { DatabaseView } from "./DatabaseView";

type Props = { status: MemoryStoreStatus | null; available: boolean; onChange: (status: MemoryStoreStatus) => void; notify: (message: string) => void };

const choices: { value: MemoryStoreStatus["choice"]; label: string; detail: string }[] = [
  { value: "", label: "Tự động", detail: "Dùng vault Obsidian khi đã kết nối, nếu không thì dùng DB của app." },
  { value: "database", label: "DB của app", detail: "Lưu trong harness.sqlite3 (bảng memories). Không cần cài gì, bật sẵn từ phiên đầu." },
  { value: "obsidian", label: "Obsidian", detail: "Lưu Markdown trong LimMemory/ của vault; xem và sửa bằng Obsidian." },
];

/** Settings → Kho bộ nhớ: which store memories go to (one choice for the whole app), copying
 *  between the two stores, and the database structure viewer. */
export function MemoryStoreSettings({ status, available, onChange, notify }: Props) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [showDb, setShowDb] = useState(false);
  const [confirmReset, setConfirmReset] = useState(false);
  const [keepBackup, setKeepBackup] = useState(false);

  async function run(action: () => Promise<void>) {
    setBusy(true); setMessage("");
    try { await action(); } catch (error) { setMessage(String(error)); } finally { setBusy(false); }
  }
  const choose = (choice: MemoryStoreStatus["choice"]) => run(async () => {
    const next = await core.setMemoryStore(choice);
    onChange(next);
    notify(next.active === "database" ? "Bộ nhớ dùng DB của app." : next.active === "obsidian" ? "Bộ nhớ dùng vault Obsidian." : "Đã chọn Obsidian; hãy kết nối vault.");
  });
  // Reloads the app afterwards: the open sessions no longer exist, and a fresh one is created.
  const reset = () => run(async () => {
    const backup = await core.resetDatabase(keepBackup);
    setConfirmReset(false);
    setMessage(backup ? `Đã reset dữ liệu DB. Bản sao lưu: ${backup}. App sẽ tải lại…` : "Đã xoá hẳn dữ liệu DB. App sẽ tải lại…");
    notify(backup ? "Đã reset dữ liệu DB và sao lưu file cũ." : "Đã xoá hẳn dữ liệu DB.");
    window.setTimeout(() => window.location.reload(), 3000);
  });
  const copy = (to: "obsidian" | "database") => run(async () => {
    const result = await core.copyMemories(to);
    onChange(await core.memoryStoreStatus());
    setMessage(`Đã sao chép ${result.copied} ghi nhớ sang ${to === "database" ? "DB của app" : "Obsidian"}${result.skipped ? `, bỏ qua ${result.skipped} ghi nhớ đã có` : ""}.`);
  });

  const active = status?.active;
  const activeText = active === "database" ? "DB của app" : active === "obsidian" ? "Vault Obsidian" : "Chưa có (đang chọn Obsidian nhưng chưa kết nối vault)";
  return (
    <section className="settings-section">
      <h2>Kho bộ nhớ</h2>
      <p>Nơi Lim lưu và tra lại các ghi nhớ ở mỗi phiên. Áp dụng cho cả app; hai kho độc lập với nhau.</p>
      <fieldset className="store-choice" disabled={!available || busy}>
        <legend className="sr-only">Chọn kho bộ nhớ</legend>
        {choices.map((choice) => <label key={choice.value || "auto"} className={status?.choice === choice.value ? "selected" : ""}>
          <input type="radio" name="memory-store" checked={status?.choice === choice.value} onChange={() => void choose(choice.value)} />
          <span><strong>{choice.label}</strong><small>{choice.detail}</small></span>
        </label>)}
      </fieldset>
      <p className="settings-status" role="status">Đang dùng: <strong>{status ? activeText : "…"}</strong>
        {status && <> · DB của app: {status.databaseCount ?? "?"} ghi nhớ{status.vault ? ` · Obsidian: ${status.obsidianCount ?? "chưa khởi tạo"}${status.obsidianCount !== null ? " ghi nhớ" : ""}` : ""}</>}
      </p>
      <div className="vault-controls">
        <button className="secondary-button" disabled={!available || busy || !status?.vault} onClick={() => void copy("database")} title={status?.vault ? "" : "Kết nối vault Obsidian trước"}>Sao chép Obsidian → DB</button>
        <button className="secondary-button" disabled={!available || busy || !status?.vault} onClick={() => void copy("obsidian")} title={status?.vault ? "" : "Kết nối vault Obsidian trước"}>Sao chép DB → Obsidian</button>
        <button className="secondary-button" disabled={!available} aria-expanded={showDb} onClick={() => setShowDb((open) => !open)}>{showDb ? "Ẩn cấu trúc DB" : "Xem cấu trúc DB"}</button>
      </div>
      {message && <p className="settings-status" role="status">{message}</p>}
      {showDb && available && <DatabaseView />}
      <div className="db-reset">
        <strong>Reset dữ liệu DB</strong>
        <small>Xoá mọi phiên, tin nhắn, ghi nhớ trong DB của app và việc ghi nhớ đang chờ. Giữ cài đặt (model, vault, kho bộ nhớ). Không đụng tới vault Obsidian. Dữ liệu bị xoá được ghi đè trong file DB, không khôi phục được.</small>
        {!confirmReset
          ? <button className="secondary-button danger" disabled={!available || busy} onClick={() => setConfirmReset(true)}>Reset dữ liệu DB…</button>
          : <div className="db-reset-confirm" role="alertdialog" aria-label="Xác nhận reset dữ liệu DB">
              <p>{keepBackup ? "Xoá toàn bộ phiên và ghi nhớ trong DB? Chỉ khôi phục được bằng bản sao lưu." : "Xoá hẳn toàn bộ phiên và ghi nhớ trong DB, cùng các bản sao lưu từ lần reset trước? Không khôi phục được."}</p>
              <label><input type="checkbox" checked={keepBackup} disabled={busy} onChange={(event) => setKeepBackup(event.target.checked)} /> Giữ một bản sao lưu cạnh file DB (mã hoá như DB)</label>
              <div className="vault-controls">
                <button className="primary-button danger" disabled={busy} onClick={() => void reset()}>{busy ? "Đang xoá…" : keepBackup ? "Xoá và sao lưu" : "Xoá hẳn"}</button>
                <button className="secondary-button" disabled={busy} onClick={() => setConfirmReset(false)}>Huỷ</button>
              </div>
            </div>}
      </div>
    </section>
  );
}
