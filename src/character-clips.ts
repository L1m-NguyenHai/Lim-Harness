// Characters (src-tauri/src/characters.rs): the cards, the clips of their feelings and which
// answer was given by which character. A clip is one picture holding every frame of a two second
// loop, drawn once by the plugin panel that plays the model (ClipStudio in Characters.tsx).

import { invoke } from "@tauri-apps/api/core";
import type { PanelInfo } from "./panel-bridge";

export type Character = { id: string; name: string; persona: string; greeting: string; panel: string | null };
export type CharacterState = { active: string | null; characters: Character[] };

export const CLIP = { size: 256, columns: 6, rows: 4 };
const MAX_CLIP = 3 * 1024 * 1024;
/** Raise it when panels draw differently, so stored clips are drawn again. */
const CLIP_FORMAT = 1;

/** The key of the character's model file in its panel. */
export const modelKey = (id: string) => `char_${id}`;

export const loadCharacters = () => invoke<CharacterState>("character_list");
export const saveCharacter = (character: Character) => invoke<CharacterState>("character_save", { character });
export const removeCharacter = (id: string) => invoke<CharacterState>("character_remove", { id });
export const selectCharacter = (id: string | null) => invoke<CharacterState>("character_select", { id });

/** The last cue of an answer: what the character feels now. `neutral` until the model writes one. */
export function feeling(text: string, cues: string[]): string {
  let last = "";
  for (const match of text.matchAll(/\[([a-z][a-z0-9_]{0,23})\]/g)) if (cues.includes(match[1])) last = match[1];
  return last || "neutral";
}

/** The picture type of a clip a panel sent, or null when it is not one: panels are not trusted. */
export function clipType(data: unknown): "image/webp" | "image/png" | null {
  if (!(data instanceof ArrayBuffer) || data.byteLength < 16 || data.byteLength > MAX_CLIP) return null;
  const head = new Uint8Array(data, 0, 12);
  const at = (from: number, text: string) => [...text].every((c, i) => head[from + i] === c.charCodeAt(0));
  if (at(0, "RIFF") && at(8, "WEBP")) return "image/webp";
  return head[0] === 0x89 && at(1, "PNG") ? "image/png" : null;
}

// Stored clips: one record per character, with what they were drawn from.
export type Clips = Record<string, string>;
type Stored = { signature: string; clips: Clips };
const known = new Map<string, Stored | null>();
const listeners = new Set<() => void>();
const changed = () => { for (const listener of listeners) listener(); };

export function onClips(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export const signature = (panel: PanelInfo) => `${CLIP_FORMAT}:${panel.id}:${panel.cues.join(",")}`;

let database: Promise<IDBDatabase> | null = null;
function open() {
  database ??= new Promise((done, fail) => {
    const request = indexedDB.open("lim-characters", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("clips");
    request.onsuccess = () => done(request.result);
    request.onerror = () => fail(request.error);
  });
  return database;
}

async function store<T>(mode: IDBTransactionMode, work: (clips: IDBObjectStore) => IDBRequest<T>): Promise<T | undefined> {
  // Without browser storage the clips only live until the app closes.
  try {
    const db = await open();
    return await new Promise((done, fail) => {
      const request = work(db.transaction("clips", mode).objectStore("clips"));
      request.onsuccess = () => done(request.result);
      request.onerror = () => fail(request.error);
    });
  } catch { return undefined; }
}

/** The clips of a character; undefined while they are being read, null when there are none. */
export function clipsOf(id: string): Stored | null | undefined {
  if (!known.has(id)) {
    void store("readonly", (clips) => clips.get(id) as IDBRequest<Stored | undefined>).then((found) => {
      if (!known.has(id)) { known.set(id, found ?? null); changed(); }
    });
  }
  return known.get(id);
}

export function keepClips(id: string, stored: Stored) {
  known.set(id, stored);
  void store("readwrite", (clips) => clips.put(stored, id));
  changed();
}

/** After another model file was chosen, or the character was removed. */
export function forgetClips(id: string) {
  known.set(id, null);
  void store("readwrite", (clips) => clips.delete(id));
  changed();
}

/** A `data:` address: the app's content policy allows no `blob:` pictures. */
export function dataUrl(data: ArrayBuffer, type: string): Promise<string> {
  return new Promise((done, fail) => {
    const reader = new FileReader();
    reader.onload = () => done(String(reader.result));
    reader.onerror = () => fail(reader.error);
    reader.readAsDataURL(new Blob([data], { type }));
  });
}

// Which character gave which answer: an old answer keeps its face after another is chosen.
const RUNS = "lim-character-runs";
const MAX_RUNS = 500;
let runs: [string, string][] | null = null;

function readRuns() {
  if (!runs) {
    try {
      const value: unknown = JSON.parse(localStorage.getItem(RUNS) ?? "[]");
      runs = Array.isArray(value) ? value.filter((item): item is [string, string] => Array.isArray(item) && typeof item[0] === "string" && typeof item[1] === "string") : [];
    } catch { runs = []; }
  }
  return runs;
}

export function recordRun(run: string, character: string) {
  if (readRuns().some(([id]) => id === run)) return;
  runs = [...readRuns(), [run, character] as [string, string]].slice(-MAX_RUNS);
  try { localStorage.setItem(RUNS, JSON.stringify(runs)); } catch { /* Only this session then. */ }
}

export const characterOfRun = (run: string | undefined | null) => run ? readRuns().find(([id]) => id === run)?.[1] : undefined;
