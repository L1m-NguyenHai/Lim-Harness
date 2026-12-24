import { invoke } from "@tauri-apps/api/core";
import { AppWindow, ArrowLeft, BadgeCheck, ChevronDown, FolderOpen, PackagePlus, Play, Plug, Puzzle, Search, ShieldCheck, Square, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import "./plugins.css";
import { locale, t, tr } from "./i18n";
import { McpAdd, McpCommand, McpTools, McpWarning, type Mcp } from "./McpServer";

// Mirrors crates/harness-plugins (manifest.rs, lib.rs). The UI is generated from the
// manifest: no service-specific code lives here.
/** Groups of the plugins that come with the app. */
type Category = "base" | "connect";
type Setting = { key: string; label: string; type: "text" | "secret" | "url" | "select"; required: boolean; help: string; placeholder: string; options: string[] };
type Action = { id: string; label: string; help: string };
type Tool = { name: string; description: string; approval: boolean; title: string };
type Manifest = {
  id: string; name: string; version: string; description: string; author: string; icon: string; category?: Category;
  permissions: { http: string[]; secrets: boolean; oauth: boolean; llm: boolean; ws?: string[]; chat?: boolean };
  settings: Setting[]; actions: Action[]; tools: Tool[];
  listener?: { label: string; help: string };
  panel?: { entry: string; title: string; cues: string[]; cueHint: string; languages: string[] };
  agents: { id: string; name: string; description: string }[];
  /** An MCP server the person added (McpServer.tsx). */
  mcp?: Mcp;
};
/** What the plugin writes about its background part (plugins/discord: setListener). */
type ListenerReport = { state?: "connecting" | "running" | "stopped" | "error"; bot?: string | null; guilds?: number; error?: string | null } | null;
type Background = { running: boolean; error: string | null; logs: string[]; listener: ListenerReport };
type Plugin = {
  id: string; manifest: Manifest | null; enabled: boolean; bundled: boolean;
  config: Record<string, string>; secretsSet: string[];
  status: { connected?: boolean; account?: string } | null; error: string | null; icon: string | null;
};
type Available = { id: string; name: string; version: string; description: string; author: string; category: Category | null; icon: string | null };
type Listing = { installed: Plugin[]; available: Available[]; root: string };
type AuditEntry = { at: number; tool: string; title: string; outcome: string; detail: string };
/** One request the plugin sent out (host.http); values are never kept. */
type EgressEntry = { at: number; via: string; origin: string; method: string; bytes: number; kinds: string[]; outcome: "sent" | "blocked" };
/** Where a message shows: "" for the list, otherwise on that plugin's page. */
type Feedback = { target: string; text: string; error: boolean };
type Run = (label: string, target: string, work: () => Promise<unknown>, done?: (result: unknown) => string) => Promise<void>;
type Filter = "all" | "enabled" | "available";

const outcomeText: Record<string, string> = { done: t("Hoàn tất"), denied: t("Đã từ chối"), unknown: t("Cần kiểm tra đích"), error: t("Lỗi") };
const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "short", timeStyle: "short", timeZone: "Asia/Bangkok" });
const filters: { id: Filter; label: string }[] = [
  { id: "all", label: t("Tất cả") },
  { id: "enabled", label: t("Đang bật") },
  { id: "available", label: t("Chưa cài") },
];

const groups: { id: Category | "other"; title: string; hint: string }[] = [
  { id: "base", title: t("Cơ bản"), hint: t("Cài xong dùng được ngay, không cần tài khoản.") },
  { id: "connect", title: t("Kết nối"), hint: t("Cần tài khoản ở dịch vụ khác; mở plugin để xem cách thiết lập.") },
  { id: "other", title: t("Tự thêm"), hint: "" },
];

