// What this device remembers: language, theme, that the notice was read, and unsent text.
// Answers, names of chats and anything about the session stay out.

const read = (key: string) => { try { return localStorage.getItem(key); } catch { return null; } };
const write = (key: string, value: string | null) => {
  try { value === null ? localStorage.removeItem(key) : localStorage.setItem(key, value); } catch { /* storage is off or full */ }
};

export type Theme = "auto" | "light" | "dark";
export const savedTheme = (): Theme => { const value = read("oh-theme"); return value === "light" || value === "dark" ? value : "auto"; };
export function saveTheme(theme: Theme) {
  write("oh-theme", theme === "auto" ? null : theme);
  applyTheme();
}
const darkPhone = matchMedia("(prefers-color-scheme: dark)");
export function applyTheme() {
  const theme = savedTheme();
  const dark = theme === "dark" || (theme === "auto" && darkPhone.matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", dark ? "#141518" : "#ffffff");
}
darkPhone.addEventListener("change", applyTheme);

export const noticeRead = () => read("oh-notice") === "1";
export const setNoticeRead = () => write("oh-notice", "1");

// Unsent text, kept with the name of its writer so the next person on a shared phone never sees it.
type Drafts = { owner: string; text: Record<string, string> };
let owner = "";
let drafts: Record<string, string> = {};
/** Call after sign-in. Drafts of someone else are dropped. */
export function openDrafts(name: string) {
  let saved: Drafts | null = null;
  try { saved = JSON.parse(read("oh-drafts") ?? "null"); } catch { /* damaged: start again */ }
  owner = name;
  drafts = saved?.owner === name && saved.text ? saved.text : {};
  if (saved && saved.owner !== name) write("oh-drafts", null);
}
export const draft = (chat: string) => drafts[chat] ?? "";
export function setDraft(chat: string, text: string) {
  if (text) drafts[chat] = text;
  else delete drafts[chat];
  write("oh-drafts", Object.keys(drafts).length ? JSON.stringify({ owner, text: drafts }) : null);
}
export function forgetPerson() {
  drafts = {};
  write("oh-drafts", null);
  write("oh-notice", null);
}
