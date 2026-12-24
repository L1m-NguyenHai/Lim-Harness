import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AppWindow, Copy, X } from "lucide-react";
import { useEffect, useState } from "react";
import { native } from "./core";
import { t, tr } from "./i18n";
import "./plugins.css";

/** The page shared from the person's own Chrome or Edge (src-tauri/src/webext). */
export type SharedPage = { title: string; url: string; browser: string };
type LinkState = { installed: boolean; folder: string; shared: SharedPage | null; sites: string[] };

export function useSharedPage(): SharedPage | null {
  const [shared, setShared] = useState<SharedPage | null>(null);
  useEffect(() => {
    if (!native) return;
    let live = true, stop: (() => void) | undefined;
    void listen<{ shared: SharedPage | null }>("webext-state", (event) => setShared(event.payload.shared)).then((unlisten) => {
      if (!live) { unlisten(); return; }
      stop = unlisten;
      void invoke<LinkState>("webext_state").then((state) => { if (live) setShared(state.shared); }).catch(() => undefined);
    });
    return () => { live = false; stop?.(); };
  }, []);
  return shared;
}

/** Above the message box while a page is shared: which one, and a way to stop. */
export function SharedPageChip({ page, unread }: { page: SharedPage; unread: boolean }) {
  return <div className="attachment-chip shared-page-chip" title={page.url}>
    <AppWindow size={14} aria-hidden="true" />
    <span>{t("Trang từ {0}: {1}", page.browser, page.title || page.url)}{unread && <small>{t(" · model này không đọc được trang")}</small>}</span>
    <button type="button" className="icon-button" aria-label={t("Dừng chia sẻ trang")} onClick={() => void invoke("webext_unshare").catch(() => undefined)}><X size={14} /></button>
  </div>;
}

export function BrowserLinkSettings({ available, visible }: { available: boolean; visible: boolean }) {
  const [state, setState] = useState<LinkState>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);

  async function run(command: "webext_state" | "webext_install" | "webext_remove") {
    setBusy(true);
    try { setState(await invoke<LinkState>(command)); setError(""); }
    catch (reason) { setError(tr(String(reason))); }
    finally { setBusy(false); }
  }
  useEffect(() => { if (available && visible) void run("webext_state"); }, [available, visible]);

  async function forget(site: string) {
    try { await invoke("webext_forget", { site }); await run("webext_state"); }
    catch (reason) { setError(tr(String(reason))); }
  }

  async function copy() {
    try { await navigator.clipboard.writeText(state!.folder); setCopied(true); setTimeout(() => setCopied(false), 2000); }
    catch { setError(t("Không sao chép được. Chọn và sao chép đường dẫn bên trên.")); }
  }

  return <section className="settings-section connection-settings">
    <h2><AppWindow size={17} aria-hidden="true" />{t(" Đọc trang từ Chrome, Edge, Brave")}</h2>
    <p>{t("Tiện ích cho Chat và Agent đọc trang cậu chọn trong trình duyệt đang dùng. Mỗi trang chỉ đọc được sau khi cậu đồng ý. App không đọc mật khẩu hay chữ trong ô nhập; khung soạn thảo như nháp Gmail, trang Notion là nội dung trang nên có đọc.")}</p>
    {state?.installed && <>
      <ol className="browser-link-steps">
        <li>{t("Mở ")}<code>chrome://extensions</code>{t(" hoặc ")}<code>edge://extensions</code>{t(", bật Chế độ dành cho nhà phát triển (Developer mode).")}</li>
        <li>{t("Bấm Tải tiện ích đã giải nén (Load unpacked) và chọn thư mục này:")}<code className="browser-link-folder">{state.folder}</code></li>
        <li>{t("Mở trang cần đọc, bấm biểu tượng Open Harness rồi chọn Cho đọc trang này.")}</li>
        <li>{t("Muốn hỏi là model tự tìm tab: trong tiện ích, bật Cho model xin đọc tab. App vẫn hỏi cậu trước khi đọc hoặc mở một tab; trang ngân hàng, đăng nhập và mật khẩu luôn bị chặn.")}</li>
      </ol>
      {state.sites.length > 0 && <div className="connection-actions" role="group" aria-label={t("Trang luôn cho đọc")}>
        <span>{t("Luôn cho đọc:")}</span>
        {state.sites.map((site) => <button type="button" key={site} className="secondary-button" aria-label={t("Bỏ {0} khỏi danh sách luôn cho đọc", site)} onClick={() => void forget(site)}>{site}<X size={13} aria-hidden="true" /></button>)}
      </div>}
      <div className="connection-actions">
        <button type="button" className="secondary-button" onClick={() => void copy()}><Copy size={14} aria-hidden="true" />{copied ? t(" Đã sao chép") : t(" Sao chép đường dẫn")}</button>
        <button type="button" className="secondary-button" disabled={busy} onClick={() => void run("webext_remove")}>{t("Gỡ kết nối")}</button>
      </div>
    </>}
    {!state?.installed && <div className="connection-actions">
      <button type="button" className="secondary-button" disabled={!available || busy || !state} onClick={() => void run("webext_install")}>{busy ? t("Đang xử lý…") : t("Cài kết nối")}</button>
    </div>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
