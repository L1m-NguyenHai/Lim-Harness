// Checks the logic of the phone client (mobile/) that needs no browser.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { sseParser } from '../mobile/src/sse.ts';
import { applyEvent, ended, followRun, newRun, settled, withMessage } from '../mobile/src/run.ts';
import { errorText, pickLanguage, t, when } from '../mobile/src/i18n.ts';
import { en, vi } from '../mobile/src/strings.ts';
import { ApiError, deviceName } from '../mobile/src/api.ts';
import { fit } from '../mobile/src/photos.ts';
import { serveBuilt } from '../mobile/dev-server.mjs';

const bytes = (text) => new TextEncoder().encode(text);

// Events come out the same wherever the network cuts the bytes, inside a letter or a line end too.
{
  const stream = bytes(': hello\n\nid: 0\ndata: {"type":"delta","text":"Đường"}\n\n: keep\n\nid: 1\r\ndata: a\r\ndata:b\r\n\r\nid: x\ndata\n\nevent: only\n\nid: 3\ndata: cut');
  const wanted = [{ id: 0, data: '{"type":"delta","text":"Đường"}' }, { id: 1, data: 'a\nb' }, { id: null, data: '' }];
  assert.deepEqual(sseParser()(stream), wanted, 'one piece; the unfinished last event is not given out');
  for (let size = 1; size < 12; size++) {
    const parse = sseParser(), events = [];
    for (let at = 0; at < stream.length; at += size) events.push(...parse(stream.subarray(at, at + size)));
    assert.deepEqual(events, wanted, `pieces of ${size} bytes`);
  }
}

// Replayed events change nothing; odd ones are passed over.
{
  const feed = (run, items) => items.reduce((state, [id, event]) => applyEvent(state, id, typeof event === 'string' ? event : JSON.stringify(event)), run);
  const start = [[0, { type: 'queued', position: 3 }], [1, { type: 'started' }], [2, { type: 'step', kind: 'search', text: 'otp' }], [3, { type: 'delta', text: 'Xin ' }], [4, { type: 'delta', text: 'chào' }]];
  const run = feed(newRun(), start);
  assert.equal(run.text, 'Xin chào');
  assert.equal(run.last, 4);
  assert.deepEqual(run.steps, [{ kind: 'search', text: 'otp' }]);
  assert.equal(feed(run, start), run, 'the same events again are the same state');
  assert.equal(feed(newRun(), [[1, { type: 'delta', text: 'a' }], [2, { type: 'delta', text: 'b' }]]).text, 'ab', 'numbers may start at 1');
  assert.equal(feed(run, [[5, 'not json'], [6, { type: 'later' }], [7, { type: 'delta', text: '!' }]]).text, 'Xin chào!');
  const message = { id: 'm', role: 'assistant', text: 'Xin chào', status: 'done', created: 1 };
  const done = feed(run, [[5, { type: 'done', message }], [6, { type: 'delta', text: 'late' }]]);
  assert.ok(ended(done));
  assert.equal(done.text, 'Xin chào');

  const question = { id: 'q', role: 'user', text: '?', status: 'done', created: 0 }, half = { ...message, text: 'Xin', status: 'running' };
  assert.deepEqual(settled([question, half], 'run'), [question], 'the stored half is replayed, not shown twice');
  assert.deepEqual(settled([question, half], null), [question, half]);
  assert.deepEqual(withMessage([question, half], message), [question, message]);
  assert.deepEqual(withMessage([question], message), [question, message]);
}

// Following an answer through every kind of trouble gives the text once, whole.
{
  const events = [{ type: 'started' }, ...'Câu trả lời không mất chữ nào'.split('').map((text) => ({ type: 'delta', text })),
    { type: 'done', message: { id: 'm', role: 'assistant', text: 'Câu trả lời không mất chữ nào', status: 'done', created: 1 } }];
  const wire = (from) => events.slice(from).map((event, index) => `id: ${from + index}\ndata: ${JSON.stringify(event)}\n\n`).join('');
  const asked = [], links = [];
  let wake = () => {}, stalled = 0;
  const body = (text, end) => new Response(new ReadableStream({ start(controller) { controller.enqueue(bytes(text)); end(controller); } }));
  const open = async (path, signal) => {
    const from = Number(/from=(\d+)$/.exec(path)[1]);
    asked.push(from);
    const all = wire(from), half = all.slice(0, Math.floor(all.length / 3) + 5);
    switch (asked.length) {
      case 1: return body(half, (c) => c.close()); // closed in the middle of an event
      case 2: throw new ApiError('offline');
      case 3: throw new ApiError('upstream');
      case 4: return body(half, (c) => queueMicrotask(() => c.error(new Error('reset'))));
      case 5: // goes silent
      case 6: { // the phone slept; the connection looks alive but is not
        stalled++;
        if (asked.length === 6) setTimeout(() => wake(), 5);
        return body(half, (c) => signal.addEventListener('abort', () => c.error(new Error('aborted'))));
      }
      case 7: return body(wire(Math.max(0, from - 3)), (c) => c.close()); // sends some events again
      default: throw new Error('asked too often');
    }
  };
  let last;
  const run = await followRun('r/1', {
    open, onWake: (call) => { wake = call; return () => {}; }, onLink: (link) => links.push(link), onChange: (next) => {
      if (last) assert.ok(next.text.startsWith(last.text), 'text only grows');
      last = next;
    }, signal: new AbortController().signal, quietMs: 40, waitMs: () => 1,
  });
  assert.equal(run.text, 'Câu trả lời không mất chữ nào');
  assert.equal(run.message.status, 'done');
  assert.equal(stalled, 2);
  assert.ok(asked.every((from, index) => index === 0 || from >= asked[index - 1]), `goes on from the next event: ${asked}`);
  assert.ok(links.includes(false) && links.at(-1) === true);

  const quick = { onWake: () => () => {}, onLink() {}, onChange() {}, waitMs: () => 1 };
  assert.equal(await followRun('gone', { ...quick, signal: new AbortController().signal, open: async () => { throw new ApiError('not_found'); } }), null);
  await assert.rejects(followRun('out', { ...quick, signal: new AbortController().signal, open: async () => { throw new ApiError('signed_out'); } }), { code: 'signed_out' });
  const stop = new AbortController();
  const left = followRun('left', { ...quick, signal: stop.signal, open: async (_, signal) => body('', (c) => signal.addEventListener('abort', () => c.error(new Error('aborted')))) });
  setTimeout(() => stop.abort(), 5);
  await assert.rejects(left, { name: 'AbortError' }, 'leaving the chat ends it');
}

