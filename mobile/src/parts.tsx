// Small pieces used by several screens.
import { useEffect, useId, useRef, useState, type InputHTMLAttributes, type ReactNode } from "react";
import { Check, Copy, Eye, EyeOff, X } from "lucide-react";
import { t } from "./i18n.ts";

/** Same drawing as src/Logo.tsx and docs/images/logo.svg. */
export const Logo = () => <svg className="logo" viewBox="0 0 32 32" fill="none" stroke="currentColor" strokeWidth="2.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
  <path d="M12 3.7a12.9 12.9 0 1 0 8 0" />
  <path d="M5.5 8.5C8.6 6 12 7.6 12 11.4v1.3c0 2.4 1.6 3.3 4 3.3s4 .9 4 3.3v1.3c0 3.8 3.4 5.4 6.5 2.9" />
  <path d="M26.5 8.5C23.4 6 20 7.6 20 11.4v1.3c0 2.4-1.6 3.3-4 3.3s-4 .9-4 3.3v1.3c0 3.8-3.4 5.4-6.5 2.9" />
  <path d="M12 19.3c0-2.4 1.6-3.3 4-3.3s4-.9 4-3.3" stroke="var(--brand-warm)" />
</svg>;

/** A sheet at the bottom on phones, a centred window on wide screens. `firm`: only its own buttons close it. */
export function Dialog({ title, onClose, firm, children }: { title: string; onClose: () => void; firm?: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return <dialog ref={ref} aria-labelledby={id}
    onCancel={(event) => { event.preventDefault(); if (!firm) onClose(); }}
    onClick={(event) => { if (event.target === ref.current && !firm) onClose(); }}>
    <div className="sheet">
      <header>
        <h2 id={id}>{title}</h2>
        {!firm && <button type="button" className="icon" aria-label={t("common.close")} onClick={onClose}><X /></button>}
      </header>
      {children}
    </div>
  </dialog>;
}

export function Field({ label, help, secret, ...input }: { label: string; help?: string; secret?: boolean } & InputHTMLAttributes<HTMLInputElement>) {
  const id = useId();
  const [shown, setShown] = useState(false);
  return <div className="field">
    <label htmlFor={id}>{label}</label>
    <div className="input">
      <input id={id} aria-describedby={help ? `${id}-help` : undefined} {...input} type={secret && !shown ? "password" : "text"} />
      {secret && <button type="button" className="icon" aria-label={t(shown ? "common.hide" : "common.show")} onClick={() => setShown(!shown)}>{shown ? <EyeOff /> : <Eye />}</button>}
    </div>
    {help && <p id={`${id}-help`} className="help">{help}</p>}
  </div>;
}

export const Problem = ({ children }: { children?: ReactNode }) => <div role="alert" className="problem-slot">{children && <p className="problem">{children}</p>}</div>;

export function CopyButton({ text, className = "quiet" }: { text: string; className?: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  return <button type="button" className={className} onClick={(event) => {
    const button = event.currentTarget;
    void copy(text, button).then(setCopied);
  }}>{copied ? <Check /> : <Copy />}<span aria-live="polite">{t(copied ? "common.copied" : "common.copy")}</span></button>;
}

async function copy(text: string, near: HTMLElement): Promise<boolean> {
  try { await navigator.clipboard.writeText(text); return true; } catch { /* not allowed: use the old way */ }
  const area = document.createElement("textarea");
  area.value = text;
  area.readOnly = true;
  area.className = "unseen";
  near.after(area); // inside an open dialog, or it could not be selected
  area.select();
  const done = document.execCommand("copy");
  area.remove();
  near.focus();
  return done;
}