function permissionText(permissions: Manifest["permissions"]) {
  const parts = permissions.http.map((origin) => origin.replace(/^https:\/\//, ""));
  if (permissions.secrets) parts.push(t("lưu bí mật"));
  if (permissions.oauth) parts.push(t("đăng nhập OAuth"));
  if (permissions.llm) parts.push(t("dùng model cục bộ"));
  for (const origin of permissions.ws ?? []) parts.push(origin.replace(/^wss:\/\//, t("kết nối ")));
  if (permissions.chat) parts.push(t("trả lời bằng model (chỉ trò chuyện)"));
  return parts.length ? parts.join(" · ") : t("Không cần quyền nào");
}

function Message({ feedback, target }: { feedback: Feedback | null; target: string }) {
  if (!feedback || feedback.target !== target || !feedback.text) return null;
  return <p className={`plugin-message${feedback.error ? " error" : ""}`} role={feedback.error ? "alert" : "status"}>{feedback.text}</p>;
}

/** The plugin's own icon, or the default one when it has none. */
function PluginIcon({ icon, size = 32 }: { icon: string | null; size?: number }) {
  const [broken, setBroken] = useState(false);
  return <span className="plugin-icon" style={{ width: size, height: size }} aria-hidden="true">
    {icon && !broken ? <img src={icon} alt="" onError={() => setBroken(true)} /> : <Puzzle size={Math.round(size * 0.55)} strokeWidth={1.7} />}
  </span>;
}

function stateText(plugin: Plugin) {
  if (plugin.error) return t("Lỗi");
  if (!plugin.enabled) return t("Đã tắt");
  if (plugin.status?.connected) return plugin.status.account || t("Đã kết nối");
  // A plugin without an account (only a panel, say) reports no status.
  if (!plugin.status || plugin.status.connected === undefined) return t("Đang bật");
  return t("Chưa kết nối");
}

export function PluginManager({ available, visible, session, onCount, onOpenPanel }: {
  available: boolean; visible: boolean; session: string; onCount: (enabled: number) => void;
  /** Opens a plugin's panel window (PluginPanels.tsx). */
  onOpenPanel?: (id: string) => void;
}) {
  const [listing, setListing] = useState<Listing>({ installed: [], available: [], root: "" });
  const [feedback, setFeedback] = useState<Feedback | null>(null);
  const [busy, setBusy] = useState("");
  const [revision, setRevision] = useState(0);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [selected, setSelected] = useState<string | null>(null);
  const [menu, setMenu] = useState(false);
  const [addingMcp, setAddingMcp] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const reload = useCallback(() => setRevision((value) => value + 1), []);

  useEffect(() => {
    if (!available) return;
    let cancelled = false;
    invoke<Listing>("plugin_list").then((next) => {
      if (cancelled) return;
      setListing(next);
      onCount(next.installed.filter((plugin) => plugin.enabled && plugin.manifest).length);
    }).catch((reason: unknown) => { if (!cancelled) setFeedback({ target: "", text: tr(String(reason)), error: true }); });
    return () => { cancelled = true; };
  }, [available, visible, revision, onCount]);

  useEffect(() => {
    if (!menu) return;
    const close = (event: MouseEvent) => { if (!menuRef.current?.contains(event.target as Node)) setMenu(false); };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") setMenu(false); };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", escape);
    return () => { document.removeEventListener("mousedown", close); document.removeEventListener("keydown", escape); };
  }, [menu]);

  const run: Run = async (label, target, work, done) => {
    setBusy(label);
    setFeedback(null);
    try {
      const result = await work();
      if (done) setFeedback({ target, text: done(result), error: false });
      reload();
    } catch (reason) {
      setFeedback({ target, text: tr(String(reason)), error: true });
    } finally {
      setBusy("");
    }
  };

  const install = (folder: boolean) => {
    setMenu(false);
    return run("install", "", () => invoke<Manifest | null>("plugin_install", { folder }),
      (result) => result ? t("Đã cài {0} {1}.", tr((result as Manifest).name), (result as Manifest).version) : "");
  };

  const needle = query.trim().toLowerCase();
  const matches = (...fields: (string | undefined)[]) => !needle || fields.some((field) => field?.toLowerCase().includes(needle));
  const installed = listing.installed
    .filter((plugin) => filter !== "available" && (filter !== "enabled" || plugin.enabled))
    .filter((plugin) => matches(plugin.id, plugin.manifest?.name, plugin.manifest?.description, plugin.manifest?.author));
  const notInstalled = listing.available
    .filter(() => filter !== "enabled")
    .filter((item) => matches(item.id, item.name, item.description, item.author));

  const missingBase = listing.available.filter((item) => item.category === "base");
  const installBase = () => run("base", "", () => invoke<string[]>("plugin_install_base"),
    (names) => t("Đã cài {0}.", (names as string[]).map((name) => tr(name)).join(", ")));

  const current = selected ? listing.installed.find((plugin) => plugin.id === selected) : undefined;
  if (current) {
    return <PluginPage plugin={current} session={session} busy={busy} run={run} feedback={feedback}
      back={() => { setSelected(null); setFeedback(null); }} removed={() => setSelected(null)} onOpenPanel={onOpenPanel} />;
  }

  if (addingMcp) {
    return <McpAdd back={() => setAddingMcp(false)} added={(name) => {
      setAddingMcp(false);
      setFeedback({ target: "", text: t("Đã thêm MCP server {0}.", name), error: false });
      reload();
    }} />;
  }

  return <section className="plugin-manager">
    <div className="plugin-toolbar">
      <label className="plugin-search">
        <Search size={15} aria-hidden="true" />
        <input type="search" placeholder={t("Tìm plugin")} value={query} onChange={(event) => setQuery(event.target.value)} aria-label={t("Tìm plugin")} />
      </label>
      <div className="plugin-filter" role="group" aria-label={t("Lọc plugin")}>
        {filters.map((item) => <button key={item.id} type="button" aria-pressed={filter === item.id} onClick={() => setFilter(item.id)}>{item.label}</button>)}
      </div>
      <div className="plugin-add" ref={menuRef}>
        <button type="button" className="plugin-add-button" aria-haspopup="menu" aria-expanded={menu} disabled={!available || !!busy}
          onClick={() => setMenu((open) => !open)}>
          {t("Thêm ")}<ChevronDown size={14} aria-hidden="true" />
        </button>
        {menu && <div className="plugin-menu" role="menu">
          <button type="button" role="menuitem" onClick={() => void install(false)}><PackagePlus size={15} aria-hidden="true" />{t(" Import tệp .zip…")}</button>
          <button type="button" role="menuitem" onClick={() => void install(true)}><FolderOpen size={15} aria-hidden="true" />{t(" Import thư mục…")}</button>
          <button type="button" role="menuitem" onClick={() => { setMenu(false); setFeedback(null); setAddingMcp(true); }}><Plug size={15} aria-hidden="true" />{t(" MCP server…")}</button>
        </div>}
      </div>
    </div>
    {!available && <p className="plugin-note">{t("Mở bản desktop để quản lý plugin.")}</p>}
    <Message feedback={feedback} target="" />

    {missingBase.length > 0 && !needle && filter !== "enabled" && <div className="plugin-base">
      <span><strong>{t("Bộ plugin cơ bản")}</strong><small>{t("Còn thiếu: {0}. Không cần tài khoản, gỡ lúc nào cũng được.", missingBase.map((item) => tr(item.name)).join(", "))}</small></span>
      <button type="button" className="primary-button" disabled={!!busy} onClick={() => void installBase()}>{busy === "base" ? t("Đang cài…") : t("Cài bộ cơ bản")}</button>
    </div>}

    {groups.map((group) => {
      const own = installed.filter((plugin) => (plugin.bundled && plugin.manifest?.category || "other") === group.id);
      const offered = notInstalled.filter((item) => (item.category ?? "other") === group.id);
      if (!own.length && !offered.length) return null;
      return <section key={group.id}>
      <h3 className="plugin-section">{group.title}{group.hint && <small>{group.hint}</small>}</h3>
      <div className="plugin-grid">
        {own.map((plugin) => {
          const name = tr(plugin.manifest?.name ?? plugin.id);
          return <button type="button" key={plugin.id} className="plugin-row" onClick={() => { setFeedback(null); setSelected(plugin.id); }}>
            <PluginIcon icon={plugin.icon} />
            <span className="plugin-row-text">
              <span className="plugin-row-title">
                {name}
                {plugin.bundled && <BadgeCheck size={14} aria-label={t("Có sẵn trong Open Harness")} />}
              </span>
              <span className="plugin-row-description">{tr(plugin.error ?? (plugin.manifest?.mcp ? [plugin.manifest.mcp.program, ...plugin.manifest.mcp.args].join(" ") : plugin.manifest?.description) ?? "")}</span>
              <span className="plugin-row-meta">
                {plugin.manifest?.mcp ? "MCP server" : "Plugin"} · {plugin.manifest?.author || t("Không rõ tác giả")} · <span className={plugin.error ? "plugin-state error" : plugin.enabled ? "plugin-state" : "plugin-state off"}>{stateText(plugin)}</span>
              </span>
            </span>
          </button>;
        })}
        {offered.map((item) => <div key={item.id} className="plugin-row static">
          <PluginIcon icon={item.icon} />
          <span className="plugin-row-text">
            <span className="plugin-row-title">{tr(item.name)}<BadgeCheck size={14} aria-label={t("Có sẵn trong Open Harness")} /></span>
            <span className="plugin-row-description">{tr(item.description)}</span>
            <span className="plugin-row-meta">Plugin · {item.author || t("Không rõ tác giả")} · {t("Chưa cài")}</span>
          </span>
          <button type="button" className="secondary-button" disabled={!!busy}
            onClick={() => void run(`bundled:${item.id}`, "", () => invoke("plugin_install_bundled", { id: item.id }), () => t("Đã cài {0}.", tr(item.name)))}>{t("Cài")}</button>
        </div>)}
      </div>
      </section>;
    })}

    {available && !installed.length && !notInstalled.length && <p className="plugin-note">
      {needle || filter !== "all" ? t("Không có plugin nào khớp.") : t("Chưa có plugin nào. Bấm Thêm để import.")}
    </p>}
    <p className="plugin-note">
      {t("Dùng chung với Open Harness CLI{0}. Bật Agent để model dùng tool của plugin; thao tác gửi ra ngoài luôn cần cậu duyệt.", listing.root ? t(" tại {0}", listing.root) : "")}
    </p>
  </section>;
}

function PluginPage({ plugin, session, busy, run, feedback, back, removed, onOpenPanel }: {
  plugin: Plugin; session: string; busy: string; run: Run; feedback: Feedback | null; back: () => void; removed: () => void;
  onOpenPanel?: (id: string) => void;
}) {
  const manifest = plugin.manifest;
  const [values, setValues] = useState<Record<string, string>>({});
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [audit, setAudit] = useState<AuditEntry[] | null>(null);
  const [egress, setEgress] = useState<EgressEntry[] | null>(null);
  const working = busy !== "";
  const title = tr(manifest?.name ?? plugin.id);
  const account = plugin.status?.connected ? plugin.status.account : "";

  useEffect(() => {
    let cancelled = false;
    invoke<AuditEntry[]>("plugin_audit", { id: plugin.id }).then((entries) => { if (!cancelled) setAudit(entries); }).catch(() => { if (!cancelled) setAudit([]); });
    invoke<EgressEntry[]>("plugin_egress", { id: plugin.id }).then((entries) => { if (!cancelled) setEgress(entries); }).catch(() => { if (!cancelled) setEgress([]); });
    return () => { cancelled = true; };
  }, [plugin]);

  async function save() {
    if (!manifest) return;
    const changed = manifest.settings.filter((setting) => values[setting.key] !== undefined);
    await run(`save:${plugin.id}`, plugin.id, async () => {
      for (const setting of changed) {
        await invoke("plugin_configure", { id: plugin.id, key: setting.key, value: values[setting.key] || null });
      }
      setValues({});
    }, () => changed.length ? t("Đã lưu cài đặt.") : t("Không có thay đổi."));
  }

  // The page closes after removal, so the message goes to the list.
  const remove = async () => {
    await run(`remove:${plugin.id}`, "", () => invoke("plugin_remove", { id: plugin.id }),
      () => t("Đã gỡ {0} cùng cài đặt và bí mật của plugin.", title));
    removed();
  };

  return <section className="plugin-manager plugin-page">
    <button type="button" className="plugin-back" onClick={back}><ArrowLeft size={15} aria-hidden="true" /> Plugin</button>
    <header className="plugin-page-header">
      <PluginIcon icon={plugin.icon} size={44} />
      <div className="plugin-page-title">
        <h3>{title}{plugin.bundled && <BadgeCheck size={16} aria-label={t("Có sẵn trong Open Harness")} />}</h3>
        <span className="plugin-row-meta">
          {manifest?.mcp ? "MCP server" : "Plugin"} · {manifest?.author || t("Không rõ tác giả")}{manifest ? ` · ${manifest.version}` : ""} · {account
            ? <span className="plugin-state"><ShieldCheck size={13} aria-hidden="true" /> {account}</span>
            : <span className={plugin.error ? "plugin-state error" : "plugin-state"}>{stateText(plugin)}</span>}
        </span>
      </div>
      <button type="button" className="toggle" role="switch" aria-checked={plugin.enabled} aria-label={t("Bật {0}", title)}
        disabled={working || !manifest}
        onClick={() => void run(`toggle:${plugin.id}`, plugin.id, () => invoke("plugin_set_enabled", { id: plugin.id, enabled: !plugin.enabled }))}>
        <span />
      </button>
    </header>
    <div className="plugin-body">
      {plugin.error && <p className="plugin-message error" role="alert">{tr(plugin.error)}</p>}
      {manifest && <>
        {manifest.mcp
          ? <><McpCommand command={manifest.mcp} /><McpWarning /></>
          : <><p>{tr(manifest.description)}</p>
            <p className="plugin-muted">{t("Quyền: ")}{permissionText(manifest.permissions)}</p></>}
        {manifest.settings.length > 0 && <form className="connection-fields" onSubmit={(event) => { event.preventDefault(); void save(); }}>
          {manifest.settings.map((setting) => {
            const secret = setting.type === "secret";
            const saved = secret ? plugin.secretsSet.includes(setting.key) : false;
            const value = values[setting.key] ?? (secret ? "" : plugin.config[setting.key] ?? "");
            const change = (next: string) => setValues((current) => ({ ...current, [setting.key]: next }));
            return <label key={setting.key}>
              {tr(setting.label)}{setting.required ? " *" : ""}
              {setting.type === "select"
                ? <select value={value} onChange={(event) => change(event.target.value)} disabled={working}>
                  <option value="">{t("Chọn…")}</option>
                  {setting.options.map((option) => <option key={option} value={option}>{option}</option>)}
                </select>
                : <input type={secret ? "password" : setting.type === "url" ? "url" : "text"} autoComplete="off" value={value}
                  placeholder={saved ? t("Đã lưu — nhập để thay") : setting.placeholder} onChange={(event) => change(event.target.value)} disabled={working} />}
              {setting.help && <small>{tr(setting.help)}</small>}
              {saved && <button type="button" className="link-button" disabled={working}
                onClick={() => void run(`clear:${plugin.id}`, plugin.id, () => invoke("plugin_configure", { id: plugin.id, key: setting.key, value: null }), () => t("Đã xoá bí mật."))}>{t("Xoá giá trị đã lưu")}</button>}
            </label>;
          })}
          <div><button type="submit" className="primary-button" disabled={working || !Object.keys(values).length}>{t("Lưu cài đặt")}</button></div>
        </form>}
        {manifest.actions.length > 0 && <div className="connection-actions">
          {manifest.actions.map((action) => <button key={action.id} type="button" className="secondary-button" title={action.help ? tr(action.help) : undefined}
            disabled={working || !plugin.enabled}
            onClick={() => void run(`action:${plugin.id}:${action.id}`, plugin.id, () => invoke<string>("plugin_action", { id: plugin.id, action: action.id, session }), (result) => String(result))}>
            {busy === `action:${plugin.id}:${action.id}` ? t("Đang chạy…") : tr(action.label)}
          </button>)}
        </div>}
        <Message feedback={feedback} target={plugin.id} />
        {manifest.panel && onOpenPanel && <div className="connection-actions">
          <button type="button" className="secondary-button" disabled={working || !plugin.enabled} onClick={() => onOpenPanel(plugin.id)}
            title={manifest.panel.cues.length ? t("Khi panel mở, model có thể dùng: {0}", manifest.panel.cues.map((cue) => `[${cue}]`).join(" ")) : undefined}>
            <AppWindow size={14} aria-hidden="true" />{t(" Mở ")}{tr(manifest.panel.title)}
          </button>
        </div>}
        {manifest.listener && <ListenerPanel plugin={plugin} listener={manifest.listener} session={session} working={working} />}
        {manifest.agents.length > 0 && <div>
          <h4>{t("Chế độ thêm vào ô chọn cạnh khung chat")}</h4>
          <ul className="plugin-tools">
            {manifest.agents.map((agent) => <li key={agent.id}><strong>{tr(agent.name)}</strong><span>{tr(agent.description)}</span></li>)}
          </ul>
        </div>}
        {manifest.mcp && <McpTools tools={manifest.mcp.tools} disabled={working}
          onChange={(on) => void run(`tools:${plugin.id}`, plugin.id, () => invoke("mcp_set_tools", { id: plugin.id, on }))} />}
        {!manifest.mcp && manifest.tools.length > 0 && <div>
          <h4>{t("Tool cho Agent")}</h4>
          <ul className="plugin-tools">
            {manifest.tools.map((tool) => <li key={tool.name}>
              <code>{tool.name}</code>{tool.approval && <span className="plugin-tag">{t("Cần duyệt")}</span>}
              <span>{tr(tool.description)}</span>
            </li>)}
          </ul>
        </div>}
      </>}
      {!manifest && <Message feedback={feedback} target={plugin.id} />}
      {audit && audit.length > 0 && <details>
        <summary>{t("Lịch sử thao tác ({0})", audit.length)}</summary>
        <ul className="connection-audit">
          {audit.slice(0, 20).map((entry, index) => <li key={`${entry.at}-${index}`}>
            <span>{dateFormat.format(new Date(entry.at * 1000))} · {outcomeText[entry.outcome] ?? entry.outcome}</span>
            <span>{tr(entry.title)}</span>
            {entry.detail && <small>{entry.detail}</small>}
          </li>)}
        </ul>
      </details>}
      {egress && egress.length > 0 && <details>
        <summary>{t("Dữ liệu gửi ra ngoài ({0}{1})", egress.length, egress.some((e) => e.outcome === "blocked") ? t(", {0} lần chặn", egress.filter((e) => e.outcome === "blocked").length) : "")}</summary>
        <ul className="connection-audit">
          {egress.slice(0, 30).map((entry, index) => <li key={`${entry.at}-${index}`}>
            <span>{dateFormat.format(new Date(entry.at * 1000))} · {entry.outcome === "blocked" ? t("Đã chặn") : t("Đã gửi")} · {entry.via}</span>
            <span>{entry.method} {entry.origin} · {entry.bytes} byte</span>
            {entry.kinds.length > 0 && <small>{t("Có thông tin riêng tư: ")}{entry.kinds.join(", ")}</small>}
          </li>)}
        </ul>
      </details>}
      <div className="connection-actions plugin-danger">
        {confirmRemove
          ? <>
            <button type="button" className="danger-button" disabled={working} onClick={() => void remove()}>{t("Xác nhận gỡ")}</button>
            <button type="button" className="secondary-button" onClick={() => setConfirmRemove(false)}>{t("Huỷ")}</button>
            <span className="plugin-muted">{manifest?.mcp ? t("Dừng server, xoá lệnh, lịch sử và biến môi trường đã lưu. Chương trình của server không bị xoá.") : t("Xoá mã plugin, cài đặt, lịch sử và bí mật đã lưu.")}</span>
          </>
          : <button type="button" className="secondary-button" disabled={working} onClick={() => setConfirmRemove(true)}>
            <Trash2 size={14} aria-hidden="true" />{t(" Gỡ plugin")}
          </button>}
      </div>
    </div>
  </section>;
}

const listenerText: Record<string, string> = { connecting: t("Đang kết nối"), running: t("Đang chạy"), stopped: t("Đã dừng"), error: t("Lỗi") };

/** Start/stop for a plugin's background part (the Discord bot), with its last log lines. */
function ListenerPanel({ plugin, listener, session, working }: {
  plugin: Plugin; listener: { label: string; help: string }; session: string; working: boolean;
}) {
  const [state, setState] = useState<Background | null>(null);
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState("");

  const refresh = useCallback(async () => {
    try {
      const all = await invoke<Record<string, Background>>("plugin_listen_status");
      setState(all[plugin.id] ?? null);
    } catch (reason) {
      setProblem(tr(String(reason)));
    }
  }, [plugin.id]);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => void refresh(), 2000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  const running = !!state?.running;
  const phase = running ? state?.listener?.state ?? "connecting" : state?.error ? "error" : "stopped";
  const toggle = async () => {
    setPending(true);
    setProblem("");
    try {
      await invoke(running ? "plugin_listen_stop" : "plugin_listen_start", running ? { id: plugin.id } : { id: plugin.id, session });
    } catch (reason) {
      setProblem(tr(String(reason)));
    } finally {
      setPending(false);
      void refresh();
    }
  };
  const detail = running && state?.listener?.bot
    ? `${state.listener.bot}${state.listener.guilds !== undefined ? t(" · {0} máy chủ", state.listener.guilds) : ""}`
    : "";

  return <div className="plugin-listener">
    <h4>{t("Chạy nền")}</h4>
    <div className="plugin-listener-row">
      <span className={`plugin-listener-state ${phase}`} role="status">
        <span className="dot" aria-hidden="true" /> {listenerText[phase] ?? phase}{detail ? ` · ${detail}` : ""}
      </span>
      <button type="button" className={running ? "secondary-button" : "primary-button"} disabled={pending || working || !plugin.enabled} onClick={() => void toggle()}>
        {running ? <><Square size={13} aria-hidden="true" />{t(" Dừng")}</> : <><Play size={13} aria-hidden="true" /> {tr(listener.label)}</>}
      </button>
    </div>
    {listener.help && <p className="plugin-muted">{tr(listener.help)}</p>}
    {(problem || state?.error) && <p className="plugin-message error" role="alert">{problem || state?.error}</p>}
    {state && state.logs.length > 0 && <ol className="plugin-listener-log" aria-label={t("Nhật ký chạy nền")}>
      {state.logs.slice(-20).map((line, index) => <li key={`${index}-${line}`}>{line}</li>)}
    </ol>}
  </div>;
}
