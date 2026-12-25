// Runs before the first paint so a dark phone does not flash white. A file, not an inline
// script, because the server only allows scripts from its own address.
(function () {
  var theme = "auto";
  try { theme = localStorage.getItem("oh-theme") || "auto"; } catch (_) { /* storage is off */ }
  var dark = theme === "dark" || (theme !== "light" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
})();
