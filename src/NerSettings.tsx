import { invoke } from "@tauri-apps/api/core";
import { ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";

type Status = { enabled: boolean; installed: boolean; supported: boolean; engine: "onnx" | "python"; onnxDir: string; model: string; revision: string; threshold: number; defaultModel: string };
type LogEntry = { at: string; provider: string; model: string; counts: Record<string, number>; ner: boolean };
type Metrics = Record<string, { precision: number; recall: number; f1: number; support: number }>;
const labels: Record<string, string> = { PERSON: "Tên người", LOCATION: "Địa danh", ORGANIZATION: "Tổ chức" };

export function NerSettings({ available, visible, onChanged }: { available: boolean; visible: boolean; onChanged: () => void }) {
  const [status, setStatus] = useState<Status>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [metrics, setMetrics] = useState<Metrics>();
  const [log, setLog] = useState<LogEntry[]>([]);
  const [model, setModel] = useState({ model: "", revision: "", threshold: "0" });
  const [folder, setFolder] = useState("");
  useEffect(() => {
    if (!available || !visible) return;
    let cancelled = false;
    invoke<Status>("ner_status").then((result) => {
      if (cancelled) return;
      setStatus(result);
      setModel({ model: result.model, revision: result.revision, threshold: String(result.threshold) });
    }).catch((reason: unknown) => { if (!cancelled) setError(String(reason)); });
    invoke<LogEntry[]>("privacy_log", { limit: 8 }).then((entries) => { if (!cancelled) setLog(entries); }).catch(() => undefined);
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
    <h2><ShieldCheck size={17} aria-hidden="true" /> Bộ lọc cho model online</h2>
    <p>Mọi thứ gửi tới model không chạy trên máy (ChatGPT, model Ollama <code>-cloud</code>) đều qua bộ lọc: tin nhắn, lịch sử, memory, tệp đính kèm và kết quả tool. Giá trị nhạy cảm được thay bằng nhãn như <code>[EMAIL_1]</code>, và câu trả lời được đổi lại giá trị thật ngay trên máy. Khoá và mật khẩu trong tin mới thì chặn hẳn.</p>
    <p>Bộ lọc mẫu (luôn bật) che email, số điện thoại, CCCD, thẻ, tài khoản, biển số, ngày sinh, khoá, số nhà kèm ngõ/phố và địa chỉ IP. NER bổ sung những gì mẫu không bắt được.</p>
    <fieldset className="ner-engine" disabled={!available || !!busy}>
      <legend>Engine NER</legend>
      <label><input type="radio" name="ner-engine" checked={status?.engine === "onnx"} onChange={() => {
        void run("engine", async () => { await invoke("ner_set_engine", { engine: "onnx" }); onChanged(); });
      }} /> Model PII của bài báo NCKH (XLM-R, ONNX int8, khoảng 270 MB): tên, địa chỉ, ngày sinh, số định danh, URL riêng tư, tên đăng nhập, IP, khoá</label>
      <label><input type="radio" name="ner-engine" checked={status?.engine === "python"} onChange={() => {
        void run("engine", async () => { await invoke("ner_set_engine", { engine: "python" }); onChanged(); });
      }} /> Model Hugging Face qua Python (PyTorch, 1–2 GB): tên người, địa danh, tổ chức</label>
    </fieldset>
    <p className="settings-status">{status?.engine === "onnx" ? "XLM-R PII · ONNX Runtime trong ứng dụng" : status?.model === status?.defaultModel ? "NlpHUST Electra (model giữ chỗ, thay được)" : status?.model} · chạy trên CPU · cài chung với CLI.</p>
    {status?.enabled && !status?.installed && <p role="alert">NER đang bật nhưng runtime chưa sẵn sàng. Cài lại hoặc chuyển về bộ lọc mẫu để tiếp tục gửi.</p>}
    {status?.engine === "onnx" && <form className="ner-model compact" onSubmit={(event) => {
      event.preventDefault();
      onChanged();
      void run("install", async () => { await invoke("ner_install_onnx", { folder }); });
    }}>
      <label>Thư mục model ONNX <input value={folder} placeholder="C:\...\xlmr-pii-onnx" onChange={(e) => setFolder(e.target.value)} spellCheck={false} /></label>
      <button type="submit" className="secondary-button" disabled={!available || !folder.trim() || !!busy}>{busy === "install" ? "Đang cài và kiểm tra…" : status?.installed ? "Cài lại từ thư mục" : "Cài từ thư mục"}</button>
      <small>Thư mục cần model.int8.onnx, tokenizer.json, config.json và onnxruntime.dll (ONNX Runtime 1.20 trở lên). Tệp được chép vào {status?.onnxDir}.</small>
    </form>}
    {status?.engine === "python" && status && !status.supported && <p>Bộ cài NER Python hiện hỗ trợ Windows.</p>}
    <div className="connection-actions">
      {status?.engine === "python" && <button type="button" className="secondary-button" disabled={!available || !status?.supported || !!busy} onClick={() => {
        onChanged();
        void run("install", async () => { setMetrics(undefined); await invoke("ner_install"); });
      }}>{busy === "install" ? "Đang cài NER…" : status?.installed ? "Cài lại NER" : "Cài NER"}</button>}
      <label><input type="checkbox" checked={status?.enabled ?? false} disabled={!!busy || !available || !(status?.installed || status?.enabled)}
        onChange={(event) => {
          const enabled = event.target.checked;
          void run("toggle", async () => { await invoke("ner_set_enabled", { enabled }); onChanged(); });
        }} /> Dùng NER cho mọi model online</label>
      {status?.engine === "python" && <button type="button" className="secondary-button" disabled={!available || !status?.installed || !!busy} onClick={() => {
        void run("benchmark", async () => setMetrics(await invoke<Metrics>("ner_benchmark")));
      }}>{busy === "benchmark" ? "Đang đo…" : "Đo trên mẫu tiếng Việt"}</button>}
    </div>
    <form className={status?.engine === "onnx" ? "ner-model compact" : "ner-model"} onSubmit={(event) => {
      event.preventDefault();
      void run("model", async () => {
        await invoke("ner_configure", { model: model.model, revision: model.revision, threshold: Number(model.threshold) });
        onChanged();
      });
    }}>
      {status?.engine === "python" && <>
        <label>Model NER (Hugging Face) <input value={model.model} onChange={(e) => setModel({ ...model, model: e.target.value })} spellCheck={false} /></label>
        <label>Revision <input value={model.revision} onChange={(e) => setModel({ ...model, revision: e.target.value })} spellCheck={false} /></label>
      </>}
      <label>Ngưỡng tin cậy <input type="number" min="0" max="1" step="0.05" value={model.threshold} onChange={(e) => setModel({ ...model, threshold: e.target.value })} /></label>
      <button type="submit" className="secondary-button" disabled={!available || !!busy}>{status?.engine === "python" ? "Lưu model" : "Lưu ngưỡng"}</button>
      {status?.engine === "python" && <small>Đổi model thì phải cài lại; nhãn cần là PERSON/LOCATION/ORGANIZATION hoặc PER/LOC/ORG.</small>}
    </form>
    {error && <p role="alert">{error}</p>}
    {log.length > 0 && <table className="ner-metrics"><caption>Lượt gửi gần đây tới model online (chỉ ghi loại và số lượng đã che)</caption>
      <thead><tr><th scope="col">Lúc</th><th scope="col">Model</th><th scope="col">Đã che</th></tr></thead>
      <tbody>{log.map((entry) => <tr key={entry.at + entry.model}>
        <td>{new Date(entry.at).toLocaleString("vi-VN")}</td><td>{entry.model}</td>
        <td>{Object.entries(entry.counts).map(([kind, n]) => `${n} ${kind}`).join(", ") || "không có"}{entry.ner ? " · NER" : ""}</td>
      </tr>)}</tbody>
    </table>}
    {metrics && <table className="ner-metrics"><caption>Kết quả trên mẫu nhỏ của Open Harness</caption>
      <thead><tr><th scope="col">Thực thể</th><th scope="col">Precision</th><th scope="col">Recall</th><th scope="col">F1</th><th scope="col">Số mẫu</th></tr></thead>
      <tbody>{Object.entries(metrics).map(([label, entry]) => <tr key={label}>
        <th scope="row">{labels[label] ?? label}</th>
        <td>{entry.precision.toFixed(2)}</td><td>{entry.recall.toFixed(2)}</td><td>{entry.f1.toFixed(2)}</td><td>{entry.support}</td>
      </tr>)}</tbody>
    </table>}
  </section>;
}

