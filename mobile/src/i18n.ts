import { en, vi, type Key } from "./strings.ts";

export type Language = "vi" | "en";
export const languages = { vi, en };

/** The saved choice, else the first of the browser's languages this app speaks. */
export function pickLanguage(saved: string | null, wanted: readonly string[]): Language {
  if (saved === "vi" || saved === "en") return saved;
  for (const tag of wanted) {
    const base = tag.toLowerCase().split("-")[0];
    if (base === "vi" || base === "en") return base;
  }
  return "en";
}

const saved = () => { try { return localStorage.getItem("oh-language"); } catch { return null; } };
let language: Language = pickLanguage(saved(), globalThis.navigator?.languages ?? []);
const listeners = new Set<() => void>();
export const currentLanguage = () => language;
export const onLanguage = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
export function setLanguage(next: Language) {
  language = next;
  try { localStorage.setItem("oh-language", next); } catch { /* storage is off */ }
  document.documentElement.lang = next;
  listeners.forEach((listener) => listener());
}

export const t = (key: Key, ...values: (string | number)[]): string =>
  languages[language][key].replace(/\{(\d+)\}/g, (_, index) => String(values[Number(index)] ?? ""));

/** What to tell the person about an error; by its code, never the server's English text. */
export function errorText(error: unknown): string {
  const { code, retryAfter = 0 } = (error ?? {}) as { code?: string; retryAfter?: number };
  if (code === "too_many" && retryAfter > 0) {
    return t("error.too_many.wait", retryAfter < 90 ? t("time.seconds", retryAfter) : t("time.minutes", Math.ceil(retryAfter / 60)));
  }
  const key = `error.${code}`;
  return t(key in vi ? key as Key : "error.internal");
}

/** Time of day for today, a date otherwise. */
export function when(time: number, now = Date.now()): string {
  const date = new Date(time), today = new Date(now), locale = language === "vi" ? "vi-VN" : "en-GB";
  if (date.toDateString() === today.toDateString()) return date.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  return date.toLocaleDateString(locale, date.getFullYear() === today.getFullYear()
    ? { day: "numeric", month: language === "vi" ? "numeric" : "short" } : { day: "numeric", month: "numeric", year: "numeric" });
}
