// Calls to /api. Errors carry the contract's code; the text shown is chosen from it in i18n.ts.
import type { ErrorCode } from "./types.ts";

export class ApiError extends Error {
  code: ErrorCode | "offline";
  /** Seconds to wait, from Retry-After. */
  retryAfter: number;
  constructor(code: ErrorCode | "offline", message = "", retryAfter = 0) {
    super(message);
    this.code = code;
    this.retryAfter = retryAfter;
  }
}

const byStatus: Record<number, ErrorCode> = {
  400: "bad_request", 401: "signed_out", 403: "forbidden", 404: "not_found", 409: "busy", 413: "too_large", 429: "too_many",
  502: "upstream", 503: "upstream", 504: "upstream",
};

let signedOut = () => {};
/** The one place that hears that the session ended, whichever call found out. */
export const onSignedOut = (handler: () => void) => { signedOut = handler; };

export async function open(path: string, signal: AbortSignal, method = "GET", body?: unknown): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(path, {
      method,
      signal,
      cache: "no-store",
      credentials: "same-origin",
      redirect: "error",
      headers: {
        ...(method === "GET" ? {} : { "X-Open-Harness": "1" }),
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError("offline");
  }
  if (response.ok) return response;
  let error: { code?: ErrorCode; message?: string } = {};
  try { error = (await response.json()).error ?? {}; } catch { /* not JSON: a proxy answered */ }
  const wait = Number(response.headers.get("Retry-After"));
  const failure = new ApiError(error.code ?? byStatus[response.status] ?? "internal", error.message, Number.isFinite(wait) ? wait : 0);
  if (failure.code === "signed_out") signedOut();
  throw failure;
}

export async function call<T = void>(method: string, path: string, body?: unknown, seconds = 30): Promise<T> {
  const response = await open(path, AbortSignal.timeout(seconds * 1000), method, body);
  if (response.status === 204) return undefined as T;
  try { return await response.json(); } catch { throw new ApiError("offline"); }
}

/** "iPhone, Safari": what the person sees in their list of devices. */
export function deviceName(agent = navigator.userAgent, touch = navigator.maxTouchPoints): string {
  const system = /iPhone/.test(agent) ? "iPhone" : /iPad/.test(agent) || (/Macintosh/.test(agent) && touch > 1) ? "iPad"
    : /Android/.test(agent) ? "Android" : /Windows/.test(agent) ? "Windows" : /Macintosh/.test(agent) ? "Mac" : /Linux/.test(agent) ? "Linux" : "";
  const browser = /Edg/.test(agent) ? "Edge" : /SamsungBrowser/.test(agent) ? "Samsung Internet" : /OPR/.test(agent) ? "Opera"
    : /Firefox|FxiOS/.test(agent) ? "Firefox" : /Chrome|CriOS/.test(agent) ? "Chrome" : /Safari/.test(agent) ? "Safari" : "";
  return [system, browser].filter(Boolean).join(", ") || "Web";
}

/** Runs `wake` when the page is shown again after a pause or the network returns. */
export function onWake(wake: () => void): () => void {
  let hidden = document.hidden ? Date.now() : 0;
  const seen = () => {
    if (document.hidden) hidden = Date.now();
    // A quick look at another app does not break the connection.
    else if (hidden && Date.now() - hidden > 2000) { hidden = 0; wake(); }
  };
  const restored = (event: PageTransitionEvent) => { if (event.persisted) wake(); };
  document.addEventListener("visibilitychange", seen);
  addEventListener("online", wake);
  addEventListener("pageshow", restored);
  return () => {
    document.removeEventListener("visibilitychange", seen);
    removeEventListener("online", wake);
    removeEventListener("pageshow", restored);
  };
}
