import { X, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { t, tr } from "./i18n";

/** What a project folder brings and the person's choice on it (harness_core::trust). */
export type Choice = { state: "new" | "changed" | "allowed" | "refused"; digest: string };

/**
 * A line under the composer about something the project folder brings, and the dialog where the
 * person reads it and decides. `load` must keep its identity between renders.
 */
export function ProjectChoice<T extends Choice>({ icon: Icon, load, decide, busy, onChanged, label, title, description, decidable = () => true, children }: {
  icon: LucideIcon;
  load: () => Promise<T | null>;
  decide: (digest: string, allowed: boolean) => Promise<void>;
  busy: boolean;
  /** Called when the content or the choice is not what it was. */
  onChanged: () => void;
  /** The line's text; empty hides it. */
  label: (found: T) => string;
  title: string;
  description: string;
  decidable?: (found: T) => boolean;
  children: (found: T) => ReactNode;
}) {
  const [found, setFound] = useState<T | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const asked = useRef(0);
  const known = useRef("");
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const id = useId();

  const refresh = useCallback(async () => {
    const turn = ++asked.current;
    let next: T | null = null;
    let reason = "";
    try { next = await load(); } catch (failure) { reason = tr(String(failure)); }
    if (turn !== asked.current) return;
    setFound(next);
    setError(reason);
    const key = next ? `${next.state}:${next.digest}` : "";
    if (key !== known.current) { known.current = key; changed.current(); }
  }, [load]);

  // Read again after each turn and when the person comes back from their editor.
  useEffect(() => {
    void refresh();
    const again = () => void refresh();
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [refresh, busy]);

  async function choose(allowed: boolean) {
    if (!found) return;
    setSaving(true);
    try {
      await decide(found.digest, allowed);
      dialog.current?.close();
      await refresh();
    } catch (reason) {
      // The content changed while it was open: show the new one with the reason.
      await refresh();
      setError(tr(String(reason)));
    } finally { setSaving(false); }
  }

  if (!found) return error ? <div className="code-workspace"><Icon size={13} aria-hidden="true" /><span role="status">{error}</span></div> : null;
  const line = label(found);
  if (!line) return null;
  const canDecide = decidable(found);
  return <>
    <div className="code-workspace">
      <Icon size={13} aria-hidden="true" />
      <span>{line}<button type="button" className="link-button" onClick={() => dialog.current?.showModal()}>{!canDecide || found.state === "allowed" || found.state === "refused" ? t("xem") : t("xem và quyết định")}</button></span>
    </div>
    <dialog ref={dialog} className="note-dialog rules-dialog" aria-labelledby={`${id}-title`} aria-describedby={`${id}-description`}>
      <div className="dialog-heading">
        <h2 id={`${id}-title`}>{title}</h2>
        <button type="button" className="icon-button" aria-label={t("Đóng")} onClick={() => dialog.current?.close()}><X size={20} /></button>
      </div>
      <p id={`${id}-description`} className="dialog-description">{description}</p>
      {children(found)}
      {error && <p role="alert">{error}</p>}
      {canDecide && <div className="dialog-footer">
        {found.state !== "refused" && <button type="button" className="secondary-button" disabled={saving} onClick={() => void choose(false)}>{t("Không dùng")}</button>}
        {found.state !== "allowed" && <button type="button" className="primary-button" disabled={saving} onClick={() => void choose(true)}>{t("Tin và dùng")}</button>}
      </div>}
    </dialog>
  </>;
}
