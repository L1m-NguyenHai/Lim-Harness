import { useCallback, useEffect, useRef, useState } from "react";
import { core, type ObsidianStatus } from "./core";
import { t, tr } from "./i18n";

type Props = { available: boolean; notify: (message: string) => void };

/** Settings → Bộ nhớ Obsidian: checks whether the Obsidian app is installed and installs it
 *  with WinGet (vault_setup.rs), like the Ollama button in the Agent section. */
export function ObsidianSetup({ available, notify }: Props) {
  const [status, setStatus] = useState<ObsidianStatus | null>(null);
  const [busy, setBusy] = useState<"" | "check" | "install" | "launch">("");
  const [message, setMessage] = useState("");
  const mounted = useRef(true);

  const check = useCallback(async (quiet = false) => {
    if (!available) return;
    if (!quiet) setBusy("check");
    try {
      const next = await core.obsidianStatus();
      if (!mounted.current) return;
      setStatus(next);
      if (!quiet) setMessage(next.installed ? t("Đã tìm thấy Obsidian: {0}", next.path) : t("Chưa tìm thấy Obsidian trên máy."));
    } catch (error) { if (mounted.current) setMessage(tr(String(error))); }
    finally { if (mounted.current && !quiet) setBusy(""); }
  }, [available]);
  useEffect(() => { mounted.current = true; void check(true); return () => { mounted.current = false; }; }, [check]);

  async function install() {
    setBusy("install");
    setMessage(t("Đang cài Obsidian qua WinGet (có thể mất vài phút)…"));
    try {
      await core.installObsidian();
      if (!mounted.current) return;
      setMessage(t("Đã cài Obsidian. Bấm Mở Obsidian một lần để hoàn tất thiết lập."));
      notify(t("Đã cài Obsidian."));
      await check(true);
    } catch (error) { if (mounted.current) setMessage(tr(String(error))); }
    finally { if (mounted.current) setBusy(""); }
  }

  async function launch() {
    setBusy("launch");
    try {
      await core.launchObsidian();
      if (mounted.current) setMessage(t("Đã mở Obsidian. Sau khi cửa sổ Obsidian hiện ra, bấm Kiểm tra lại."));
    } catch (error) { if (mounted.current) setMessage(tr(String(error))); }
    finally { if (mounted.current) setBusy(""); }
  }

  const state = !status ? "…" : !status.installed ? t("Chưa cài") : status.opened ? t("Đã cài") : t("Đã cài, chưa mở lần nào");
  return (
    <>
      <div className="setup-row">
        <div><strong>{t("Ứng dụng Obsidian")}</strong><small>{t("Dùng để xem và sửa ghi nhớ trong vault · cài cho người dùng hiện tại qua WinGet")}</small></div>
        <span className={`setup-state ${status?.installed ? "ok" : ""}`}>{state}</span>
        {status && !status.installed && status.installer && <button className="secondary-button" disabled={!available || !!busy} onClick={() => void install()}>{busy === "install" ? t("Đang cài…") : t("Cài")}</button>}
        {status?.installed && !status.opened && <button className="secondary-button" disabled={!available || !!busy} onClick={() => void launch()}>{t("Mở Obsidian")}</button>}
        <button className="secondary-button" disabled={!available || !!busy} onClick={() => void check()}>{busy === "check" ? t("Đang kiểm tra…") : t("Kiểm tra")}</button>
      </div>
      {status && !status.installed && !status.installer && <div className="setup-detail"><small>{t("Không tìm thấy WinGet. Tải bộ cài tại obsidian.md rồi bấm Kiểm tra.")}</small></div>}
      {message && <div className="setup-detail" role="status"><small>{message}</small></div>}
    </>
  );
}
