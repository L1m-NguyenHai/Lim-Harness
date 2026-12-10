import { useState } from "react";
import { Check, ChevronDown, FileText, FolderOpen, Globe, PenLine, Search, Trash2, ShieldAlert, SquareTerminal, TriangleAlert, X } from "lucide-react";
import type { AgentStep } from "./state";
import { ThinkingSteps } from "./ThinkingSteps";
import type { ThinkingStep } from "./thinking-steps";
import { ModelAvatar } from "./ModelAvatar";

const icons: Record<string, typeof Search> = { web_search: Search, browser_search: Search, fetch_url: Globe, browser_open: Globe, browser_read: Globe, list_dir: FolderOpen, project_tree: FolderOpen, read_file: FileText, glob: Search, grep: Search, edit: PenLine, write_file: PenLine, delete_file: Trash2, run_command: SquareTerminal };
const statusLabels: Record<AgentStep["status"], string> = { waiting: "Chờ cho phép", running: "Đang chạy", done: "Xong", denied: "Đã từ chối", error: "Lỗi" };

/** A turn's activity is collapsible; approvals stay visible independently. */
export function MessageActivity({ model, steps = [], thinking, live, thinkingTokens, onResolve }: {
  model: string; steps?: AgentStep[]; thinking: ThinkingStep[]; live: boolean; thinkingTokens?: number;
  onResolve?: (approvalId: string, allow: boolean) => Promise<void>;
}) {
  const [busy, setBusy] = useState("");
  async function resolve(approvalId: string, allow: boolean) {
    if (!onResolve || busy) return;
    setBusy(approvalId);
    try { await onResolve(approvalId, allow); } finally { setBusy(""); }
  }
  const pending = steps.filter((step) => step.status === "waiting" && step.approvalId);
  const history = steps.filter((step) => step.status !== "waiting" || !step.approvalId);
  const errors = history.filter((step) => step.status === "error").length;
  const summary = [
    thinking.length ? `${thinking.length} bước suy nghĩ` : "",
    history.length ? `${history.length} bước công cụ` : "",
  ].filter(Boolean).join(" · ");

  return <>
    {(thinking.length > 0 || history.length > 0) && <details className="message-activity">
      <summary className="activity-summary" title={thinkingTokens ? `Suy nghĩ khoảng ${thinkingTokens.toLocaleString("vi-VN")} token` : undefined}>
        <ModelAvatar model={model} size={15} />
        <span className="activity-model" title={model}>{model}</span>
        <small>{live ? "Đang xử lý · " : ""}{summary}</small>
        {errors > 0 && <small className="activity-error">{errors} lỗi</small>}
        <ChevronDown className="activity-caret" size={14} aria-hidden="true" />
      </summary>
      <div className="activity-timeline">
        {thinking.length > 0 && <ThinkingSteps steps={thinking} live={live} />}
        {history.length > 0 && <ol className="agent-steps" aria-label="Các bước công cụ">
          {history.map((step) => {
            const Icon = icons[step.tool] ?? SquareTerminal;
            const label = <><Icon className="agent-step-icon" size={14} aria-hidden="true" /><span className="activity-step-title">{step.title}</span><span className={step.status === "done" ? "sr-only" : "agent-step-status"}>{statusLabels[step.status]}</span></>;
            return <li key={step.id} className={`agent-step ${step.status}`}>
              {step.output
                ? <details className="agent-step-output"><summary className="activity-step-row">{label}<ChevronDown className="activity-caret" size={12} aria-hidden="true" /></summary><pre>{step.output}</pre></details>
                : <div className="activity-step-row">{label}</div>}
            </li>;
          })}
        </ol>}
      </div>
    </details>}
    {pending.map((step) => {
      const approvalId = step.approvalId!;
      const detail = step.tool === "run_command" ? step.args?.command : step.tool === "write_file" ? step.args?.content : step.tool === "browser_type" ? step.args?.text : undefined;
      return <div key={step.id} className="agent-approval" role="group" aria-label="Xin phép thao tác">
        <p><ShieldAlert size={14} aria-hidden="true" /><strong>Chờ cho phép</strong> · {step.title}{step.tool === "run_command" && step.args?.cwd ? ` (thư mục ${step.args.cwd})` : ""}</p>
        {step.args?.page && <small className="approval-page">{String(step.args.page)}</small>}
        {step.tool === "run_command" && step.args?.warning && <small className="approval-warning"><TriangleAlert size={13} aria-hidden="true" />{step.args.warning}</small>}
        {step.tool === "edit" && step.args?.diff && <pre className="approval-diff">{clip(String(step.args.diff), 20000).split("\n").map((line, index) =>
          <span key={index} className={line.startsWith("+ ") ? "diff-add" : line.startsWith("- ") ? "diff-del" : "diff-at"}>{line}</span>)}</pre>}
        {/* A command is shown whole: what runs is what the user reads (the box scrolls). */}
        {detail && <pre>{step.tool === "run_command" ? String(detail) : clip(String(detail), 20000)}</pre>}
        <div className="agent-approval-actions">
          <button className="primary-button" disabled={Boolean(busy) || !onResolve} onClick={() => void resolve(approvalId, true)}><Check size={13} aria-hidden="true" />Cho phép</button>
          <button className="secondary-button" disabled={Boolean(busy) || !onResolve} onClick={() => void resolve(approvalId, false)}><X size={13} aria-hidden="true" />Từ chối</button>
        </div>
      </div>;
    })}
  </>;
}

/** `text` cut at `max` characters, saying how much is not shown. */
function clip(text: string, max: number) {
  return text.length <= max ? text : `${text.slice(0, max)}\n… còn ${text.length - max} ký tự không hiển thị`;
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
    <summary>Nguồn web · {sources.size}</summary>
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
