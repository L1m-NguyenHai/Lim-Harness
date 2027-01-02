import { useEffect, useState } from "react";
import { Check, ChevronDown, Circle, CircleDot, MessageCircleQuestion, Square, SquareTerminal } from "lucide-react";
import { core, type BackgroundJob } from "./core";
import type { AgentStep } from "./state";
import { t, tr } from "./i18n";

type Todo = { text: string; status: "todo" | "doing" | "done" };

function todosOf(steps: AgentStep[]): Todo[] {
  const last = steps.filter((step) => step.tool === "update_todos" && step.status === "done").pop();
  const items = last?.args?.items as unknown;
  return Array.isArray(items) ? items.filter((item) => typeof item?.text === "string") : [];
}

const todoLabels: Record<Todo["status"], string> = { todo: t("Chưa làm"), doing: t("Đang làm"), done: t("Xong") };

/** The task list of a turn, as the model last wrote it. */
export function TodoList({ steps = [], live }: { steps?: AgentStep[]; live: boolean }) {
  const items = todosOf(steps);
  if (!items.length) return null;
  const done = items.filter((item) => item.status === "done").length;
  return <details className="todo-list" open={live || done < items.length}>
    <summary><strong>{t("Danh sách việc")}</strong><span>{done}/{items.length}</span><ChevronDown className="activity-caret" size={14} aria-hidden="true" /></summary>
    <ul>
      {items.map((item, index) => {
        const status = todoLabels[item.status] ? item.status : "todo";
        const Icon = status === "done" ? Check : status === "doing" ? CircleDot : Circle;
        return <li key={index} className={status}><Icon size={14} aria-hidden="true" /><span>{item.text}</span><span className="sr-only">{todoLabels[status]}</span></li>;
      })}
    </ul>
  </details>;
}

/** A question of the model: pick an answer, write one, or let the model decide. */
export function QuestionCard({ step, onAnswer }: { step: AgentStep; onAnswer?: (questionId: string, answer: string | null) => Promise<void> }) {
  const [own, setOwn] = useState("");
  const [busy, setBusy] = useState(false);
  const options = step.args?.options as unknown;
  async function answer(text: string | null) {
    if (!onAnswer || busy) return;
    setBusy(true);
    try { await onAnswer(step.approvalId!, text); } finally { setBusy(false); }
  }
  return <form className="agent-question" aria-label={t("Câu hỏi của model")} onSubmit={(event) => { event.preventDefault(); if (own.trim()) void answer(own.trim()); }}>
    <p><MessageCircleQuestion size={15} aria-hidden="true" />{step.args?.question}</p>
    {Array.isArray(options) && options.length > 0 && <div className="question-options">
      {options.map((option) => <button key={String(option)} type="button" className="secondary-button" disabled={busy || !onAnswer} onClick={() => void answer(String(option))}>{String(option)}</button>)}
    </div>}
    <div className="question-own">
      <input type="text" value={own} maxLength={2000} disabled={busy || !onAnswer} onChange={(event) => setOwn(event.target.value)} placeholder={t("Câu trả lời khác")} aria-label={t("Câu trả lời khác")} />
      <button type="submit" className="primary-button" disabled={busy || !onAnswer || !own.trim()}>{t("Trả lời")}</button>
      <button type="button" className="secondary-button" disabled={busy || !onAnswer} onClick={() => void answer(null)}>{t("Để model tự chọn")}</button>
    </div>
  </form>;
}

/** Commands the model left running; each can be read and stopped at any time. */
export function BackgroundJobs({ onError }: { onError: (message: string) => void }) {
  const [jobs, setJobs] = useState<BackgroundJob[]>([]);
  const [stopping, setStopping] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    const read = () => { if (!document.hidden) core.backgroundJobs().then((list) => { if (live) setJobs((old) => old.length || list.length ? list : old); }).catch(() => {}); };
    read();
    const timer = setInterval(read, 2500);
    return () => { live = false; clearInterval(timer); };
  }, []);
  async function stop(id: string) {
    setStopping((ids) => [...ids, id]);
    try {
      await core.stopBackground(id);
      setJobs((list) => list.filter((job) => job.id !== id));
    } catch (error) { onError(tr(String(error))); }
    finally { setStopping((ids) => ids.filter((other) => other !== id)); }
  }
  if (!jobs.length) return null;
  return <section className="background-jobs" aria-label={t("Lệnh đang chạy nền")}>
    {jobs.map((job) => <div key={job.id} className="background-job">
      <details>
        <summary title={job.folder}><SquareTerminal size={14} aria-hidden="true" /><code>{job.command}</code><small>{job.seconds < 60 ? t("{0} giây", job.seconds) : t("{0} phút", Math.floor(job.seconds / 60))}</small></summary>
        <pre>{job.output}</pre>
      </details>
      <button type="button" className="secondary-button" disabled={stopping.includes(job.id)} aria-label={t("Dừng lệnh {0}", job.command)} onClick={() => void stop(job.id)}><Square size={11} aria-hidden="true" />{t("Dừng")}</button>
    </div>)}
  </section>;
}
