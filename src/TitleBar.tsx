import { getCurrentWindow } from "@tauri-apps/api/window";
import { PanelLeftClose, PanelLeftOpen } from "lucide-react";
import { useEffect, useState } from "react";
import { native } from "./core";
import Logo from "./Logo";
import { t } from "./i18n";

/**
 * The app's own title bar (the system frame is off in tauri.conf.json).
 * Empty space drags the window; double-click maximizes, like a native title bar.
 */
export function TitleBar({ collapsed, onToggleSidebar, onHome }: {
  collapsed: boolean; onToggleSidebar: () => void; onHome: () => void;
}) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!native) return;
    const window = getCurrentWindow();
    let stop: (() => void) | undefined;
    let cancelled = false;
    const sync = () => void window.isMaximized().then((value) => { if (!cancelled) setMaximized(value); }).catch(() => {});
    sync();
    window.onResized(sync).then((unlisten) => { if (cancelled) unlisten(); else stop = unlisten; }).catch(() => {});
    return () => { cancelled = true; stop?.(); };
  }, []);

  const act = (action: (window: ReturnType<typeof getCurrentWindow>) => Promise<void>) => () => {
    if (native) void action(getCurrentWindow()).catch(() => {});
  };

  return <header className={`titlebar ${collapsed ? "collapsed" : ""}`} data-tauri-drag-region>
    <div className="titlebar-start" data-tauri-drag-region>
      <button type="button" className="titlebar-brand" aria-label={t("Open Harness — mở hội thoại")} onClick={onHome}>
        <span className="brand-mark"><Logo /></span>
        {!collapsed && <span className="brand-name">Open Harness</span>}
      </button>
      <button type="button" className="titlebar-icon" aria-label={collapsed ? t("Mở rộng sidebar") : t("Thu gọn sidebar")}
        aria-expanded={!collapsed} aria-controls="sidebar" title={collapsed ? t("Mở rộng sidebar") : t("Thu gọn sidebar")} onClick={onToggleSidebar}>
        {collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
      </button>
    </div>
    <div className="titlebar-drag" data-tauri-drag-region />
    {native && <div className="window-controls">
      <button type="button" aria-label={t("Thu nhỏ")} title={t("Thu nhỏ")} onClick={act((window) => window.minimize())}>
        <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5h10" /></svg>
      </button>
      <button type="button" aria-label={maximized ? t("Khôi phục") : t("Phóng to")} title={maximized ? t("Khôi phục") : t("Phóng to")}
        onClick={act((window) => window.toggleMaximize())}>
        {maximized
          ? <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 2.5V.5h7v7h-2" /><rect x=".5" y="2.5" width="7" height="7" /></svg>
          : <svg viewBox="0 0 10 10" aria-hidden="true"><rect x=".5" y=".5" width="9" height="9" /></svg>}
      </button>
      <button type="button" className="close" aria-label={t("Đóng")} title={t("Đóng")} onClick={act((window) => window.close())}>
        <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M.5.5l9 9M9.5.5l-9 9" /></svg>
      </button>
    </div>}
  </header>;
}
