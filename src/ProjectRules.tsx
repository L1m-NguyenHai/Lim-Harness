import { invoke } from "@tauri-apps/api/core";
import { ScrollText, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { InferenceSettings } from "./core";
import { t, tr } from "./i18n";

/** The AGENTS.md of the working folder (harness_core::rules); `used` is the percentage that fits. */
type Rules = { state: "new" | "changed" | "allowed" | "refused"; digest: string; used: number; text: string };

/** Under the composer in Agent and Code: whether the project's AGENTS.md is used, and the choice. */
export function ProjectRules({ settings, contextSize, busy, onChanged }: { settings: InferenceSettings; contextSize: number; busy: boolean; onChanged: () => void }) {
  const [rules, setRules] = useState<Rules | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const asked = useRef(0);

  const load = useCallback(async () => {
    const turn = ++asked.current;
    try {
      const found = await invoke<Rules | null>("project_rules_state", { settings, contextSize });
      if (turn === asked.current) { setRules(found); setError(""); }
    } catch (reason) {
      if (turn === asked.current) { setRules(null); setError(tr(String(reason))); }
    }
  }, [settings, contextSize]);

  // Read again after each turn and when the person comes back from their editor.
  useEffect(() => {
    void load();
    const refresh = () => void load();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [load, busy]);

  async function decide(allowed: boolean) {
    if (!rules) return;
    setSaving(true);
    try {
      await invoke("project_rules_decide", { folder: settings.agentWorkspace, digest: rules.digest, allowed });
      dialog.current?.close();
      await load();
      onChanged();
    } catch (reason) {
      // The file changed while it was open: show the new text with the reason.
      await load();
      setError(tr(String(reason)));
    } finally { setSaving(false); }
  }

  if (!rules) return error ? <div className="code-workspace"><ScrollText size={13} aria-hidden="true" /><span role="status">{error}</span></div> : null;
  const label = {
    new: t("Dự án có AGENTS.md, chưa được dùng — "),
    changed: t("AGENTS.md đã thay đổi, tạm không dùng — "),
    allowed: t("Đang theo AGENTS.md — "),
    refused: t("Không dùng AGENTS.md — "),
  }[rules.state];
  return <>
    <div className="code-workspace">
      <ScrollText size={13} aria-hidden="true" />
      <span>{label}<button type="button" className="link-button" onClick={() => dialog.current?.showModal()}>{rules.state === "allowed" || rules.state === "refused" ? t("xem") : t("xem và quyết định")}</button></span>
    </div>
    <dialog ref={dialog} className="note-dialog rules-dialog" aria-labelledby="rules-heading" aria-describedby="rules-description">
      <div className="dialog-heading">
        <h2 id="rules-heading">{t("Quy tắc của dự án")}</h2>
        <button type="button" className="icon-button" aria-label={t("Đóng")} onClick={() => dialog.current?.close()}><X size={20} /></button>
      </div>
      <p id="rules-description" className="dialog-description">{t("Agent và Code sẽ làm theo nội dung này khi làm việc trong thư mục. Chỉ cho dùng nếu bạn tin người viết. Ghi tệp và chạy lệnh vẫn hỏi bạn như trước.")}</p>
      <pre tabIndex={0}>{rules.text}</pre>
      {rules.used < 100 && <p className="dialog-description">{rules.used > 0
        ? t("Context hiện tại chỉ đủ cho khoảng {0}% đầu. Tăng context để dùng cả tệp.", rules.used)
        : t("Context hiện tại không đủ chỗ cho tệp này. Tăng context để dùng.")}</p>}
      {error && <p role="alert">{error}</p>}
      <div className="dialog-footer">
        {rules.state !== "refused" && <button type="button" className="secondary-button" disabled={saving} onClick={() => void decide(false)}>{t("Không dùng")}</button>}
        {rules.state !== "allowed" && <button type="button" className="primary-button" disabled={saving} onClick={() => void decide(true)}>{t("Tin và dùng")}</button>}
      </div>
    </dialog>
  </>;
}
