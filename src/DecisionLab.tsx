import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Download, FlaskConical, Globe, HardDrive, Square } from "lucide-react";
import { DecisionPlayground, type Target } from "./DecisionPlayground";
import { native } from "./core";
import { cookbook } from "./cookbook-api";
import { locale, t, tr } from "./i18n";

type Candidate = { id: string; name: string; model: string; online: boolean; selected: boolean; installed: boolean | null; needsKey: boolean };
type Case = { text: string; action: string; kind?: string; current?: boolean };
type Choice = { action: string; kind: string; current: boolean; probability: number | null };
type Reading = { choice: Choice; ms: number };
type Score = { done: number; total: number; action: number; kind: [number, number]; current: [number, number]; ms: number[]; sure: [number, number] | null; wrong: { text: string; expected: string; got: string }[]; failed: string };

const ACTIONS: Record<string, string> = { open_page: t("Mở trang"), find_info: t("Tra cứu"), use_computer: t("Làm với tệp, chạy lệnh"), chat: t("Trò chuyện, viết") };
const KINDS: Record<string, string> = { video_or_music: t("video, nhạc"), product: t("sản phẩm"), news: t("tin tức"), map: t("bản đồ"), homepage: t("trang chủ"), document: t("tài liệu"), other: t("loại khác") };
const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
const seconds = (ms: number) => t("{0} giây", (ms / 1000).toLocaleString(locale, { maximumFractionDigits: 2 }));
const QUICK = 24;
/** Every nth case, so the short run has the same mix as the full one. */
const pick = (cases: Case[], count: number) => count >= cases.length ? cases : Array.from({ length: count }, (_, i) => cases[Math.floor((i * cases.length) / count)]);

