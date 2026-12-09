import { invoke } from "@tauri-apps/api/core";
import { ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";

type Status = { enabled: boolean; installed: boolean; supported: boolean };
type Metrics = Record<string, { precision: number; recall: number; f1: number; support: number }>;
const labels: Record<string, string> = { PERSON: "Tên người", LOCATION: "Địa danh", ORGANIZATION: "Tổ chức" };

export function NerSettings({ available, visible, onChanged }: { available: boolean; visible: boolean; onChanged: () => void }) {
  const [status, setStatus] = useState<Status>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [metrics, setMetrics] = useState<Metrics>();
  useEffect(() => {
    if (!available || !visible) return;
    let cancelled = false;
    invoke<Status>("ner_status").then((result) => { if (!cancelled) setStatus(result); })
      .catch((reason: unknown) => { if (!cancelled) setError(String(reason)); });
    return () => { cancelled = true; };
  }, [available, visible]);

  async function run(task: string, action: () => Promise<void>) {
    setBusy(task);
    setError("");
    try { await action(); }
    catch (reason) { setError(String(reason)); }
    finally {
      try { setStatus(await invoke<Status>("ner_status")); } catch (reason) { setError(String(reason)); }
      setBusy("");
    }
  }

  return <section className="settings-section connection-settings">
    <h2><ShieldCheck size={17} aria-hidden="true" /> Bộ lọc riêng tư</h2>
    <p>Bộ lọc mẫu che số điện thoại, email và các mẫu dữ liệu nhạy cảm. NER tiếng Việt bổ sung tên người, địa danh và tổ chức trước khi xem trước tin gửi tới ChatGPT.</p>
    <p className="settings-status">NlpHUST Electra · chạy trên CPU · khoảng 532 MB trọng số, ngoài dung lượng Python và PyTorch.</p>
    {status?.enabled && !status?.installed && <p role="alert">NER đang bật nhưng runtime chưa sẵn sàng. Cài lại hoặc chuyển về bộ lọc mẫu để tiếp tục gửi.</p>}
    {status && !status.supported && <p>Bộ cài NER hiện hỗ trợ Windows.</p>}
    <div className="connection-actions">
      <button type="button" className="secondary-button" disabled={!available || !status?.supported || !!busy} onClick={() => {
        onChanged();
        void run("install", async () => { setMetrics(undefined); await invoke("ner_install"); });
      }}>{busy === "install" ? "Đang cài NER…" : status?.installed ? "Cài lại NER" : "Cài NER"}</button>
      <label><input type="checkbox" checked={status?.enabled ?? false} disabled={!!busy || !available || !(status?.installed || status?.enabled)}
        onChange={(event) => {
          const enabled = event.target.checked;
          void run("toggle", async () => { await invoke("ner_set_enabled", { enabled }); onChanged(); });
        }} /> Dùng NER cho tin gửi ChatGPT</label>
      <button type="button" className="secondary-button" disabled={!available || !status?.installed || !!busy} onClick={() => {
        void run("benchmark", async () => setMetrics(await invoke<Metrics>("ner_benchmark")));
      }}>{busy === "benchmark" ? "Đang đo…" : "Đo trên mẫu tiếng Việt"}</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {metrics && <table className="ner-metrics"><caption>Kết quả trên mẫu nhỏ của Open Harness</caption>
      <thead><tr><th scope="col">Thực thể</th><th scope="col">Precision</th><th scope="col">Recall</th><th scope="col">F1</th><th scope="col">Số mẫu</th></tr></thead>
      <tbody>{Object.entries(metrics).map(([label, entry]) => <tr key={label}>
        <th scope="row">{labels[label] ?? label}</th>
        <td>{entry.precision.toFixed(2)}</td><td>{entry.recall.toFixed(2)}</td><td>{entry.f1.toFixed(2)}</td><td>{entry.support}</td>
      </tr>)}</tbody>
    </table>}
  </section>;
}

