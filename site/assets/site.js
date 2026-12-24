// The pages work without this file. It remembers the language, adds copy buttons and closes open menus.
document.querySelector("[data-lang]")?.addEventListener("click", (event) => {
  try { localStorage.setItem("oh-lang", event.currentTarget.dataset.lang); } catch { /* storage is off: ?lang= in the link is enough */ }
});

const vi = document.documentElement.lang === "vi";
if (navigator.clipboard) {
  for (const box of document.querySelectorAll(".code")) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = vi ? "Chép" : "Copy";
    button.addEventListener("click", async () => {
      try { await navigator.clipboard.writeText(box.querySelector("code").textContent); } catch { return; }
      button.textContent = vi ? "Đã chép" : "Copied";
      setTimeout(() => { button.textContent = vi ? "Chép" : "Copy"; }, 1600);
    });
    box.append(button);
  }
}

const menus = [...document.querySelectorAll("details.more")];
const close = (keep) => menus.forEach((menu) => { if (menu !== keep) menu.open = false; });
document.addEventListener("click", (event) => {
  const menu = event.target.closest("details.more");
  close(event.target.closest("a") ? null : menu);
});
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  const open = menus.find((menu) => menu.open);
  if (!open) return;
  if (open.contains(document.activeElement)) open.querySelector("summary").focus();
  close();
});
for (const menu of menus) menu.addEventListener("focusout", (event) => {
  if (event.relatedTarget && !menu.contains(event.relatedTarget)) menu.open = false;
});
