import { invoke } from "@tauri-apps/api/core";
import { Link2, ShieldCheck } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import "./connections.css";

const providers = ["discord", "slack", "drive", "jira"] as const;
type Provider = typeof providers[number];
const labels: Record<Provider, string> = { discord: "Discord", slack: "Slack", drive: "Google Drive", jira: "Jira Cloud" };
const actions: Record<Provider, string> = { discord: "Gửi tin", slack: "Gửi tin", drive: "Tạo tệp", jira: "Thêm bình luận" };
type Resource = { id: string; name: string };
type Target = Resource & { parent: string; parentName: string };
type Connection = { provider: Provider; account: string | null; target: Target | null };
type Review = { id: string; destination: string; account: string; filename: string; body: string };
type Receipt = { label: string; url: string };
type Audit = { at: string; provider: Provider; action: string; destination: string; outcome: string; receipt: Receipt | null };
type Snapshot = { connections: Connection[]; audit: Audit[] };
const empty: Snapshot = { connections: [], audit: [] };

function useConnections(session: string, enabled: boolean, refresh: number) {
  const [snapshot, setSnapshot] = useState<Snapshot>(empty);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    setLoading(true);
    invoke<Snapshot>("connector_status", { session }).then((next) => {
      if (!cancelled) setSnapshot(next);
    }).catch((reason: unknown) => {
      if (!cancelled) setError(String(reason));
    }).finally(() => {
      if (!cancelled) setLoading(false);
    });
    return () => { cancelled = true; };
  }, [session, enabled, refresh, revision]);
  return { snapshot, error, setError, loading, reload: () => setRevision((value) => value + 1) };
}

