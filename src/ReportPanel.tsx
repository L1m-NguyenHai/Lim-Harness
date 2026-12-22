import { invoke } from "@tauri-apps/api/core";
import { FileText, ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";
import type { VaultHit } from "./core";
import { locale, t, tr } from "./i18n";

type Review = { id: string; path: string; replaces: boolean; diff: string };
type History = { at: string; file: string; sources: string[]; status: "done" | "denied" | "error" };

export function ReportPanel({ session, available, visible, vault, workspace, model, openSettings }: {
  session: string; available: boolean; visible: boolean; vault: string; workspace: string; model: string; openSettings: () => void;
}) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<VaultHit[]>([]);
  const [chosen, setChosen] = useState<VaultHit[]>([]);
  const [searched, setSearched] = useState(false);
  const [topic, setTopic] = useState(t("Báo cáo tuần"));
  const [filename, setFilename] = useState("bao-cao-tuan.md");
  const [body, setBody] = useState("");
  const [review, setReview] = useState<Review | null>(null);
  const [history, setHistory] = useState<History[]>([]);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  useEffect(() => {
    if (!available || !visible) return;
    let cancelled = false;
    invoke<History[]>("report_audit", { session }).then((result) => {
      if (!cancelled) setHistory(result);
    }).catch((reason: unknown) => { if (!cancelled) setError(tr(String(reason))); });
    return () => { cancelled = true; };
  }, [session, available, visible, revision]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice("");
    try { await action(); }
    catch (reason) { setError(tr(String(reason))); }
    finally { setBusy(false); }
  }

  function select(hit: VaultHit) {
    setChosen((items) => items.some((note) => note.path === hit.path)
      ? items.filter((note) => note.path !== hit.path) : [...items, hit]);
  }

  const sources = chosen.map((note) => note.path);
  const locked = busy || !!review;
  return <section className="settings-section connection-settings">
    <h2><FileText size={18} aria-hidden="true" />{t(" Báo cáo từ Obsidian")}</h2>
    {!(vault && workspace) && <div className="connection-actions">
      <p>{!vault ? t("Kết nối vault Obsidian để chọn nguồn.") : t("Chọn thư mục làm việc của phiên để lưu báo cáo.")}</p>
      <button type="button" className="secondary-button" onClick={openSettings}>{t("Mở Cài đặt")}</button>
    </div>}
    {available && vault && <div className="connection-fields">
      <form className="connection-fields" onSubmit={(event) => {
        event.preventDefault();
        void run(async () => { setHits(await invoke<VaultHit[]>("report_search", { query })); setSearched(true); });
      }}>
        <label>{t("Tìm ghi chú trong vault ")}<input value={query} onChange={(event) => setQuery(event.target.value)} disabled={locked} maxLength={500} placeholder={t("Ví dụ: tiến độ đồ án")} /></label>
        <div><button type="submit" className="secondary-button" disabled={locked || !query.trim()}>{t("Tìm nguồn")}</button></div>
      </form>
      {searched && !hits.length && <p>{t("Chưa tìm thấy ghi chú phù hợp.")}</p>}
      {hits.length > 0 && <fieldset className="report-source-list" disabled={locked}>
        <legend>{t("Nguồn tìm thấy")}</legend>
        {hits.map((hit) => {
          const selected = chosen.some((item) => item.path === hit.path);
          return <label key={hit.path}><input type="checkbox" checked={selected} disabled={!selected && chosen.length >= 5}
            onChange={() => select(hit)} /><span>{hit.title}<small>{hit.path}</small></span></label>;
        })}
      </fieldset>}
      {chosen.length > 0 && <div className="connection-actions" aria-label={t("Nguồn đã chọn")}>
        {chosen.map((note) => <button key={note.path} type="button" className="secondary-button" disabled={locked} onClick={() => select(note)} title={note.path}>
          {t("Bỏ ")}{note.title}
        </button>)}
      </div>}
      <label>{t("Chủ đề báo cáo ")}<input value={topic} onChange={(event) => setTopic(event.target.value)} disabled={locked} maxLength={200} /></label>
      <div className="connection-actions">
        {([true, false] as const).map((useModel) => <button key={String(useModel)} type="button" className={useModel ? "primary-button" : "secondary-button"}
          disabled={locked || !sources.length || !topic.trim() || (useModel && !model)}
          onClick={() => void run(async () => setBody(await invoke<string>("report_draft", { session, sources, topic, useModel })))}>
          {useModel ? t("Soạn bằng Ollama") : t("Tạo từ trích đoạn")}
        </button>)}
      </div>
      <label>{t("Bản nháp Markdown ")}<textarea rows={7} value={body} maxLength={64000} disabled={locked} onChange={(event) => setBody(event.target.value)} /></label>
      <label>{t("Tệp đích ")}<input value={filename} maxLength={150} disabled={locked} onChange={(event) => setFilename(event.target.value)} /></label>
      {workspace && <small title={workspace}>{workspace}</small>}
      {!review && <div><button type="button" className="primary-button" disabled={locked || !workspace || !body.trim() || !sources.length}
        onClick={() => void run(async () => setReview(await invoke<Review>("report_preview", { session, name: filename, sources, body })))}>
        {t("Xem trước thay đổi")}
      </button></div>}
      {review && <section className="agent-approval report-review" aria-label={t("Duyệt báo cáo")}>
        <p><ShieldCheck size={15} aria-hidden="true" /><strong>{review.replaces ? t("Cập nhật Markdown đã có") : t("Tạo tệp Markdown")}</strong></p>
        <small>{review.path}</small>
        <pre>{review.diff}</pre>
        <div className="agent-approval-actions">
          <button type="button" className="primary-button" disabled={busy} onClick={() => void run(async () => {
            const id = review.id;
            setReview(null);
            try {
              await invoke("report_resolve", { session, id, approve: true });
              setNotice(t("Đã lưu ") + review.path);
            } finally { setRevision((value) => value + 1); }
          })}>{t("Cho phép lưu")}</button>
          <button type="button" className="secondary-button" disabled={busy} onClick={() => void run(async () => {
            const id = review.id;
            setReview(null);
            await invoke("report_resolve", { session, id, approve: false });
            setNotice(t("Đã từ chối thao tác ghi."));
            setRevision((value) => value + 1);
          })}>{t("Từ chối")}</button>
        </div>
      </section>}
    </div>}
    {busy && <p role="status">{t("Đang xử lý…")}</p>}
    {error && <p role="alert">{error}</p>}
    {notice && <p role="status">{notice}</p>}
    {!!history.length && <details><summary>{t("Nhật ký báo cáo")}</summary>
      <ul className="connection-audit">{history.map((item, index) => <li key={item.at + index}>
        <time dateTime={item.at}>{new Date(item.at).toLocaleString(locale)}</time>
        <strong>{item.file} · {item.status === "done" ? t("Đã lưu") : item.status === "denied" ? t("Đã từ chối") : t("Lỗi")}</strong>
        <span>{item.sources.join(" · ")}</span>
      </li>)}</ul>
    </details>}
  </section>;
}

