import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Copy, Globe, HardDrive, Play, Plus, Send, X } from "lucide-react";
import { native } from "./core";
import { locale, t, tr } from "./i18n";

/** A model the page can ask: a plugin's, or a decision model installed in Ollama (`ollama:NAME`). */
export type Target = { id: string; model: string; online: boolean; blocked: string };
type Kind = "choice" | "noul" | "score";
/** One question in the form. `rows`: options (choice), levels from low to high (score), what no and yes mean (noul). */
type Question = { name: string; kind: Kind; ask: string; rows: { key: string; text: string }[] };
type Answer = { type: Kind; choice?: string; noul?: number; score?: number; probabilities?: Record<string, number>; legend?: Record<string, string> };
type Sent = { sent: unknown; masked: Record<string, number> | null };
type Done = Sent & { reply: unknown; answers: Record<string, Answer>; ms: number };
type Result = { preview: Sent } | { done: Done } | { failed: string } | { waiting: true };

const KINDS: Record<Kind, string> = { choice: t("Chọn một đáp án"), noul: t("Có hay không"), score: t("Chấm điểm") };
const blank = (kind: Kind): Question["rows"] => kind === "noul" ? [{ key: "false", text: "" }, { key: "true", text: "" }] : [{ key: "", text: "" }, { key: "", text: "" }];
const options = (...rows: [string, string][]) => rows.map(([key, text]) => ({ key, text }));
const levels = (...rows: string[]) => rows.map((text) => ({ key: "", text }));

const SAMPLES: { label: string; input: string; questions: Question[] }[] = [
  { label: t("Phân loại email"), input: t("Từ: Lan <lan.pham@example.com>\nChào shop, mình bị trừ tiền hai lần cho đơn 4821. Nhờ shop hoàn lại khoản dư trong hôm nay giúp mình."), questions: [
    { name: "nhom", kind: "choice", ask: "Which team should handle this message?", rows: options([t("thanh toán"), "Payments, charges, refunds"], [t("kỹ thuật"), "Bugs, errors, the app does not work"], [t("giao hàng"), "Delivery and shipping"], [t("khác"), "Anything else"]) },
    { name: "hoan_tien", kind: "noul", ask: "Is the sender asking for a refund?", rows: blank("noul") },
    { name: "gap", kind: "score", ask: "How urgent is this message?", rows: levels("No time pressure", "Wants an answer soon", "Needs action today") },
  ] },
  { label: t("Kết quả tìm kiếm"), input: t("Câu hỏi: giá vàng hôm nay\nKết quả: Giá vàng SJC sáng nay bán ra 152 triệu đồng một lượng, tăng 500.000 đồng so với hôm qua."), questions: [
    { name: "lien_quan", kind: "score", ask: "How well does the result answer the question?", rows: levels("Not related", "Same topic, does not answer it", "Answers it directly") },
    { name: "tin_moi", kind: "noul", ask: "Does the result describe today?", rows: blank("noul") },
  ] },
  { label: t("Ghi chú đáng nhớ"), input: t("Mình dị ứng tôm, sau này gợi ý món ăn thì tránh giúp mình nhé."), questions: [
    { name: "nen_nho", kind: "noul", ask: "Should an assistant remember this for future conversations?", rows: options(["false", "Only matters now"], ["true", "A lasting fact or preference about the person"]) },
    { name: "loai", kind: "choice", ask: "What kind of information is it?", rows: options([t("sở thích"), "A like or dislike"], [t("sức khoẻ"), "Health or allergies"], [t("công việc"), "Work or study"], [t("khác"), "Anything else"]) },
  ] },
];

