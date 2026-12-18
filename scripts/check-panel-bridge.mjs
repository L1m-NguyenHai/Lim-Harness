import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setCueWords, stripCues, subscribe, turnStarted, turnText, turnEnded } from '../src/panel-bridge.ts';

// Without panels nothing is touched.
assert.equal(stripCues('[happy] Chào'), '[happy] Chào');

setCueWords(['happy', 'wave']);
assert.equal(stripCues('[happy] Chào bạn! [wave]Tạm biệt.'), 'Chào bạn! Tạm biệt.');
// Other brackets stay: links, unknown words, capitals.
assert.equal(stripCues('Xem [tài liệu](https://x.vn) và [sad] [Happy]'), 'Xem [tài liệu](https://x.vn) và [sad] [Happy]');
// While streaming, a cue still being written is hidden; when done, a lone "[" stays.
assert.equal(stripCues('Chào [hap', true), 'Chào ');
assert.equal(stripCues('Chào [hap'), 'Chào [hap');

// Streaming: each cue goes out once, even when split across deltas; shown text has no cues.
const events = [];
const stop = subscribe((event) => events.push(event));
turnStarted('s', 'r');
let text = '';
for (const delta of ['[hap', 'py] Xin ', 'chào! [wa', 've] Hẹn gặp lại [link]']) {
  const previous = text;
  text += delta;
  turnText('s', 'r', text, previous);
}
turnEnded('s', 'r');
stop();
assert.deepEqual(events.filter((e) => e.type === 'cue').map((e) => e.cue), ['happy', 'wave']);
const shown = events.filter((e) => e.type === 'turn' && e.phase === 'delta').map((e) => e.text).join('');
assert.equal(shown, 'Xin chào! Hẹn gặp lại [link]');
assert.deepEqual(events.filter((e) => e.type === 'turn').map((e) => e.phase).filter((p) => p !== 'delta'), ['start', 'end']);
// The panel frame keeps an opaque origin: no allow-same-origin, no other sandbox tokens.
const frames = readFileSync(new URL('../src/PluginPanels.tsx', import.meta.url), 'utf8');
const sandboxes = [...frames.matchAll(/sandbox="([^"]*)"/g)].map((m) => m[1]);
assert.ok(sandboxes.length > 0 && sandboxes.every((s) => s === 'allow-scripts'), sandboxes.join(', '));

console.log('panel bridge: ok');
