// Keeps the app's own files so it opens without a network. Chats, sign-in and everything else
// under /api never pass through here: only the files listed below are ever answered or stored.
// The build fills in the two values.
const VERSION = "__VERSION__";
const FILES = ["__FILES__"];
const CACHE = `open-harness-${VERSION}`;

self.addEventListener("install", (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    await cache.addAll(FILES.map((url) => new Request(url, { cache: "reload" })));
  })());
});

self.addEventListener("activate", (event) => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) if (name.startsWith("open-harness-") && name !== CACHE) await caches.delete(name);
    await self.clients.claim();
  })());
});

// A new version waits until the person presses "Reload", so an open page never mixes two versions.
self.addEventListener("message", (event) => {
  if (event.data === "use-new-version") self.skipWaiting();
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== self.location.origin || !FILES.includes(url.pathname)) return;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE);
    return (await cache.match(url.pathname, { ignoreVary: true })) ?? fetch(request);
  })());
});
