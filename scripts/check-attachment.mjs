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