// The same against the scripted server, whose /drop cuts the connection every few events.
{
  const server = await serveBuilt({ port: 0, delay: 1 });
  const base = `http://127.0.0.1:${server.address().port}`;
  let cookie = '';
  const call = (method, path, body) => fetch(base + path, { method, headers: { cookie, 'X-Open-Harness': '1' }, body: body && JSON.stringify(body) });
  const signedIn = await call('POST', '/api/login', { name: 'lan', password: 'test-password-1', device: 'check' });
  cookie = signedIn.headers.get('set-cookie').split(';')[0];
  const { id } = await (await call('POST', '/api/chats')).json();
  const { run: runId } = await (await call('POST', `/api/chats/${id}/messages`, { text: '/drop /search', model: 'm', web: true, images: [] })).json();
  let connections = 0;
  const run = await followRun(runId, {
    open: (path, signal) => { connections++; return fetch(base + path, { signal, headers: { cookie } }); },
    onWake: () => () => {}, onLink() {}, onChange() {}, signal: new AbortController().signal, waitMs: () => 1,
  });
  assert.equal(run.text, run.message.text);
  assert.equal(run.steps.length, 2);
  assert.ok(connections > 5, `connections: ${connections}`);
  assert.equal((await fetch(`${base}/api/logout`, { method: 'POST', headers: { cookie } })).status, 403, 'a change needs the header');
  server.closeAllConnections();
  server.close();
}

// Both languages say everything, with the same values, and nothing is left over.
{
  const slots = (text) => [...new Set(text.match(/\{\d+\}/g) ?? [])].sort().join();
  const accents = /[ạảãầấậẩẫăằắặẳẵẹẻẽềếệểễịỉĩọỏõồốộổỗơờớợởỡụủũưừứựửữỳỵỷỹđ]/i;
  assert.deepEqual(Object.keys(en), Object.keys(vi), 'same texts in the same order');
  for (const key of Object.keys(vi)) {
    assert.ok(vi[key].trim() && en[key].trim(), key);
    assert.equal(slots(en[key]), slots(vi[key]), `values of ${key}`);
    assert.ok(!accents.test(en[key]), `English of ${key}`);
  }
  const folder = new URL('../mobile/src/', import.meta.url);
  const source = readdirSync(folder).filter((name) => name !== 'strings.ts' && /\.tsx?$/.test(name)).map((name) => readFileSync(new URL(name, folder), 'utf8')).join('\n');
  const used = new Set([...source.matchAll(/"([a-z]+\.[a-z_.-]+)"/g)].map(([, key]) => key));
  assert.deepEqual(Object.keys(vi).filter((key) => !key.startsWith('error.') && !used.has(key)), [], 'texts nothing uses');
  for (const code of ['bad_request', 'signed_out', 'wrong_login', 'forbidden', 'not_found', 'busy', 'too_large', 'too_many', 'upstream', 'internal', 'offline']) assert.ok(vi[`error.${code}`], code);

  assert.equal(pickLanguage(null, ['fr-FR', 'vi-VN', 'en']), 'vi');
  assert.equal(pickLanguage(null, ['de']), 'en');
  assert.equal(pickLanguage('en', ['vi']), 'en');
  assert.match(t('chat.queued', 2), /2/);
  assert.equal(errorText(new ApiError('too_many', '', 20)), t('error.too_many.wait', t('time.seconds', 20)));
  assert.equal(errorText(new ApiError('too_many', '', 120)), t('error.too_many.wait', t('time.minutes', 2)));
  assert.equal(errorText(new ApiError('too_many')), t('error.too_many'));
  assert.equal(errorText({ code: 'something_new' }), t('error.internal'));
  assert.match(when(Date.UTC(2026, 0, 5, 5), Date.UTC(2026, 0, 5, 6)), /\d\d:\d\d/);
}

assert.deepEqual(fit(4000, 3000, 1600), [1600, 1200]);
assert.deepEqual(fit(300, 200, 1600), [300, 200], 'small photos are not blown up');
assert.deepEqual(fit(9000, 2, 1600), [1600, 1]);
assert.equal(deviceName('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1', 5), 'iPhone, Safari');
assert.equal(deviceName('Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/131.0.0.0 Mobile Safari/537.36', 5), 'Android, Chrome');
assert.equal(deviceName('Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0', 0), 'Windows, Edge');
console.log(`Phone client checks passed: ${Object.keys(vi).length} texts in two languages.`);