/** Cookbook → Phòng thử: which model reads what a request asks for, measured on the same requests. */
export function DecisionLab({ visible, installed, onChanged }: { visible: boolean; installed: string[]; onChanged: () => void }) {
  const [view, setView] = useState<"compare" | "json">("compare");
  const [models, setModels] = useState<Candidate[]>([]);
  const [cases, setCases] = useState<Case[]>([]);
  const [scores, setScores] = useState<Record<string, Score>>({});
  const [running, setRunning] = useState<string | null>(null); // a model id ("" is the app's own), or "try"
  const [full, setFull] = useState(false);
  const [pull, setPull] = useState<{ id: string; text: string } | null>(null);
  const [error, setError] = useState("");
  const [text, setText] = useState("");
  const [tried, setTried] = useState<Record<string, Reading | string>>({});
  const stop = useRef(false);
  const alive = useRef(true);

  const refresh = useCallback(async () => {
    if (!native) return;
    try {
      const next = await invoke<Candidate[]>("decision_models");
      if (alive.current) setModels(next);
    } catch (failure) { if (alive.current) setError(tr(String(failure))); }
  }, []);
  useEffect(() => { alive.current = true; return () => { alive.current = false; stop.current = true; }; }, []);
  useEffect(() => { if (visible) void refresh(); }, [visible, refresh]);
  useEffect(() => { if (native) invoke<Case[]>("decision_cases").then(setCases, () => undefined); }, []);

  const ready = (model: Candidate) => model.installed !== false && !model.needsKey;
  const read = (model: Candidate, message: string) => invoke<Reading>("decision_try", { id: model.id, text: message });

  async function measure(model: Candidate) {
    const chosen = pick(cases, full ? cases.length : QUICK);
    const score: Score = { done: 0, total: chosen.length, action: 0, kind: [0, 0], current: [0, 0], ms: [], sure: null, wrong: [], failed: "" };
    const show = () => { if (alive.current) setScores((all) => ({ ...all, [model.id]: { ...score, ms: [...score.ms], wrong: [...score.wrong] } })); };
    stop.current = false;
    setRunning(model.id);
    show();
    try {
      // The first call loads the model; its time says nothing about the others.
      await read(model, chosen[0].text);
      for (const item of chosen) {
        if (stop.current) break;
        const { choice, ms } = await read(model, item.text);
        const right = choice.action === item.action;
        score.done += 1;
        score.ms.push(ms);
        if (right) score.action += 1;
        else score.wrong.push({ text: item.text, expected: item.action, got: choice.action });
        if (item.kind) { score.kind[1] += 1; if (choice.kind === item.kind) score.kind[0] += 1; }
        if (item.current !== undefined) { score.current[1] += 1; if (choice.current === item.current) score.current[0] += 1; }
        if (choice.probability !== null) {
          score.sure ??= [0, 0];
          if (choice.probability >= 0.8) { score.sure[1] += 1; if (right) score.sure[0] += 1; }
        }
        show();
      }
    } catch (failure) { score.failed = tr(String(failure)); show(); }
    if (alive.current) setRunning(null);
  }

  async function use(model: Candidate) {
    setError("");
    try { await invoke("decision_select", { id: model.id }); await refresh(); }
    catch (failure) { setError(tr(String(failure))); }
  }

  async function install(model: Candidate) {
    setPull({ id: model.id, text: t("Đang bắt đầu tải…") });
    try {
      await cookbook.download(model.model, (event) => {
        if (!alive.current) return;
        if (event.type === "downloaded" || event.type === "ready") { setPull(null); void refresh(); onChanged(); }
        else if (event.type === "failed" || event.type === "cancelled") { setPull(null); setError(event.error ? tr(event.error) : t("Đã dừng tải.")); }
        else setPull({ id: model.id, text: event.total ? `${Math.round(((event.completed || 0) / event.total) * 100)}%` : t("Đang tải") });
      });
    } catch (failure) { setPull(null); setError(tr(String(failure))); }
  }

  async function tryText() {
    const message = text.trim();
    if (!message) return;
    setTried({});
    setRunning("try");
    // One after another: together they would share the CPU and all look slow. Nothing the person
    // types here goes online unless that model is the one in use.
    for (const model of models.filter((m) => ready(m) && (!m.online || m.selected))) {
      const result = await read(model, message).catch((failure) => tr(String(failure)));
      if (alive.current) setTried((all) => ({ ...all, [model.id]: result }));
    }
    if (alive.current) setRunning(null);
  }

  const targets: Target[] = [
    ...models.filter((model) => model.id).map((model) => ({ id: model.id, model: model.model, online: model.online, blocked: model.needsKey ? t("Nhập API key trong mục Plugin") : model.installed === false ? t("Chưa tải, tải ở mục So sánh") : "" })),
    ...installed.filter((name) => !models.some((model) => model.id && !model.online && model.model === name)).map((name) => ({ id: `ollama:${name}`, model: name, online: /[:-]cloud$/i.test(name), blocked: "" })),
  ];

  return <section className="decision-lab">
    <div className="decision-head"><h2>{t("Model quyết định")}</h2>
      <div className="decision-views" role="group" aria-label={t("Cách thử")}>
        <button type="button" aria-pressed={view === "compare"} onClick={() => setView("compare")}>{t("So sánh")}</button>
        <button type="button" aria-pressed={view === "json"} onClick={() => setView("json")}>{t("Thử JSON")}</button>
      </div></div>
    <div hidden={view !== "json"}><DecisionPlayground targets={targets} /></div>
    <div className="decision-compare" hidden={view !== "compare"}>
    <p className="cookbook-section-help">{t("Model đọc yêu cầu để chọn việc cho Agent: mở trang, tra cứu, làm với tệp hay chỉ trò chuyện. Thêm model khác bằng plugin (nhóm Cơ bản có Kev, nhóm Kết nối có Jev); tắt hoặc gỡ plugin thì app quay lại model mặc định.")}</p>
    {!native && <p className="cookbook-callout">{t("Mở ứng dụng desktop để đọc cấu hình máy, tải và nạp model.")}</p>}
    {error && <p className="cookbook-callout cookbook-error" role="alert">{error}</p>}
    <div className="cookbook-table-wrap"><table className="cookbook-table">
      <thead><tr><th scope="col">Model</th><th scope="col">{t("Chọn đúng việc")}</th><th scope="col">{t("Đúng loại nội dung")}</th><th scope="col">{t("Biết cần tin mới")}</th><th scope="col" title={t("Thời gian giữa của các câu, không tính lần nạp model")}>{t("Mỗi câu")}</th><th scope="col"><span className="sr-only">{t("Thao tác")}</span></th></tr></thead>
      <tbody>{models.map((model) => {
        const score = scores[model.id];
        const of = (pair?: [number, number]) => pair?.[1] ? `${pair[0]}/${pair[1]}` : "—";
        return <tr key={model.id} className={model.selected ? "is-selected" : ""}>
          <td><strong>{tr(model.name)}</strong><small>{model.model}<span className="decision-where">{model.online ? <Globe size={11} aria-hidden="true" /> : <HardDrive size={11} aria-hidden="true" />}{model.online ? t("Online, che thông tin trước khi gửi") : t("Chạy trên máy")}</span></small></td>
          <td>{score ? of([score.action, score.done]) : "—"}{running === model.id && score && <small>{t("đang đo {0}/{1}", score.done, score.total)}</small>}{score?.failed && <small className="decision-failed">{score.failed}</small>}</td>
          <td>{of(score?.kind)}</td>
          <td>{of(score?.current)}</td>
          <td>{score?.ms.length ? seconds(median(score.ms)) : "—"}</td>
          <td className="cookbook-row-actions">
            {model.needsKey ? <small>{t("Nhập API key trong mục Plugin")}</small>
              : model.installed === false ? <button className="secondary-button" disabled={!!pull} onClick={() => void install(model)}><Download size={13} />{pull?.id === model.id ? pull.text : t("Tải")}</button>
              : running === model.id ? <button className="secondary-button" onClick={() => { stop.current = true; }}><Square size={12} />{t("Dừng")}</button>
              : <button className="secondary-button" disabled={running !== null || !cases.length} onClick={() => void measure(model)}><FlaskConical size={13} />{t("Đo")}</button>}
            {model.selected ? <span className="decision-in-use"><Check size={13} aria-hidden="true" />{t("Đang dùng")}</span>
              : <button className="secondary-button" disabled={!ready(model)} onClick={() => void use(model)}>{t("Dùng model này")}</button>}
          </td>
        </tr>;
      })}</tbody>
    </table></div>
    <label className="decision-full"><input type="checkbox" checked={full} disabled={running !== null} onChange={(event) => setFull(event.target.checked)} />{t("Đo đủ {0} câu thay vì {1}. Model chạy trên CPU cần vài phút.", cases.length, QUICK)}</label>
    <p className="cookbook-table-note">{t("Bộ câu đo do dự án viết sẵn, không lấy từ hội thoại của bạn. Đo model online tốn lượt gọi của API key.")}</p>
    {models.filter((model) => scores[model.id]?.done).map((model) => {
      const { wrong, sure } = scores[model.id];
      return <details key={model.id} className="decision-wrong"><summary>{t("{0}: {1} câu chọn sai việc", model.model, wrong.length)}</summary>
        {sure && <p>{sure[1] ? t("Khi model chắc từ 80% trở lên: đúng {0}/{1} câu.", sure[0], sure[1]) : t("Chưa có câu nào model chắc từ 80% trở lên.")}</p>}
        <ul>{wrong.map((item) => <li key={item.text}>{item.text}<small>{t("đáp án {0} · model chọn {1}", ACTIONS[item.expected], ACTIONS[item.got])}</small></li>)}</ul>
      </details>;
    })}
    <form className="decision-try" onSubmit={(event) => { event.preventDefault(); void tryText(); }}>
      <label htmlFor="decision-text">{t("Thử câu của bạn")}</label>
      <div><input id="decision-text" value={text} maxLength={500} placeholder={t("Ví dụ: mở bài Nơi này có anh")} onChange={(event) => setText(event.target.value)} /><button className="secondary-button" disabled={!native || running !== null || !text.trim()}>{running === "try" ? t("Đang đọc…") : t("Thử")}</button></div>
      <ul aria-live="polite">{models.filter((model) => tried[model.id]).map((model) => {
        const result = tried[model.id];
        return <li key={model.id}><strong>{model.model}</strong>{typeof result === "string" ? result : <>
          {ACTIONS[result.choice.action]} · {KINDS[result.choice.kind]}{result.choice.current && ` · ${t("cần tin mới")}`}
          {result.choice.probability !== null && ` · ${t("chắc {0}%", Math.round(result.choice.probability * 100))}`} · {seconds(result.ms)}</>}</li>;
      })}</ul>
    </form>
    </div>
  </section>;
}
