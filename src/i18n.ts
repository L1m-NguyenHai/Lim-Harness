import en from "./data/en.json" with { type: "json" };
import enCore from "./data/en-core.json" with { type: "json" };

/**
 * The interface is written in Vietnamese; `data/en.json` maps each text to English.
 * `data/en-core.json` does the same for messages the Rust side and the plugins return.
 */
export type Language = "vi" | "en";
const LANGUAGE_KEY = "lim-language";

function saved(): Language {
  try { return localStorage.getItem(LANGUAGE_KEY) === "en" ? "en" : "vi"; } catch { return "vi"; }
}
export const language = saved();
if (typeof document !== "undefined") document.documentElement.lang = language;
export const locale = language === "en" ? "en-US" : "vi-VN";

/** The text in the chosen language; `{0}`, `{1}`… take the values in order. A text without a translation stays Vietnamese. */
export function t(text: string, ...values: unknown[]): string {
  const shown = language === "en" ? (en as Record<string, string>)[text] ?? text : text;
  if (!values.length) return shown;
  return shown.replace(/\{(\d+)\}/g, (_, index) => { const value = values[Number(index)]; return value == null || typeof value === "boolean" ? "" : String(value); });
}

const slots = Object.entries(enCore as Record<string, string>).filter(([text]) => /\{\d+\}/.test(text))
  // Longer texts first, so a general pattern never hides a specific one.
  .sort(([a], [b]) => b.length - a.length)
  .map(([text, shown]) => ({ shown, pattern: new RegExp(`^${text.split(/\{\d+\}/).map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("([\\s\\S]*?)")}$`) }));

/** A message from the Rust side or a plugin, in the chosen language. Never use it on what a person or a model wrote. */
export function tr(message: string, to: Language = language): string {
  if (to !== "en") return message;
  const exact = (enCore as Record<string, string>)[message] ?? (en as Record<string, string>)[message];
  if (exact) return exact;
  for (const { shown, pattern } of slots) {
    const found = message.match(pattern);
    // What fills a slot may be a message itself, e.g. the reason of a failure.
    if (found) return shown.replace(/\{(\d+)\}/g, (_, index) => tr(found[Number(index) + 1] ?? "", to));
  }
  return message;
}

/** Texts are read when modules load, so the page starts again in the new language. */
export function setLanguage(next: Language) {
  localStorage.setItem(LANGUAGE_KEY, next);
  location.reload();
}
