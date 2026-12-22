import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

const read = (path) => readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');
const en = JSON.parse(read('data/en.json')), core = JSON.parse(read('data/en-core.json'));
const slots = (text) => [...new Set(text.match(/\{\d+\}/g) ?? [])].sort().join();
const accents = /[ạảãầấậẩẫăằắặẳẵẹẻẽềếệểễịỉĩọỏõồốộổỗơờớợởỡụủũưừứựửữỳỵỷỹđ]/i;

// Every text the interface asks for has an English version, and none is left over.
const used = new Set();
for (const file of readdirSync(new URL('../src/', import.meta.url)).filter((name) => /\.tsx?$/.test(name) && name !== 'i18n.ts')) {
  for (const [, literal] of read(file).matchAll(/\bt\(("(?:[^"\\]|\\.)*")/g)) used.add(JSON.parse(literal));
}
assert.deepEqual([...used].filter((text) => !(text in en)), [], 'texts without an English version in data/en.json');
assert.deepEqual(Object.keys(en).filter((text) => !used.has(text)), [], 'texts in data/en.json that nothing uses');
for (const [text, shown] of [...Object.entries(en), ...Object.entries(core)]) {
  assert.equal(slots(shown), slots(text), `values of: ${text}`);
  assert.ok(shown.trim() && !accents.test(shown), `English version of: ${text}`);
}

// So has everything the Plugin window shows of the plugins that come with the app.
const plugins = new URL('../plugins/', import.meta.url);
const shown = new Set();
for (const id of readdirSync(plugins)) {
  const m = JSON.parse(readFileSync(new URL(`${id}/plugin.json`, plugins), 'utf8'));
  const list = (items, ...keys) => (items ?? []).flatMap((item) => keys.map((key) => item[key]));
  for (const text of [m.name, m.description, m.panel?.title, m.listener?.label, m.listener?.help, ...list(m.settings, 'label', 'help'),
    ...list(m.actions, 'label', 'help'), ...list(m.agents, 'name', 'description'), ...list(m.tools, 'description')]) if (text) shown.add(text);
}
assert.deepEqual([...shown].filter((text) => accents.test(text) && !(text in core) && !(text in en)), [], 'plugin texts without an English version in data/en-core.json');

globalThis.localStorage = { getItem: () => 'en' };
const { t, tr, locale } = await import('../src/i18n.ts');
assert.equal(locale, 'en-US');
assert.equal(t('Mở phiên: {0}', 'a {1} $& b'), 'Open chat: a {1} $& b', 'values are inserted as they are');
assert.equal(t('không có bản dịch'), 'không có bản dịch');
assert.equal(tr('Mở trang: https://example.com'), 'Open page: https://example.com');
assert.equal(tr('Ollama không gửi dữ liệu trong 5 phút; lượt đã dừng.'), 'Ollama sent no data for 5 minutes; the turn was stopped.');
assert.equal(tr('một thông báo lạ'), 'một thông báo lạ');
console.log(`Language checks passed: ${used.size} interface texts, ${Object.keys(core).length} core messages.`);
