import assert from 'node:assert/strict';
import { segments, splitParts } from '../src/sent.ts';

const values = { '[PERSON_1]': 'chị Lan', '[PHONE_1]': '0912 345 678', '[APIKEY_1]': '' };
const pieces = segments('Hẹn [PERSON_1], [PHONE_1][PERSON_1] [EMAIL_9]', values);
assert.equal(pieces.map((p) => p.original).join(''), 'Hẹn chị Lan, 0912 345 678chị Lan [EMAIL_9]');
assert.equal(pieces.map((p) => p.sent).join(''), 'Hẹn [PERSON_1], [PHONE_1][PERSON_1] [EMAIL_9]');
assert.equal(pieces.filter((p) => p.masked).length, 3, 'an unknown placeholder is plain text');
assert.match(segments('[APIKEY_1]', values)[0].original, /không lưu/);
assert.deepEqual(segments('', values), []);

const { question, rest } = splitParts([{ role: 'user', text: 'a' }, { role: 'user', text: 'b' }, { role: 'tool', text: 'c' }]);
assert.equal(question.text, 'b');
assert.deepEqual(rest.map((p) => p.text), ['a', 'c']);
assert.equal(splitParts([]).question, undefined);
console.log('sent request checks passed');
