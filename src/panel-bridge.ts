// What the chat tells plugin panels (src-tauri/src/panels.rs, PluginPanels.tsx): the turns as
// they stream and the cues (`[happy]`) the model writes. Cues are taken out of the shown text.

export type PanelInfo = { id: string; title: string; cues: string[]; languages: string[]; url: string; character?: { extensions: string[]; sample: boolean } | null };
export type PanelEvent =
  | { type: "turn"; phase: "start" | "delta" | "end"; sessionId: string; text?: string }
  | { type: "cue"; sessionId: string; cue: string }
  | { type: "code"; panel: string };

let words = new Set<string>();
const listeners = new Set<(event: PanelEvent) => void>();
/** Per run: how much of its text was already scanned for cues. */
const scanned = new Map<string, number>();

const CUE = /\[([a-z][a-z0-9_]{0,23})\] ?/g;
/** A cue still being written at the end of a streaming answer (`[hap`). */
const PARTIAL = /\[[a-z0-9_]{0,24}$/;

/** The cue words of every enabled panel: these are hidden in answers even after a panel closes. */
export function setCueWords(list: Iterable<string>) {
  words = new Set(list);
}

/** `text` without the known cues; while `live`, a cue still being written is hidden too. */
export function stripCues(text: string, live = false): string {
  if (!words.size || !text.includes("[")) return text;
  const clean = text.replace(CUE, (match, word: string) => words.has(word) ? "" : match);
  return live ? clean.replace(PARTIAL, "") : clean;
}

/** Which panel shows a code block language (`mermaid`), and what opens that panel. */
let viewers = new Map<string, PanelInfo>();
let openPanel: (id: string) => void = () => undefined;
const viewerListeners = new Set<() => void>();
/** A block waiting for its panel: a panel just opened is not ready to take it yet. */
const waiting = new Map<string, { language: string; code: string }>();

export function setCodeViewers(panels: PanelInfo[], open: (id: string) => void) {
  viewers = new Map(panels.flatMap((panel) => panel.languages.map((language) => [language, panel] as const)));
  openPanel = open;
  for (const listener of viewerListeners) listener();
}

export function onCodeViewers(listener: () => void) {
  viewerListeners.add(listener);
  return () => { viewerListeners.delete(listener); };
}

/** The title of the panel that shows `language`, if a plugin has one. */
export const codeViewer = (language: string): string | undefined => viewers.get(language)?.title;

/** Opens the panel for `language` with this code. */
export function showCode(language: string, code: string) {
  const panel = viewers.get(language);
  if (!panel) return;
  waiting.set(panel.id, { language, code });
  openPanel(panel.id);
  publish({ type: "code", panel: panel.id });
}

export function takeCode(panel: string) {
  const code = waiting.get(panel);
  waiting.delete(panel);
  return code;
}

export function subscribe(listener: (event: PanelEvent) => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function publish(event: PanelEvent) {
  for (const listener of listeners) listener(event);
}

/** A run started: its text is scanned from the beginning. */
export function turnStarted(sessionId: string, runId: string) {
  scanned.set(runId, 0);
  publish({ type: "turn", phase: "start", sessionId });
}

/** The answer of `runId` is now `text`: new cues go out, then the new shown text. */
export function turnText(sessionId: string, runId: string, text: string, previous: string) {
  if (!listeners.size) return;
  let from = scanned.get(runId) ?? 0;
  if (from > text.length) from = 0; // the answer was reset
  // Only whole cues: a `[` near the end may still be growing.
  const open = text.lastIndexOf("[");
  const until = open >= from && !text.slice(open).includes("]") ? open : text.length;
  for (const match of text.slice(from, until).matchAll(CUE)) {
    if (words.has(match[1])) publish({ type: "cue", sessionId, cue: match[1] });
  }
  scanned.set(runId, until);
  const shown = stripCues(text, true);
  const before = stripCues(previous, true);
  const delta = shown.startsWith(before) ? shown.slice(before.length) : shown;
  if (delta) publish({ type: "turn", phase: "delta", sessionId, text: delta });
}

export function turnEnded(sessionId: string, runId: string) {
  scanned.delete(runId);
  publish({ type: "turn", phase: "end", sessionId });
}
