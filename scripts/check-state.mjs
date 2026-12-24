import assert from 'node:assert/strict';
import { initialState, newSession, readState, STORAGE_KEY, storedState } from '../src/state.ts';

let raw = null;
globalThis.localStorage = { getItem: () => raw };
assert.equal(readState().state.sessions.length, 1);
assert.notEqual(newSession().id, newSession().id);
const saved = initialState();
saved.notes.push({ id: 'note-1', title: 'Quyết định', content: 'Chọn Tauri', updated: new Date().toISOString() });
raw = JSON.stringify(saved);
assert.deepEqual(readState().state, saved, 'Valid saved state survives reload');
raw = JSON.stringify({ ...saved, preferences: { ...saved.preferences, modules: ['text'] } });
assert.deepEqual(readState(), { state: saved, error: '' }, 'Saves from before plugins load without the old modules list');
raw = JSON.stringify(saved);
for (const field of ['session', 'note', 'activity']) {
  const damaged = structuredClone(saved);
  if (field === 'session') damaged.sessions[0].created = 'not-a-date';
  if (field === 'note') damaged.notes[0].updated = 'not-a-date';
  if (field === 'activity') damaged.activities.push({ id: 'bad', text: 'bad', time: 'not-a-date' });
  raw = JSON.stringify(damaged);
  assert.ok(readState().error, `Reject invalid ${field} date before it reaches UI`);
  assert.equal(raw, JSON.stringify(damaged), 'Loader must not overwrite original data');
}
const chat = initialState();
chat.sessions[0].messages.push({ id: 'm', role: 'user', text: 'CANARY-CHAT' });
const kept = storedState(chat, true);
assert.ok(!JSON.stringify(kept).includes('CANARY-CHAT'), 'The app keeps chats only in its encrypted database');
raw = JSON.stringify(kept);
assert.deepEqual([readState().error, readState().state.active], ['', chat.active], 'The selected session survives reload');
assert.equal(storedState(chat, false), chat, 'The browser preview has no other store');
raw = '{malformed';
assert.ok(readState().error);
globalThis.localStorage = { getItem: () => { throw new Error('Storage unavailable'); } };
assert.ok(readState().error);
console.log(`State checks passed (${STORAGE_KEY}): reload, invalid dates, corrupt JSON, inaccessible storage.`);
