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

// "Let the model ask": access to every site, granted or taken back here only. The browser shows
// its own question, which may close this popup; the background page notices the change.
const EVERY_SITE = { origins: ["http://*/*", "https://*/*"] };
const access = element("access");
async function showAccess() {
  const on = await chrome.permissions.contains(EVERY_SITE);
  access.textContent = text(on ? "access_off" : "access_on");
  element("access-note").textContent = text(on ? "access_is_on" : "access_is_off");
  access.onclick = async () => {
    await (on ? chrome.permissions.remove(EVERY_SITE) : chrome.permissions.request(EVERY_SITE)).catch(() => false);
    await showAccess();
  };
}
await showAccess();
