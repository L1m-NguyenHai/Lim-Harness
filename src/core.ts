import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Message, Session } from "./state";

export const native = isTauri();
export const CONTEXT_SIZES = [4096, 8192, 16384, 32768, 65536, 131072];
export type VaultHit = { path: string; title: string; excerpt: string; memoryId?: string; revision?: string };
export type MemorySettings = { enabled: boolean; useMemory: boolean; autoMemory: boolean };
export type MemorySource = { sessionId: string; messageId: string; quote: string };
export type MemoryRecord = {
  id: string; path: string; revision: string; title: string; category: string;
  status: "active" | "retracted"; pinned: boolean; createdAt: string; updatedAt: string;
  content: string; sources: MemorySource[]; history: MemoryHistory[];
};
export type MemoryHistory = { title: string; category: string; content: string; status: string; pinned: boolean; updatedAt: string; sources: MemorySource[] };
export type MemoryJob = { id: string; sessionId: string; model: string; status: string; error: string | null; changedCount: number; createdAt: string };
export type MemoryStoreKind = "obsidian" | "database" | "none";
export type MemorySnapshot = { settings: MemorySettings; records: MemoryRecord[]; diagnostics: string[]; truncated: boolean; jobs: MemoryJob[]; store: MemoryStoreKind };
/** Which memory store the app uses: choice "" = automatic (vault if connected, else app database). */
export type MemoryStoreStatus = { choice: "" | "obsidian" | "database"; active: MemoryStoreKind; vault: string; databasePath: string; obsidianCount: number | null; databaseCount: number | null };
export type DbColumn = { name: string; type: string; notNull: boolean; primaryKey: boolean };
export type DbForeignKey = { column: string; table: string; to: string };
export type DbTable = { name: string; columns: DbColumn[]; foreignKeys: DbForeignKey[]; indexes: string[]; rows: number };
export type DatabaseSchema = { path: string; encrypted: boolean; tables: DbTable[] };
export type VaultSearchResult = {
  hits: VaultHit[];
  scannedFiles: number;
  skippedFiles: number;
  truncated: boolean;
};
export type InferenceSettings = { systemPrompt: string; temperature: number; topP: number; topK: number; repeatPenalty: number; numPredict: number; seed: number | null; autoCompact: boolean; agentMode: boolean; codeMode: boolean; webSearch: boolean; agentWorkspace: string; agent: string };
/** An agent of the mode select (src-tauri/src/agent/agents.rs): the app's own, a plugin's or the project folder's. */
export type AgentOption = { id: string; name: string; description: string; base: "chat" | "agent" | "code"; plugin: string | null; project?: boolean };
/** The app's own agents, until the native side lists them with the plugins' agents. */
export const builtinAgents: AgentOption[] = [
  { id: "chat", name: "Chat", description: "", base: "chat", plugin: null },
  { id: "agent", name: "Agent", description: "", base: "agent", plugin: null },
  { id: "code", name: "Code", description: "", base: "code", plugin: null },
];
export type RunUsage = { thinkingTokens: number; answerTokens: number; budget: number };
export const defaultInference: InferenceSettings = {
  systemPrompt: "You are a helpful assistant.",
  temperature: 0.7, topP: 0.9, topK: 40, repeatPenalty: 1.1, numPredict: 2048, seed: null, autoCompact: true, agentMode: false, codeMode: false, webSearch: false, agentWorkspace: "", agent: "",

};
export type Snapshot = { sessions: Session[]; model: string; vaultPath: string; contextSize: number; inferenceSettings: InferenceSettings };
export type ChatGptModel = { slug: string; display_name: string; reasoning_efforts: string[] };
/** A model of OpenCode Zen, OpenAI API, OpenRouter or the user's own server: `id` is `<provider>:<model>`. */
export type ProviderModel = { id: string; name: string; provider: string; free: boolean; tools: boolean };
/** Whether what is sent to `model` leaves this machine and is masked first (`harness_privacy::is_online`). */
export const leavesMachine = (model: ProviderModel) => model.provider !== "local-server" || /[:-]cloud$/i.test(model.id);
export type CloudSend = { cloudApprovalId: string; reasoningEffort?: string };
export type RunEvent = {
  type: "started" | "text_delta" | "text_reset" | "thinking_delta" | "metrics" | "memory_sources" | "usage" | "compacting" | "compacted" | "notice" | "agent_step" | "completed" | "truncated" | "cancelled" | "failed";
  sessionId: string;
  runId: string;
  sequence: number;
  delta?: string;
  /** text_reset: the answer text so far, replacing what was streamed. */
  text?: string;
  error?: string;
  message?: Message;
  userMessage?: Message;
  sources?: VaultHit[];
  metrics?: import("./state").ChatMetrics;
  usage?: RunUsage;
  notice?: string;
  step?: import("./state").AgentStep;
  count?: number;
  truncated?: boolean;
  skippedFiles?: number;
};
/** A command left running by the code agent. */
export type BackgroundJob = { id: string; command: string; folder: string; seconds: number; output: string };

