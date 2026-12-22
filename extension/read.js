// Reads the page as text plus its numbered interactive elements. One script for both readers: the
// app's own browser (src-tauri/src/browser.rs embeds this file) and the extension (background.js).
// It must stay a single expression: both take its value.
(() => {
  // The browser extension only reads: it leaves no marks in the page and takes no field's value.
  // Editors (contenteditable: a Gmail draft, a Notion page) are page text and are read. It sets this flag first, in its own isolated world; the in-app browser never does.
  const readOnly = globalThis.openHarnessReadOnly === true;
  const visible = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none'; };
  const clean = (t) => (t || '').replace(/\s+/g, ' ').trim();
  if (!readOnly) document.querySelectorAll('[data-lim-id]').forEach((el) => el.removeAttribute('data-lim-id'));
  // Passwords, one-time codes and card numbers never reach a model.
  const secret = (el) => (el.type || '').toLowerCase() === 'password' || /password|one-time-code|cc-/.test(el.getAttribute('autocomplete') || '');
  const items = []; let n = 0;
  const selector = 'a[href], button, input:not([type=hidden]), textarea, select, [role=button], [role=link], [role=tab], [role=menuitem], [role=checkbox], [contenteditable=true]';
  // The page's content: article body (Wikipedia), search results (Google), else the main region.
  // In this order: querySelector with a list would return whichever comes first in the page.
  // Pages with none of these (many news and shop pages): the block holding the most paragraph
  // text, links discounted, as Mozilla Readability scores it (idea only, no code of it).
  const densest = () => {
    const scores = new Map();
    for (const p of document.querySelectorAll('p, pre, td, dd, li')) {
      const t = clean(p.textContent);
      if (t.length < 25) continue;
      const score = 1 + (t.match(/[,،、]/g) || []).length + Math.min(t.length / 100, 3);
      const parent = p.parentElement, grand = parent && parent.parentElement;
      if (parent) scores.set(parent, (scores.get(parent) || 0) + score);
      if (grand) scores.set(grand, (scores.get(grand) || 0) + score / 2);
    }
    let best = null, top = 0;
    for (const [el, score] of scores) {
      if (el === document.body || el.closest('nav, header, footer, aside')) continue;
      const text = clean(el.textContent).length || 1;
      const linkText = [...el.querySelectorAll('a')].reduce((n, a) => n + clean(a.textContent).length, 0);
      const s = score * (1 - Math.min(linkText / text, 1));
      if (s > top) { top = s; best = el; }
    }
    return best;
  };
  const scope = ['#mw-content-text', '#rso', '#search', 'article', '[role=main]', 'main', '#content'].map((s) => document.querySelector(s)).find(Boolean) || densest();
  const here = location.href.split('#')[0];
  const samePage = (href) => { try { const u = new URL(href, location.href); return u.href.split('#')[0] === here || (u.host === location.host && u.pathname === location.pathname && /search|results/.test(u.pathname)); } catch (e) { return false; } };
  // Rank: 0 fields and content links (result titles, links in paragraphs and lists), 1 other
  // content elements, 2 page chrome, 3 links back to this same page. Elements already scrolled
  // past go after all of them, so scrolling brings new ones to the top of the list.
  const rank = (el, tag, field, rect) => {
    const inScope = !!scope && scope.contains(el);
    let g;
    // Text fields (search boxes, forms) count as content; menu toggles (hidden checkboxes) do not.
    const textField = field && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'file', 'range', 'color'].includes((el.type || '').toLowerCase());
    if (textField || (field && inScope)) g = 0;
    else if (field) g = 2;
    else if (tag === 'a' && samePage(el.href)) g = 3;
    else if (tag === 'a' && inScope && (el.querySelector('h1, h2, h3') || el.closest('p, li, td, h2, h3, dd'))) g = 0;
    else g = inScope ? 1 : 2;
    return rect.bottom < 0 ? g + 4 : g;
  };
  // Ranking uses cheap checks only (size, position); styles and text are read afterwards, in
  // ranked order, until 60 elements are listed. Heavy pages (YouTube: thousands of elements)
  // otherwise took over the 10 s read limit.
  const candidates = [];
  [...document.querySelectorAll(selector)].slice(0, 4000).forEach((el, order) => {
    if (el.disabled) return;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const tag = el.tagName.toLowerCase();
    const field = tag === 'input' || tag === 'textarea' || tag === 'select';
    candidates.push({ el, tag, field, order, g: rank(el, tag, field, rect) });
  });
  candidates.sort((a, b) => a.g - b.g || a.order - b.order);
  const seenHref = new Set();
  for (const c of candidates) {
    if (items.length >= 60) break;
    if (!visible(c.el)) continue;
    const label = clean(c.field ? (c.el.getAttribute('aria-label') || c.el.placeholder || c.el.name || c.el.title) : (c.el.innerText || c.el.getAttribute('aria-label') || c.el.title || (c.el.querySelector('img') || {}).alt)).slice(0, 80);
    if (!label && !c.field) continue;
    if (c.tag === 'a') { const key = c.el.href.split('#')[0]; if (seenHref.has(key)) continue; seenHref.add(key); }
    n += 1; if (!readOnly) c.el.setAttribute('data-lim-id', String(n));
    items.push({ i: n, tag: c.tag, type: c.field ? (c.el.type || c.tag) : (c.el.getAttribute('role') || ''), label, value: c.field && !readOnly && !secret(c.el) ? clean(c.el.value).slice(0, 60) : '', href: c.tag === 'a' ? c.el.href : '' });
  }
  // Text: the content region when it has enough of it (skips menus), else the whole page.
  // Long runs of bare numbers (chart axes, hourly tables) carry nothing readable: shortened.
  const scopeText = scope ? scope.innerText || '' : '';
  const source = scopeText.length >= 300 ? scopeText : (document.body ? document.body.innerText : '');
  const text = clean(source.replace(/\n\s*\n+/g, '\n§'))
    .replace(/[\d:]{24,}/g, '…')
    .replace(/(?:-?\d+(?:[.,]\d+)?[°%]?\s+){12,}/g, '… ')
    .replace(/ ?§ ?/g, '\n');
  return { url: location.href, title: document.title, text, scroll: Math.round(scrollY), height: document.documentElement.scrollHeight, viewport: innerHeight, items };
})()
