// Open Harness Plugin API v1: types for plugin authors.
// Reference from main.js with:  /// <reference path="harness-plugin.d.ts" />  and  // @ts-check
// Source of truth: crates/harness-plugins (runtime.rs host prelude, http.rs, oauth.rs, lib.rs).
//
// Plugins run as ES modules in a QuickJS sandbox: no Node, no filesystem, no process.
// Every host call is synchronous and fails (throws Error) when plugin.json does not grant
// the matching permission. One call to an export may run for 60 s of script time; time spent
// waiting on host calls does not count. Memory limit: 64 MB.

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
  /** Opens an HTTPS URL in the system browser (the CLI prints it). */
  openUrl(url: string): void;
  /** One line (≤ 500 characters) to the plugin's log. */
  log(message: unknown): void;
  uuid(): string;
  /** URL-encodes fields for an x-www-form-urlencoded body; null/undefined are skipped. */
  form(fields: Record<string, string | number | boolean | null | undefined>): string;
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
/** Runs one of the `tools` in plugin.json. */
type ToolExport = (name: string, args: Record<string, any>, ctx: PluginContext) => ToolResult | Promise<ToolResult>;
