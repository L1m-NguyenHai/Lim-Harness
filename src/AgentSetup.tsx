import { useCallback, useEffect, useRef, useState } from "react";
import { AirllmSetup, type AirllmControls } from "./Airllm";
import { agentSetup, type AgentSetupStatus } from "./core";
import { cookbook, type SetupEvent } from "./cookbook-api";

type Props = { lab: AirllmControls; available: boolean; visible: boolean; notify: (message: string) => void; onModelsChanged: () => void };

/** One-click install of what Agent mode needs besides the chat model: the decision and embedding
 *  models (pulled through Ollama like Cookbook downloads) and the local SearXNG (scripts/setup-searxng.ps1). */
export function AgentSetup({ lab, available, visible, notify, onModelsChanged }: Props) {
  const [status, setStatus] = useState<AgentSetupStatus | null>(null);
  const [model, setModel] = useState<{ busy: boolean; percent?: number; text: string }>({ busy: false, text: "" });
  const [embed, setEmbed] = useState<{ busy: boolean; percent?: number; text: string }>({ busy: false, text: "" });
  const [search, setSearch] = useState<{ busy: boolean; text: string }>({ busy: false, text: "" });
  const [ollama, setOllama] = useState({ busy: false, text: "" });
  const [checking, setChecking] = useState(false);
  const [statusError, setStatusError] = useState("");
  const mounted = useRef(true);

  const refresh = useCallback(async () => {
    if (!available) return;
    setChecking(true);
    setStatusError("");
    try {
      const next = await agentSetup.status();
      if (mounted.current) setStatus(next);
    } catch (error) {
      if (mounted.current) setStatusError(String(error));
    } finally {
      if (mounted.current) setChecking(false);
    }
  }, [available]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => { if (visible) void refresh(); }, [refresh, visible]);

  async function installOllama() {
    setOllama({ busy: true, text: "Đang cài Ollama qua WinGet…" });
    try {
      await agentSetup.installOllama();
      await refresh();
      onModelsChanged();
      setOllama({ busy: false, text: "WinGet đã hoàn tất. Nếu chưa kết nối, mở Ollama từ Start rồi kiểm tra lại." });
    } catch (error) {
      setOllama({ busy: false, text: String(error) });
    }
  }

  async function startSearch() {
    setSearch({ busy: true, text: "Đang khởi động SearXNG…" });
    try {
      await agentSetup.startSearxng();
      setSearch({ busy: false, text: "" });
    } catch (error) { setSearch({ busy: false, text: String(error) }); }
    await refresh();
  }

  /** Pulls a model through Ollama (same path as Cookbook downloads), reporting progress in `set`. */
  async function installModel(name: string, label: string, set: typeof setModel) {
    set({ busy: true, text: "Đang bắt đầu tải…" });
    const receive = (event: SetupEvent) => {
      if (!mounted.current) return;
      if (event.type === "progress") {
        const percent = event.total ? Math.round(((event.completed || 0) / event.total) * 100) : undefined;
        set({ busy: true, percent, text: event.status || "Đang tải" });
      } else if (event.type === "downloaded" || event.type === "ready") {
        set({ busy: false, text: `Đã cài ${event.model}.` });
        notify(`Đã cài ${label} ${event.model}.`);
        onModelsChanged();
        void refresh();
      } else if (event.type === "failed" || event.type === "cancelled") {
        set({ busy: false, text: event.error || "Đã dừng tải." });
      } else if (event.status) {
        set((m) => ({ ...m, text: event.status || m.text }));
      }
    };
    try { await cookbook.download(name, receive); }
    catch (error) { set({ busy: false, text: String(error) }); }
  }

  async function installSearch() {
    setSearch({ busy: true, text: "Đang chuẩn bị…" });
    try {
      await agentSetup.installSearxng((event) => {
        if (!mounted.current) return;
        if (event.type === "log" && event.line) setSearch({ busy: true, text: event.line });
        else if (event.type === "failed") setSearch({ busy: false, text: event.error || "Cài đặt thất bại." });
        else if (event.type === "done") {
          setSearch({ busy: false, text: "Đã cài SearXNG, đang khởi động…" });
          notify("Đã cài SearXNG.");
          // SearXNG needs a few seconds before it answers on 127.0.0.1:8888.
          window.setTimeout(() => void refresh(), 5000);
          void refresh();
        }
      });
    } catch (error) { setSearch({ busy: false, text: String(error) }); }
  }

  const searx = status?.searxng;
  const modelState = !status ? "…" : status.decisionInstalled === null ? "Không kết nối được Ollama" : status.decisionInstalled ? "Đã cài" : "Chưa cài";
  const embedState = !status ? "…" : status.embedInstalled === null ? "Không kết nối được Ollama" : status.embedInstalled ? "Đã cài" : "Chưa cài";
  const searchState = !searx ? "…" : searx.running ? "Đang chạy" : searx.installed ? "Đã cài, chưa chạy" : "Chưa cài";
  const missingTools = searx && !searx.installed ? [!searx.git && "Git for Windows", !searx.python && "Python 3.10+ (python.org)"].filter(Boolean) : [];

  return (
    <section className="settings-section agent-setup">
      <div className="setup-heading">
        <h2>Thiết lập</h2>
        <button className="secondary-button" disabled={!available || checking}
          onClick={() => { void refresh(); onModelsChanged(); }}>{checking ? "Đang kiểm tra…" : "Kiểm tra lại"}</button>
      </div>
      {!available && <p>Mở Open Harness trên desktop để cài và kiểm tra dịch vụ cục bộ.</p>}
      {statusError && <p role="alert">{statusError}</p>}
      <div className="setup-row">
        <div><strong>Ollama</strong><small>Chạy model cục bộ · 127.0.0.1:11434</small></div>
        <span className={`setup-state ${status?.ollama ? "ok" : ""}`}>{!status ? "Chưa kiểm tra" : status.ollama ? "Đã kết nối" : "Chưa kết nối"}</span>
        {status && !status.ollama && status.ollamaInstaller && <button className="secondary-button" disabled={ollama.busy} onClick={() => void installOllama()}>{ollama.busy ? "Đang cài…" : "Cài qua WinGet"}</button>}
      </div>
      {status && !status.ollama && <div className="setup-detail">
        <small>Mở Ollama nếu đã cài, rồi bấm Kiểm tra lại. <a href="https://ollama.com/download" target="_blank" rel="noreferrer">Bộ cài chính thức</a></small>
        {ollama.text && <small role="status">{ollama.text}</small>}
      </div>}
      <div className="setup-row">
        <div><strong>Model ra quyết định</strong><small>{status?.decisionModel || "granite4:3b"} · khoảng 2 GB · giúp Agent hiểu yêu cầu · chạy trên CPU</small></div>
        <span className={`setup-state ${status?.decisionInstalled ? "ok" : ""}`}>{modelState}</span>
        <button className="secondary-button" disabled={!available || !status || !status.ollama || !!status.decisionInstalled || model.busy} onClick={() => status && void installModel(status.decisionModel, "model quyết định", setModel)}>{model.busy ? "Đang tải…" : status?.decisionInstalled ? "Đã cài" : "Cài"}</button>
      </div>
      {(model.busy || model.text) && <div className="setup-detail" role="status">{model.percent !== undefined && model.busy && <progress max={100} value={model.percent} />}<small>{model.text}{model.percent !== undefined && model.busy ? ` · ${model.percent}%` : ""}</small></div>}
      <div className="setup-row">
        <div><strong>Model embedding</strong><small>{status?.embedModel || "bge-m3"} · khoảng 1,2 GB · Agent hiểu ý định theo nghĩa và xếp kết quả tìm kiếm · chạy trên CPU</small></div>
        <span className={`setup-state ${status?.embedInstalled ? "ok" : ""}`}>{embedState}</span>
        <button className="secondary-button" disabled={!available || !status || !status.ollama || !!status.embedInstalled || embed.busy} onClick={() => status && void installModel(status.embedModel, "model embedding", setEmbed)}>{embed.busy ? "Đang tải…" : status?.embedInstalled ? "Đã cài" : "Cài"}</button>
      </div>
      {(embed.busy || embed.text) && <div className="setup-detail" role="status">{embed.percent !== undefined && embed.busy && <progress max={100} value={embed.percent} />}<small>{embed.text}{embed.percent !== undefined && embed.busy ? ` · ${embed.percent}%` : ""}</small></div>}
      <div className="setup-row">
        <div><strong>SearXNG</strong><small>Máy tìm kiếm cho Chat và Agent · 127.0.0.1:8888</small></div>
        <span className={`setup-state ${searx?.running ? "ok" : ""}`}>{searchState}</span>
        <button className="secondary-button" disabled={!available || !searx || searx.running || search.busy || searx.installing || missingTools.length > 0}
          onClick={() => void (searx?.installed ? startSearch() : installSearch())}>{search.busy || searx?.installing ? "Đang xử lý…" : searx?.running ? "Đang chạy" : searx?.installed ? "Khởi động" : "Cài"}</button>
      </div>
      {missingTools.length > 0 && <div className="setup-detail"><small>Cần cài trước: {missingTools.join(", ")}. Sau đó bấm Kiểm tra lại.</small></div>}
      {search.text && <div className="setup-detail" role="status"><small>{search.text}</small></div>}
      <AirllmSetup lab={lab} />
    </section>
  );
}
