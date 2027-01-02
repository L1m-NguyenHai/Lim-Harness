import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, ChevronDown, FileText, FolderOpen, Globe, PenLine, Search, ListTodo, MessageCircleQuestion, Trash2, ShieldAlert, SquareTerminal, TriangleAlert, X } from "lucide-react";
import type { AgentStep } from "./state";
import { QuestionCard, TodoList } from "./AgentCards";
import { ThinkingSteps } from "./ThinkingSteps";
import type { ThinkingStep } from "./thinking-steps";
import { locale, t, tr } from "./i18n";

const icons: Record<string, typeof Search> = { web_search: Search, browser_search: Search, fetch_url: Globe, browser_open: Globe, browser_read: Globe, shared_page: Globe, tab_list: Globe, tab_read: Globe, tab_open: Globe, list_dir: FolderOpen, project_tree: FolderOpen, read_file: FileText, skill: FileText, glob: Search, grep: Search, edit: PenLine, write_file: PenLine, delete_file: Trash2, run_command: SquareTerminal, update_todos: ListTodo, ask_user: MessageCircleQuestion };
const statusLabels: Record<AgentStep["status"], string> = { waiting: t("Chờ cho phép"), running: t("Đang chạy"), done: t("Xong"), denied: t("Đã từ chối"), error: t("Lỗi") };

/** A turn's activity is collapsible; approvals stay visible independently. */
export function MessageActivity({ steps = [], thinking, live, thinkingTokens, onResolve, onAnswer }: {
  steps?: AgentStep[]; thinking: ThinkingStep[]; live: boolean; thinkingTokens?: number;
  onResolve?: (approvalId: string, allow: boolean) => Promise<void>;
  onAnswer?: (questionId: string, answer: string | null) => Promise<void>;
}) {
  const [busy, setBusy] = useState("");
  const [notSaved, setNotSaved] = useState("");
  /** `always`: a site the model may read from now on. Not saved, nothing is allowed. */
  async function resolve(approvalId: string, allow: boolean, always?: string) {
    if (!onResolve || busy) return;
    setBusy(approvalId);
    setNotSaved("");
    try {
      if (always) await invoke("webext_always", { site: always });
      await onResolve(approvalId, allow);
    } catch (reason) { setNotSaved(tr(String(reason))); }
    finally { setBusy(""); }
  }
  const pending = steps.filter((step) => step.status === "waiting" && step.approvalId);
  const history = steps.filter((step) => step.status !== "waiting" || !step.approvalId);
  const errors = history.filter((step) => step.status === "error").length;
  const summary = [
    thinking.length ? t("{0} bước suy nghĩ", thinking.length) : "",
    history.length ? t("{0} bước công cụ", history.length) : "",
  ].filter(Boolean).join(" · ");

  return <>
    {(thinking.length > 0 || history.length > 0) && <details className="message-activity">
      <summary className="activity-summary" title={thinkingTokens ? t("Suy nghĩ khoảng {0} token", thinkingTokens.toLocaleString(locale)) : undefined}>
        <small>{live ? t("Đang xử lý · ") : ""}{summary}</small>
        {errors > 0 && <small className="activity-error">{errors}{t(" lỗi")}</small>}
        <ChevronDown className="activity-caret" size={14} aria-hidden="true" />
      </summary>
      <div className="activity-timeline">
        {thinking.length > 0 && <ThinkingSteps steps={thinking} live={live} />}
        {history.length > 0 && <ol className="agent-steps" aria-label={t("Các bước công cụ")}>
          {history.map((step) => {
            const Icon = icons[step.tool] ?? SquareTerminal;
            const label = <><Icon className="agent-step-icon" size={14} aria-hidden="true" /><span className="activity-step-title">{tr(step.title)}</span><span className={step.status === "done" ? "sr-only" : "agent-step-status"}>{step.expired ? t("Hết thời gian chờ") : statusLabels[step.status]}</span></>;
            return <li key={step.id} className={`agent-step ${step.status}`}>
              {step.output
                ? <details className="agent-step-output"><summary className="activity-step-row">{label}<ChevronDown className="activity-caret" size={12} aria-hidden="true" /></summary><pre>{step.output}</pre></details>
                : <div className="activity-step-row">{label}</div>}
            </li>;
          })}
        </ol>}
      </div>
    </details>}
    <TodoList steps={steps} live={live} />
    {pending.map((step) => {
      if (step.tool === "ask_user") return <QuestionCard key={step.id} step={step} onAnswer={onAnswer} />;
      const approvalId = step.approvalId!;
      const detail = step.tool === "run_command" ? step.args?.command : step.tool === "write_file" ? step.args?.content : step.tool === "browser_type" ? step.args?.text : step.review?.args;
      return <div key={step.id} className="agent-approval" role="group" aria-label={t("Xin phép thao tác")}>
        <p><ShieldAlert size={14} aria-hidden="true" /><strong>{t("Chờ cho phép")}</strong> · {tr(step.title)}{step.tool === "run_command" && step.args?.cwd ? t(" (thư mục {0})", String(step.args.cwd).replace(/^\\\\\?\\/, "")) : ""}</p>
        {step.args?.page && <small className="approval-page">{String(step.args.page)}</small>}
        {(step.tool === "run_command" || step.tool === "browser_type") && step.args?.warning && <small className="approval-warning"><TriangleAlert size={13} aria-hidden="true" />{step.args.warning}</small>}
        {step.review?.warning && <small className="approval-warning"><TriangleAlert size={13} aria-hidden="true" />{tr(step.review.warning)}</small>}
        {step.tool === "edit" && step.args?.diff && <pre className="approval-diff">{clip(String(step.args.diff), 20000).split("\n").map((line, index) =>
          <span key={index} className={line.startsWith("+ ") ? "diff-add" : line.startsWith("- ") ? "diff-del" : "diff-at"}>{line}</span>)}</pre>}
        {/* A command is shown whole: what runs is what the user reads (the box scrolls). */}
        {detail && <pre>{step.tool === "run_command" ? String(detail) : clip(String(detail), 20000)}</pre>}
        {step.tool === "tab_read" && <small className="approval-page">{t("Model sẽ đọc chữ trên trang này. Mật khẩu và chữ trong ô nhập không được đọc.")}</small>}
        {notSaved && <small className="approval-warning" role="alert"><TriangleAlert size={13} aria-hidden="true" />{notSaved}</small>}
        <div className="agent-approval-actions">
          <button className="primary-button" disabled={Boolean(busy) || !onResolve} onClick={() => void resolve(approvalId, true)}><Check size={13} aria-hidden="true" />{step.tool === "tab_read" ? t("Cho đọc một lần") : t("Cho phép")}</button>
          {step.tool === "tab_read" && step.args?.site && <button className="secondary-button" disabled={Boolean(busy) || !onResolve} onClick={() => void resolve(approvalId, true, String(step.args!.site))}>{t("Luôn cho {0}", String(step.args.site))}</button>}
          <button className="secondary-button" disabled={Boolean(busy) || !onResolve} onClick={() => void resolve(approvalId, false)}><X size={13} aria-hidden="true" />{t("Từ chối")}</button>
        </div>
      </div>;
    })}
  </>;
}

