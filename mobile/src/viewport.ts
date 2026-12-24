// Keeps the app inside the part of the screen the on-screen keyboard leaves free. Chrome does it
// itself (interactive-widget in index.html); Safari only reports the free part.
export function followViewport() {
  const view = window.visualViewport;
  if (!view) return;
  const root = document.documentElement;
  const update = () => {
    if (view.scale > 1.01) return; // zoomed by hand: leave the layout alone
    root.style.setProperty("--view-height", `${view.height}px`);
    root.style.setProperty("--view-top", `${view.offsetTop}px`);
    root.toggleAttribute("data-keyboard", innerHeight - view.height > 120 || screen.height - view.height > screen.height * 0.4 && typing());
  };
  const typing = () => document.activeElement?.matches("input, textarea") && matchMedia("(pointer: coarse)").matches;
  view.addEventListener("resize", update);
  view.addEventListener("scroll", update);
  update();
}

/** Tells the page when a new version of the app waits; `use` switches to it and reloads. */
export function watchForUpdate(ready: (use: () => void) => void) {
  if (!import.meta.env.PROD || !("serviceWorker" in navigator)) return;
  void (async () => {
    const registration = await navigator.serviceWorker.register("/sw.js", { updateViaCache: "none" });
    const offer = (worker: ServiceWorker | null) => {
      // Without a controller this is the first visit: nothing older is on screen.
      if (!worker || !navigator.serviceWorker.controller) return;
      ready(() => {
        navigator.serviceWorker.addEventListener("controllerchange", () => location.reload(), { once: true });
        worker.postMessage("use-new-version");
      });
    };
    offer(registration.waiting);
    registration.addEventListener("updatefound", () => {
      const worker = registration.installing;
      worker?.addEventListener("statechange", () => { if (worker.state === "installed") offer(worker); });
    });
    document.addEventListener("visibilitychange", () => { if (!document.hidden) registration.update().catch(() => {}); });
  })().catch(() => { /* private window or blocked: the app still works online */ });
}
