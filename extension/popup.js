const text = (key) => chrome.i18n.getMessage(key);
const element = (id) => document.getElementById(id);
const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
const button = element("toggle");
// Opening this popup is the click that gives access to this tab; the address is empty without it.
const readable = /^(https?|file):/.test(tab?.url ?? "");
let sharing = false;

document.documentElement.lang = chrome.i18n.getUILanguage();
element("note").textContent = text("note");
element("page").textContent = tab?.title ?? "";

function show({ shared, ended, error }) {
  sharing = shared?.tab === tab?.id;
  element("status").textContent = sharing ? text("sharing") : shared ? chrome.i18n.getMessage("sharingOther", [shared.title]) : ended ? text(`ended_${ended}`) : readable ? text("ask") : "";
  element("error").textContent = error ? text(`error_${error}`) || text("error_app_closed") : readable ? "" : text("error_unreadable");
  button.textContent = sharing ? text("stop") : text("share");
  button.className = sharing ? "stop" : "";
  button.disabled = !sharing && !readable;
}

button.addEventListener("click", async () => {
  button.disabled = true;
  show(await chrome.runtime.sendMessage(sharing ? { type: "unshare" } : { type: "share", tab: { id: tab.id, title: tab.title } }));
});

show(await chrome.runtime.sendMessage({ type: "state" }));
