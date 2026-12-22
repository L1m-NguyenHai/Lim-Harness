import { useCallback, useEffect, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { native } from "./core";
import { locale, t, tr } from "./i18n";

const models = [
  { id: "qwen-05b", name: "Qwen2.5 0.5B Instruct", bytes: 1_000_000_000 },
  { id: "qwen-7b", name: "Qwen2.5 7B Instruct", bytes: 15_200_000_000 },
] as const;
type ModelId = typeof models[number]["id"];
type Action = "install" | "check" | "prepare" | "run";
type Status = {
  supported: boolean;
  hasEnvironment: boolean;
  busy: boolean;
  diskAvailableBytes: number | null;
  models: { id: ModelId; downloadBytes: number; splitBytes: number; prepared: boolean }[];
};
type Metrics = { firstTextMs: number | null; tokensPerSecond: number; peakVramBytes: number; tokens: number };
type LabEvent =
  | { type: "progress" | "delta"; text: string }
  | { type: "device"; gpu: string }
  | ({ type: "metrics" } & Metrics)
  | { type: "started" | "done" | "cancelled" };

const gb = (bytes: number) => (bytes / 1e9).toLocaleString(locale, { maximumFractionDigits: 1 }) + " GB";
const gib = (bytes: number) => (bytes / 1024 ** 3).toLocaleString(locale, { maximumFractionDigits: 2 }) + " GiB";
const format = (value: number) => value.toLocaleString(locale, { maximumFractionDigits: 2 });

export function useAirllm(visible: boolean) {
  const [model, setModel] = useState<ModelId>(models[0].id);
  const [prompt, setPrompt] = useState(t("Trả lời ngắn bằng tiếng Việt. Vì sao bầu trời có màu xanh?"));
  const [resultModel, setResultModel] = useState<ModelId | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [gpu, setGpu] = useState("");
  const [action, setAction] = useState<Action | null>(null);
  const [stoppable, setStoppable] = useState(false);
  const [progress, setProgress] = useState("");
  const [error, setError] = useState("");
  const [answer, setAnswer] = useState("");
  const [metrics, setMetrics] = useState<Metrics | null>(null);

  const refresh = useCallback(async () => {
    if (!native) return;
    try { setStatus(await invoke<Status>("airllm_status")); }
    catch (error) { setError(tr(String(error))); }
  }, []);
  useEffect(() => { if (visible) void refresh(); }, [visible, refresh]);

  async function start(next: Action, model: ModelId | null = null, prompt: string | null = null) {
    if (action) return;
    setAction(next);
    setStoppable(false);
    setProgress(t("Đang bắt đầu…"));
    setError("");
    if (next === "check" || next === "install") setGpu("");
    if (next === "run") {
      setResultModel(model);
      setAnswer("");
      setMetrics(null);
    }
    let cancelled = false;
    const onEvent = new Channel<LabEvent>();
    onEvent.onmessage = (event) => {
      switch (event.type) {
        case "started": setStoppable(true); break;
        case "progress": setProgress(event.text); break;
        case "delta": setAnswer((value) => value + event.text); break;
        case "device": setGpu(event.gpu); break;
        case "metrics": setMetrics(event); break;
        case "cancelled":
          cancelled = true;
          setProgress(t("Đã dừng. Các tệp đã chuẩn bị được giữ lại."));
          break;
      }
    };
    try {
      await invoke("airllm_task", { action: next, model, prompt, onEvent });
      if (!cancelled && next === "install") {
        setAction("check");
        setStoppable(false);
        setProgress(t("Đang thử tính toán CUDA…"));
        await invoke("airllm_task", { action: "check", model: null, prompt: null, onEvent });
      }
      if (!cancelled) setProgress(next === "prepare" ? t("Model đã sẵn sàng.") : next === "run" ? t("Đã chạy xong.") : t("Đã kiểm tra GPU."));
    } catch (error) {
      setError(tr(String(error)));
      setProgress("");
    } finally {
      await refresh();
      setAction(null);
      setStoppable(false);
    }
  }
  async function stop() {
    setStoppable(false);
    setProgress(t("Đang dừng…"));
    try { await invoke<boolean>("airllm_stop"); }
    catch (error) { setError(tr(String(error))); }
  }

  return { status, gpu, action, stoppable, progress, error, answer, metrics, refresh, start, stop, model, setModel, prompt, setPrompt, resultModel };
}

export type AirllmControls = ReturnType<typeof useAirllm>;

export function AirllmSetup({ lab }: { lab: AirllmControls }) {
  const { status, gpu, action, stoppable, progress, error, start, stop } = lab;
  const checking = action === "check" || action === "install";
  return <>
    <div className="setup-row">
      <div><strong>AirLLM</strong><small>{t("Thử model theo lớp trong Cookbook · Python 3.11 x64 và NVIDIA")}</small></div>
      <span className={"setup-state " + (gpu ? "ok" : "")}>{gpu ? t("GPU đã kiểm tra") : status?.hasEnvironment ? t("Có môi trường") : t("Chưa cài")}</span>
      <button className="secondary-button" disabled={!status?.supported || !!action} onClick={() => void start("install")}>{status?.hasEnvironment ? t("Cài lại") : t("Cài")}</button>
      <button className="secondary-button" disabled={!status?.hasEnvironment || !!action} onClick={() => void start("check")}>{t("Kiểm tra GPU")}</button>
    </div>
    {checking && <div className="setup-detail">
      <small role="status">{progress}</small>
      <button className="secondary-button" disabled={!stoppable} onClick={() => void stop()}>{t("Dừng")}</button>
    </div>}
    {!checking && gpu && <div className="setup-detail"><small>{gpu}</small></div>}
    {!action && error && <div className="setup-detail"><small role="alert">{error}</small></div>}
  </>;
}

export function AirllmLab({ lab, chatBusy, onSetup }: { lab: AirllmControls; chatBusy: boolean; onSetup: () => void }) {
  const { status, gpu, action, stoppable, progress, error, answer, metrics, refresh, start, stop, model, setModel, prompt, setPrompt, resultModel } = lab;
  const disk = status?.diskAvailableBytes;
  const inventory = status?.models.find((entry) => entry.id === model);
  const busy = !!action || !!status?.busy;
  return <section className="cookbook-config-section airllm-lab" aria-label={t("AirLLM thử nghiệm")}>
    <div className="cookbook-section-title">
      <h2>{t("AirLLM thử nghiệm")}</h2>
      <button className="secondary-button" onClick={onSetup}>{t("Thiết lập runtime")}</button>
    </div>
    <p>{t("Nạp trọng số theo lớp từ ổ đĩa. Chạy thử với tối đa 64 token đầu ra.")}</p>
    {!native && <p>{t("Mở app desktop trên Windows để chạy thử.")}</p>}
    {native && status && !status.supported && <p>{t("Runtime này yêu cầu Windows và GPU NVIDIA.")}</p>}
    {status?.supported && !status.hasEnvironment && <p>{t("Cài runtime trong Thiết lập trước khi chuẩn bị model.")}</p>}
    <div className="cookbook-setting-row">
      <div><strong>{t("Ổ đĩa cho cache")}</strong><p>{disk == null ? t("Chưa đọc được dung lượng trống") : gib(disk) + t(" còn trống")}{gpu && " · " + gpu}</p></div>
      <button className="secondary-button" disabled={!status?.supported || busy} onClick={() => void refresh()}>{t("Cập nhật")}</button>
    </div>
    <fieldset className="airllm-models" disabled={busy}>
      <legend>Model</legend>
      {models.map((item) => {
        const entry = status?.models.find((entry) => entry.id === item.id);
        return <label key={item.id}>
          <input type="radio" name="airllm-model" checked={item.id === model} onChange={() => setModel(item.id)} />
          <span><strong>{item.name}</strong><small>{gb(entry?.downloadBytes ?? item.bytes)}{t(" tải xuống · khoảng {0} thêm để tách lớp · ", gb(entry?.splitBytes ?? item.bytes))}{entry?.prepared ? t("Đã chuẩn bị") : "SafeTensors"}</small></span>
        </label>;
      })}
    </fieldset>
    <div className="airllm-actions">
      <button className="secondary-button" disabled={!status?.hasEnvironment || busy || !!inventory?.prepared} onClick={() => void start("prepare", model)}>{t("Tải và chuẩn bị")}</button>
      {inventory?.prepared && <small>{t("Trọng số gốc được giữ trong cache riêng.")}</small>}
    </div>
    <label className="airllm-prompt">{t("Prompt thử")}
      <textarea rows={3} value={prompt} disabled={busy} onChange={(event) => setPrompt(event.target.value)} maxLength={2000} />
    </label>
    <div className="airllm-actions">
      <button className="primary-button" disabled={!inventory?.prepared || !status?.hasEnvironment || busy || chatBusy || !prompt.trim()} onClick={() => void start("run", model, prompt)}>{t("Chạy thử")}</button>
      {action && <button className="secondary-button" disabled={!stoppable} onClick={() => void stop()}>{t("Dừng")}</button>}
      {chatBusy && <small>{t("Đợi hội thoại hoàn tất trước khi chạy thử.")}</small>}
    </div>
    {progress && <p role="status">{progress}</p>}
    {error && <p className="cookbook-callout cookbook-error" role="alert">{error}</p>}
    {answer && <strong>{t("Kết quả · ")}{models.find((item) => item.id === resultModel)?.name}</strong>}
    {answer && <pre className="airllm-answer">{answer}</pre>}
    {metrics && <dl className="airllm-metrics">
      <div><dt>{t("Tới chữ đầu")}</dt><dd>{metrics.firstTextMs === null ? "—" : format(metrics.firstTextMs / 1000) + " s"}</dd></div>
      <div><dt>{t("Tốc độ sinh")}</dt><dd>{t("{0} token/s", format(metrics.tokensPerSecond))}</dd></div>
      <div><dt>{t("VRAM đỉnh PyTorch")}</dt><dd>{gib(metrics.peakVramBytes)}</dd></div>
      <div><dt>{t("Token đầu ra")}</dt><dd>{metrics.tokens}</dd></div>
    </dl>}
  </section>;
}
