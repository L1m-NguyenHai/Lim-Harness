import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, Plus, TriangleAlert, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { t, tr } from "./i18n";

// MCP servers are plugins whose code is a program on this machine
// (crates/harness-plugins/src/mcp.rs). This file adds one and lists its tools.
export type McpTool = { remote: string; name: string; description: string; on: boolean };
export type Mcp = { program: string; args: string[]; tools: McpTool[] };
type Command = { program: string; args: string[] };
type Probe = { manifest: { name: string; version: string; author: string; mcp: Mcp }; skipped: string[] };

/** Small local models choose badly from a long list. */
const MANY_TOOLS = 8;

/** The exact program and arguments, one per line so spaces inside an argument stay clear. */
export function McpCommand({ command }: { command: Command }) {
  return <ol className="mcp-command" aria-label={t("Lệnh sẽ chạy")}>
    {[command.program, ...command.args].map((part, index) => <li key={index}><code>{part || "\"\""}</code></li>)}
  </ol>;
}

export function McpWarning() {
  return <p className="mcp-warning"><TriangleAlert size={14} aria-hidden="true" />
    <span>{t("MCP server là chương trình chạy trên máy với quyền của cậu, không nằm trong hộp cách ly như plugin: nó có thể đọc, sửa tệp và tự kết nối mạng. Chỉ thêm server cậu tin.")}</span></p>;
}

/** The server's tools with a switch for each: only those on are offered to the model. */
export function McpTools({ tools, disabled, onChange }: { tools: McpTool[]; disabled: boolean; onChange: (on: string[]) => void }) {
  const on = tools.filter((tool) => tool.on).map((tool) => tool.name);
  return <div>
    <h4>{t("Tool cho Agent ({0}/{1} đang bật)", on.length, tools.length)}</h4>
    <p className="plugin-muted">{t("Mọi tool đều hỏi cậu trước khi chạy. Chỉ bật tool cần dùng: model nhỏ dễ chọn sai khi có nhiều tool.")}</p>
    {on.length > MANY_TOOLS && <p className="plugin-muted">{t("Đang bật hơn {0} tool; nên tắt bớt nếu dùng model chạy trên máy.", MANY_TOOLS)}</p>}
    <ul className="plugin-tools mcp-tools">
      {tools.map((tool) => <li key={tool.name}><label>
        <input type="checkbox" checked={tool.on} disabled={disabled}
          onChange={() => onChange(tool.on ? on.filter((name) => name !== tool.name) : [...on, tool.name])} />
        <span><code>{tool.name}</code> {tool.description}</span>
      </label></li>)}
    </ul>
  </div>;
}

