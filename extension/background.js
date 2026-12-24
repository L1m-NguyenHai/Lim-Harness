// Open Harness extension: lets the app on this computer read the page a person shares.
//
// By default it holds `activeTab` only: the browser gives access to a tab when the person clicks
// the icon there, and takes it back when the tab goes to another site. A person can also turn on
// "let the model ask" in the popup, which grants access to every site: the app then lists tabs,
// and asks in its own window before it reads or opens one. Pages are read when the app asks,
// never before. Messages go through native messaging to the app; nothing goes to the network.

const HOST = "dev.lim.harness";
const MAX_TEXT = 400_000;
const EVERY_SITE = { origins: ["http://*/*", "https://*/*"] };
const OPEN_WAIT = 10_000;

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
      else if (message?.type === "read") void (message.tab === undefined ? answer(opened, message.id) : answerTab(opened, message));
      else if (message?.type === "tabs") void answerTabs(opened, message.id);
      else if (message?.type === "open") void answerOpen(opened, message);
      else if (message?.type === "unshare") stop();
    });
    opened.onDisconnect.addListener(() => fail(chrome.runtime.lastError?.message?.includes("not found") ? "not_installed" : "app_closed"));
    opened.postMessage({ type: "hello", browser: browserName(), version: chrome.runtime.getManifest().version });
    void allowed().then((on) => { if (port === opened) opened.postMessage({ type: "access", on }); });
  });
  return ready;
}

function browserName() {
  const brands = navigator.userAgentData?.brands?.map((b) => b.brand) ?? [];
  if (brands.includes("Brave")) return "Brave";
  return /\bEdg\//.test(navigator.userAgent) ? "Edge" : "Chrome";
}

/** Whether the person turned on "let the model ask": access to every site. */
const allowed = () => chrome.permissions.contains(EVERY_SITE);

/** With that on, the extension joins the app by itself, so the app can ask without a click here. */
async function join() {
  if (!port && await allowed()) await connect().catch(() => {});
}

const web = (url) => /^https?:/.test(url ?? "");
const site = (url) => { try { return new URL(url).origin; } catch { return ""; } };

async function answerTabs(to, id) {
  if (!await allowed()) { to.postMessage({ type: "tabs", id, error: "off" }); return; }
  const [front] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  const tabs = (await chrome.tabs.query({}))
    .filter((tab) => web(tab.url) && !tab.incognito)
    .sort((a, b) => (b.lastAccessed ?? 0) - (a.lastAccessed ?? 0))
    .slice(0, 200)
    .map((tab) => ({ tab: tab.id, title: (tab.title ?? "").slice(0, 300), url: tab.url.slice(0, 2000), active: tab.id === front?.id }));
  to.postMessage({ type: "tabs", id, tabs });
}

/** Waits until a tab has loaded, at most `limit` ms. */
async function loaded(tab, limit) {
  let now = await chrome.tabs.get(tab);
  for (const end = Date.now() + limit; now.status !== "complete" && Date.now() < end;) {
    await new Promise((resolve) => setTimeout(resolve, 200));
    now = await chrome.tabs.get(tab);
  }
  return now;
}

/** Reading a tab that may fall asleep meanwhile: it must not wait for ever. */
const readSoon = (tab) => Promise.race([read(tab), new Promise((_, fail) => setTimeout(() => fail(new Error("asleep")), 4_000))]);

/**
 * Browsers put tabs to sleep, and a script in a sleeping tab never answers. An unloaded tab is
 * loaded again. A frozen one wakes when it is shown, which needs its window to be visible; behind
 * another window the same address is loaded in a background tab, read and closed.
 */
async function readAwake(tab) {
  if (tab.discarded) {
    await chrome.tabs.reload(tab.id);
    await loaded(tab.id, 7_000);
    return { ...await readSoon(tab.id), again: true };
  }
  if (!tab.frozen) return readSoon(tab.id);
  const [front] = await chrome.tabs.query({ active: true, windowId: tab.windowId });
  await chrome.tabs.update(tab.id, { active: true });
  try {
    for (let i = 0; i < 6; i++) {
      await new Promise((resolve) => setTimeout(resolve, 200));
      if (!(await chrome.tabs.get(tab.id)).frozen) return await readSoon(tab.id);
    }
  } finally {
    if (front && front.id !== tab.id) await chrome.tabs.update(front.id, { active: true }).catch(() => {});
  }
  const copy = await chrome.tabs.create({ url: tab.url, active: false, windowId: tab.windowId });
  try {
    await loaded(copy.id, 7_000);
    return { ...await readSoon(copy.id), again: true };
  } finally {
    await chrome.tabs.remove(copy.id).catch(() => {});
  }
}

/** Reads one tab the person allowed in the app, only while it is still on the site they allowed. */
async function answerTab(to, { id, tab, url }) {
  const reply = (rest) => to.postMessage({ type: "page", id, ...rest });
  if (!await allowed()) return reply({ error: "off" });
  try {
    const now = await chrome.tabs.get(tab);
    if (now.incognito || !site(url) || site(now.url) !== site(url)) return reply({ error: "moved" });
    const page = await readAwake(now);
    return reply(site(page.url) === site(url) ? { page } : { error: "moved" });
  } catch (error) {
    return reply({ error: /No tab with id/i.test(String(error?.message)) ? "closed" : "failed" });
  }
}

/** Opens an address the person allowed in the app, in a new tab, and waits for it to load. */
async function answerOpen(to, { id, url }) {
  const reply = (rest) => to.postMessage({ type: "opened", id, ...rest });
  if (!web(url) || !await allowed()) return reply({ error: "off" });
  try {
    const tab = await loaded((await chrome.tabs.create({ url, active: true })).id, OPEN_WAIT);
    return reply({ tab: tab.id, title: (tab.title ?? "").slice(0, 300), url: tab.url || url });
  } catch {
    return reply({ error: "failed" });
  }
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

// Joining again after the app was closed: once a minute, and when the person changes window (which
// also happens when they leave the browser for the app). Nothing runs while access is off.
async function watch() {
  if (await allowed()) await chrome.alarms.create("join", { periodInMinutes: 1 });
  else await chrome.alarms.clear("join");
  await join();
}
chrome.alarms.onAlarm.addListener(() => void join());
chrome.windows.onFocusChanged.addListener(() => void join());
chrome.runtime.onStartup.addListener(() => void watch());
chrome.runtime.onInstalled.addListener(() => void watch());
for (const [event, on] of [[chrome.permissions.onAdded, true], [chrome.permissions.onRemoved, false]]) {
  event.addListener(() => { void watch(); port?.postMessage({ type: "access", on }); });
}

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
