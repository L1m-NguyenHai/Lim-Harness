// Follows one answer. The answer lives on the server; this side may lose the connection at any
// time and asks again from the number after the last event it saw.
import { sseParser } from "./sse.ts";
import type { Message, RunEvent, Source } from "./types.ts";

export type Run = {
  /** Number of the last event taken in; -1 before the first. */
  last: number;
  phase: "connecting" | "queued" | "started" | "thinking" | "search" | "read" | "answering";
  position: number;
  steps: { kind: "search" | "read"; text: string }[];
  text: string;
  sources: Source[];
  message?: Message;
  error?: { code: string; message: string };
};

export const newRun = (): Run => ({ last: -1, phase: "connecting", position: 0, steps: [], text: "", sources: [] });
export const ended = (run: Run) => Boolean(run.message || run.error);

/** Takes in one event. An event seen before (sent again after a reconnect) changes nothing. */
export function applyEvent(run: Run, id: number | null, data: string): Run {
  const number = id ?? run.last + 1;
  if (number <= run.last || ended(run)) return run;
  const next = { ...run, last: number };
  let event: RunEvent;
  try { event = JSON.parse(data); } catch { return next; }
  switch (event.type) {
    case "queued": return { ...next, phase: "queued", position: event.position };
    case "started": return { ...next, phase: "started" };
    case "thinking": return { ...next, phase: "thinking" };
    case "step": return { ...next, phase: event.kind, steps: [...run.steps, { kind: event.kind, text: event.text }] };
    case "delta": return { ...next, phase: "answering", text: run.text + event.text };
    case "sources": return { ...next, sources: event.items };
    case "done": return { ...next, message: event.message };
    case "failed": return { ...next, error: event.error };
    default: return next; // an event type of a newer server
  }
}

/** Puts a finished message in the list, in place of an unfinished or older copy of it. */
export function withMessage(messages: Message[], message: Message): Message[] {
  const at = messages.findIndex((item) => item.id === message.id);
  if (at >= 0) return messages.map((item, index) => index === at ? message : item);
  return [...messages, message];
}

/** While an answer runs, its events are replayed from the start, so the stored half is left out. */
export const settled = (messages: Message[], run: string | null) =>
  run ? messages.filter((message) => message.status !== "running") : messages;

type Failure = { code?: string; retryAfter?: number };
export type FollowOptions = {
  open: (path: string, signal: AbortSignal) => Promise<Response>;
  /** Calls back when the phone wakes or the network returns. Gives the way to stop listening. */
  onWake: (wake: () => void) => () => void;
  onChange: (run: Run) => void;
  /** false while the connection is lost for longer than a moment. */
  onLink: (connected: boolean) => void;
  signal: AbortSignal;
  /** The server writes something at least every 15 s; silence for this long means a dead connection. */
  quietMs?: number;
  waitMs?: (failures: number) => number;
};

/** Resolves with the finished run, or null when the server no longer knows it. */
export async function followRun(id: string, options: FollowOptions): Promise<Run | null> {
  const { open, onWake, onChange, onLink, signal, quietMs = 40_000 } = options;
  const waitMs = options.waitMs ?? ((failures) => Math.min(10_000, 400 * 2 ** failures));
  let run = newRun();
  let failures = 0;
  for (;;) {
    signal.throwIfAborted();
    const link = new AbortController();
    const cut = () => link.abort();
    let woken = false;
    let quiet = setTimeout(cut, quietMs);
    const stopListening = onWake(() => { woken = true; cut(); });
    signal.addEventListener("abort", cut);
    let retryAfter = 0;
    try {
      const response = await open(`/api/runs/${encodeURIComponent(id)}/events?from=${run.last + 1}`, link.signal);
      const parse = sseParser();
      const reader = response.body!.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        clearTimeout(quiet);
        quiet = setTimeout(cut, quietMs);
        onLink(true);
        const before = run;
        for (const event of parse(value)) run = applyEvent(run, event.id, event.data);
        if (run === before) continue;
        failures = 0;
        onChange(run);
        if (ended(run)) { cut(); return run; }
      }
    } catch (error) {
      signal.throwIfAborted();
      const { code, retryAfter: seconds } = error as Failure;
      if (code === "not_found") return null;
      if (code === "signed_out" || code === "forbidden" || code === "bad_request") throw error;
      retryAfter = (seconds ?? 0) * 1000;
    } finally {
      clearTimeout(quiet);
      stopListening();
      signal.removeEventListener("abort", cut);
    }
    signal.throwIfAborted();
    if (woken) continue;
    if (++failures > 1) onLink(false);
    await new Promise<void>((resolve) => {
      const go = () => { clearTimeout(timer); stop(); signal.removeEventListener("abort", go); resolve(); };
      const timer = setTimeout(go, Math.max(retryAfter, waitMs(failures - 1)));
      const stop = onWake(go);
      signal.addEventListener("abort", go);
    });
  }
}
