import { Brain, ChevronDown } from "lucide-react";
import type { ThinkingStep } from "./thinking-steps";
import { t } from "./i18n";

/** Thinking steps share the compact activity timeline. */
export function ThinkingSteps({ steps, live }: { steps: ThinkingStep[]; live: boolean }) {
  return <ol className="thinking-steps" aria-label={t("Các bước suy nghĩ")}>
    {steps.map((step, index) => {
      const current = live && index === steps.length - 1;
      const label = <><Brain size={14} aria-hidden="true" /><span className="activity-step-title">{step.title}</span></>;
      return <li key={index} aria-current={current ? "step" : undefined}>
        {step.body.length
          ? <details>
              <summary className="activity-step-row">{label}<ChevronDown className="activity-caret" size={12} aria-hidden="true" /></summary>
              <div className="thinking-body">{step.body.map((line, i) => <p key={i} className={line.startsWith("• ") ? "bullet" : ""}>{line.startsWith("• ") ? line.slice(2) : line}</p>)}</div>
            </details>
          : <div className="activity-step-row">{label}</div>}
      </li>;
    })}
  </ol>;
}