/** The form as the JSON a model gets. Throws what is missing. */
function build(input: string, questions: Question[]) {
  const text = input.trim();
  let state: unknown = text;
  if (/^[[{]/.test(text)) try { state = JSON.parse(text); } catch { /* plain text that starts with a bracket */ }
  const out: Record<string, unknown> = {};
  for (const [index, { name, kind, ask, rows }] of questions.entries()) {
    const id = name.trim();
    if (!/^[A-Za-z0-9_.-]{1,100}$/.test(id)) throw new Error(t("Câu hỏi {0}: tên chỉ gồm chữ không dấu, số, gạch dưới, chấm hoặc gạch nối.", index + 1));
    if (id in out) throw new Error(t("Có hai câu hỏi cùng tên {0}.", id));
    if (!ask.trim()) throw new Error(t("Câu hỏi {0}: chưa có nội dung hỏi.", id));
    const filled = rows.map((row) => ({ key: row.key.trim(), text: row.text.trim() }));
    let criteria: unknown;
    if (kind === "noul") {
      const said = filled.filter((row) => row.text);
      criteria = said.length ? Object.fromEntries(said.map((row) => [row.key, row.text])) : undefined;
    } else if (kind === "score") {
      criteria = filled.filter((row) => row.text).map((row) => row.text);
      if ((criteria as string[]).length < 2) throw new Error(t("Câu hỏi {0}: cần ít nhất hai mức điểm.", id));
    } else {
      const named = filled.filter((row) => row.key);
      criteria = Object.fromEntries(named.map((row) => [row.key, row.text || row.key]));
      if (Object.keys(criteria as object).length < 2) throw new Error(t("Câu hỏi {0}: cần ít nhất hai đáp án khác nhau.", id));
    }
    out[id] = { type: kind, instructions: ask.trim(), ...(criteria ? { criteria } : {}) };
  }
  return { state, questions: out };
}

/** The request JSON as form fields. Throws when it is not one the form can show. */
function read(json: string): { input: string; questions: Question[] } {
  const { state, questions } = JSON.parse(json);
  if (state === undefined || typeof questions !== "object" || !questions) throw new Error(t("JSON cần có state và questions."));
  return {
    input: typeof state === "string" ? state : JSON.stringify(state, null, 2),
    questions: Object.entries<{ type: Kind; instructions?: unknown; criteria?: unknown }>(questions).map(([name, q]) => {
      if (!(q?.type in KINDS) || typeof q.instructions !== "string") throw new Error(t("Câu hỏi {0} có kiểu mà biểu mẫu không hiển thị được.", name));
      const given = (q.criteria ?? {}) as Record<string, string> | string[];
      const rows = q.type === "score" ? levels(...Object.values(given)) : q.type === "choice" ? options(...Object.entries(given as Record<string, string>)) : blank("noul").map((row) => ({ ...row, text: (given as Record<string, string>)[row.key] ?? "" }));
      return { name, kind: q.type, ask: q.instructions, rows: rows.length ? rows : blank(q.type) };
    }),
  };
}

const pretty = (value: unknown) => JSON.stringify(value, null, 2);
const percent = (value: number) => `${(value * 100).toLocaleString(locale, { maximumFractionDigits: 1 })}%`;
const number = (value: number) => value.toLocaleString(locale, { maximumFractionDigits: 2 });

function Bar({ label, value, best }: { label: string; value: number; best?: boolean }) {
  return <li className={best ? "is-best" : ""}><span>{label}</span><b>{percent(value)}</b><i aria-hidden="true"><i style={{ width: `${Math.max(0, Math.min(1, value)) * 100}%` }} /></i></li>;
}

function AnswerView({ name, answer }: { name: string; answer: Answer }) {
  const shares = Object.entries(answer.probabilities ?? {});
  const top = Math.max(...shares.map(([, value]) => value));
  const yes = answer.noul ?? 0;
  return <section className="play-answer">
    <h4><code>{name}</code>{answer.type === "choice" ? answer.choice : answer.type === "noul" ? (yes >= 0.5 ? t("Có") : t("Không")) : t("{0} trên {1}", number(answer.score ?? 0), Math.max(shares.length - 1, 1))}</h4>
    <ul>{answer.type === "noul" ? <><Bar label={t("Có")} value={yes} best={yes >= 0.5} /><Bar label={t("Không")} value={1 - yes} best={yes < 0.5} /></>
      : (answer.type === "score" ? shares : [...shares].sort((a, b) => b[1] - a[1])).map(([key, value]) => <Bar key={key} label={answer.legend?.[key] ? `${key} · ${answer.legend[key]}` : key} value={value} best={value === top} />)}</ul>
  </section>;
}

function Json({ title, value }: { title: string; value: unknown }) {
  const text = pretty(value);
  return <details className="play-json"><summary>{title}</summary><div><button type="button" className="secondary-button" onClick={() => void navigator.clipboard.writeText(text)}><Copy size={12} />{t("Sao chép")}</button><pre tabIndex={0}>{text}</pre></div></details>;
}

/** Cookbook → Phòng thử → Thử JSON: any text, any questions, to any decision model. */
export function DecisionPlayground({ targets }: { targets: Target[] }) {
  const [input, setInput] = useState(SAMPLES[0].input);
  const [questions, setQuestions] = useState<Question[]>(SAMPLES[0].questions);
  const [json, setJson] = useState<string | null>(null);
  const [picked, setPicked] = useState<string[] | null>(null);
  const [results, setResults] = useState<Record<string, Result>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const usable = targets.filter((target) => !target.blocked);
  // Until the person picks: the first model on this machine, never an online one.
  const chosen = usable.filter((target) => picked ? picked.includes(target.id) : target.id === usable.find((item) => !item.online)?.id);
  // A preview or an answer belongs to the request it was made from.
  const edited = () => { setResults({}); setError(""); };
  const change = (index: number, next: Partial<Question>) => { edited(); setQuestions((all) => all.map((q, i) => i === index ? { ...q, ...next } : q)); };
  const show = (id: string, result: Result) => { if (alive.current) setResults((all) => ({ ...all, [id]: result })); };

  function request() {
    if (json === null) return build(input, questions);
    const body = JSON.parse(json);
    if (body?.state === undefined || typeof body.questions !== "object" || !body.questions) throw new Error(t("JSON cần có state và questions."));
    return { state: body.state, questions: body.questions };
  }

  /** An online model first shows what would leave this machine; `confirmed` sends it. */
  async function ask(list: Target[], confirmed: boolean) {
    setError("");
    let body: { state: unknown; questions: unknown };
    try { body = request(); } catch (failure) { setError(failure instanceof SyntaxError ? t("JSON chưa đúng cú pháp: {0}", failure.message) : (failure as Error).message); return; }
    setBusy(true);
    // One after another, so each time is the model's own.
    for (const target of list) {
      const preview = target.online && !confirmed;
      show(target.id, { waiting: true });
      try {
        const reply = await invoke<Done>("decision_send", { id: target.id, request: JSON.stringify(body), preview });
        show(target.id, preview ? { preview: reply } : { done: reply });
      } catch (failure) { show(target.id, { failed: tr(String(failure)) }); }
    }
    if (alive.current) setBusy(false);
  }

  function toggleJson() {
    setError("");
    try {
      if (json === null) setJson(pretty(build(input, questions)));
      else { const next = read(json); setInput(next.input); setQuestions(next.questions); setJson(null); }
    } catch (failure) { setError(failure instanceof SyntaxError ? t("JSON chưa đúng cú pháp: {0}", failure.message) : (failure as Error).message); }
  }

  const maskedList = (masked: Sent["masked"]) => Object.entries(masked ?? {}).map(([kind, count]) => `${kind} ×${count}`).join(", ");

  return <div className="play">
    <div className="play-request">
      <div className="play-samples"><span>{t("Mẫu:")}</span>{SAMPLES.map((sample) => <button key={sample.label} type="button" className="secondary-button" disabled={busy} onClick={() => { edited(); setJson(null); setInput(sample.input); setQuestions(sample.questions); }}>{sample.label}</button>)}
        <button type="button" className="secondary-button play-toggle" aria-pressed={json !== null} disabled={busy} onClick={toggleJson}>{json === null ? t("Sửa dạng JSON") : t("Về biểu mẫu")}</button></div>
      {json !== null ? <label className="play-field">{t("JSON gửi cho model")}<textarea className="play-code" rows={24} spellCheck={false} value={json} disabled={busy} onChange={(event) => { edited(); setJson(event.target.value); }} /></label> : <>
        <label className="play-field">{t("Nội dung cho model đọc (chữ hoặc JSON)")}<textarea rows={5} value={input} disabled={busy} onChange={(event) => { edited(); setInput(event.target.value); }} /></label>
        {questions.map((question, index) => <fieldset key={index} className="play-question" disabled={busy}>
          <legend>{t("Câu hỏi {0}", index + 1)}</legend>
          <div className="play-row">
            <input aria-label={t("Tên câu hỏi")} value={question.name} maxLength={100} onChange={(event) => change(index, { name: event.target.value })} />
            <select aria-label={t("Kiểu câu hỏi")} value={question.kind} onChange={(event) => { const kind = event.target.value as Kind; change(index, { kind, rows: blank(kind) }); }}>{(Object.keys(KINDS) as Kind[]).map((kind) => <option key={kind} value={kind}>{KINDS[kind]}</option>)}</select>
            <button type="button" className="icon-button" aria-label={t("Bỏ câu hỏi {0}", index + 1)} disabled={questions.length === 1} onClick={() => { edited(); setQuestions(questions.filter((_, i) => i !== index)); }}><X size={14} /></button>
          </div>
          <input aria-label={t("Nội dung hỏi")} placeholder={t("Hỏi gì? Viết tiếng Anh thường cho kết quả tốt hơn")} value={question.ask} onChange={(event) => change(index, { ask: event.target.value })} />
          {question.rows.map((row, at) => {
            const edit = (next: Partial<typeof row>) => change(index, { rows: question.rows.map((r, i) => i === at ? { ...r, ...next } : r) });
            return <div className="play-row" key={at}>
              {question.kind === "choice" ? <input aria-label={t("Đáp án {0}", at + 1)} placeholder={t("Đáp án {0}", at + 1)} value={row.key} onChange={(event) => edit({ key: event.target.value })} />
                : <span className="play-level">{question.kind === "score" ? t("Mức {0}", at) : row.key === "true" ? t("Có nghĩa là") : t("Không nghĩa là")}</span>}
              <input aria-label={t("Mô tả")} placeholder={question.kind === "noul" ? t("Không bắt buộc") : t("Mô tả")} value={row.text} onChange={(event) => edit({ text: event.target.value })} />
              {question.kind !== "noul" && <button type="button" className="icon-button" aria-label={t("Bỏ dòng {0}", at + 1)} disabled={question.rows.length <= 2} onClick={() => change(index, { rows: question.rows.filter((_, i) => i !== at) })}><X size={13} /></button>}
            </div>;
          })}
          {question.kind !== "noul" && question.rows.length < (question.kind === "score" ? 10 : 26) && <button type="button" className="secondary-button play-add" onClick={() => change(index, { rows: [...question.rows, { key: "", text: "" }] })}><Plus size={12} />{question.kind === "score" ? t("Thêm mức") : t("Thêm đáp án")}</button>}
        </fieldset>)}
        <button type="button" className="secondary-button play-add" disabled={busy || questions.length >= 64} onClick={() => { edited(); setQuestions([...questions, { name: `cau_${questions.length + 1}`, kind: "noul", ask: "", rows: blank("noul") }]); }}><Plus size={13} />{t("Thêm câu hỏi")}</button>
      </>}
    </div>

    <div className="play-results">
      <fieldset className="play-models" disabled={busy}><legend>{t("Model")}</legend>
        {targets.length === 0 && <p>{t("Chưa có model quyết định nào. Cài plugin Model quyết định Kev rồi tải model ở mục So sánh.")}</p>}
        {targets.map((target) => <label key={target.id}><input type="checkbox" disabled={!!target.blocked} checked={chosen.includes(target)} onChange={(event) => { const ids = chosen.map((item) => item.id); setPicked(event.target.checked ? [...ids, target.id] : ids.filter((id) => id !== target.id)); }} />
          <span>{target.model}<small>{target.online ? <Globe size={11} aria-hidden="true" /> : <HardDrive size={11} aria-hidden="true" />}{target.blocked || (target.online ? t("Online, che thông tin trước khi gửi") : t("Chạy trên máy"))}</small></span></label>)}
      </fieldset>
      <button type="button" className="primary-button play-run" disabled={!native || busy || !chosen.length} onClick={() => { setResults({}); void ask(chosen, false); }}><Play size={13} />{busy ? t("Đang chạy…") : t("Chạy")}</button>
      {error && <p className="cookbook-callout cookbook-error" role="alert">{error}</p>}
      <div aria-live="polite">{targets.filter((target) => results[target.id]).map((target) => {
        const result = results[target.id];
        return <article key={target.id} className="play-result">
          <h3>{target.model}{"done" in result && <small>{result.done.ms < 1000 ? t("{0} mili giây", result.done.ms) : t("{0} giây", number(result.done.ms / 1000))}</small>}</h3>
          {"waiting" in result && <p>{t("Đang chờ model…")}</p>}
          {"failed" in result && <p className="play-failed">{result.failed}</p>}
          {"preview" in result && <><p>{maskedList(result.preview.masked) ? t("Chưa gửi. Đã che: {0}. Xem lại bản sẽ rời máy:", maskedList(result.preview.masked)) : t("Chưa gửi. Bộ lọc không thấy gì cần che. Xem lại bản sẽ rời máy:")}</p>
            <pre className="play-preview" tabIndex={0}>{pretty(result.preview.sent)}</pre>
            <button type="button" className="secondary-button" disabled={busy} onClick={() => void ask([target], true)}><Send size={13} />{t("Gửi bản này")}</button></>}
          {"done" in result && <>{Object.entries(result.done.answers ?? {}).map(([name, answer]) => <AnswerView key={name} name={name} answer={answer} />)}
            <Json title={t("JSON gửi đi")} value={result.done.sent} /><Json title={t("JSON trả về")} value={result.done.reply} /></>}
        </article>;
      })}</div>
      <p className="cookbook-table-note">{t("Lần chạy đầu gồm cả thời gian nạp model. Xác suất là mức chắc của model, không bảo đảm đúng. Nội dung ở đây không được lưu lại.")}</p>
    </div>
  </div>;
}