/** Three steps: what to run, the exact command to confirm, then the tools it offers. */
export function McpAdd({ back, added }: { back: () => void; added: (name: string) => void }) {
  const [name, setName] = useState("");
  const [line, setLine] = useState("");
  const [env, setEnv] = useState<{ key: string; value: string }[]>([]);
  const [command, setCommand] = useState<Command | null>(null);
  const [probe, setProbe] = useState<Probe | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // Leaving or cancelling makes a late answer worthless.
  const round = useRef(0);

  // Leaving the page ends a server still being tried and forgets the typed keys.
  useEffect(() => () => { round.current += 1; void invoke("mcp_cancel").catch(() => undefined); }, []);

  async function step<T>(work: () => Promise<T>, done: (result: T) => void) {
    const own = ++round.current;
    setBusy(true);
    setError("");
    try {
      const result = await work();
      if (own === round.current) done(result);
    } catch (reason) {
      if (own === round.current) setError(tr(String(reason)));
    } finally {
      if (own === round.current) setBusy(false);
    }
  }

  const edit = () => {
    round.current += 1;
    setBusy(false);
    setError("");
    setCommand(null);
    setProbe(null);
    void invoke("mcp_cancel").catch(() => undefined);
  };
  const preview = () => step(() => invoke<Command>("mcp_preview", { command: line }), setCommand);
  const run = () => command && step(() => invoke<Probe>("mcp_probe", { spec: { name, ...command, env: env.map(({ key, value }) => [key, value]) } }), setProbe);
  const add = () => probe && step(() => invoke("mcp_add", { on: probe.manifest.mcp.tools.filter((tool) => tool.on).map((tool) => tool.name) }), () => added(probe.manifest.name));
  const choose = (on: string[]) => setProbe((current) => current && { ...current, manifest: { ...current.manifest, mcp: {
    ...current.manifest.mcp, tools: current.manifest.mcp.tools.map((tool) => ({ ...tool, on: on.includes(tool.name) })) } } });
  const change = (index: number, next: Partial<{ key: string; value: string }>) => setEnv((rows) => rows.map((row, i) => i === index ? { ...row, ...next } : row));

  return <section className="plugin-manager plugin-page">
    <button type="button" className="plugin-back" onClick={back}><ArrowLeft size={15} aria-hidden="true" /> Plugin</button>
    <header className="plugin-page-header"><div className="plugin-page-title"><h3>{t("Thêm MCP server")}</h3></div></header>
    <div className="plugin-body">
      {!command && <form className="connection-fields" onSubmit={(event) => { event.preventDefault(); void preview(); }}>
        <label>{t("Tên")}<input type="text" required maxLength={40} value={name} onChange={(event) => setName(event.target.value)} disabled={busy} /></label>
        <label>{t("Lệnh chạy server")}
          <input type="text" required autoComplete="off" spellCheck={false} placeholder="npx -y @modelcontextprotocol/server-filesystem &quot;C:\Tài liệu&quot;" value={line} onChange={(event) => setLine(event.target.value)} disabled={busy} />
          <small>{t("Lấy trong hướng dẫn của server (phần command và args). Đặt đường dẫn có dấu cách trong ngoặc kép.")}</small>
        </label>
        <fieldset className="mcp-env"><legend>{t("Biến môi trường (không bắt buộc)")}</legend>
          {env.map((row, index) => <div key={index}>
            <input type="text" required aria-label={t("Tên biến")} placeholder="API_KEY" autoComplete="off" spellCheck={false} value={row.key} onChange={(event) => change(index, { key: event.target.value })} />
            <input type="password" required aria-label={t("Giá trị")} placeholder={t("Giá trị")} autoComplete="off" value={row.value} onChange={(event) => change(index, { value: event.target.value })} />
            <button type="button" className="secondary-button" aria-label={t("Bỏ biến này")} onClick={() => setEnv((rows) => rows.filter((_, i) => i !== index))}><X size={13} aria-hidden="true" /></button>
          </div>)}
          <button type="button" className="secondary-button" onClick={() => setEnv((rows) => [...rows, { key: "", value: "" }])}><Plus size={13} aria-hidden="true" />{t(" Thêm biến")}</button>
          <small>{t("Khoá và token đặt ở đây, không đặt trong lệnh. Mọi giá trị được lưu trong Windows Credential Manager.")}</small>
        </fieldset>
        <div><button type="submit" className="primary-button" disabled={busy}>{t("Xem lệnh sẽ chạy")}</button></div>
      </form>}

      {command && !probe && <>
        <p>{t("Lệnh dưới đây sẽ chạy trên máy để đọc danh sách tool. Chưa có gì được lưu.")}</p>
        <McpCommand command={command} />
        {env.length > 0 && <p className="plugin-muted">{t("Kèm biến môi trường: {0}", env.map((row) => row.key).join(", "))}</p>}
        <McpWarning />
        <div className="connection-actions">
          <button type="button" className="primary-button" disabled={busy} onClick={() => void run()}>{busy ? t("Đang khởi động server…") : t("Chạy và đọc tool")}</button>
          <button type="button" className="secondary-button" onClick={edit}>{busy ? t("Dừng") : t("Sửa lại")}</button>
        </div>
        {busy && <p className="plugin-muted">{t("Lần đầu có thể mất hơn một phút vì npx hoặc uvx tải server về.")}</p>}
      </>}

      {command && probe && <>
        <p><strong>{probe.manifest.name}</strong> · {[probe.manifest.author, probe.manifest.version].filter(Boolean).join(" ")}</p>
        <McpCommand command={probe.manifest.mcp} />
        <McpTools tools={probe.manifest.mcp.tools} disabled={busy} onChange={choose} />
        {probe.skipped.length > 0 && <p className="plugin-muted">{t("Bỏ qua tool không dùng được: {0}", probe.skipped.join(", "))}</p>}
        <div className="connection-actions">
          <button type="button" className="primary-button" disabled={busy} onClick={() => void add()}>{t("Thêm server này")}</button>
          <button type="button" className="secondary-button" disabled={busy} onClick={edit}>{t("Huỷ")}</button>
        </div>
      </>}
      {error && <p className="plugin-message error" role="alert">{error}</p>}
    </div>
  </section>;
}