export const core = {
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  /** The snapshot when the CLI (or another program) changed the shared chats, else null. */
  changedSnapshot: () => invoke<Snapshot | null>("get_changed_snapshot"),
  importSessions: (sessions: Session[]) => invoke<void>("import_sessions", { sessions }),
  createSession: () => invoke<Session>("create_session"),
  deleteSession: (sessionId: string) => invoke<Session | null>("delete_session", { sessionId }),
  /** Summarize older turns now; returns how many messages were folded. */
  compactSession: (sessionId: string, model: string) => invoke<number>("compact_session", { sessionId, model }),
  /** The model's trained context length from Ollama metadata, if known. */
  modelContext: (model: string) => invoke<number | null>("model_context", { model }),
  setSessionConfig: (sessionId: string, config: import("./state").SessionConfig) => invoke<void>("set_session_config", { sessionId, config }),
  /** Text of a PDF/DOCX file attached in the composer (src-tauri/src/documents.rs). */
  extractDocument: (bytes: Uint8Array, kind: "pdf" | "docx") =>
    invoke<string>("extract_document", bytes, { headers: { "x-document-kind": kind } }),
  agents: (folder: string) => invoke<AgentOption[]>("agent_list", { folder }),
  models: () => invoke<string[]>("list_models"),
  runningModels: () => invoke<string[]>("list_running_models"),
  chatGptModels: () => invoke<ChatGptModel[]>("chatgpt_models"),
  providerModels: () => invoke<{ models: ProviderModel[]; errors: string[] }>("provider_models"),
  /** A vision model on this machine reads images for an online model, which only gets the text. */
  readImages: (images: string[]) => invoke<{ text: string; model: string }>("read_images", { images }),
  /** What an online model would receive of this message. */
  onlinePreview: (session: string, text: string) => invoke<{ text: string; masked: Record<string, number>; ner: boolean }>("online_preview", { session, text }),
  chatGptPreview: (session: string, model: string, text: string, effort?: string) =>
    invoke<{ approvalId: string; text: string; masked: Record<string, number> }>("chatgpt_preview", { session, model, text, effort }),
  /** What an answer's turn sent to its online model; null when it is no longer kept. */
  sentRequest: (runId: string) => invoke<import("./sent").SentRequest | null>("sent_request", { runId }),
  setModel: (model: string) => invoke<void>("set_model", { model }),
  setContext: (contextSize: number) => invoke<void>("set_context_size", { contextSize }),
  setInference: (settings: InferenceSettings, contextSize: number) => invoke<void>("set_inference_settings", { settings, contextSize }),
  /** Largest message (UTF-8 bytes) a turn with these settings can keep, tool instructions included. */
  messageLimit: (settings: InferenceSettings, contextSize: number) => invoke<{ bytes: number; room: number }>("message_limit", { settings, contextSize }),
  setVault: (path: string) => invoke<string>("set_vault", { path }),
  initializeMemoryVault: () => invoke<string>("initialize_memory_vault"),
  openMemoryObsidian: () => invoke<string>("open_memory_obsidian"),
  obsidianStatus: () => invoke<ObsidianStatus>("obsidian_status"),
  installObsidian: () => invoke<void>("install_obsidian"),
  launchObsidian: () => invoke<void>("launch_obsidian"),
  searchMemory: (query: string) => invoke<VaultSearchResult>("search_memory", { query }),
  memorySnapshot: () => invoke<MemorySnapshot>("get_memory_snapshot"),
  memoryStoreStatus: () => invoke<MemoryStoreStatus>("memory_store_status"),
  setMemoryStore: (choice: MemoryStoreStatus["choice"]) => invoke<MemoryStoreStatus>("set_memory_store", { choice }),
  copyMemories: (to: "obsidian" | "database") => invoke<{ copied: number; skipped: number }>("copy_memories", { to }),
  databaseSchema: () => invoke<DatabaseSchema>("database_schema"),
  /** Deletes sessions, messages and DB memories after backing the file up; returns the backup path. */
  resetDatabase: (keepBackup: boolean) => invoke<string | null>("reset_database", { keepBackup }),
  configureMemory: (settings: MemorySettings) => invoke<MemorySettings>("configure_memory", { settings }),
  createMemory: (input: Pick<MemoryRecord, "title" | "category" | "content">) => invoke<MemoryRecord>("create_memory", { input }),
  updateMemory: (input: Pick<MemoryRecord, "id" | "revision" | "title" | "category" | "content" | "pinned" | "status">) => invoke<MemoryRecord>("update_memory", { input }),
  retryMemoryJob: (id: string) => invoke<void>("retry_memory_job", { id }),
  /** `images`: data URLs of images sent with the message (vision models only). */
  start: (sessionId: string, text: string, model: string, receive: (event: RunEvent) => void, cloud?: CloudSend, images?: string[]) => {
    const onEvent = new Channel<RunEvent>();
    onEvent.onmessage = receive;
    return invoke<string>("start_turn", { sessionId, text, model, onEvent, images, ...cloud });
  },
  /** One image of a sent message, as a data URL. */
  messageImage: (messageId: string, index: number) => invoke<string>("message_image", { messageId, index }),
  /** Continues an answer that stopped at the output limit, in a new run with a fresh budget. */
  /** Answer an agent step that waits for Allow/Deny. */
  resolveApproval: (approvalId: string, allow: boolean) => invoke<boolean>("resolve_approval", { approvalId, allow }),
  /** Answer a question of the model (ask_user); null lets it decide. */
  answerQuestion: (questionId: string, answer: string | null) => invoke<boolean>("answer_question", { questionId, answer }),
  backgroundJobs: () => invoke<BackgroundJob[]>("background_jobs"),
  stopBackground: (id: string) => invoke<void>("background_stop", { id }),
  continueTurn: (sessionId: string, messageId: string, model: string, receive: (event: RunEvent) => void) => {
    const onEvent = new Channel<RunEvent>();
    onEvent.onmessage = receive;
    return invoke<string>("continue_turn", { sessionId, messageId, model, onEvent });
  },
  cancel: (sessionId: string, runId: string) => invoke<boolean>("cancel_turn", { sessionId, runId }),
};