export function ConnectionSettings({ session, enabled, visible, version, onChanged }: {
  session: string; enabled: boolean; visible: boolean; version: number; onChanged: () => void;
}) {
  const { snapshot, error, setError, loading } = useConnections(session, enabled && visible, version);
  const [provider, setProvider] = useState<Provider>("discord");
  const [token, setToken] = useState("");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [relay, setRelay] = useState("");
  const [busy, setBusy] = useState(false);
  const account = snapshot.connections.find((item) => item.provider === provider)?.account;
  useEffect(() => {
    if (!visible) { setToken(""); setClientSecret(""); }
  }, [visible]);

  async function connect() {
    setBusy(true);
    setError("");
    try {
      if (provider === "discord") {
        await invoke("connector_discord_login", { token });
      } else {
        await invoke("connector_oauth_login", { provider, clientId, clientSecret, relay, session });
      }
      onChanged();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setToken("");
      setClientSecret("");
      setBusy(false);
    }
  }

  async function disconnect() {
    setBusy(true);
    setError("");
    try {
      await invoke("connector_disconnect", { provider });
      onChanged();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return <section className="settings-section connection-settings">
    <h2><Link2 size={16} aria-hidden="true" /> Kết nối</h2>
    <nav className="connection-tabs" aria-label="Dịch vụ">
      {providers.map((item) => <button key={item} type="button" className="secondary-button" aria-pressed={provider === item}
        disabled={busy} onClick={() => { setProvider(item); setClientId(""); setClientSecret(""); setRelay(""); setToken(""); setError(""); }}>
        {labels[item]}{snapshot.connections.some((connection) => connection.provider === item && connection.account) && <span className="connection-dot" aria-label="Đã kết nối" />}
      </button>)}
    </nav>
    {account ? <p className="connection-account"><ShieldCheck size={15} aria-hidden="true" /> {account}</p>
      : <p>{loading ? "Đang kiểm tra…" : "Chưa kết nối"}</p>}
    {account ? <>
      <button type="button" className="secondary-button" disabled={!enabled || busy} onClick={() => void disconnect()}>Ngắt kết nối</button>
      <p className="settings-status">Xóa credential trên thiết bị này. Quyền của ứng dụng trên dịch vụ được quản lý tại dịch vụ.</p>
    </> : <form onSubmit={(event) => { event.preventDefault(); void connect(); }} className="connection-fields">
      {provider === "discord" && <label>Discord bot token <input type="password" autoComplete="off" value={token} onChange={(event) => setToken(event.target.value)} disabled={!enabled || busy} required /></label>}
      {provider !== "discord" && provider !== "jira" && <label>OAuth client ID <input value={clientId} onChange={(event) => setClientId(event.target.value)} disabled={!enabled || busy} required /></label>}
      {provider === "drive" && <label>OAuth client secret của ứng dụng Desktop <input type="password" autoComplete="off" value={clientSecret} onChange={(event) => setClientSecret(event.target.value)} disabled={!enabled || busy} required /></label>}
      {provider === "jira" && <label>Địa chỉ relay OAuth <input type="url" placeholder="https://..." value={relay} onChange={(event) => setRelay(event.target.value)} disabled={!enabled || busy} required /></label>}
      <p className="settings-status">{provider === "discord" ? "Mời bot vào máy chủ của cậu và cấp quyền cho kênh văn bản cần dùng." :
        provider === "slack" ? "Dùng ứng dụng Slack bật PKCE với callback http://localhost:48172/oauth/slack/callback." :
        provider === "drive" ? "Dùng OAuth client loại Desktop. Chọn tệp trong trình duyệt khi Google yêu cầu." :
        "Relay trao đổi token OAuth. Open Harness gọi Jira trực tiếp để đọc và gửi."}</p>
      <div><button type="submit" className="primary-button" disabled={!enabled || busy || loading}>
        {busy ? "Đang xác thực…" : provider === "discord" ? "Xác minh bot" : "Đăng nhập bằng trình duyệt"}
      </button></div>
    </form>}
    {error && <p role="alert">{error}</p>}
  </section>;
}

const outcomeText: Record<string, string> = { done: "Hoàn tất", denied: "Đã từ chối", unknown: "Cần kiểm tra đích", sending: "Cần kiểm tra đích", error: "Lỗi" };
const actionText: Record<string, string> = { read: "Đọc", send: "Gửi", comment: "Bình luận", create: "Tạo tệp" };

export function AgentConnections({ session, version, openLink }: {
  session: string; version: number; openLink: (url: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const { snapshot, error, setError, loading, reload } = useConnections(session, true, version);
  const [preferredProvider, setProvider] = useState<Provider>("discord");
  const [resourceId, setResourceId] = useState("");
  const [parent, setParent] = useState("");
  const [resources, setResources] = useState<Resource[]>([]);
  const [source, setSource] = useState<string | null>(null);
  const [instruction, setInstruction] = useState("");
  const [body, setBody] = useState("");
  const [filename, setFilename] = useState("bao-cao-tuan.md");
  const [review, setReview] = useState<Review | null>(null);
  const [receipt, setReceipt] = useState<Receipt | null>(null);
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState("");
  const connected = snapshot.connections.filter((item) => item.account);
  const connection = connected.find((item) => item.provider === preferredProvider) ?? connected[0];
  const provider = connection?.provider ?? preferredProvider;
  const { account, target } = connection ?? {};
  const working = !!busy || loading;
  const inputDisabled = working || !!review;
  const scopeLabel = provider === "jira" ? "Mã issue Jira" : "ID kênh";

  useEffect(() => {
    if (!open || !account || provider !== "jira") return;
    let cancelled = false;
    invoke<Resource[]>("connector_targets", { provider }).then((next) => {
      if (!cancelled) setResources(next);
    }).catch((reason: unknown) => {
      if (!cancelled) setError(String(reason));
    });
    return () => { cancelled = true; };
  }, [account, open, provider, version, setError]);

  useEffect(() => {
    setResources([]);
    setResourceId("");
    setParent("");
    invalidateDraft();
  }, [provider, version]);

  async function run(task: string, action: () => Promise<void>) {
    setBusy(task);
    setNotice("");
    setError("");
    try {
      await action();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy("");
      reload();
    }
  }

  function invalidateDraft() {
    setReview(null);
    setReceipt(null);
    setSource(null);
    setBody("");
    setInstruction("");
  }

  async function setScope(id: string) {
    await invoke("connector_set_scope", { session, provider, id, parent });
    invalidateDraft();
    setNotice(id ? "Đã cấp quyền cho nguồn trong phiên này." : "Đã bỏ quyền truy cập nguồn.");
  }

  function openReceipt(item: Receipt): ReactNode {
    return <button type="button" className="secondary-button" onClick={() => openLink(item.url)}>Mở {item.label}</button>;
  }

  if (!connected.length && !snapshot.audit.length && !error) return null;

  return <details className="connection-lab" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary><Link2 size={14} aria-hidden="true" /> Nguồn của phiên</summary>
    <div className="connection-lab-content">
      {connected.length > 1 && <label className="connection-select">Nguồn
        <select value={provider} disabled={inputDisabled} onChange={(event) => {
          setProvider(event.target.value as Provider); setError(""); setNotice("");
        }}>
          {connected.map((item) => <option key={item.provider} value={item.provider}>{labels[item.provider]}</option>)}
        </select>
      </label>}
      {account && <>
        {connected.length === 1 && <strong>{labels[provider]}</strong>}
        {target && <p>{target.parentName && target.parentName !== labels[provider] ? target.parentName + " / " : ""}{target.name}</p>}
        {provider === "drive" ? <div className="connection-actions">
          <button type="button" className="secondary-button" disabled={inputDisabled} onClick={() => void run("picker", async () => {
            await invoke("connector_drive_pick", { session });
            invalidateDraft();
            setNotice("Đã cấp quyền cho tệp trong phiên này.");
          })}>Chọn tệp trên Google Drive</button>
          {target && <button type="button" className="secondary-button" disabled={inputDisabled} onClick={() => void run("scope", () => setScope(""))}>Bỏ nguồn</button>}
        </div> : <form className="connection-fields" onSubmit={(event) => { event.preventDefault(); void run("scope", () => setScope(resourceId)); }}>
          {provider === "jira" && <label>Jira site <select required value={parent} disabled={inputDisabled}
            onChange={(event) => setParent(event.target.value)}><option value="">Chọn site</option>{resources.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>}
          <label>{scopeLabel} <input value={resourceId} maxLength={160} disabled={inputDisabled} required
              placeholder={provider === "jira" ? "DEMO-123" : provider === "slack" ? "C0123456789" : "123456789012345678"}
              onChange={(event) => setResourceId(event.target.value)} /></label>
          <div className="connection-actions">
            <button type="submit" className="secondary-button" disabled={inputDisabled}>Xác minh và chọn nguồn</button>
            {target && <button type="button" className="secondary-button" disabled={inputDisabled} onClick={() => void run("scope", () => setScope(""))}>Bỏ nguồn</button>}
          </div>
        </form>}
        {target && <div className="connection-fields">
          <div><button type="button" className="secondary-button" disabled={inputDisabled} onClick={() => void run("read", async () => {
            setSource(await invoke<string>("connector_read", { session, provider }));
          })}>Đọc nguồn đã chọn</button></div>
          {source !== null && <details open><summary>Nội dung nguồn</summary><pre>{source || "Nguồn chưa có nội dung văn bản."}</pre></details>}
          <label>Yêu cầu soạn bằng Ollama <input value={instruction} disabled={inputDisabled} maxLength={1000}
            placeholder="Ví dụ: tóm tắt các việc đã xong" onChange={(event) => setInstruction(event.target.value)} /></label>
          <div><button type="button" className="secondary-button" disabled={inputDisabled || !instruction.trim()} onClick={() => void run("draft", async () => {
            setBody(await invoke<string>("connector_suggest", { session, provider, instruction }));
            setReceipt(null);
          })}>Soạn bản nháp</button></div>
          {provider === "drive" && <label>Tên tệp <input value={filename} maxLength={180} disabled={inputDisabled} onChange={(event) => setFilename(event.target.value)} /></label>}
          <label>Bản nháp <textarea rows={4} value={body} maxLength={40000} disabled={inputDisabled} onChange={(event) => { setBody(event.target.value); setReceipt(null); }} /></label>
          {!review && <div><button type="button" className="primary-button" disabled={working || !body.trim()}
            onClick={() => void run("preview", async () => setReview(await invoke<Review>("connector_preview", { session, provider, filename, body })))}>
            Xem trước · {actions[provider]}
          </button></div>}
          {review && <section className="agent-approval" aria-label="Duyệt thao tác kết nối">
            <p><ShieldCheck size={15} aria-hidden="true" /> <strong>{actions[provider]} · {review.destination}</strong></p>
            <p>Thực hiện bằng {review.account}</p>
            <pre>{review.body}</pre>
            <div className="agent-approval-actions">
              <button type="button" className="primary-button" disabled={working} onClick={() => void run("send", async () => {
                const id = review.id;
                setReview(null);
                setReceipt(await invoke<Receipt>("connector_resolve", { session, id, approve: true }));
                setBody("");
              })}>Cho phép · {actions[provider]}</button>
              <button type="button" className="secondary-button" disabled={working} onClick={() => void run("deny", async () => {
                const id = review.id;
                setReview(null);
                await invoke("connector_resolve", { session, id, approve: false });
                setNotice("Đã từ chối thao tác.");
              })}>Từ chối</button>
            </div>
          </section>}
          {receipt && openReceipt(receipt)}
        </div>}
      </>}
      {busy && <p role="status">Đang xử lý…</p>}
      {notice && <p role="status">{notice}</p>}
      {error && <p role="alert">{error}</p>}
      {!!snapshot.audit.length && <details>
        <summary>Nhật ký kết nối</summary>
        <ul className="connection-audit">{snapshot.audit.map((entry, index) =>
          <li key={entry.at + index}>
            <time dateTime={entry.at}>{new Date(entry.at).toLocaleString("vi-VN")}</time>
            <span>{labels[entry.provider]} · {actionText[entry.action]} · {entry.destination}</span>
            <strong>{outcomeText[entry.outcome]}</strong>
            {entry.receipt && openReceipt(entry.receipt)}
          </li>)}</ul>
      </details>}
    </div>
  </details>;
}

