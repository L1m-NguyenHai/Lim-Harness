import assert from 'node:assert/strict';
import { messageText, splitAttachment } from '../src/attachment.ts';

// A question with a file: the bubble shows the question and the file's name, not its text.
const both = messageText('nội dung trong này có gì', { name: 'coffee-menu.docx', text: 'THỰC ĐƠN\nEspresso' });
assert.equal(both, 'nội dung trong này có gì\n\nTệp: coffee-menu.docx\nTHỰC ĐƠN\nEspresso');
assert.deepEqual(splitAttachment(both), { question: 'nội dung trong này có gì', fileName: 'coffee-menu.docx' });

// Only a file.
assert.deepEqual(splitAttachment(messageText('', { name: 'a.pdf', text: 'x' })), { question: '', fileName: 'a.pdf' });

// No file.
assert.deepEqual(splitAttachment('chào\n\nbạn'), { question: 'chào\n\nbạn', fileName: null });
console.log('attachment ok');

// Images: shrunk to at most 1024 px on the long side, never enlarged.
import { fitSize, imagesFit, IMAGE_TOKENS } from '../src/attachment.ts';
import { estimateTokens } from '../src/context-usage.ts';
assert.deepEqual(fitSize(4032, 3024), { width: 1024, height: 768 });
assert.deepEqual(fitSize(1000, 3000), { width: 341, height: 1024 });
assert.deepEqual(fitSize(640, 480), { width: 640, height: 480 });

// Same rule as runtime new_message_fits: text + IMAGE_TOKENS per image + 16 within the room.
assert.equal(IMAGE_TOKENS, 1040);
assert.equal(imagesFit(estimateTokens('Ảnh có gì?'), 1, 1782), true);
assert.equal(imagesFit(estimateTokens('Ảnh có gì?'), 1, 900), false);
assert.equal(imagesFit(estimateTokens('Ảnh có gì?'), 0, 0), true);
console.log('image ok');