export type BrowserTab = { id: number; title: string; url: string; loading: boolean };
export type BrowserState = { tabs: BrowserTab[]; active: number | null };
type Rect = { x: number; y: number; width: number; height: number };
/** In-app browser (src-tauri/src/browser.rs): native tabs placed over the browser panel. */
export const browser = {
  state: () => invoke<BrowserState>("browser_state"),
  setBounds: (bounds: Rect, visible: boolean) => invoke<void>("browser_set_bounds", { bounds, visible }),
  open: (url: string, newTab: boolean) => invoke<void>("browser_open", { url, newTab }),
  nav: (action: "back" | "forward" | "reload") => invoke<void>("browser_nav", { action }),
  select: (id: number) => invoke<void>("browser_select", { id }),
  close: (id: number) => invoke<void>("browser_close", { id }),
  focusMain: () => invoke<void>("browser_focus_main"),
  listen: (handler: (state: BrowserState & { reveal: boolean }) => void) => listen<BrowserState & { reveal: boolean }>("browser-state", (event) => handler(event.payload)),
};

export type SearxngStatus = { installed: boolean; running: boolean; installing: boolean; git: boolean; python: boolean };
export type AgentSetupStatus = { decisionModel: string; decisionInstalled: boolean | null; embedModel: string; embedInstalled: boolean | null; ollama: boolean; ollamaInstaller: boolean; searxng: SearxngStatus };
export type SearxngEvent = { type: "log" | "done" | "failed"; line?: string; error?: string; start?: string };
/** What Agent mode needs besides the chat model: the decision model and the local SearXNG. */
export const agentSetup = {
  status: () => invoke<AgentSetupStatus>("agent_setup_status"),
  installOllama: () => invoke<void>("install_ollama"),
  startSearxng: () => invoke<void>("start_searxng"),
  installSearxng: (receive: (event: SearxngEvent) => void) => {
    const onEvent = new Channel<SearxngEvent>();
    onEvent.onmessage = receive;
    return invoke<void>("install_searxng", { onEvent });
  },
};

/** The Obsidian app on this computer (Settings → Bộ nhớ Obsidian). */
export type ObsidianStatus = { installed: boolean; path: string | null; opened: boolean; installer: boolean };
