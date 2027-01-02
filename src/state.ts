import { t } from "./i18n.ts";

export type Page = "chat" | "memory" | "plugins" | "cookbook" | "characters" | "settings";
export type ChatMetrics = {
  outputTokens?: number;
  promptTokens?: number;
  evalDurationMs?: number;
  totalDurationMs?: number;
  tokensPerSecond?: number;
  /** Streamed-chunk estimates per phase (≈ tokens). */
  thinkingTokens?: number;
  answerTokens?: number;
  /** Output limit granted so far; grows by one run's limit on each "Tiếp tục". */
  outputLimit?: number;
};
/** One tool call made in agent mode, with the user's approval state for risky tools. */
export type AgentStep = {
  id: string;
  tool: string;
  title: string;
  args?: Record<string, string>;
  status: "waiting" | "running" | "done" | "denied" | "error";
  output?: string;
  approvalId?: string;
  /** While an MCP tool waits: every argument it gets, and a warning about private values. */
  review?: { args: string; warning: string | null };
  /** Denied because nobody answered the approval in time. */
  expired?: boolean;
};
export type Message = {
  id: string;
  role: "user" | "assistant";
  text: string;
  source?: "user" | "model" | "ui_preview";
  runId?: string;
  /** "truncated": stopped at the output limit; can be continued. */
  status?: "running" | "completed" | "truncated" | "cancelled" | "failed" | "interrupted";
  sources?: { path: string; title: string; excerpt: string; memoryId?: string; revision?: string }[];
  model?: string;
  thinking?: string;
  metrics?: ChatMetrics;
  error?: string;
  steps?: AgentStep[];
  /** Images sent with a user message (stored by the runtime; fetched with core.messageImage). */
  images?: number;
  /** Local copies of those images while the message was just sent (not saved). */
  imageUrls?: string[];
  /** The request this turn sent to an online model is kept (core.sentRequest). */
  sent?: boolean;
};
/** All run settings of one session: context window plus every inference parameter. */
export type SessionConfig = import("./core").InferenceSettings & { contextSize: number };
export type Session = {
  id: string;
  title: string;
  created: string;
  messages: Message[];
  config?: SessionConfig;
  /** Summary of older turns (compaction) and the id of the last message it covers. */
  summary?: string;
  summaryUntil?: string;
};
export type Note = {
  id: string;
  title: string;
  content: string;
  updated: string;
};
export type Activity = { id: string; text: string; time: string };
export type Preferences = {
  theme: "light" | "dark";
  provider: string;
  model: string;
};
export type State = {
  sessions: Session[];
  active: string;
  notes: Note[];
  activities: Activity[];
  preferences: Preferences;
};
export const STORAGE_KEY = "lim-harness-ui-v1";
export const newSession = (): Session => ({
  id: crypto.randomUUID(),
  title: "Phiên mới",
  created: new Date().toISOString(),
  messages: [],
});
export function initialState(): State {
  const session = newSession();
  return {
    sessions: [session],
    active: session.id,
    notes: [],
    activities: [],
    preferences: { theme: "dark", provider: "", model: "" },
  };
}
/** What is kept in the browser's plain storage. In the app, chats live only in its encrypted
 *  database: a copy here stays readable on disk, and came back after "delete all data". */
export function storedState(state: State, native: boolean): State {
  return native ? { ...state, sessions: [{ ...newSession(), id: state.active }] } : state;
}
export function readState(): { state: State; error: string } {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return { state: initialState(), error: "" };
    const data = JSON.parse(raw);
    const validString = (v: unknown) => typeof v === "string";
    const validDate = (v: unknown) =>
      typeof v === "string" && Number.isFinite(Date.parse(v));
    if (
      !data ||
      !Array.isArray(data.sessions) ||
      !data.sessions.length ||
      !data.sessions.every(
        (s: Session) =>
          s &&
          validString(s.id) &&
          validString(s.title) &&
          validDate(s.created) &&
          Array.isArray(s.messages) &&
          s.messages.every(
            (m) =>
              m &&
              validString(m.id) &&
              validString(m.text) &&
              ["user", "assistant"].includes(m.role),
          ),
      ) ||
      !data.sessions.some((s: Session) => s.id === data.active) ||
      !Array.isArray(data.notes) ||
      !data.notes.every(
        (n: Note) =>
          n &&
          validString(n.id) &&
          validString(n.title) &&
          validString(n.content) &&
          validDate(n.updated),
      ) ||
      !Array.isArray(data.activities) ||
      !data.activities.every(
        (a: Activity) =>
          a && validString(a.id) && validString(a.text) && validDate(a.time),
      ) ||
      !data.preferences ||
      !["light", "dark"].includes(data.preferences.theme) ||
      !validString(data.preferences.provider) ||
      !validString(data.preferences.model)
    )
      throw new Error("invalid state");
    // Older saves carry the removed sample "modules" list; drop it instead of rejecting the save.
    const { theme, provider, model } = data.preferences;
    return { state: { ...data, preferences: { theme, provider, model } }, error: "" };
  } catch {
    return {
      state: initialState(),
      error:
        t("Không đọc được dữ liệu cục bộ. Bạn vẫn có thể thử giao diện; dữ liệu cũ chưa bị ghi đè."),
    };
  }
}
