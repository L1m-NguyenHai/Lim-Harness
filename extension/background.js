// Open Harness extension: lets the app on this computer read the page a person shares.
//
// It holds `activeTab` only: the browser gives access to a tab when the person clicks the icon
// there, and takes it back when the tab goes to another site. The page is read when the app asks,
// never before. Messages go through native messaging to the app; nothing goes to the network.

const HOST = "dev.lim.harness";
const MAX_TEXT = 400_000;

let port = null;
/** Resolves once the app has answered; rejects with a code the popup explains. */
let ready = null;
/** The tab being shared: { tab, title, url }. */
let shared = null;
/** Why sharing ended without the person asking, for the popup. */
let ended = "";

function connect() {
  if (ready) return ready;
  ready = new Promise((resolve, reject) => {
    const timer = setTimeout(() => fail("app_closed"), 6000);
    const opened = chrome.runtime.connectNative(HOST);
    const fail = (code) => {
      clearTimeout(timer);
      if (port === opened || port === null) { port = null; ready = null; stop(code); }
      reject(new Error(code));
      opened.disconnect();
    };
    port = opened;
    opened.onMessage.addListener((message) => {
      if (message?.type === "ready") { clearTimeout(timer); resolve(opened); }
      else if (message?.type === "app_closed") fail("app_closed");
      else if (message?.type === "read") void answer(opened, message.id);
      else if (message?.type === "unshare") stop();
    });
    opened.onDisconnect.addListener(() => fail(chrome.runtime.lastError?.message?.includes("not found") ? "not_installed" : "app_closed"));
    opened.postMessage({ type: "hello", browser: /\bEdg\//.test(navigator.userAgent) ? "Edge" : "Chrome", version: chrome.runtime.getManifest().version });
  });
  return ready;
}

function badge(tab, on) {
  // The tab may be gone already.
  void chrome.action.setBadgeText({ tabId: tab, text: on ? "●" : "" }).catch(() => {});
  if (on) void chrome.action.setBadgeBackgroundColor({ tabId: tab, color: "#15803d" }).catch(() => {});
}

function stop(reason = "") {
  if (!shared) return;
  badge(shared.tab, false);
  shared = null;
  ended = reason;
}

async function read(tab) {
  await chrome.scripting.executeScript({ target: { tabId: tab }, func: () => { globalThis.openHarnessReadOnly = true; } });
  const [result] = await chrome.scripting.executeScript({ target: { tabId: tab }, files: ["read.js"] });
  const page = result?.result;
  if (!page) throw new Error("empty");
  return { ...page, text: String(page.text ?? "").slice(0, MAX_TEXT) };
}

async function answer(to, id) {
  if (!shared) { to.postMessage({ type: "page", id, error: "lost" }); return; }
  const { tab } = shared;
  try {
    to.postMessage({ type: "page", id, page: await read(tab) });
  } catch (error) {
    const lost = /Cannot access|No tab with id|permission/i.test(String(error?.message));
    to.postMessage({ type: "page", id, error: lost ? "lost" : "failed" });
    if (lost) leave("left_site");
  }
}

/** Ends sharing and tells the app. */
function leave(reason = "") {
  if (!shared) return;
  stop(reason);
  port?.postMessage({ type: "unshare" });
}

async function share(tab) {
  const app = await connect();
  // Fails here, while the popup can say so, for pages no extension may read.
  const page = await read(tab.id).catch(() => { throw new Error("unreadable"); });
  if (shared && shared.tab !== tab.id) badge(shared.tab, false);
  shared = { tab: tab.id, title: page.title || tab.title || "", url: page.url };
  ended = "";
  badge(tab.id, true);
  app.postMessage({ type: "share", title: shared.title, url: shared.url });
}

chrome.tabs.onRemoved.addListener((tab) => { if (shared?.tab === tab) leave(); });

// Another page in the same tab: still readable on the same site, not after leaving it.
chrome.tabs.onUpdated.addListener((tab, change) => {
  if (shared?.tab !== tab || change.status !== "complete") return;
  void read(tab).then((page) => {
    if (shared?.tab !== tab) return;
    shared = { tab, title: page.title, url: page.url };
    badge(tab, true);
    port?.postMessage({ type: "share", update: true, title: page.title, url: page.url });
  }).catch(() => { if (shared?.tab === tab) leave("left_site"); });
});

// Only this extension's own popup can send these: nothing is exposed to pages.
chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false;
  const state = (error = "") => ({ shared, ended, error });
  if (message?.type === "share") {
    share(message.tab).then(() => reply(state()), (error) => reply(state(error.message)));
    return true;
  }
  if (message?.type === "unshare") leave();
  reply(state());
  return false;
});
