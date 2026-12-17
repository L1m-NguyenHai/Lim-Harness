// Open Harness Plugin API v1: types for plugin authors.
// Reference from main.js with:  /// <reference path="harness-plugin.d.ts" />  and  // @ts-check
// Source of truth: crates/harness-plugins (runtime.rs host prelude, http.rs, oauth.rs, lib.rs).
//
// Plugins run as ES modules in a QuickJS sandbox: no Node, no filesystem, no process.
// Every host call is synchronous and fails (throws Error) when plugin.json does not grant
// the matching permission. One call to an export may run for 60 s of script time; time spent
// waiting on host calls does not count. Memory limit: 64 MB.
//
// A listener (`export function listen(ctx)`, declared by `listener` in plugin.json) has no
// total limit: it runs until it returns, throws or sees a stop request, as long as it calls the
// host at least every 15 s (host.ws.recv and host.sleep wait at most 10 s, so a loop around
// them is fine). A loop that never calls the host is cut off.

/** Where the call comes from. */
interface PluginContext {
  /** Chat session id, or null outside a chat (settings, CLI command). */
  session: string | null;
  /** Workspace folder of the CLI or the desktop session, or null. */
  workspace: string | null;
  surface: "desktop" | "cli";
}

interface HttpRequest {
  /** GET by default. */
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | string;
  headers?: Record<string, string>;
  /** Request body as text (≤ 256 KB). Use JSON.stringify or host.form. */
  body?: string;
  /** Read at most this many bytes (≤ 512 KB). */
  maxBytes?: number;
  /** Keep the first maxBytes instead of failing on a larger response. */
  truncate?: boolean;
  /** Turn non-2xx answers into readable errors (host.http.json always does). */
  check?: boolean;
  /** The request changes something: never retried; unclear failures say so. */
  write?: boolean;
}

interface HttpResponse {
  status: number;
  ok: boolean;
  headers: Record<string, string>;
  body: string;
}

interface PkceOptions {
  authorizeUrl: string;
  tokenUrl: string;
  clientId: string;
  clientSecret?: string;
  /** Extra authorize query parameters (scope, prompt…). */
  params?: Record<string, string>;
  redirectHost?: "localhost" | "127.0.0.1";
  /** 0 picks a free port; give one when the provider needs a registered port. */
  port?: number;
  path?: string;
  /** Callback query fields to return in `extras`, e.g. "picked_file_ids". */
  keep?: string[];
}

interface PkceResult {
  status: number;
  /** The token endpoint's JSON answer (access_token, refresh_token, expires_in…). */
  tokens: Record<string, unknown>;
  extras: Record<string, string>;
}

interface Host {
  /** Needs `permissions.http` to list the URL's origin (HTTPS only). */
  http: {
    fetch(url: string, request?: HttpRequest): HttpResponse;
    /** fetch with error checking: non-2xx throws a readable Error; the body is parsed as JSON. */
    json<T = any>(url: string, request?: HttpRequest): T;
  };
  /** Needs `permissions.secrets`. Stored in the OS credential store, never in config. */
  secrets: {
    get(key: string): string | null;
    /** An empty value deletes. */
    set(key: string, value: string): void;
    delete(key: string): void;
  };
  /** Plain settings of this plugin (shown in the UI); always available. */
  config: {
    get<T = any>(key: string): T | null;
    /** undefined or null removes the key. Keys: 1–64 characters. */
    set(key: string, value: unknown): void;
    all(): Record<string, unknown>;
  };
  /** Needs `permissions.oauth`. */
  oauth: {
    /** Loopback OAuth with PKCE: opens the browser and waits for the redirect. */
    pkce(options: PkceOptions): PkceResult;
    /** Login through a relay whose URL is the setting named `setting`. */
    relayLogin(options: { setting: string; callbackPath?: string }): any;
    relayPost(options: { setting: string; path: string; body: unknown }): any;
  };
  /** Needs `permissions.llm`. Drafts with the user's local model (prompt ≤ 64 KB, system ≤ 8 KB). */
  llm: {
    draft(options: { system?: string; prompt: string }): string;
  };
  /** Needs `permissions.ws` to list the URL's origin (WSS only). Text messages only. */
  ws: {
    /** Opens a WebSocket (≤ 4 open per call, messages ≤ 4 MB) and returns its handle. */
    connect(url: string): number;
    /** Sends a text message (≤ 1 MB). */
    send(handle: number, text: string): void;
    /** Waits up to timeoutMs (≤ 10 000) for the next message. Pings are answered for you. */
    recv(handle: number, timeoutMs?: number): WsEvent;
    close(handle: number, code?: number): void;
  };
  /**
   * Needs `permissions.chat`. Answers from the user's model on someone's behalf: chat only, no
   * tools or files; masked by the privacy filter when the model runs online. The host keeps the
   * last 20 messages of each `conversation` in memory.
   */
  chat: {
    /** Blocks until the answer is ready. */
    ask(options: ChatOptions): ChatAnswer;
    /** Starts the answer on a host thread (≤ 3 at once) and returns a job id at once. */
    start(options: ChatOptions): number;
    /** `{ pending: true }` until the job ends; then the answer or `{ error }`. */
    result(job: number): ChatAnswer | { pending: true } | { error: string };
  };
  /** True once the user asked the listener to stop. */
  stopping(): boolean;
  /** Waits up to ms (≤ 10 000); returns true early when the user asked to stop. */
  sleep(ms: number): boolean;
  /** Opens an HTTPS URL in the system browser (the CLI prints it). */
  openUrl(url: string): void;
  /** One line (≤ 500 characters) to the plugin's log. */
  log(message: unknown): void;
  uuid(): string;
  /** URL-encodes fields for an x-www-form-urlencoded body; null/undefined are skipped. */
  form(fields: Record<string, string | number | boolean | null | undefined>): string;
}

type WsEvent =
  | { text: string }
  | { timeout: true }
  | { closed: true; code: number }
  /** The user asked the listener to stop: close and return. */
  | { stop: true };

interface ChatOptions {
  /** Whose history this is, e.g. a channel or thread id (1–100 characters). */
  conversation: string;
  /** The new question (≤ 8 000 characters); not needed with regenerate or reset. */
  text?: string;
  /** Drop the last answer and answer the last question again. */
  regenerate?: boolean;
  /** Forget the conversation (then answer `text`, if given). */
  reset?: boolean;
  /** Model to use; the app's model when left out. */
  model?: string;
  /** Extra instructions after the host's own (≤ 2 000 characters). */
  system?: string;
}

interface ChatAnswer {
  text: string;
  model: string;
  reset?: boolean;
}

declare const host: Readonly<Host>;

/** What a tool returns: text for the model, optionally a link shown to the user. */
type ToolResult = string | { text: string; url?: string };

/** Optional export: shown in the plugin list, e.g. { connected: true, account: "…" }. */
type StatusExport = () => Record<string, unknown> | Promise<Record<string, unknown>>;
/** Runs a button from `actions` in plugin.json; the returned text is shown. */
type ActionExport = (id: string, ctx: PluginContext) => string | void | Promise<string | void>;
/** Optional: checks a tool call before the user is asked to approve it; throw to refuse. */
type ValidateExport = (name: string, args: Record<string, any>, ctx: PluginContext) => void | Promise<void>;
/** The background part declared by `listener`; runs until it returns or the user stops it. */
type ListenExport = (ctx: PluginContext) => string | void | Promise<string | void>;
/** Runs one of the `tools` in plugin.json. */
type ToolExport = (name: string, args: Record<string, any>, ctx: PluginContext) => ToolResult | Promise<ToolResult>;