/** `text` cut at `max` characters, saying how much is not shown. */
function clip(text: string, max: number) {
  return text.length <= max ? text : t("{0}\n… còn {1} ký tự không hiển thị", text.slice(0, max), text.length - max);
}

export function WebSources({ steps = [], onOpen }: { steps?: AgentStep[]; onOpen?: (url: string) => void }) {
  const sources = new Map<string, string>();
  function add(raw: string, title: string) {
    try {
      const url = new URL(raw);
      if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) return;
      if (!sources.has(url.href)) sources.set(url.href, title || url.hostname);
    } catch { /* Ignore incomplete results. */ }
  }

  for (const step of steps) {
    if (step.status !== "done") continue;
    const output = step.output ?? "";
    if (step.tool === "web_search") {
      for (const result of output.matchAll(/^\d+\. ([^\n]+)\n {3}(https?:\/\/\S+)\s*$/gm)) add(result[2], result[1]);
    } else if (step.tool === "fetch_url") {
      const result = output.match(/^Nội dung trang (https?:\/\/\S+) \(HTTP 2\d\d\):/);
      if (result) add(result[1], "");
    }
  }
  if (!sources.size) return null;
  return <details className="message-sources web-sources">
    <summary>{t("Nguồn web · ")}{sources.size}</summary>
    <ol>
      {[...sources].map(([url, title]) => <li key={url}>
        <a href={url} target="_blank" rel="noreferrer" onClick={(event) => {
          if (onOpen && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey) {
            event.preventDefault();
            onOpen(url);
          }
        }}>{title}</a>
        <small>{new URL(url).hostname}</small>
      </li>)}
    </ol>
  </details>;
}
