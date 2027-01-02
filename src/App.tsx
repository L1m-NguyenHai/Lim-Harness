import { Fragment, lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { PluginPanels } from "./PluginPanels";
import { setCodeViewers, setCueWords, stripCues, turnEnded, turnStarted, turnText } from "./panel-bridge";
import type { PanelInfo } from "./panel-bridge";
import { CharacterClip, CharacterManager, CharacterStudio, Face, MessageCharacter, useHasClips } from "./Characters";
import { characterOfRun, loadCharacters, modelKey, recordRun } from "./character-clips";
import type { CharacterState } from "./character-clips";
import { MemoryStoreSettings } from "./MemoryStoreSettings";
import type { MemoryStoreStatus, MemoryStoreKind } from "./core";
import { ObsidianSetup } from "./ObsidianSetup";
import { AgentSetup } from "./AgentSetup";
import { useAirllm } from "./Airllm";
import Logo from "./Logo";
import { TitleBar } from "./TitleBar";
import { ModelAvatar } from "./ModelAvatar";
import Cookbook from "./Cookbook";
import type { CookbookTab } from "./Cookbook";
import FloatingWindow from "./FloatingWindow";
import type { WindowMode } from "./FloatingWindow";
import { CONTEXT_SIZES, core, leavesMachine, native, defaultInference, browser, builtinAgents } from "./core";
import SentCompare from "./SentCompare";
import type { AgentOption, ChatGptModel, InferenceSettings, ProviderModel, RunEvent, RunUsage } from "./core";
import { InferencePanel } from "./InferencePanel";
import { ContextMeter } from "./ContextMeter";
import { BackgroundJobs } from "./AgentCards";
import { MessageActivity, WebSources } from "./AgentSteps";
import { PluginManager } from "./Plugins";
import { ReportPanel } from "./ReportPanel";
import { NerSettings } from "./NerSettings";
import { ImageReview } from "./ImageReview";
import type { ImageReading } from "./ImageReview";
import { NetworkSettings } from "./NetworkSettings";
import { ProjectExtras } from "./ProjectExtras";
import { ProjectRules } from "./ProjectRules";
import { BrowserLinkSettings, SharedPageChip, useSharedPage } from "./BrowserLink";
import { BrowserPanel } from "./BrowserPanel";
import { thinkingSteps } from "./thinking-steps";
import { contextUsage, estimateTokens, maxMessageBytes, utf8Bytes } from "./context-usage";
import { imagesFit, MAX_IMAGES, messageText, shrinkImage, splitAttachment } from "./attachment";
import type { Attachment, ImageDraft } from "./attachment";
import { MessageImages } from "./MessageImages";
import type { VaultHit, MemoryRecord, MemorySettings, MemorySnapshot } from "./core";
import {
  ArrowUp,
  BookOpen,
  Check,
  Cpu,
  FileText,
  MessageSquare,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Paperclip,
  Plus,
  Search,
  Settings2,
  Sun,
  X,
  Copy,
  Square,
  Trash2,
  Play,
  Globe,
  Puzzle,
  Smile,
  FolderOpen,
  Languages,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { newSession, readState, storedState, STORAGE_KEY } from "./state";
import type { Note, Page, SessionConfig, State } from "./state";
import { locale, t, tr, language, setLanguage } from "./i18n";

const navigation: { id: Page; label: string; icon: LucideIcon }[] = [
  { id: "chat", label: t("Hội thoại"), icon: MessageSquare },
  { id: "memory", label: t("Bộ nhớ"), icon: BookOpen },
  { id: "cookbook", label: "Cookbook", icon: Cpu },
  { id: "characters", label: t("Nhân vật"), icon: Smile },
  { id: "plugins", label: t("Plugin"), icon: Puzzle },
];
type ToolPage = Exclude<Page, "chat">;
type ComposerDraft = { text: string; attachment: Attachment | null; images: ImageDraft[] };
type CloudReview = { session: string; model: string; effort: string; raw: string; text: string; approvalId: string; masked: Record<string, number> };
/** Ollama cloud models run off this machine; the native side masks what they receive. */
const ollamaCloud = (model: string) => /[-:]cloud$/i.test(model.trim());
const MarkdownReply = lazy(() => import("./MarkdownReply"));
const chatGptPrefix = "chatgpt:";
const reloadKey = "lim-language-reload";
/** Unsent drafts and the ChatGPT model survive the reload that changes the language. */
function keptForReload(): { drafts?: Record<string, ComposerDraft>; cloudModel?: string } {
  try { return JSON.parse(sessionStorage.getItem(reloadKey) ?? "{}"); } catch { return {}; }
}
/** An unnamed chat is stored with a Vietnamese title, shared with the CLI. */
const chatTitle = (title: string) => title === "Phiên mới" ? t("Phiên mới") : title;
const effortLabel: Record<string, string> = {
  none: "None", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max",
};
const emptyComposer: ComposerDraft = { text: "", attachment: null, images: [] };
const inferencePanelPreference = "lim-inference-open-v2";
const toolTitles: Record<ToolPage, string> = { cookbook: "Cookbook", memory: t("Bộ nhớ"), characters: t("Nhân vật"), plugins: t("Plugin"), settings: t("Cài đặt") };
const formatDate = (value: string) =>
  !Number.isFinite(new Date(value).getTime()) ? t("Ngày không hợp lệ") : new Intl.DateTimeFormat(locale, {
    day: "2-digit",
    month: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    timeZone: "Asia/Bangkok",
  }).format(new Date(value));

// Tách <think>...</think> mà một số model nhúng trong content thành reasoning riêng.
function splitThink(text: string): { thinking: string; answer: string } {
  const match = text.match(/<think>([\s\S]*?)<\/think>/i);
  if (!match) return { thinking: "", answer: text };
  return {
    thinking: match[1].trim(),
    answer: (text.slice(0, match.index) + text.slice((match.index ?? 0) + match[0].length)).trim(),
  };
}
// Live per-phase token estimate while a run streams (Ollama sends ~1 token per chunk).
function liveUsage(meta: { startedAt: number; chars: number; usage?: RunUsage; compacting?: boolean }): string {
  if (meta.compacting) return t("Đang thu gọn hội thoại cũ…");
  const u = meta.usage;
  const seconds = (Date.now() - meta.startedAt) / 1000;
  const parts: string[] = [];
  if (u) parts.push(t("~{0}/{1} token", (u.thinkingTokens + u.answerTokens).toLocaleString(locale), u.budget.toLocaleString(locale)));
  const total = u ? u.thinkingTokens + u.answerTokens : meta.chars / 4;
  if (seconds > 0.5 && total > 0) parts.push(t("{0} token/s", (total / seconds).toFixed(1)));
  const phase = u && u.answerTokens > 0 ? t("đang trả lời") : u && u.thinkingTokens > 0 ? t("đang suy nghĩ") : t("đang chạy");
  return parts.length ? `${parts.join(" · ")} · ${phase}…` : t("Đang chạy…");
}
// One output limit: show Ollama's real total against it; the thinking/answer split is an estimate.
// Splits Ollama's real output total: the answer part is the streamed answer estimate, the rest
// is reasoning (Vietnamese text streams fewer chunks than tokens, so the split stays consistent).
function outputSplit(m: import("./state").ChatMetrics) {
  if (m.outputTokens == null || !m.thinkingTokens) return null;
  const answer = Math.min(m.outputTokens, m.answerTokens ?? 0);
  return { thinking: m.outputTokens - answer, answer };
}
function formatMetrics(m: import("./state").ChatMetrics | undefined, limit: number): string {
  if (!m) return "";
  const parts: string[] = [];
  const vi = (value: number) => value.toLocaleString(locale);
  // The limit is cumulative: each "Tiếp tục" adds one run's limit to the answer.
  const granted = m.outputLimit ?? limit;
  const split = outputSplit(m);
  if (m.outputTokens != null) parts.push(`${t("Output {0}/{1} token", vi(m.outputTokens), vi(granted))}${split ? t(" (suy nghĩ ~{0} · trả lời ~{1})", vi(split.thinking), vi(split.answer)) : ""}`);
  if (m.tokensPerSecond != null && Number.isFinite(m.tokensPerSecond))
    parts.push(t("{0} token/s", m.tokensPerSecond.toFixed(1)));
  const ms = m.totalDurationMs ?? m.evalDurationMs;
  if (ms != null) parts.push(ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`);
  return parts.join(" · ");
}
function metricsDetail(m: import("./state").ChatMetrics | undefined, limit: number): string {
  if (!m || m.outputTokens == null) return "";
  const vi = (value: number) => value.toLocaleString(locale);
  const split = outputSplit(m);
  const lines = [t("Output: {0} token Lim đã sinh ra ở lượt này (Ollama đếm), trên giới hạn {1}.", vi(m.outputTokens), vi(m.outputLimit ?? limit))];
  if (split) lines.push(t("Gồm suy nghĩ ~{0} và trả lời ~{1} token (chia theo ước tính khi stream).", vi(split.thinking), vi(split.answer)), t("Lượt sau Lim chỉ nhớ phần trả lời; phần suy nghĩ không được gửi lại nên không chiếm bộ nhớ hội thoại."));
  if (m.promptTokens != null) lines.push(t("Đầu vào lượt này: {0} token (system prompt, tóm tắt, hội thoại, câu hỏi).", vi(m.promptTokens)));
  return lines.join("\n");
}

export default function App() {
  const [pluginCount, setPluginCount] = useState(0);
  // Plugin panels (PluginPanels.tsx): reloaded whenever the Plugin window reads the plugin list.
  const [panels, setPanels] = useState<PanelInfo[]>([]);
  const [panelModes, setPanelModes] = useState<Record<string, WindowMode>>({});
  const [panelRevision, setPanelRevision] = useState(0);
  const onPluginCount = useCallback((count: number) => { setPluginCount(count); setPanelRevision((r) => r + 1); }, []);
  const openPanel = useCallback((id: string) => setPanelModes((current) => ({ ...current, [id]: "open" })), []);
  // Characters (Characters.tsx): the cards, and the card open in their window.
  const [characters, setCharacters] = useState<CharacterState>({ active: null, characters: [] });
  const [openCharacter, setOpenCharacter] = useState<string | null>(null);
  const [drawing, setDrawing] = useState({ round: 0, error: "" });
  const character = characters.characters.find((item) => item.id === characters.active);
  const characterPlays = useHasClips(character?.id);
  const activeCharacter = useRef<string | null>(null);
  activeCharacter.current = characters.active;
  const onCharacterOpen = useCallback((id: string | null) => { setOpenCharacter(id); setDrawing((current) => ({ round: current.round + 1, error: "" })); }, []);
  // The mode select: the app's agents, those of enabled plugins and those of the project folder (listed again when they change).
  const [agents, setAgents] = useState<AgentOption[]>(builtinAgents);
  const [loaded] = useState(() => {
    const loaded = readState();
    try { if (!localStorage.getItem("lim-minimal-style-v1")) loaded.state.preferences.theme = "light"; } catch { /* Keep app usable without browser storage. */ }
    return loaded;
  });
  const [state, setState] = useState<State>(loaded.state);
  const [page, setFocusedPage] = useState<Page>("chat");
  const [detached, setDetached] = useState<Partial<Record<ToolPage, boolean>>>({});
  const [windows, setWindows] = useState<Record<ToolPage, WindowMode>>({ cookbook: "closed", memory: "closed", characters: "closed", plugins: "closed", settings: "closed" });
  const [windowOrder, setWindowOrder] = useState<ToolPage[]>(["memory", "characters", "plugins", "settings", "cookbook"]);
  const [cookbookTab, setCookbookTab] = useState<CookbookTab>("download");
  const airllm = useAirllm(windows.settings === "open" || (windows.cookbook === "open" && cookbookTab === "airllm"));
  const [collapsed, setCollapsed] = useState(false);
  const [drafts, setDrafts] = useState<Record<string, ComposerDraft>>(() => keptForReload().drafts ?? {});
  useEffect(() => { try { sessionStorage.removeItem(reloadKey); } catch { /* nothing kept */ } }, []);
  const [notice, setNotice] = useState("");
  const [storageError, setStorageError] = useState(loaded.error);
  const [query, setQuery] = useState("");
  const [editor, setEditor] = useState<Note | null>(null);
  const [noteTitle, setNoteTitle] = useState("");
  const [noteContent, setNoteContent] = useState("");
  const [ready, setReady] = useState(!native);
  const [models, setModels] = useState<string[]>([]);
  const [runningModels, setRunningModels] = useState<string[]>([]);
  const [cloudModels, setCloudModels] = useState<ChatGptModel[]>([]);
  const [cloudModelError, setCloudModelError] = useState("");
  const [providerModels, setProviderModels] = useState<ProviderModel[]>([]);
  const [providerModelError, setProviderModelError] = useState("");
  const [cloudModel, setCloudModel] = useState(() => keptForReload().cloudModel ?? "");
  const [effortByModel, setEffortByModel] = useState<Record<string, string>>({});
  const [cloudReview, setCloudReview] = useState<CloudReview | null>(null);
  const [imageReading, setImageReading] = useState<ImageReading | null>(null);
  const [readingImages, setReadingImages] = useState<object | null>(null);
  const [reviewingCloud, setReviewingCloud] = useState(false);
  const cloudRefresh = useRef(0);
  const modelPicker = useRef<HTMLSelectElement>(null);
  const [ollamaAvailable, setOllamaAvailable] = useState<boolean | null>(null);
  const [modelError, setModelError] = useState("");
  const [runtimeError, setRuntimeError] = useState("");
  const [running, setRunning] = useState<Record<string, string>>({});
  const [pendingDelete, setPendingDelete] = useState("");
  const [streamMeta, setStreamMeta] = useState<Record<string, { startedAt: number; chars: number; usage?: RunUsage; compacting?: boolean }>>({});
  const runLock = useRef(new Set<string>());
  const sessionIds = useRef<string[]>([]);
  sessionIds.current = state.sessions.map((s) => s.id);
  const sessionChange = useRef(false);
  const attachmentRequest = useRef(0);
  const [vaultPath, setVaultPath] = useState("");
  // Which memory store is in use (Obsidian vault or the app database), see MemoryStoreSettings.
  const [memoryStore, setMemoryStore] = useState<MemoryStoreStatus | null>(null);
  const refreshMemoryStore = () => { if (native) core.memoryStoreStatus().then(setMemoryStore).catch(() => undefined); };
  const storeKind: MemoryStoreKind = memoryStore?.active ?? (vaultPath ? "obsidian" : "none");
  const [vaultDraft, setVaultDraft] = useState("");
  const [memoryQuery, setMemoryQuery] = useState("");
  const [memoryHits, setMemoryHits] = useState<VaultHit[]>([]);
  const [memoryStatus, setMemoryStatus] = useState("");
  const [memoryBusy, setMemoryBusy] = useState(false);
  const [contextSize, setContextSize] = useState(() => {
    if (native) return 4096;
    try { const size = JSON.parse(localStorage.getItem("lim-inference-preview") || "{}").contextSize; return CONTEXT_SIZES.includes(size) ? size : 4096; } catch { return 4096; }
  });
  const [inferenceOpen, setInferenceOpen] = useState(() => { try { return localStorage.getItem(inferencePanelPreference) === "true"; } catch { return false; } });
  const [browserOpen, setBrowserOpen] = useState(() => { try { return localStorage.getItem("lim-browser-open") === "true"; } catch { return false; } });
  useEffect(() => { try { localStorage.setItem("lim-browser-open", String(browserOpen)); } catch { /* preference only */ } }, [browserOpen]);
  // Chat, browser and run settings don't all fit on a narrow window: show one side panel.
  const narrow = () => window.innerWidth < 1500;
  function showBrowser() { if (narrow()) setInferenceOpen(false); setBrowserOpen(true); }
  useEffect(() => { if (browserOpen && narrow()) setInferenceOpen(false); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const [inferenceDirty, setInferenceDirty] = useState(false);
  const [inferenceSettings, setInferenceSettings] = useState<InferenceSettings>(() => {
    if (native) return defaultInference;
    try { const { contextSize: _context, ...saved } = JSON.parse(localStorage.getItem("lim-inference-preview") || "{}"); return { ...defaultInference, ...saved, webSearch: saved.webSearch ?? (saved.agentMode === true) }; }
    catch { return defaultInference; }
  });
  const searchDialog = useRef<HTMLDialogElement>(null);
  const noteDialog = useRef<HTMLDialogElement>(null);
  const composer = useRef<HTMLTextAreaElement>(null);
  const sharedPage = useSharedPage();
  const messageEnd = useRef<HTMLDivElement>(null);
  const session = state.sessions.find((s) => s.id === state.active)!;
  const { text: draft, attachment, images = [] } = drafts[session.id] ?? emptyComposer;
  function switchLanguage() {
    try { sessionStorage.setItem(reloadKey, JSON.stringify({ drafts, cloudModel })); }
    catch { setNotice(t("Ảnh đang soạn quá lớn để giữ khi đổi ngôn ngữ. Gửi hoặc gỡ ảnh trước.")); return; }
    setLanguage(language === "vi" ? "en" : "vi");
  }
  function updateDraft(id: string, changes: Partial<ComposerDraft>) {
    setDrafts((current) => ({ ...current, [id]: { ...(current[id] ?? emptyComposer), ...changes } }));
  }
  function clearDraft(id: string) {
    setDrafts((current) => {
      const next = { ...current };
      delete next[id];
      return next;
    });
  }
  // Run settings of the open session; everything in the panel follows the selected session.
  // Merged over full values so configs saved by older versions (only some fields) stay complete.
  // Configs from the build with separate thinking/answer limits fold thinkPredict into numPredict
  // (as the backend does) and drop it, so it is never sent back and counted twice.
  const { thinkPredict: legacyThink = 0, ...savedConfig } = (session.config ?? {}) as Partial<SessionConfig> & { thinkPredict?: number };
  const effective: SessionConfig = { ...inferenceSettings, contextSize, ...savedConfig,
    webSearch: savedConfig.webSearch ?? savedConfig.agentMode ?? inferenceSettings.webSearch };
  if (legacyThink > 0) effective.numPredict = Math.min(8192, effective.numPredict + legacyThink);
  // Code rounds may use all the context left, and keep at least half the window for it (agents.rs fit).
  const codeTurns = effective.codeMode && !cloudModel;
  // The agent of this session: the one picked, else what the switches choose (sessions saved before agent packs).
  const [projectChanges, setProjectChanges] = useState(0);
  const onProjectChange = useCallback(() => setProjectChanges((n) => n + 1), []);
  useEffect(() => {
    if (!native || !ready) return;
    let live = true;
    core.agents(effective.agentWorkspace).then((list) => { if (live) setAgents(list); }).catch(() => { if (live) setAgents(builtinAgents); });
    return () => { live = false; };
  }, [ready, pluginCount, effective.agentWorkspace, projectChanges]);
  const pickedAgent = effective.agent && agents.some((agent) => agent.id === effective.agent)
    ? effective.agent : effective.codeMode ? "code" : effective.agentMode ? "agent" : "chat";
  const outputReserve = codeTurns ? Math.max(effective.numPredict, Math.floor(effective.contextSize / 2)) : effective.numPredict;
  const effectiveKey = JSON.stringify(effective);
  // The runtime knows the tool instructions Agent/Code add; until it answers, estimate without them.
  const [rulesChanges, setRulesChanges] = useState(0);
  const [nativeLimit, setNativeLimit] = useState<{ key: string; bytes: number; room: number } | null>(null);
  const messageLimit = nativeLimit?.key === effectiveKey
    ? nativeLimit.bytes
    : maxMessageBytes(effective.contextSize, outputReserve, effective.systemPrompt);
  const activeCloudModel = cloudModels.find(({ slug }) => slug === cloudModel);
  const effortOptions = activeCloudModel?.reasoning_efforts ?? [];
  const savedEffort = effortByModel[cloudModel];
  const cloudEffort = effortOptions.includes(savedEffort) ? savedEffort : "";
  const selectedModel = cloudModel ? chatGptPrefix + cloudModel : state.preferences.model;
  const activeProviderModel = providerModels.find(({ id }) => id === state.preferences.model);
  const modelLabel = cloudModel ? activeCloudModel?.display_name ?? cloudModel : activeProviderModel ? `${activeProviderModel.name} · ${providerName(activeProviderModel.provider)}` : state.preferences.model;
  const payload = messageText(draft, cloudModel ? null : attachment);
  const review = cloudReview?.session === session.id && cloudReview.model === cloudModel
    && cloudReview.effort === cloudEffort && cloudReview.raw === payload && !attachment ? cloudReview : null;
  // An online model (Ollama cloud or a provider) gets text read on this machine instead of images.
  const imagesAsText = !cloudModel && images.length > 0 && (activeProviderModel ? leavesMachine(activeProviderModel) : ollamaCloud(selectedModel));
  const imageReview = imagesAsText && imageReading?.session === session.id && imageReading.model === selectedModel
    && imageReading.images === images && imageReading.question === (payload || t("Mô tả ảnh này.")) ? imageReading : null;
  const payloadBytes = utf8Bytes(payload);
  const messageLimitLabel = messageLimit.toLocaleString(locale);
  const payloadTooLarge = payloadBytes > (cloudModel ? 8000 : messageLimit);
  // Context left for a message with images (runtime message_room); estimated until the runtime answers.
  const roomTokens = nativeLimit?.key === effectiveKey ? nativeLimit.room : Math.floor(messageLimit / 3) + 16;
  const imagesTooLarge = !cloudModel && !imagesAsText && !imagesFit(estimateTokens(payload || t("Mô tả ảnh này.")), images.length, roomTokens);
  // Keyed by value so a refreshed snapshot with identical settings does not reset the panel draft.
  const panelSettings = useMemo<InferenceSettings>(() => { const { contextSize: _context, ...settings } = JSON.parse(effectiveKey) as SessionConfig; return settings; }, [effectiveKey]);
  useEffect(() => {
    if (!native) return;
    let live = true;
    const { contextSize: size } = JSON.parse(effectiveKey) as SessionConfig;
    core.messageLimit(panelSettings, size).then(({ bytes, room }) => { if (live) setNativeLimit({ key: effectiveKey, bytes, room }); }).catch(() => {});
    return () => { live = false; };
  }, [effectiveKey, panelSettings, rulesChanges, projectChanges]);
  function applySessionConfig(id: string, config: SessionConfig) {
    setState((c) => ({ ...c, sessions: c.sessions.map((s) => s.id === id ? { ...s, config } : s) }));
  }
  const toolSavePending = useRef(false);
  const checkingModel = useRef(false);
  const enterWhileComposing = useRef(false);
  const [savingTools, setSavingTools] = useState(false);
  const busy = !!running[session.id];
  function focusWindow(id: ToolPage) {
    setFocusedPage(id);
    setWindowOrder((current) => current.at(-1) === id ? current : [...current.filter((item) => item !== id), id]);
  }
  function setPage(id: Page) {
    // A page fills the workspace, so another one replaces it; pages detached as windows stay.
    if (id === "chat") {
      setFocusedPage("chat");
      setWindows((current) => Object.fromEntries(Object.entries(current).map(([key, mode]) => [key, mode !== "open" ? mode : detached[key as ToolPage] ? "minimized" : "closed"])) as Record<ToolPage, WindowMode>);
      return;
    }
    setWindows((current) => ({ ...(detached[id] ? current : Object.fromEntries(Object.entries(current).map(([key, mode]) => [key, detached[key as ToolPage] ? mode : "closed"])) as Record<ToolPage, WindowMode>), [id]: "open" }));
    focusWindow(id);
  }
  function openCookbook(tab: CookbookTab) {
    setCookbookTab(tab);
    setPage("cookbook");
  }
  const needsModel = cloudModel ? !activeCloudModel : !state.preferences.model
    || (activeProviderModel ? false : ollamaAvailable !== true || ![...models, ...runningModels].includes(state.preferences.model));
  const runtimeStatus = !native ? { kind: "idle", text: t("Bản xem trước") }
    : !ready ? { kind: "idle", text: t("Đang mở dữ liệu") }
    : busy ? { kind: "busy", text: t("Đang trả lời") }
    : cloudModel ? (needsModel ? { kind: "warn", text: t("Chưa kết nối ChatGPT") } : { kind: "ready", text: t("Sẵn sàng · ChatGPT") })
    : activeProviderModel ? { kind: "ready", text: t("Sẵn sàng · {0}", providerName(activeProviderModel.provider)) }
    : ollamaAvailable === null ? { kind: "idle", text: t("Đang kiểm tra Ollama") }
    : !ollamaAvailable ? { kind: "warn", text: t("Ollama chưa chạy") }
    : needsModel ? { kind: "warn", text: t("Chưa có model") }
    : { kind: "ready", text: ollamaCloud(selectedModel) ? t("Sẵn sàng · Ollama cloud") : t("Sẵn sàng · Ollama") };
  // Only what matters before sending: unsaved settings, and whether the message leaves this machine.
  const composerNote = cloudModel ? t("Gói ChatGPT · chỉ gửi tin đã duyệt")
    : inferenceDirty ? t("Chưa áp dụng tham số · gửi dùng cấu hình đã lưu")
    : needsModel ? ""
    : (activeProviderModel ? leavesMachine(activeProviderModel) : ollamaCloud(selectedModel)) ? t("Model online · che dữ liệu nhạy cảm trước khi gửi")
    : t("Model chạy trên máy này");
  function setupChat() {
    if (cloudModel && !activeCloudModel) openCookbook("subscriptions");
    else modelPicker.current?.focus();
  }
  function windowProps(id: ToolPage) {
    return { id, title: toolTitles[id], mode: windows[id], zIndex: 100 + windowOrder.indexOf(id),
      docked: !detached[id],
      onDock: (dock: boolean) => {
        setDetached((current) => ({ ...current, [id]: !dock }));
        // Docking puts away the page that filled the workspace until now.
        if (dock) setWindows((current) => Object.fromEntries(Object.entries(current).map(([key, mode]) => [key, key === id || detached[key as ToolPage] ? mode : "closed"])) as Record<ToolPage, WindowMode>);
      },
      onFocus: () => focusWindow(id),
      onClose: () => { setWindows((current) => ({ ...current, [id]: "closed" })); setFocusedPage("chat"); },
      onMinimize: () => { setWindows((current) => ({ ...current, [id]: "minimized" })); setFocusedPage("chat"); },
    };
  }

  useEffect(() => {
    if (!native || !ready) return;
    let alive = true;
    invoke<PanelInfo[]>("plugin_panels").then((list) => {
      if (!alive) return;
      setPanels(list);
      setCueWords(list.flatMap((panel) => panel.cues));
      setCodeViewers(list, openPanel);
      // A panel whose plugin was turned off or removed closes.
      setPanelModes((current) => Object.fromEntries(Object.entries(current).filter(([id]) => list.some((panel) => panel.id === id))));
    }).catch(() => undefined);
    return () => { alive = false; };
  }, [ready, panelRevision]);

  useEffect(() => {
    if (!native || !ready) return;
    loadCharacters().then(setCharacters).catch(() => undefined);
  }, [ready]);

  useEffect(() => {
    if (!native) return;
    let alive = true;
    async function loadCore() {
      try {
        let snapshot = await core.snapshot();
        if (!snapshot.sessions.length) {
          await core.importSessions(loaded.state.sessions);
          snapshot = await core.snapshot();
        }
        if (!snapshot.sessions.length) snapshot.sessions = [await core.createSession()];
        if (!alive) return;
        setState((c) => ({ ...c, sessions: snapshot.sessions,
          active: snapshot.sessions.some((s) => s.id === c.active) ? c.active : snapshot.sessions[0].id,
          preferences: { ...c.preferences, provider: "ollama", model: snapshot.model },
        }));
        setVaultPath(snapshot.vaultPath);
        setVaultDraft(snapshot.vaultPath);
        setContextSize(snapshot.contextSize);
        setInferenceSettings(snapshot.inferenceSettings);
        setReady(true);
        void refreshModels();
        core.memoryStoreStatus().then((status) => { if (alive) setMemoryStore(status); }).catch(() => undefined);
        void refreshCloudModels();
      } catch (error) { if (alive) setRuntimeError(tr(String(error))); }
    }
    void loadCore();
    return () => { alive = false; };
  }, [loaded]);

  // The CLI keeps its chats in the same database: show what it wrote while the app is open.
  useEffect(() => {
    if (!native || !ready) return;
    let checking = false;
    const refresh = async () => {
      if (checking || document.hidden) return;
      checking = true;
      const before = new Set(sessionIds.current);
      try {
        const snapshot = await core.changedSnapshot();
        // Sessions answering here keep the streamed copy; ones created or deleted meanwhile stay so.
        if (snapshot) setState((c) => {
          const fresh = new Set(snapshot.sessions.map((s) => s.id));
          const now = new Set(c.sessions.map((s) => s.id));
          return { ...c, sessions: [
            ...c.sessions.filter((s) => !fresh.has(s.id)),
            ...snapshot.sessions.filter((s) => now.has(s.id) || !before.has(s.id)).map((s) => runLock.current.has(s.id) ? c.sessions.find((o) => o.id === s.id) ?? s : s),
          ] };
        });
      } catch { /* The next check tries again. */ } finally { checking = false; }
    };
    const timer = window.setInterval(() => void refresh(), 3000);
    const onFocus = () => void refresh();
    window.addEventListener("focus", onFocus);
    return () => { window.clearInterval(timer); window.removeEventListener("focus", onFocus); };
  }, [ready]);

  async function refreshModels() {
    setModelError("");
    try {
      const [names, loaded] = await Promise.all([core.models(), core.runningModels().catch(() => [])]);
      setModels(names);
      setRunningModels(loaded);
      setOllamaAvailable(true);
      if (!names.length) setModelError(t("Ollama chưa có model. Mở Cookbook để tải model."));
      return names;
    } catch (error) {
      setOllamaAvailable(false);
      setModels([]);
      setRunningModels([]);
      setModelError(tr(String(error)));
      return null;
    }
  }
  async function refreshCloudModels() {
    const request = ++cloudRefresh.current;
    core.providerModels().then(({ models, errors }) => {
      if (request !== cloudRefresh.current) return;
      setProviderModels(models);
      setProviderModelError(errors.map((error) => tr(error)).join(" · "));
    }).catch((error: unknown) => { if (request === cloudRefresh.current) setProviderModelError(tr(String(error))); });
    try {
      const available = await core.chatGptModels();
      if (request === cloudRefresh.current) {
        setCloudModels(available);
        setCloudModelError("");
      }
    } catch (error) {
      if (request === cloudRefresh.current) setCloudModelError(tr(String(error)));
    }
  }
  async function chooseModel(model: string) {
    try {
      await core.setModel(model);
      setCloudModel("");
      setCloudReview(null);
      setState((c) => ({ ...c, preferences: { ...c.preferences, provider: "ollama", model } }));
      if (model) { setPage("chat"); composer.current?.focus(); }
    } catch (error) { setRuntimeError(tr(String(error))); }
  }
  // Context picked in Cookbook/Settings applies to the open session only.
  async function chooseContext(size: number) {
    const config = { ...effective, contextSize: size };
    try {
      if (native) await core.setSessionConfig(session.id, config);
      applySessionConfig(session.id, config);
    } catch (error) { setRuntimeError(tr(String(error))); }
  }
  const [modelMax, setModelMax] = useState<number | null>(null);
  useEffect(() => {
    const model = state.preferences.model;
    if (!native || !model) { setModelMax(null); return; }
    let live = true;
    core.modelContext(model).then((limit) => { if (live) setModelMax(limit); }).catch(() => { if (live) setModelMax(null); });
    return () => { live = false; };
  }, [state.preferences.model]);
  useEffect(() => { try { localStorage.setItem(inferencePanelPreference, String(inferenceOpen)); } catch { /* UI remains usable without persistence. */ } }, [inferenceOpen]);
  // Every parameter in the panel is saved on the open session only; other sessions keep theirs.
  async function saveInference(settings: InferenceSettings, size: number) {
    const config = { ...settings, contextSize: size };
    if (native) await core.setSessionConfig(session.id, config);
    applySessionConfig(session.id, config);
  }
  async function connectVault(path: string) {
    setMemoryBusy(true);
    try {
      const canonical = await core.setVault(path);
      setVaultPath(canonical); setVaultDraft(canonical); setMemoryHits([]);
      setMemoryStatus(canonical ? t("Đã kết nối vault. Ghi chú liên quan sẽ được tìm khi gửi tin nhắn.") : t("Đã ngắt vault."));
      refreshMemoryStore();
    } catch (error) { setMemoryStatus(tr(String(error))); }
    finally { setMemoryBusy(false); }
  }
  async function initializeVault() {
    if (memoryBusy || !native || !ready) return;
    setMemoryBusy(true);
    try {
      const path = await core.initializeMemoryVault();
      setVaultPath(path); setVaultDraft(path); setMemoryHits([]);
      setMemoryStatus(t("Đã khởi tạo và bật bộ nhớ: {0}", path));
      refreshMemoryStore();
      setNotice(t("Đã khởi tạo vault và bật tự ghi nhớ."));
      try { const message = await core.openMemoryObsidian(); setMemoryStatus(message); setNotice(message); }
      catch (error) { const message = t("Vault đã sẵn sàng. {0}", tr(String(error))); setMemoryStatus(message); setNotice(message); }
    } catch (error) { setMemoryStatus(tr(String(error))); setNotice(tr(String(error))); }
    finally { setMemoryBusy(false); }
  }
  async function openObsidian() {
    setMemoryBusy(true);
    try {
      const message = await core.openMemoryObsidian();
      setMemoryStatus(message); setNotice(message);
    } catch (error) { setMemoryStatus(tr(String(error))); }
    finally { setMemoryBusy(false); }
  }
  async function searchVault() {
    if (!memoryQuery.trim()) return;
    setMemoryBusy(true);
    try {
      const result = await core.searchMemory(memoryQuery);
      setMemoryHits(result.hits);
      setMemoryStatus(t("{0} kết quả · {1} tệp đã đọc{2}", result.hits.length, result.scannedFiles, result.truncated ? t(" · đã đạt giới hạn tìm kiếm") : ""));
    } catch (error) { setMemoryStatus(tr(String(error))); }
    finally { setMemoryBusy(false); }
  }

  useEffect(() => {
    document.documentElement.dataset.theme = state.preferences.theme;
    // Until the app's own store answered, this may be the only copy of chats from an old version.
    if (loaded.error || !ready) return;
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(storedState(state, native)));
      localStorage.setItem("lim-minimal-style-v1", "1");
      setStorageError("");
    } catch {
      setStorageError(
        t("Không lưu được dữ liệu cục bộ. Hãy giải phóng dung lượng hoặc cho phép lưu trữ; giữ cửa sổ mở để tránh mất thay đổi."),
      );
    }
  }, [state, loaded.error, ready]);
  useEffect(() => {
    messageEnd.current?.scrollIntoView({ behavior: "instant", block: "end" });
  }, [session.id, session.messages, page]);
  useEffect(() => {
    if (page === "chat") composer.current?.focus({ preventScroll: true });
  }, [page, session.id]);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(""), 4000);
    return () => clearTimeout(timer);
  }, [notice]);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (
        !(event.ctrlKey || event.metaKey) ||
        !["k", "n"].includes(event.key.toLowerCase())
      )
        return;
      event.preventDefault();
      if (noteDialog.current?.open || searchDialog.current?.open) return;
      if (event.key.toLowerCase() === "k") openSearch();
      else createSession();
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [ready]);
  function openSearch() {
    searchDialog.current?.showModal();
    searchDialog.current
      ?.querySelector<HTMLInputElement>("#search-input")
      ?.focus();
  }
  async function createSession() {
    if (!ready || sessionChange.current) return;
    sessionChange.current = true;
    let next;
    try { next = native ? await core.createSession() : { ...newSession(), config: { ...defaultInference, contextSize: 4096 } }; }
    catch (error) { setRuntimeError(tr(String(error))); return; }
    finally { sessionChange.current = false; }
    setState((c) => ({
      ...c,
      active: next.id,
      sessions: [next, ...c.sessions],
    }));
    setPage("chat");
    composer.current?.focus();
  }
  // Two-step delete: the first click arms the button, the second removes the session.
  async function deleteSession(id: string) {
    if (!ready || sessionChange.current) return;
    if (running[id]) { setRuntimeError(t("Phiên đang chạy; dừng trả lời trước khi xoá.")); return; }
    if (pendingDelete !== id) { setPendingDelete(id); return; }
    setPendingDelete("");
    sessionChange.current = true;
    let replacement;
    try { replacement = native ? await core.deleteSession(id) : state.sessions.length === 1 ? newSession() : null; }
    catch (error) { setRuntimeError(tr(String(error))); return; }
    finally { sessionChange.current = false; }
    setState((c) => {
      const rest = c.sessions.filter((s) => s.id !== id);
      const sessions = replacement ? [replacement, ...rest] : rest;
      if (!sessions.length) return c;
      return { ...c, sessions, active: c.active === id ? sessions[0].id : c.active };
    });
    attachmentRequest.current++;
    clearDraft(id);
  }
  function openSession(id: string) {
    setState((c) => ({ ...c, active: id }));
    setPage("chat");
  }
  /** Send with an unusable model: check again (Ollama may have started since), then send or say why not. */
  async function explainModel() {
    const model = state.preferences.model;
    if (cloudModel || !model) {
      setRuntimeError(cloudModel ? t("Chưa gửi được: cần kết nối lại gói ChatGPT.") : t("Chưa gửi được: hãy chọn model trước."));
      setupChat();
      return;
    }
    if (checkingModel.current) return;
    checkingModel.current = true;
    setRuntimeError("");
    try {
      const names = await refreshModels();
      let usable = !!names?.includes(model);
      if (!usable) {
        const providers = await core.providerModels().then((result) => result.models).catch(() => []);
        if (providers.length) setProviderModels(providers);
        usable = providers.some(({ id }) => id === model);
      }
      // Submit after the new model list is on screen, with whatever the box holds by then.
      if (usable) { setTimeout(() => composer.current?.form?.requestSubmit()); return; }
      setRuntimeError(names
        ? t("Chưa gửi được: không tìm thấy model {0}. Hãy chọn model khác.", model)
        : t("Chưa gửi được: Ollama chưa chạy. Mở Ollama rồi nhấn Enter lại, hoặc chọn model khác."));
      if (names) modelPicker.current?.focus();
    } finally { checkingModel.current = false; }
  }
  async function readImages(question: string) {
    const mine = {};
    setRuntimeError("");
    setReadingImages(mine);
    try {
      const { text, model: reader } = await core.readImages(images.map((image) => image.url));
      // Shown only while the same message for the same model is still in the box (imageReview).
      setImageReading({ session: session.id, model: selectedModel, images, question, text, reader });
    } catch (error) { setRuntimeError(tr(String(error))); }
    finally { setReadingImages((current) => current === mine ? null : current); }
  }
  async function send(approved?: CloudReview, withImages?: string) {
    // A message with only images still needs words for the model; say what is asked.
    const question = payload || (images.length ? t("Mô tả ảnh này.") : "");
    const text = withImages ?? question;
    if (!text || !ready || runLock.current.has(session.id)) return;
    if (!native) { setRuntimeError(t("Mở ứng dụng desktop bằng npm run tauri dev để dùng Ollama và vault.")); return; }
    if (needsModel) { void explainModel(); return; }
    if (payloadTooLarge) return;
    if (imagesAsText && withImages === undefined) {
      if (!readingImages && !imageReview) await readImages(question);
      return;
    }
    if (imagesTooLarge) { setRuntimeError(t("Tin nhắn kèm {0} ảnh không vừa context {1} token. Tăng context trong Cài đặt (nên từ 8K) hoặc bớt ảnh.", images.length, effective.contextSize.toLocaleString(locale))); return; }
    if (cloudModel) {
      if (attachment) { setRuntimeError(t("Gỡ tệp đính kèm trước khi gửi tới ChatGPT.")); return; }
      if (images.length) { setRuntimeError(t("ChatGPT chưa nhận ảnh trong Lim. Gỡ ảnh, hoặc chọn một model Ollama đọc được ảnh.")); return; }
      if (!approved) {
        if (reviewingCloud) return;
        setRuntimeError("");
        setReviewingCloud(true);
        try {
          const filtered = await core.chatGptPreview(session.id, selectedModel, text, cloudEffort || undefined);
          setCloudReview({ session: session.id, model: cloudModel, effort: cloudEffort, raw: text, ...filtered });
        } catch (error) { setRuntimeError(tr(String(error))); }
        finally { setReviewingCloud(false); }
        return;
      }
      if (approved !== review) return;
    }
    setCloudReview(null);
    setImageReading(null);
    const sessionId = session.id;
    const userId = crypto.randomUUID();
    const assistantId = crypto.randomUUID();
    runLock.current.add(sessionId);
    setRunning((c) => ({ ...c, [sessionId]: "starting" }));
    setRuntimeError("");
    setState((c) => ({
      ...c,
      sessions: c.sessions.map((s) =>
        s.id === sessionId
          ? {
              ...s,
              title: s.messages.length
                ? s.title
                : (draft.trim() || attachment?.name || t("Hội thoại")).slice(
                    0,
                    48,
                  ),
              messages: [
                ...s.messages,
                { id: userId, role: "user", text, source: "user", ...(images.length ? { images: images.length, imageUrls: images.map((image) => image.url) } : {}) },
                {
                  id: assistantId,
                  role: "assistant",
                  text: "",
                  source: "model",
                  model: selectedModel,
                  status: "running",
                },
              ],
            }
          : s,
      ),
    }));
    const cloud = approved ? { cloudApprovalId: approved.approvalId, reasoningEffort: approved.effort || undefined } : undefined;
    const imageUrls = images.map((image) => image.url);
    await streamRun(sessionId, assistantId, userId, (receive) => core.start(sessionId, text, selectedModel, receive, cloud, imageUrls.length ? imageUrls : undefined));
  }
  // Shared by send and continue: applies run events to the session's messages and
  // reloads the authoritative transcript when the run ends.
  async function streamRun(sessionId: string, assistantId: string, userId: string | null, start: (receive: (event: RunEvent) => void) => Promise<string>) {
    let sequence = -1;
    let ended = false;
    let currentAssistantId: string = assistantId;
    // The answer as it streams, for plugin panels (cues, speaking).
    let liveText = "";
    const finish = () => {
      ended = true;
      runLock.current.delete(sessionId);
      setRunning((c) => { const next = { ...c }; delete next[sessionId]; return next; });
      setStreamMeta((c) => { const next = { ...c }; delete next[sessionId]; return next; });
    };
    try {
      await start((event) => {
        if (ended || event.sessionId !== sessionId || event.sequence <= sequence) return;
        sequence = event.sequence;
        if (event.type === "started" && userId) clearDraft(sessionId);
        if (event.type === "started") {
          turnStarted(sessionId, event.runId);
          if (activeCharacter.current && !effective.codeMode) recordRun(event.runId, activeCharacter.current);
        }
        if (event.type === "text_delta" || event.type === "text_reset") {
          const previous = liveText;
          liveText = event.type === "text_delta" ? liveText + (event.delta ?? "") : event.text ?? "";
          turnText(sessionId, event.runId, liveText, previous);
        }
        if (["completed", "truncated", "cancelled", "failed"].includes(event.type)) turnEnded(sessionId, event.runId);
        if (event.type === "started") setStreamMeta((c) => ({ ...c, [sessionId]: { startedAt: Date.now(), chars: 0 } }));
        if (event.type === "usage" && event.usage) { const usage = event.usage; setStreamMeta((c) => ({ ...c, [sessionId]: { startedAt: c[sessionId]?.startedAt ?? Date.now(), chars: c[sessionId]?.chars ?? 0, usage } })); }
        if (event.type === "text_delta") setStreamMeta((c) => ({ ...c, [sessionId]: { startedAt: c[sessionId]?.startedAt ?? Date.now(), chars: (c[sessionId]?.chars ?? 0) + (event.delta ?? "").length, usage: c[sessionId]?.usage } }));
        if (event.type === "compacting") setStreamMeta((c) => ({ ...c, [sessionId]: { startedAt: c[sessionId]?.startedAt ?? Date.now(), chars: c[sessionId]?.chars ?? 0, usage: c[sessionId]?.usage, compacting: true } }));
        if (event.type === "compacted" || event.type === "notice") setStreamMeta((c) => ({ ...c, [sessionId]: { startedAt: Date.now(), chars: 0, usage: c[sessionId]?.usage, compacting: false } }));
        if (event.type === "compacted" && event.count) setNotice(t("Đã thu gọn {0} tin cũ thành bản tóm tắt.", event.count));
        if (event.type === "notice" && event.notice) setNotice(tr(event.notice));
        if (event.type === "memory_sources" && (event.truncated || event.skippedFiles)) setMemoryStatus(t("Lượt tìm ghi chú có tệp bỏ qua hoặc đã chạm giới hạn; nguồn có thể chưa đầy đủ."));
        setRunning((c) => ({ ...c, [sessionId]: event.runId }));
        const previousId = currentAssistantId;
        if (event.message) currentAssistantId = event.message.id;
        setState((c) => ({ ...c, sessions: c.sessions.map((s) => s.id !== sessionId ? s : {
          ...s, messages: s.messages.map((m) => {
            // Keep the local copies of the images so they do not have to be fetched back.
            if (userId && m.id === userId && event.userMessage) return { ...event.userMessage, imageUrls: m.imageUrls };
            if (m.id !== previousId) return m;
            const base = { ...m, runId: event.runId, ...(event.message ?? {}) };
            if (event.type === "text_delta") base.text = m.text + (event.delta ?? "");
            if (event.type === "text_reset") base.text = event.text ?? "";
            if (event.type === "thinking_delta") base.thinking = (m.thinking ?? "") + (event.delta ?? "");
            if (event.type === "agent_step" && event.step) {
              const step = event.step;
              const steps = m.steps ?? [];
              base.steps = steps.some((s) => s.id === step.id) ? steps.map((s) => s.id === step.id ? step : s) : [...steps, step];
            }
            if (event.type === "metrics" && event.metrics) base.metrics = event.metrics;
            if (event.sources) base.sources = event.sources;
            if (["completed", "truncated", "cancelled", "failed"].includes(event.type))
              base.status = event.type as "completed" | "truncated" | "cancelled" | "failed";
            if (event.type === "failed" && event.error) base.error = event.error;
            return base;
          }),
        }) }));
        if (event.error) setRuntimeError(tr(event.error));
        if (["completed", "truncated", "cancelled", "failed"].includes(event.type)) {
          ended = true;
          setStreamMeta((c) => { const next = { ...c }; delete next[sessionId]; return next; });
          // Native transcript is authoritative, including IDs and partial/error status.
          void core.snapshot().then((snapshot) => setState((c) => ({ ...c,
            sessions: c.sessions.map((s) => s.id === sessionId ? snapshot.sessions.find((n) => n.id === sessionId) ?? s : s),
          }))).catch((error) => setRuntimeError(tr(String(error)))).finally(finish);
        }
      });
    } catch (error) {
      finish(); setRuntimeError(tr(String(error)));
      try {
        const snapshot = await core.snapshot();
        setState((c) => ({ ...c, sessions: c.sessions.map((s) => s.id === sessionId ? snapshot.sessions.find((n) => n.id === sessionId) ?? s : s) }));
      } catch (loadError) { setRuntimeError(`${tr(String(error))} · ${tr(String(loadError))}`); }
    }
  }
  async function continueAnswer(messageId: string) {
    const sessionId = session.id;
    if (!ready || !native || runLock.current.has(sessionId)) return;
    const model = session.messages.find((m) => m.id === messageId)?.model || state.preferences.model;
    if (!model) { setPage("settings"); setModelError(t("Chọn một model Ollama trước khi tiếp tục.")); return; }
    runLock.current.add(sessionId);
    setRunning((c) => ({ ...c, [sessionId]: "starting" }));
    setRuntimeError("");
    setState((c) => ({ ...c, sessions: c.sessions.map((s) => s.id !== sessionId ? s : { ...s, messages: s.messages.map((m) => m.id === messageId ? { ...m, status: "running" as const, error: undefined } : m) }) }));
    await streamRun(sessionId, messageId, null, (receive) => core.continueTurn(sessionId, messageId, model, receive));
  }
  // Manual "Thu gọn ngay": fold older turns into the session summary, then reload the transcript.
  async function compactNow() {
    const sessionId = session.id;
    try {
      const count = await core.compactSession(sessionId, state.preferences.model);
      const snapshot = await core.snapshot();
      setState((c) => ({ ...c, sessions: c.sessions.map((s) => s.id === sessionId ? snapshot.sessions.find((n) => n.id === sessionId) ?? s : s) }));
      setNotice(count ? t("Đã thu gọn {0} tin cũ thành bản tóm tắt.", count) : t("Chưa có lượt cũ nào cần thu gọn."));
    } catch (error) { setRuntimeError(tr(String(error))); }
  }
  // Agent mode is a per-session setting, saved like the other run parameters.
  async function saveTools(changes: Partial<Pick<InferenceSettings, "agentMode" | "codeMode" | "webSearch" | "agentWorkspace" | "agent">>) {
    if (toolSavePending.current) return;
    toolSavePending.current = true;
    setSavingTools(true);
    try {
      await saveInference({ ...panelSettings, ...changes }, effective.contextSize);
    } catch (error) {
      setRuntimeError(tr(String(error)));
    } finally {
      toolSavePending.current = false;
      setSavingTools(false);
    }
  }

  async function resolveApproval(approvalId: string, allow: boolean) {
    try {
      const pending = await core.resolveApproval(approvalId, allow);
      if (!pending) setNotice(t("Yêu cầu này đã hết hạn hoặc lượt chạy đã dừng."));
    } catch (error) { setRuntimeError(tr(String(error))); }
  }
  async function answerQuestion(questionId: string, answer: string | null) {
    try {
      if (!await core.answerQuestion(questionId, answer)) setNotice(t("Yêu cầu này đã hết hạn hoặc lượt chạy đã dừng."));
    } catch (error) { setRuntimeError(tr(String(error))); }
  }
  async function stop() {
    const runId = running[session.id];
    if (!runId || runId === "starting") return;
    try { await core.cancel(session.id, runId); }
    catch (error) { setRuntimeError(tr(String(error))); }
  }
  function openNote(note?: Note) {
    setEditor(note ?? null);
    setNoteTitle(note?.title ?? "");
    setNoteContent(note?.content ?? "");
    noteDialog.current?.showModal();
    noteDialog.current?.querySelector<HTMLInputElement>("#note-title")?.focus();
  }
  function saveNote() {
    if (!noteTitle.trim() || !noteContent.trim()) return;
    const note = {
      id: editor?.id ?? crypto.randomUUID(),
      title: noteTitle.trim(),
      content: noteContent.trim(),
      updated: new Date().toISOString(),
    };
    setState((c) => ({
      ...c,
      notes: editor
        ? c.notes.map((n) => (n.id === editor.id ? note : n))
        : [note, ...c.notes],
    }));
    noteDialog.current?.close();
    setNotice(t("Đã lưu ghi chú cục bộ."));
  }
  async function addImages(files: File[]) {
    if (busy || !files.length) return;
    if (cloudModel) { setNotice(t("ChatGPT chưa nhận ảnh trong Lim. Chọn một model Ollama đọc được ảnh.")); return; }
    const sessionId = session.id;
    const free = MAX_IMAGES - images.length;
    if (files.length > free) setNotice(t("Mỗi tin nhắn gửi được tối đa {0} ảnh.", MAX_IMAGES));
    const added: ImageDraft[] = [];
    for (const file of files.slice(0, Math.max(0, free))) {
      if (file.size > 30_000_000) { setNotice(t("Ảnh {0} lớn hơn 30 MB.", file.name)); continue; }
      try { added.push({ name: file.name || t("Ảnh dán"), url: await shrinkImage(file) }); }
      catch { setNotice(t("Không đọc được ảnh {0}. Chọn ảnh JPEG, PNG, WebP hoặc GIF.", file.name)); }
    }
    if (!added.length) return;
    setDrafts((current) => {
      const draft = current[sessionId] ?? emptyComposer;
      return { ...current, [sessionId]: { ...draft, images: [...(draft.images ?? []), ...added].slice(0, MAX_IMAGES) } };
    });
  }
  async function attach(file?: File) {
    if (!file || busy) return;
    const request = ++attachmentRequest.current;
    const docKind = /\.(pdf|docx)$/i.exec(file.name)?.[1].toLowerCase() as "pdf" | "docx" | undefined;
    if (!docKind && !/\.(txt|md)$/i.test(file.name)) {
      setNotice(t("Chọn tệp .txt, .md, .pdf hoặc .docx."));
      return;
    }
    if (docKind ? file.size > 20_000_000 : file.size > 8000) {
      setNotice(docKind ? t("Tệp lớn hơn 20 MB.") : t("Tệp vượt giới hạn 8.000 byte. Hãy đính kèm một đoạn ngắn hơn."));
      return;
    }
    try {
      const text = docKind
        ? await core.extractDocument(new Uint8Array(await file.arrayBuffer()), docKind)
        : await file.text();
      const next = { name: file.name, text };
      if (request !== attachmentRequest.current || runLock.current.has(session.id)) return;
      if (utf8Bytes(messageText(draft, next)) > messageLimit) {
        setNotice(docKind
          ? t("Chữ trong {0} dài {1} byte, vượt giới hạn {2} byte của một tin nhắn. Với tài liệu dài, đặt tệp vào thư mục làm việc rồi nhờ Agent hoặc Code đọc.", file.name, utf8Bytes(text).toLocaleString(locale), messageLimitLabel)
          : t("Tin nhắn, tên tệp và nội dung tệp vượt giới hạn {0} byte UTF-8 của phiên này.", messageLimitLabel));
        return;
      }
      updateDraft(session.id, { attachment: next });
    } catch (error) {
      setNotice(docKind && typeof error === "string" ? error : t("Không đọc được tệp. Hãy chọn lại."));
    }
  }
  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setNotice(t("Đã sao chép."));
    } catch {
      setNotice(
        t("Không có quyền clipboard. Bạn có thể chọn và sao chép văn bản trực tiếp."),
      );
    }
  }

  return (
    <>
      <a className="skip-link" href="#main">
        {t("Đến nội dung chính")}
      </a>
      <div className={`app-frame ${collapsed ? "sidebar-collapsed" : ""}`}>
      <TitleBar collapsed={collapsed} onToggleSidebar={() => setCollapsed(!collapsed)} onHome={() => setPage("chat")} />
      <div className={`app-shell ${collapsed ? "sidebar-collapsed" : ""}`}>
        <aside id="sidebar" className="sidebar" aria-label={t("Điều hướng")}>
          <div className="sidebar-actions">
            <button
              className="sidebar-action"
              onClick={createSession}
              aria-label={t("Phiên mới")}
              title={t("Phiên mới (Ctrl N)")}
            >
              <Plus size={18} />
              <span>{t("Phiên mới")}</span>
            </button>
            <button
              className="sidebar-action"
              onClick={openSearch}
              aria-label={t("Tìm kiếm")}
              title={t("Tìm kiếm (Ctrl K)")}
            >
              <Search size={17} />
              <span>{t("Tìm kiếm")}</span>
              <kbd>Ctrl K</kbd>
            </button>
          </div>
          <nav className="navigation">
            {navigation.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                className={`nav-item ${page === id ? "active" : ""}`}
                aria-current={page === id ? "page" : undefined}
                aria-label={label}
                title={label}
                data-window-opener={id}
                onClick={() => setPage(id)}
              >
                <Icon size={18} />
                <span>{label}</span>
                {id === "plugins" && pluginCount > 0 && <small className="nav-count" title={t("{0} plugin đang bật", pluginCount)}>{pluginCount}</small>}
              </button>
            ))}
          </nav>
          <div className="session-label">{t("Hội thoại gần đây")}</div>
          <div className="session-list">
            {state.sessions.map((s) => (
              <div className={`session-row ${state.active === s.id && page === "chat" ? "selected" : ""}`} key={s.id} onMouseLeave={() => pendingDelete === s.id && setPendingDelete("")}>
                <button
                  className={`session-item ${state.active === s.id && page === "chat" ? "selected" : ""}`}
                  onClick={() => openSession(s.id)}
                  title={chatTitle(s.title)}
                  aria-label={t("Mở phiên: {0}", chatTitle(s.title))}
                >
                  <MessageSquare size={14} />
                  <span>{chatTitle(s.title)}</span>
                </button>
                <button
                  className={`session-delete ${pendingDelete === s.id ? "armed" : ""}`}
                  onClick={() => void deleteSession(s.id)}
                  onBlur={() => pendingDelete === s.id && setPendingDelete("")}
                  disabled={!ready || Boolean(running[s.id])}
                  title={running[s.id] ? t("Đang chạy, chưa xoá được") : pendingDelete === s.id ? t("Bấm lần nữa để xoá vĩnh viễn") : t("Xoá hội thoại")}
                  aria-label={pendingDelete === s.id ? t("Xác nhận xoá phiên: {0}", chatTitle(s.title)) : t("Xoá phiên: {0}", chatTitle(s.title))}
                >
                  {pendingDelete === s.id ? <span>{t("Xoá?")}</span> : <Trash2 size={13} aria-hidden="true" />}
                </button>
              </div>
            ))}
          </div>
          {Object.values(windows).includes("minimized") && <nav className="window-dock" aria-label={t("Cửa sổ đã thu gọn")}><span className="dock-label">{t("Đã thu gọn")}</span>{(Object.keys(toolTitles) as ToolPage[]).filter((id) => windows[id] === "minimized").map((id) => { const Icon = navigation.find((item) => item.id === id)?.icon || Settings2; return <button key={id} onClick={() => setPage(id)} aria-label={t("Khôi phục {0}", toolTitles[id])} title={t("Khôi phục {0}", toolTitles[id])}><Icon size={14} aria-hidden="true" /><span>{toolTitles[id]}</span></button>; })}</nav>}
          <div className="sidebar-footer">
            <button className="footer-action" disabled={Object.keys(running).length > 0} onClick={switchLanguage}
              aria-label={language === "vi" ? "Switch to English" : "Chuyển sang tiếng Việt"} title={Object.keys(running).length ? t("Chờ câu trả lời xong rồi đổi ngôn ngữ") : language === "vi" ? "Switch to English" : "Chuyển sang tiếng Việt"}>
              <Languages size={18} />
              <span lang={language === "vi" ? "en" : "vi"}>{language === "vi" ? "English" : "Tiếng Việt"}</span>
            </button>
            <button
              className={`footer-action ${page === "settings" ? "active" : ""}`}
              aria-label={t("Cài đặt")}
              title={t("Cài đặt")}
              data-window-opener="settings"
              onClick={() => setPage("settings")}
            >
              <Settings2 size={18} />
              <span>{t("Cài đặt")}</span>
            </button>
            <button
              className="footer-action"
              aria-label={
                state.preferences.theme === "light"
                  ? t("Bật giao diện tối")
                  : t("Bật giao diện sáng")
              }
              title={t("Đổi giao diện")}
              onClick={() =>
                setState((c) => ({
                  ...c,
                  preferences: {
                    ...c.preferences,
                    theme: c.preferences.theme === "light" ? "dark" : "light",
                  },
                }))
              }
            >
              {state.preferences.theme === "light" ? (
                <Moon size={18} />
              ) : (
                <Sun size={18} />
              )}
              <span>
                {state.preferences.theme === "light"
                  ? t("Giao diện tối")
                  : t("Giao diện sáng")}
              </span>
            </button>
          </div>
        </aside>
        <div className="workspace-main">
          {(
            <header className="topbar">
              <span className={`runtime-status ${runtimeStatus.kind}`} role="status">{runtimeStatus.text}</span>
                <select ref={modelPicker} className="chat-model-select" aria-label={t("Model hội thoại")}
                  title={modelLabel || t("Chọn model")} value={selectedModel} disabled={!native || !ready || busy}
                  onFocus={() => { void refreshModels(); void refreshCloudModels(); }}
                  onChange={(event) => {
                    const next = event.target.value;
                    if (next === "@subscriptions") openCookbook("subscriptions");
                    else if (next === "@local") openCookbook(models.length ? "launch" : "download");
                    else if (next.startsWith(chatGptPrefix)) {
                      setCloudModel(next.slice(chatGptPrefix.length));
                      setCloudReview(null);
                      composer.current?.focus();
                    } else void chooseModel(next);
                  }}>
                  <option value="" disabled>{t("Chọn model")}</option>
                  {needsModel && selectedModel && <option value={selectedModel} disabled>{modelLabel}{t(" · chưa khả dụng")}</option>}
                  {runningModels.length > 0 && <optgroup label={t("Ollama · Đang nạp")}>
                    {runningModels.map((model) => <option key={model} value={model}>{model}</option>)}
                  </optgroup>}
                  {models.some((model) => !runningModels.includes(model)) && <optgroup label={t("Ollama · Đã tải")}>
                    {models.filter((model) => !runningModels.includes(model)).map((model) => <option key={model} value={model}>{model}</option>)}
                  </optgroup>}
                  {cloudModels.length > 0 && <optgroup label={t("Gói ChatGPT")}>
                    {cloudModels.map(({ slug, display_name }) => <option key={slug} value={chatGptPrefix + slug}>{display_name} · ChatGPT</option>)}
                  </optgroup>}
                  {[...new Set(providerModels.map(({ provider }) => provider))].map((provider) => <optgroup key={provider} label={providerName(provider)}>
                    {providerModels.filter((m) => m.provider === provider).map(({ id, name, free }) => <option key={id} value={id}>{name}{free ? t(" · miễn phí") : ""}</option>)}
                  </optgroup>)}
                  <optgroup label="Cookbook">
                    <option value="@local">{t("Quản lý model cục bộ")}</option>
                    <option value="@subscriptions">{cloudModels.length ? t("Quản lý gói AI") : t("Kết nối gói ChatGPT")}</option>
                  </optgroup>
                </select>
              <span className="session-title" title={chatTitle(session.title)}>{chatTitle(session.title)}</span>
              {!cloudModel && <ContextMeter usage={contextUsage(session, payload, effective.contextSize, outputReserve, effective.systemPrompt)} memory={storeKind !== "none"} autoCompact={effective.autoCompact} onCompact={native && ready && !running[session.id] && state.preferences.model ? compactNow : undefined} />}
              <button className={`icon-button browser-toggle ${browserOpen ? "on" : ""}`} aria-label={t("Trình duyệt")} title={browserOpen ? t("Ẩn trình duyệt") : t("Mở trình duyệt bên cạnh")} aria-pressed={browserOpen} onClick={() => (browserOpen ? setBrowserOpen(false) : showBrowser())}><Globe size={17} /></button>
              {!cloudModel && <button className={`icon-button inference-toggle ${inferenceDirty ? "has-draft" : ""}`} aria-label={inferenceDirty ? t("Tham số chạy model · có thay đổi chưa áp dụng") : t("Tham số chạy model")} title={t("Tham số chạy model")} aria-expanded={inferenceOpen} aria-controls="inference-heading" onClick={() => { if (!inferenceOpen && narrow()) setBrowserOpen(false); setInferenceOpen((open) => !open); }}><Settings2 size={17} /></button>}
            </header>
          )}
          {storageError && (
            <div className="storage-error" role="alert">
              {storageError}
            </div>
          )}
          {runtimeError && <div className="storage-error dismissible" role="alert"><span>{runtimeError}</span><button className="icon-button" aria-label={t("Đóng thông báo")} onClick={() => setRuntimeError("")}><X size={15} /></button></div>}
          <div className="chat-layout"><main
            id="main"
            tabIndex={-1}
            className={`chat-main chat-column ${!session.messages.length ? "chat-empty" : ""}`}
          >
            <FloatingWindow {...windowProps("cookbook")} width={1100} height={780}>
              <Cookbook lab={airllm} onSetup={() => setPage("settings")} visible={windows.cookbook === "open"} tab={cookbookTab} onTabChange={setCookbookTab} selectedModel={state.preferences.model} contextSize={effective.contextSize} modelMax={modelMax} chatBusy={Object.keys(running).length > 0} onContext={(size) => void chooseContext(size)} onChat={() => { setPage("chat"); composer.current?.focus(); }} subscriptionModelError={cloudModelError} providerModelError={providerModelError} onSubscriptionsChanged={() => void refreshCloudModels()} onInventory={(available, names) => {
                setOllamaAvailable(available);
                setModels(names);
                if (available) setModelError(names.length ? "" : t("Ollama chưa có model. Mở Cookbook để tải model."));
              }} onDeleted={(model) => {
                setState((c) => ({ ...c, preferences: { ...c.preferences, model: c.preferences.model.toLowerCase() === model.toLowerCase() ? "" : c.preferences.model } }));
                void refreshModels();
                setNotice(t("Đã xoá {0} khỏi máy.", model));
              }} onSelected={(model, size) => {
                setCloudModel("");
                setCloudReview(null);
                setContextSize(size);
                setState((c) => ({ ...c, preferences: { ...c.preferences, provider: "ollama", model } }));
                void refreshModels();
                setNotice(t("Đã nạp {0} và chọn cho hội thoại.", model));
                void core.snapshot().then((snapshot) => {
                  setContextSize(snapshot.contextSize);
                  setState((c) => ({ ...c, preferences: { ...c.preferences, provider: "ollama", model: snapshot.model } }));
                }).catch((error) => setRuntimeError(tr(String(error))));
              }} />
            </FloatingWindow>
            {(
              <>
                <div
                  className={`conversation ${!session.messages.length ? "is-empty" : ""}`}
                >
                  {!session.messages.length ? (
                    <div className="welcome">
                      {character && !effective.codeMode ? <>
                        {characterPlays && <CharacterClip id={character.id} cue="happy" live />}
                        <div className="welcome-logo"><h1>{character.name}</h1></div>
                        {character.greeting && <p className="character-greeting">{character.greeting}</p>}
                      </> : <div className="welcome-logo">
                        <span className="brand-mark">
                          <Logo />
                        </span>
                        <h1>Open Harness</h1>
                      </div>}
                      <p>{!native ? t("Mở bản desktop để chat với model.") : !ready ? t("Đang mở dữ liệu hội thoại…") : needsModel ? t("Chọn model để bắt đầu hội thoại.") : t("Bắt đầu một cuộc hội thoại.")}</p>
                      {native && ready && needsModel && <button className="primary-button welcome-action" onClick={setupChat}>{cloudModel ? t("Kết nối lại ChatGPT") : t("Chọn model")}</button>}
                    </div>
                  ) : (
                    <div
                      className="messages"
                      role="log"
                      aria-label={t("Nội dung hội thoại")}
                      aria-live="polite"
                      aria-relevant="additions"
                    >
                      {session.messages.map((m) => {
                        const isUser = m.role === "user";
                        const cloudSlug = m.model?.startsWith(chatGptPrefix) ? m.model.slice(chatGptPrefix.length) : "";
                        const fromProvider = providerModels.find(({ id }) => id === m.model);
                        const modelLabel = cloudSlug
                          ? `${cloudModels.find(({ slug }) => slug === cloudSlug)?.display_name ?? cloudSlug} · ChatGPT`
                          : fromProvider ? `${fromProvider.name} · ${providerName(fromProvider.provider)}` : m.model || t("Model chưa xác định");
                        const speaker = isUser ? undefined : characters.characters.find(({ id }) => id === characterOfRun(m.runId));
                        const parsed = isUser ? null : splitThink(m.text);
                        const thinking = isUser ? "" : (m.thinking || parsed?.thinking || "");
                        const sent = isUser ? splitAttachment(m.text) : null;
                        const isRunning = m.status === "running";
                        const answer = sent ? sent.question : isUser ? (parsed?.answer ?? m.text) : stripCues(parsed?.answer ?? m.text, isRunning);
                        const meta = streamMeta[session.id];
                        const liveSpeed = isRunning && !isUser && meta ? liveUsage(meta) : "";
                        return (
                        <Fragment key={m.id}>
                        <article className={`message ${m.role}`}>
                          <span className="message-avatar" aria-hidden="true">
                            {isUser ? "B" : speaker ? <Face id={speaker.id} /> : <ModelAvatar model={modelLabel} />}
                          </span>
                          <div className="message-body">
                            <div className="message-author">
                              {isUser ? t("Bạn") : speaker ? <><strong>{speaker.name}</strong>{modelLabel}</> : modelLabel}
                              {m.source === "ui_preview" && (
                                <span className="demo-label">{t("UI thử")}</span>
                              )}
                            </div>
                            {!isUser && (thinking || !!m.steps?.length) && <MessageActivity
                              thinking={thinking ? thinkingSteps(thinking) : []}
                              thinkingTokens={m.metrics?.thinkingTokens ?? undefined}
                              steps={m.steps} live={isRunning} onResolve={native ? resolveApproval : undefined} onAnswer={native ? answerQuestion : undefined}
                            />}
                            {/* App-side warning, independent of what the model writes: the turn tried the web but got no usable source. */}
                            {!isUser && m.status !== "running" && m.steps?.some((s) => s.tool === "web_search" || s.tool === "fetch_url") && !m.steps.some((s) => (s.tool === "web_search" && s.status === "done") || (s.tool === "fetch_url" && s.status === "done" && !/\(HTTP [45]\d\d\)/.test(s.output ?? ""))) && <p className="agent-unverified" role="note">{t("Chưa lấy được nguồn web nào trong lượt này. Câu trả lời dựa trên kiến thức có sẵn của model, có thể đã cũ hoặc sai.")}</p>}
                            {speaker && <MessageCharacter character={speaker} text={parsed?.answer ?? m.text} live={m.id === session.messages[session.messages.length - 1]?.id} />}
                            <div className="message-bubble">
                              {isUser && !!m.images && <MessageImages messageId={m.id} count={m.images} urls={m.imageUrls} />}
                              {sent?.fileName && <div className="attachment-chip message-attachment" title={t("Nội dung tệp đã gửi kèm cho model")}><FileText size={14} />{tr(sent.fileName)}</div>}
                              {!isUser && answer
                                ? <Suspense fallback={<p>{answer}</p>}><MarkdownReply text={answer} onError={setRuntimeError} /></Suspense>
                                : (answer || !sent?.fileName) && <p>{answer || (isRunning ? t("Đang chờ model…") : t("Không có nội dung trả lời."))}</p>}
                            </div>
                            {!isUser && m.steps?.length ? <WebSources steps={m.steps} onOpen={native
                              ? (url) => void browser.open(url, true).catch((error) => setRuntimeError(tr(String(error))))
                              : undefined} /> : null}
                            {m.source === "ui_preview" && <small className="message-status">{t("Thông báo từ bản UI thử")}</small>}
                            {m.status === "truncated" && !isUser && <div className="message-truncated"><small className="message-status">{codeTurns ? t("Đã dừng vì context đầy") : t("Đã dừng vì hết {0} token output", (m.metrics?.outputLimit ?? effective.numPredict).toLocaleString(locale))}{answer.trim() ? "" : t(" khi đang suy nghĩ")}.</small>{/* Only the newest answer can be continued; after a new question the old one stays as is. */}
                              {m.id === session.messages[session.messages.length - 1]?.id && <button className="secondary-button" disabled={!ready || !native || Boolean(running[session.id])} title={!native ? t("Mở app desktop để tiếp tục") : codeTurns ? t("Làm tiếp các bước còn lại") : t("Viết tiếp câu trả lời với giới hạn output mới")} onClick={() => void continueAnswer(m.id)}><Play size={13} aria-hidden="true" />{codeTurns ? t("Tiếp tục") : t("Tiếp tục (+{0} token)", effective.numPredict.toLocaleString(locale))}</button>}</div>}
                            {m.status && m.status !== "completed" && m.status !== "truncated" && !isUser && <small className="message-status">{{ running: liveSpeed || t("Đang trả lời"), cancelled: t("Đã dừng · câu trả lời chưa hoàn tất"), failed: m.error ? t("Lượt chạy bị lỗi: {0}", tr(m.error)) : t("Lượt chạy bị lỗi"), interrupted: t("Bị gián đoạn khi đóng ứng dụng") }[m.status]}</small>}
                            {!isUser && m.metrics && (m.status === "completed" || m.status === "truncated") && formatMetrics(m.metrics, effective.numPredict) && (
                              <small className="message-metrics" title={metricsDetail(m.metrics, effective.numPredict)}>{formatMetrics(m.metrics, effective.numPredict)}</small>
                            )}
                            {!isUser && m.sent && !!m.runId && !isRunning && <SentCompare runId={m.runId} model={modelLabel} />}
                            {!!m.sources?.length && <details className="message-sources"><summary>{t("Nguồn từ Obsidian · ")}{m.sources[0].title}{m.sources.length > 1 ? ` +${m.sources.length - 1}` : ""}</summary>{m.sources.map((source, i) => <div key={source.path}><strong>[vault:{i + 1}] {source.title}</strong><small>{source.path}{source.memoryId ? t(" · memory {0} · bản {1}", source.memoryId, source.revision?.slice(0, 12) ?? "") : ""}</small><p>{source.excerpt}</p></div>)}</details>}
                            <button
                              className="message-copy"
                              aria-label={t("Sao chép tin nhắn")}
                              onClick={() => copy(answer)}
                            >
                              <Copy size={13} />
                              {t("Sao chép")}
                            </button>
                          </div>
                        </article>
                        {m.id === session.summaryUntil && session.summary && <details className="compact-divider">
                          <summary>{t("Đã thu gọn {0} tin phía trên thành bản tóm tắt", session.messages.findIndex((x) => x.id === m.id) + 1)}</summary>
                          <p>{session.summary}</p>
                        </details>}
                        </Fragment>
                        );
                      })}
                      <div ref={messageEnd} />
                    </div>
                  )}
                </div>
                <div className="composer-area">
                  {native && ready && <BackgroundJobs onError={setRuntimeError} />}
                  <form
                    className="composer"
                    onSubmit={(e) => {
                      e.preventDefault();
                      send();
                    }}
                  >
                    {sharedPage && <SharedPageChip page={sharedPage} unread={!!cloudModel || effective.codeMode} />}
                    {attachment && (
                      <div className="attachment-chip">
                        <FileText size={14} />
                        {attachment.name}
                        <button
                          type="button"
                          className="icon-button"
                          aria-label={t("Gỡ tệp đính kèm")}
                          disabled={busy}
                          onClick={() => { attachmentRequest.current++; updateDraft(session.id, { attachment: null }); }}
                        >
                          <X size={14} />
                        </button>
                      </div>
                    )}
                    <label className="sr-only" htmlFor="message-input">
                      {t("Nội dung tin nhắn")}
                    </label>
                    {images.length > 0 && (
                      <div className="composer-images">
                        {images.map((image, index) => (
                          <div className="composer-image" key={`${index}-${image.name}`}>
                            <img src={image.url} alt={image.name} title={image.name} />
                            <button
                              type="button"
                              className="icon-button"
                              aria-label={t("Gỡ ảnh {0}", image.name)}
                              disabled={busy}
                              onClick={() => updateDraft(session.id, { images: images.filter((_, other) => other !== index) })}
                            >
                              <X size={12} />
                            </button>
                          </div>
                        ))}
                      </div>
                    )}
                    <textarea
                      id="message-input"
                      title={t("Enter để gửi, Shift Enter để xuống dòng")}
                      ref={composer}
                      placeholder={!cloudModel && effective.codeMode ? t("Giao việc lập trình trong thư mục dự án…") : !cloudModel && effective.agentMode ? t("Giao việc cho model: mở trang, đọc hoặc sửa tệp…") : modelLabel ? t("Nhắn cho {0}...", modelLabel) : t("Nhắn cho Lim...")}
                      value={draft}
                      readOnly={busy}
                      maxLength={20000}
                      rows={1}
                      aria-invalid={payloadTooLarge || undefined}
                      aria-describedby={payloadTooLarge ? "composer-limit" : undefined}
                      onChange={(e) => updateDraft(session.id, { text: e.target.value })}
                      onPaste={(e) => {
                        const pasted = [...e.clipboardData.files].filter((file) => file.type.startsWith("image/"));
                        if (!pasted.length) return;
                        e.preventDefault();
                        void addImages(pasted);
                      }}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" || e.shiftKey) { enterWhileComposing.current = false; return; }
                        if (e.nativeEvent.isComposing) { enterWhileComposing.current = true; return; }
                        e.preventDefault();
                        enterWhileComposing.current = false;
                        send();
                      }}
                      onCompositionEnd={(e) => {
                        // Vietnamese input methods end the word with Enter: send then. Others (Chinese, Japanese…) pick a candidate with it.
                        const typed = enterWhileComposing.current && /^[\p{Script=Latin}\p{M}\p{N}\p{P}\s]*$/u.test(e.data);
                        enterWhileComposing.current = false;
                        const { form } = e.currentTarget;
                        if (typed) setTimeout(() => form?.requestSubmit());
                      }}
                    />
                    <div className="composer-bottom">
                      <div className="composer-options">
                        {!cloudModel && <label
                          className="icon-button attachment-button"
                          title={t("Thêm ảnh (tối đa {0}, cần model có vision) hoặc tệp .txt, .md, .pdf, .docx · tổng giới hạn {1} byte UTF-8", MAX_IMAGES, messageLimitLabel)}
                        >
                          <Paperclip size={18} />
                          <span className="sr-only">{t("Thêm ảnh hoặc tệp")}</span>
                          <input
                            type="file"
                            accept=".txt,.md,.pdf,.docx,.png,.jpg,.jpeg,.webp,.gif"
                            multiple
                            disabled={busy}
                            onChange={(e) => {
                              const files = [...(e.target.files ?? [])];
                              void addImages(files.filter((file) => file.type.startsWith("image/")));
                              void attach(files.find((file) => !file.type.startsWith("image/")));
                              e.target.value = "";
                            }}
                          />
                        </label>}
                        {effortOptions.length > 0 && <select className="chat-effort-select" aria-label={t("Mức suy luận (effort)")}
                          value={cloudEffort} disabled={busy || reviewingCloud} onChange={(event) => {
                            const effort = event.target.value;
                            setEffortByModel((current) => ({ ...current, [cloudModel]: effort }));
                            setCloudReview(null);
                          }}>
                          <option value="">{t("Effort · Mặc định")}</option>
                          {effortOptions.map((effort) => <option key={effort} value={effort}>Effort · {effortLabel[effort]}</option>)}
                        </select>}
                        {!cloudModel && <><select className="mode-select" aria-label={t("Chế độ hội thoại")} value={pickedAgent}
                          title={tr(agents.find((agent) => agent.id === pickedAgent)?.description ?? "") || undefined}
                          disabled={!ready || busy || savingTools} onChange={(event) => {
                            const picked = agents.find((agent) => agent.id === event.target.value);
                            // The switches follow the agent's base, so the rest of the screen (Code's folder line, limits) stays right.
                            if (picked) void saveTools({ agent: picked.id, agentMode: picked.base === "agent", codeMode: picked.base === "code" });
                          }}>
                          {agents.map((agent) => <option key={agent.id} value={agent.id} title={tr(agent.description ?? "") || undefined}>
                            {agent.project ? `${agent.name} · ${t("dự án")}` : agent.plugin ? `${tr(agent.name)} · plugin` : agent.name}</option>)}
                        </select>
                        <button type="button" className={`module-button web-toggle ${effective.webSearch ? "on" : ""}`}
                          aria-pressed={effective.webSearch} aria-label={t("Tìm web")}
                          title={effective.webSearch ? t("Tìm web đang bật") : t("Bật tìm web cho hội thoại này")}
                          disabled={!ready || busy || savingTools} onClick={() => void saveTools({ webSearch: !effective.webSearch })}>
                          <Globe size={15} aria-hidden="true" /><span>{t("Tìm web")}</span>
                        </button></>}
                      </div>
                      <button
                        className="send-button"
                        type={busy ? "button" : "submit"}
                        onClick={busy ? () => void stop() : undefined}
                        aria-label={busy ? t("Dừng trả lời") : cloudModel ? t("Xem trước tin gửi tới ChatGPT") : t("Gửi tin nhắn")}
                        disabled={!ready || (busy ? running[session.id] === "starting" : reviewingCloud || !!readingImages || !!imageReview || payloadTooLarge || imagesTooLarge || (payloadBytes === 0 && images.length === 0))}
                      >
                        {busy ? <Square size={15} /> : <ArrowUp size={19} />}
                      </button>
                    </div>
                    {imagesTooLarge && !payloadTooLarge && <p className="composer-limit" role="status">{t("Tin nhắn kèm {0} ảnh không vừa context {1} token (mỗi ảnh khoảng 1.000 token). Tăng context trong Cài đặt (nên từ 8K) hoặc bớt ảnh.", images.length, effective.contextSize.toLocaleString(locale))}</p>}
                    {payloadTooLarge && <p id="composer-limit" className="composer-limit" role="status">{t("Nội dung dùng {0} / {1} byte UTF-8. Hãy rút gọn trước khi gửi.", payloadBytes.toLocaleString(locale), cloudModel ? "8.000" : messageLimitLabel)}</p>}
                    {readingImages && <p className="composer-limit" role="status">{t("Đang đọc ảnh trên máy. Bạn sẽ xem nội dung trước khi gửi.")}</p>}
                    {imageReview && !busy && <ImageReview key={imageReview.text} reading={imageReview} modelLabel={modelLabel} limit={messageLimit}
                      onSend={(message) => void send(undefined, message)} onCancel={() => { setImageReading(null); composer.current?.focus(); }} />}
                    {review && <section className="cloud-review" aria-labelledby="cloud-review-title">
                      <strong id="cloud-review-title">{t("Tin sẽ gửi tới ")}{modelLabel}{review.effort && ` · Effort ${effortLabel[review.effort]}`}</strong>
                      <p>{t("Đã che {0}. Câu trả lời sẽ được đổi lại giá trị thật trên máy. Hãy kiểm tra chi tiết cần giữ kín mà bộ lọc chưa nhận ra.", Object.entries(review.masked ?? {}).map(([kind, n]) => `${n} ${kind}`).join(", ") || t("không mục nào"))}</p>
                      <pre>{review.text}</pre>
                      <div className="vault-controls">
                        <button type="button" className="primary-button" onClick={() => void send(review)}>{t("Gửi tới ChatGPT")}</button>
                        <button type="button" className="secondary-button" onClick={() => { setCloudReview(null); composer.current?.focus(); }}>{t("Sửa tin")}</button>
                      </div>
                    </section>}
                  </form>
                  {native && ready && effective.codeMode && !cloudModel && <div className="code-workspace">
                    <FolderOpen size={13} aria-hidden="true" />
                    {effective.agentWorkspace
                      ? <span title={effective.agentWorkspace}>{t("Thư mục dự án: ")}{effective.agentWorkspace}</span>
                      : <span>{t("Chưa chọn thư mục dự án — ")}<button type="button" className="link-button" onClick={() => setPage("settings")}>{t("chọn trong Cài đặt")}</button></span>}
                  </div>}
                  {native && ready && !cloudModel && (effective.agentMode || effective.codeMode) && effective.agentWorkspace && <ProjectRules
                    key={`rules:${effective.agentWorkspace}`} settings={panelSettings} contextSize={effective.contextSize} busy={busy} onChanged={() => setRulesChanges((n) => n + 1)} />}
                  {native && ready && !cloudModel && effective.agentWorkspace && <ProjectExtras
                    key={`extras:${effective.agentWorkspace}`} settings={panelSettings} contextSize={effective.contextSize} busy={busy} onChanged={onProjectChange} />}
                  {native && ready && composerNote && <div className="composer-hint">{composerNote}</div>}
                </div>
              </>
            )}
            <FloatingWindow {...windowProps("memory")} offset={20}>
              <>
                <PageHeading title={t("Bộ nhớ")} description={t("Những điều Lim nhớ, có nguồn và xem được trong Obsidian.")} />
                <MemoryManager key={`${vaultPath}:${storeKind}`} available={native && ready && storeKind !== "none"} storeKind={storeKind} vaultPath={vaultPath} notify={setNotice} connect={() => setPage("settings")} initialize={() => void initializeVault()} initializing={memoryBusy || !native || !ready} />
                {vaultPath && storeKind === "obsidian" && <section className="settings-section vault-search"><form onSubmit={(e) => { e.preventDefault(); void searchVault(); }}><label htmlFor="vault-query">{t("Tìm trong Obsidian")}</label><div className="vault-controls"><input id="vault-query" value={memoryQuery} onChange={(e) => setMemoryQuery(e.target.value)} maxLength={2000} placeholder={t("Từ khóa ghi chú")} /><button className="secondary-button" disabled={memoryBusy || !memoryQuery.trim()}>{t("Tìm")}</button></div></form><p role="status">{memoryStatus}</p>{memoryHits.map((hit, i) => <article className="vault-hit" key={hit.path}><h2>[vault:{i + 1}] {hit.title}</h2><small>{hit.path}</small><p>{hit.excerpt}</p></article>)}</section>}
                <details className="local-notes-section"><summary>{t("Ghi chú cục bộ ({0})", state.notes.length)}</summary>
                <p>{t("Lưu riêng trong ứng dụng; không tự đưa vào bộ nhớ Obsidian.")}</p>
                <button className="secondary-button" onClick={() => openNote()}><Plus size={16} />{t(" Ghi chú mới")}</button>
                {state.notes.length ? (
                  <div className="note-grid">
                    {state.notes.map((n) => (
                      <button
                        className="note-card"
                        key={n.id}
                        onClick={() => openNote(n)}
                      >
                        <h2>{n.title}</h2>
                        <p>{n.content}</p>
                        <footer>{formatDate(n.updated)}</footer>
                      </button>
                    ))}
                  </div>
                ) : (
                  <div className="empty-state">
                    <BookOpen size={27} strokeWidth={1.5} />
                    <h2>{t("Chưa có ghi chú")}</h2>
                    <p>{t("Lưu một ý tưởng hoặc quyết định để tìm lại sau.")}</p>
                    <button
                      className="secondary-button"
                      onClick={() => openNote()}
                    >
                      <Plus size={16} />
                      {t("Tạo ghi chú")}
                    </button>
                  </div>
                )}</details>
              </>
            </FloatingWindow>
            <FloatingWindow {...windowProps("characters")} width={860} height={680} offset={30}>
              <>
                <PageHeading
                  title={t("Nhân vật")}
                  description={t("Tên, tính cách và hình của model khi trò chuyện.")}
                />
                <CharacterManager state={characters} panels={panels} available={native && ready} drawError={drawing.error} onState={setCharacters}
                  onOpen={onCharacterOpen} notify={setNotice} openPlugins={() => setPage("plugins")} />
              </>
            </FloatingWindow>
            <FloatingWindow {...windowProps("plugins")} width={860} height={640} offset={40}>
              <>
                <PageHeading
                  title={t("Plugin")}
                  description={t("Cài, gỡ và cấu hình plugin. Agent dùng tool của plugin đang bật.")}
                />
                <PluginManager available={native && ready} visible={windows.plugins === "open"} session={session.id} onCount={onPluginCount} onOpenPanel={openPanel} />
                <details className="builtin-features">
                  <summary>{t("Tích hợp sẵn · Báo cáo từ ghi chú")}</summary>
                  <ReportPanel key={`report:${session.id}:${vaultPath}:${effective.agentWorkspace}`} session={session.id} available={native && ready}
                    visible={windows.plugins === "open"} vault={vaultPath} workspace={effective.agentWorkspace}
                    model={state.preferences.model} openSettings={() => setPage("settings")} />
                </details>
              </>
            </FloatingWindow>
            <FloatingWindow {...windowProps("settings")} width={650} height={660} offset={60}>
              <>
                <PageHeading
                  title={t("Cài đặt")}
                  description={t("Cấu hình cho Open Harness.")}
                />
                <div className="settings-form">
                  <AgentSetup lab={airllm} available={native && ready} visible={windows.settings === "open"} notify={setNotice} onModelsChanged={() => void refreshModels()} />
                  <NetworkSettings available={native && ready} visible={windows.settings === "open"} />
                  <BrowserLinkSettings available={native && ready} visible={windows.settings === "open"} />
                  <NerSettings available={native && ready} visible={windows.settings === "open"} onChanged={() => setCloudReview(null)} />
                  <AgentWorkspace key={`workspace:${session.id}:${effective.agentWorkspace}`} value={effective.agentWorkspace}
                    disabled={!native || !ready || busy || savingTools} onSave={(agentWorkspace) => saveTools({ agentWorkspace })} />
                  <section className="settings-section">
                    <h2>{t("Model hội thoại")}</h2>
                    <div className="field-row">
                      <label htmlFor="model">{t("Tên model")}</label>
                      <select
                        id="model"
                        value={state.preferences.model}
                        disabled={!native || !ready}
                        onChange={(e) => void chooseModel(e.target.value)}
                      ><option value="">{t("Chọn model đã tải")}</option>{state.preferences.model && !models.includes(state.preferences.model) && <option value={state.preferences.model}>{state.preferences.model}{t(" (chưa tìm thấy)")}</option>}{models.map((name) => <option key={name} value={name}>{name}</option>)}</select>
                    </div>
                    <button className="secondary-button" disabled={!native || !ready} onClick={() => void refreshModels()}>{t("Tải lại danh sách")}</button>
                    <button className="secondary-button" onClick={() => setPage("cookbook")}>{t("Mở Cookbook")}</button>
                    <p className="settings-status" role="status">{modelError}</p>
                    <div className="field-row"><label htmlFor="context-size">Context</label><select id="context-size" value={effective.contextSize} disabled={!native || !ready} onChange={(e) => void chooseContext(Number(e.target.value))}>{CONTEXT_SIZES.filter((size) => !modelMax || size <= modelMax || size === effective.contextSize).map((size) => <option key={size} value={size}>{size / 1024}K{size === 4096 ? t(" · tiết kiệm bộ nhớ") : size >= 32768 ? t(" · cần nhiều RAM/VRAM") : ""}</option>)}</select></div>
                  </section>
                  <MemoryStoreSettings status={memoryStore} available={native && ready} onChange={setMemoryStore} notify={setNotice} />
                  <section className="settings-section">
                    <h2>{t("Bộ nhớ Obsidian")}</h2>
                    <ObsidianSetup available={native && ready} notify={setNotice} />
                    <div className="vault-controls"><button className="secondary-button" disabled={!native || !ready || memoryBusy || !!vaultPath} onClick={() => void initializeVault()}>{memoryBusy ? t("Đang xử lý…") : t("Khởi tạo vault mặc định")}</button>{vaultPath && <button className="secondary-button" disabled={!native || !ready || memoryBusy} onClick={() => void openObsidian()}>{t("Mở trong Obsidian")}</button>}</div>
                    <p>{t("Tạo kho tại Documents/Lim Harness Memory, tự kết nối và bật bộ nhớ. Vault mới cần chọn Open folder as vault một lần trong Obsidian. Nếu đang kết nối vault khác, ngắt trước khi khởi tạo.")}</p>
                    <label htmlFor="vault-path">{t("Thư mục vault")}</label>
                    <div className="vault-controls"><input id="vault-path" value={vaultDraft} onChange={(e) => setVaultDraft(e.target.value)} placeholder="C:\\Notes\\My Vault" maxLength={4096} /><button className="secondary-button" disabled={!native || !ready || memoryBusy || !vaultDraft.trim()} onClick={() => void connectVault(vaultDraft)}>{t("Kết nối")}</button>{vaultPath && <button className="secondary-button" disabled={memoryBusy} onClick={() => void connectVault("")}>{t("Ngắt")}</button>}</div>
                    <p className="settings-status" role="status">{memoryStatus || t("Kết nối để đọc ghi chú. Bật bộ nhớ trong cửa sổ Bộ nhớ để lưu Markdown vào LimMemory/.")}</p>
                  </section>
                </div>
              </>
            </FloatingWindow>
          </main>
          <CharacterStudio key={drawing.round} character={characters.characters.find(({ id }) => id === openCharacter) ?? character} panels={panels}
            onError={(error) => setDrawing((current) => ({ ...current, error }))} />
          <PluginPanels panels={panels} modes={panelModes} theme={state.preferences.theme}
            files={character?.panel ? { [character.panel]: modelKey(character.id) } : {}}
            onMode={(id, mode) => setPanelModes((current) => ({ ...current, [id]: mode }))} />
          <BrowserPanel open={browserOpen} obscured={Object.values(windows).includes("open") || Object.values(panelModes).includes("open")} onOpen={showBrowser} onClose={() => setBrowserOpen(false)} />
          <InferencePanel key={`inference:${session.id}`} sessionTitle={chatTitle(session.title)} modelMax={modelMax} open={!cloudModel && inferenceOpen} settings={panelSettings} contextSize={effective.contextSize} model={state.preferences.model} ready={ready} onDirty={setInferenceDirty} onSave={saveInference} onClose={() => setInferenceOpen(false)} />
          </div>
        </div>
      </div>
      </div>
      <div
        className={`toast ${notice ? "visible" : ""}`}
        role="status"
        aria-live="polite"
      >
        {notice}
      </div>
      <dialog
        ref={searchDialog}
        className="search-dialog"
        aria-labelledby="search-title"
      >
        <div className="dialog-heading">
          <h2 id="search-title">{t("Tìm kiếm")}</h2>
          <button
            className="icon-button"
            aria-label={t("Đóng tìm kiếm")}
            onClick={() => searchDialog.current?.close()}
          >
            <X size={20} />
          </button>
        </div>
        <label className="sr-only" htmlFor="search-input">
          {t("Tìm phiên và ghi chú")}
        </label>
        <div className="dialog-search">
          <Search size={18} />
          <input
            id="search-input"
            placeholder={t("Tìm phiên hoặc ghi chú...")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <div className="search-results">
          {state.sessions
            .filter((s) => s.title.toLowerCase().includes(query.toLowerCase()))
            .map((s) => (
              <button
                key={s.id}
                onClick={() => {
                  openSession(s.id);
                  searchDialog.current?.close();
                }}
              >
                <MessageSquare size={17} />
                <span>
                  {s.title}
                  <small>{t("Hội thoại")}</small>
                </span>
              </button>
            ))}
          {state.notes
            .filter((n) =>
              `${n.title} ${n.content}`
                .toLowerCase()
                .includes(query.toLowerCase()),
            )
            .map((n) => (
              <button
                key={n.id}
                onClick={() => {
                  searchDialog.current?.close();
                  setPage("memory");
                  openNote(n);
                }}
              >
                <FileText size={17} />
                <span>
                  {n.title}
                  <small>{t("Ghi chú")}</small>
                </span>
              </button>
            ))}
          {!state.sessions.some((s) =>
            s.title.toLowerCase().includes(query.toLowerCase()),
          ) &&
            !state.notes.some((n) =>
              `${n.title} ${n.content}`
                .toLowerCase()
                .includes(query.toLowerCase()),
            ) && <p>{t("Không tìm thấy kết quả.")}</p>}
        </div>
        <div className="dialog-hint">
          <kbd>Esc</kbd>{t(" để đóng")}
        </div>
      </dialog>
      <dialog
        ref={noteDialog}
        className="note-dialog"
        aria-labelledby="note-heading"
        aria-describedby="note-description"
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            saveNote();
          }}
        >
          <div className="dialog-heading">
            <h2 id="note-heading">
              {editor ? t("Chỉnh sửa ghi chú") : t("Ghi chú mới")}
            </h2>
            <button
              type="button"
              className="icon-button"
              aria-label={t("Đóng ghi chú")}
              onClick={() => noteDialog.current?.close()}
            >
              <X size={20} />
            </button>
          </div>
          <p id="note-description" className="dialog-description">
            {t("Lưu cục bộ, chưa đồng bộ với Obsidian.")}
          </p>
          <label htmlFor="note-title">{t("Tiêu đề")}</label>
          <input
            id="note-title"
            value={noteTitle}
            onChange={(e) => setNoteTitle(e.target.value)}
            maxLength={120}
            required
          />
          <label htmlFor="note-content">{t("Nội dung")}</label>
          <textarea
            id="note-content"
            value={noteContent}
            onChange={(e) => setNoteContent(e.target.value)}
            maxLength={30000}
            required
            rows={8}
          />
          <div className="dialog-footer">
            <button
              type="button"
              className="secondary-button"
              onClick={() => noteDialog.current?.close()}
            >
              {t("Hủy")}
            </button>
            <button
              type="submit"
              className="primary-button"
              disabled={!noteTitle.trim() || !noteContent.trim()}
            >
              <Check size={16} />
              {t("Lưu ghi chú")}
            </button>
          </div>
        </form>
      </dialog>
    </>
  );
}

function AgentWorkspace({ value, disabled, onSave }: { value: string; disabled: boolean; onSave: (path: string) => Promise<void> }) {
  const [draft, setDraft] = useState(value);
  const [saving, setSaving] = useState(false);
  async function save(path: string) {
    setSaving(true);
    try { await onSave(path); } finally { setSaving(false); }
  }

  return <section className="settings-section">
    <h2>{t("Thư mục làm việc của Agent")}</h2>
    <p>{t("Áp dụng cho hội thoại hiện tại. Agent có thể liệt kê và đọc trong thư mục đã chọn. Ghi hoặc xoá tệp cần bạn xác nhận.")}</p>
    <label htmlFor="agent-workspace">{t("Đường dẫn thư mục")}</label>
    <div className="vault-controls">
      <input id="agent-workspace" value={draft} disabled={disabled || saving} placeholder={"C:\\Du-an\\Thu-muc"}
        onChange={(event) => setDraft(event.target.value)} maxLength={4096} />
      <button type="button" className="secondary-button" disabled={disabled || saving || !draft.trim() || draft.trim() === value}
        onClick={() => void save(draft.trim())}>{t("Lưu")}</button>
      {value && <button type="button" className="secondary-button" disabled={disabled || saving} onClick={() => void save("")}>{t("Bỏ quyền")}</button>}
    </div>
    <p className="settings-status">{value || t("Chưa cấp quyền tệp cho Agent.")}</p>
  </section>;
}

function MemoryManager({ available, storeKind, vaultPath, notify, connect, initialize, initializing }: { available: boolean; storeKind: MemoryStoreKind; vaultPath: string; notify: (text: string) => void; connect: () => void; initialize: () => void; initializing: boolean }) {
  const inDatabase = storeKind === "database";
  const [snapshot, setSnapshot] = useState<MemorySnapshot | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const [query, setQuery] = useState("");
  const [showRetracted, setShowRetracted] = useState(false);
  const [selected, setSelected] = useState<MemoryRecord | null>(null);
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState("");
  const [category, setCategory] = useState("personal");
  const [content, setContent] = useState("");
  const seenJobs = useRef<Map<string, number> | null>(null);
  const notification = useRef(notify);
  notification.current = notify;
  useEffect(() => {
    if (!available) return;
    let alive = true;
    let inFlight = false;
    async function poll() {
      if (inFlight) return;
      inFlight = true;
      try {
        const next = await core.memorySnapshot();
        if (!alive) return;
        if (seenJobs.current) {
          for (const job of next.jobs) {
            if (job.changedCount > (seenJobs.current.get(job.id) ?? 0)) notification.current(t("Đã cập nhật bộ nhớ · {0} thay đổi{1}", job.changedCount, job.status === "failed" ? t("; một phần cần xem lại") : ""));
          }
        }
        seenJobs.current = new Map(next.jobs.map((job) => [job.id, job.changedCount]));
        setSnapshot(next);
      } catch (cause) { if (alive) setError(String(cause)); }
      finally { inFlight = false; }
    }
    void poll();
    const timer = setInterval(() => void poll(), 3000);
    return () => { alive = false; clearInterval(timer); };
  }, [available]);
  async function run(action: () => Promise<unknown>, success?: string) {
    setPending(true); setError("");
    try {
      await action();
      if (success) notify(success);
      setSnapshot(await core.memorySnapshot());
    } catch (cause) { setError(String(cause)); }
    finally { setPending(false); }
  }
  function open(record: MemoryRecord | null) {
    setSelected(record); setTitle(record?.title ?? ""); setCategory(record?.category ?? "personal"); setContent(record?.content ?? ""); setEditing(true); setError("");
  }
  async function save() {
    await run(async () => {
      const record = selected
        ? await core.updateMemory({ id: selected.id, revision: selected.revision, title, category, content, pinned: selected.pinned, status: selected.status })
        : await core.createMemory({ title, category, content });
      setSelected(record); setEditing(false);
    }, t("Đã cập nhật bộ nhớ"));
  }
  async function changeRecord(record: MemoryRecord, fields: Partial<Pick<MemoryRecord, "pinned" | "status">>) {
    await run(async () => {
      const changed = await core.updateMemory({ id: record.id, revision: record.revision, title: record.title, category: record.category, content: record.content, pinned: record.pinned, status: record.status, ...fields });
      if (selected?.id === record.id) setSelected(changed);
    }, fields.status === "retracted" ? t("Đã quên memory; lịch sử được giữ lại.") : t("Đã cập nhật bộ nhớ"));
  }
  if (!available) return <section className="settings-section"><p>{native ? t("Đang chọn kho Obsidian nhưng chưa kết nối vault. Khởi tạo vault tại Documents/Lim Harness Memory, kết nối vault có sẵn, hoặc chọn DB của app trong Cài đặt → Kho bộ nhớ.") : t("Mở ứng dụng desktop để dùng bộ nhớ.")}</p><div className="vault-controls"><button className="primary-button" disabled={initializing} onClick={initialize}>{t("Khởi tạo vault mặc định")}</button><button className="secondary-button" onClick={connect}>{t("Cài đặt vault")}</button></div></section>;
  const settings = snapshot?.settings;
  const normalize = (value: string) => value.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/đ/g, "d");
  const records = snapshot?.records.filter((record) => (showRetracted || record.status === "active") && normalize(`${record.title} ${record.content}`).includes(normalize(query))) ?? [];
  const current = selected && snapshot?.records.find((record) => record.id === selected.id);
  const detail = editing ? selected : current;
  const canWrite = !!settings?.enabled && !pending;
  function configure(next: MemorySettings) { void run(() => core.configureMemory(next)); }
  return <section className="markdown-memory" aria-label={inDatabase ? t("Memory trong DB của app") : "Memory Obsidian"}>
    <small className="memory-path">{inDatabase ? t("DB của app · harness.sqlite3 · bảng memories") : `${vaultPath}/LimMemory/`}</small>
    {!inDatabase && <><button className="secondary-button" disabled={pending || !settings?.enabled} onClick={() => void run(async () => { notify(await core.openMemoryObsidian()); })}>{t("Mở trong Obsidian")}</button>
    <details className="memory-diagnostics"><summary>{t("Sửa memory trong Obsidian")}</summary><p>{t("Mở note trong LimMemory/facts/, sửa phần Nội dung hoặc thuộc tính title, pinned, status ở đầu note. Đặt status thành retracted để quên. Lim đọc lại ở lượt tiếp theo. Giữ nguyên ID, nguồn và metadata lịch sử do Lim quản lý.")}</p></details></>}
    {!snapshot && !error && <p role="status">{t("Đang đọc bộ nhớ…")}</p>}
    {settings && <div className="memory-preferences">
      <label><input type="checkbox" checked={settings.enabled} disabled={pending} onChange={(e) => configure({ enabled: e.target.checked, useMemory: e.target.checked ? true : settings.useMemory, autoMemory: e.target.checked ? true : settings.autoMemory })} /> {inDatabase ? t("Bật bộ nhớ") : t("Bật bộ nhớ cho vault")}</label>
      <label><input type="checkbox" checked={settings.useMemory} disabled={!canWrite} onChange={(e) => configure({ ...settings, useMemory: e.target.checked })} />{t(" Dùng memory khi trả lời")}</label>
      <label><input type="checkbox" checked={settings.autoMemory} disabled={!canWrite} onChange={(e) => configure({ ...settings, autoMemory: e.target.checked })} />{t(" Tự ghi nhớ sau hội thoại")}</label>
      {!settings.enabled && <p>{inDatabase ? t("Bộ nhớ đang tắt. Bật để Lim lưu và tra lại ghi nhớ trong DB của app.") : t("Vault đang chỉ đọc. Bật bộ nhớ để Lim tạo và cập nhật các note trong LimMemory/.")}</p>}
    </div>}
    {error && <div className="memory-error" role="alert"><p>{error}</p><button className="secondary-button" disabled={pending} onClick={() => void run(async () => { const next = await core.memorySnapshot(); if (selected) { const record = next.records.find((item) => item.id === selected.id); if (record) open(record); } })}>{t("Tải lại từ vault")}</button></div>}
    {!!snapshot?.diagnostics.length && <details className="memory-diagnostics"><summary>{t("Tệp cần kiểm tra ({0})", snapshot.diagnostics.length)}</summary>{snapshot.diagnostics.map((text, i) => <p key={i}>{text}</p>)}</details>}
    {snapshot?.truncated && <p role="status">{t("Kho vượt giới hạn quét; danh sách có thể chưa đầy đủ.")}</p>}
    <div className="memory-toolbar"><label htmlFor="memory-filter" className="sr-only">{t("Tìm memory")}</label><input id="memory-filter" placeholder={t("Tìm điều Lim nhớ…")} value={query} onChange={(e) => setQuery(e.target.value)} maxLength={2000} /><button className="primary-button" disabled={!canWrite} onClick={() => open(null)}><Plus size={16} />{t(" Thêm memory")}</button></div>
    <label className="memory-archive"><input type="checkbox" checked={showRetracted} onChange={(e) => setShowRetracted(e.target.checked)} />{t(" Hiện memory đã quên")}</label>
    <div className="memory-layout">
      <div className="memory-records" aria-label={t("Danh sách memory")}>{records.map((record) => <button key={record.id} className={`memory-record ${selected?.id === record.id ? "selected" : ""}`} disabled={pending || editing} onClick={() => { setSelected(record); setEditing(false); }}><strong>{record.title}</strong><span>{record.status === "retracted" ? t("Đã quên") : record.pinned ? t("Đã ghim") : t("Đang dùng")} · {record.category}</span><p>{record.content.slice(0, 160)}</p></button>)}{snapshot && !records.length && <p>{t("Chưa có memory phù hợp.")}</p>}</div>
      <div className="memory-detail">
        {editing ? <form onSubmit={(e) => { e.preventDefault(); void save(); }}><h2>{selected ? t("Sửa memory") : t("Memory mới")}</h2>
          <label htmlFor="memory-title">{t("Tiêu đề")}</label><input id="memory-title" value={title} onChange={(e) => setTitle(e.target.value)} maxLength={160} required disabled={pending} />
          <label htmlFor="memory-category">{t("Loại")}</label><select id="memory-category" value={category} onChange={(e) => setCategory(e.target.value)} disabled={pending}><option value="personal">{t("Cá nhân")}</option><option value="preference">{t("Sở thích")}</option><option value="work">{t("Công việc / quyết định")}</option>{!["personal", "preference", "work"].includes(category) && <option value={category}>{category}</option>}</select>
          <label htmlFor="memory-content">{t("Nội dung hiện tại")}</label><textarea id="memory-content" value={content} onChange={(e) => setContent(e.target.value)} maxLength={12000} rows={7} required disabled={pending} />
          {selected && current?.revision !== selected.revision && <p role="status">{t("Note đã thay đổi ngoài trình sửa. Bản nhập của bạn được giữ; tải lại trước khi lưu.")}</p>}
          <div className="vault-controls"><button className="primary-button" disabled={!canWrite || !title.trim() || !content.trim() || (!!selected && current?.revision !== selected.revision)}>{t("Lưu memory")}</button><button type="button" className="secondary-button" disabled={pending} onClick={() => setEditing(false)}>{t("Hủy")}</button></div>
        </form> : detail ? <article><h2>{detail.title}</h2><small>{detail.path}</small><p className="memory-content">{detail.content}</p><small>{t("Cập nhật {0} · ", formatDate(detail.updatedAt))}{detail.status === "active" ? t("Đang dùng") : t("Đã quên")}</small><div className="vault-controls"><button className="secondary-button" disabled={!canWrite} onClick={() => open(detail)}>{t("Sửa")}</button><button className="secondary-button" disabled={!canWrite || detail.status !== "active"} onClick={() => void changeRecord(detail, { pinned: !detail.pinned })}>{detail.pinned ? t("Bỏ ghim") : "Ghim"}</button><button className="secondary-button" disabled={!canWrite || detail.status !== "active"} onClick={() => void changeRecord(detail, { status: "retracted" })}>{t("Quên")}</button></div>
          <h3>{t("Nguồn")}</h3>{detail.sources.length ? detail.sources.map((source, i) => <blockquote key={i}><p>{source.quote}</p><small>{t("Phiên {0} · tin ", source.sessionId)}{source.messageId}</small></blockquote>) : <p>{t("Người dùng thêm hoặc chỉnh sửa trực tiếp.")}</p>}
          <details><summary>{t("Lịch sử ({0})", detail.history.length)}</summary>{detail.history.map((entry, i) => <article className="memory-history" key={i}><strong>{entry.title}</strong><small>{formatDate(entry.updatedAt)} · {entry.status}</small><p>{entry.content}</p></article>)}</details>
        </article> : <p>{t("Chọn một memory để xem nội dung, nguồn và lịch sử.")}</p>}
      </div>
    </div>
    {!!snapshot?.jobs.length && <details className="memory-jobs"><summary>{t("Tự ghi nhớ ({0} đang chờ / cần xem)", snapshot.jobs.filter((job) => !["completed", "cancelled", "obsolete"].includes(job.status)).length)}</summary>{snapshot.jobs.map((job) => <div className="memory-job" key={job.id}><p>{({ pending: t("Đang chờ"), running: t("Đang trích xuất"), completed: t("Hoàn tất"), failed: t("Lỗi"), cancelled: t("Đã dừng"), obsolete: t("Không còn áp dụng") } as Record<string, string>)[job.status] ?? job.status}{t(" · {0} · {1} thay đổi", job.model, job.changedCount)}</p><small>{t("Phiên {0} · ", job.sessionId)}{formatDate(job.createdAt)}</small>{job.error && <p>{job.error}</p>}{job.status === "failed" && <button className="secondary-button" disabled={!canWrite || !settings?.autoMemory} onClick={() => void run(() => core.retryMemoryJob(job.id))}>{t("Thử lại")}</button>}</div>)}</details>}
  </section>;
}

function PageHeading({
  title,
  description,
  action,
}: {
  title: string;
  description: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="page-heading">
      <div>
        <h1>{title}</h1>
        <p>{description}</p>
      </div>
      {action}
    </div>
  );
}

/** Display name of a model provider (`harness_core::providers::PROVIDERS`). */
function providerName(id: string) {
  return ({ opencode: "OpenCode Zen", openai: "OpenAI API", openrouter: "OpenRouter", "local-server": t("Máy chủ trên máy này"), "remote-server": t("Máy chủ khác") } as Record<string, string>)[id] ?? id;
}
