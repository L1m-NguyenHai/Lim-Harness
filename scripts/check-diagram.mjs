import assert from 'node:assert/strict';
import { readFileSync, statSync } from 'node:fs';
import mermaid from 'mermaid';
import { mermaidBlocks, repair } from '../plugins/diagram/src/blocks.ts';

const fence = '```';
const answer = `Đây là sơ đồ:\n\n${fence}mermaid\nflowchart TD\n  A --> B\n${fence}\n\nvà mã:\n${fence}js\nconst mermaid = 1;\n${fence}\n1. Trong danh sách:\n   ${fence}Mermaid\n   pie\n     "A" : 1\n   ${fence}\n`;
assert.deepEqual(mermaidBlocks(answer), [{ code: 'flowchart TD\n  A --> B', done: true }, { code: 'pie\n  "A" : 1', done: true }]);
// While streaming: every prefix parses, and only the last block may be open.
let closed = 0;
for (let i = 0; i <= answer.length; i++) {
  const blocks = mermaidBlocks(answer.slice(0, i));
  assert.ok(blocks.slice(0, -1).every((block) => block.done), `prefix ${i}`);
  closed = Math.max(closed, blocks.filter((block) => block.done).length);
}
assert.equal(closed, 2);
assert.deepEqual(mermaidBlocks(`${fence}mermaid\ngantt\n`), [{ code: 'gantt', done: false }]);
assert.deepEqual(mermaidBlocks(`${fence}mermaid\n${fence}`), [], 'an empty block is no diagram');
assert.deepEqual(mermaidBlocks('mermaid flowchart TD'), []);

// Mistakes seen from a 3B model: they do not parse as written and do once mended; good code still parses.
for (const code of [
  'flowchart TD\n  A[Gửi (email)] --> B{Đúng "mã"?}\n  B -->|có (1)| C["Trả về "Not found""]',
  'erDiagram\nKHACH ||--o{ DON : dat\nDON : ngay\nDON : +ngay\nDON : ma',
  'classDiagram\n  Class "Sach" {\n    +ten: string\n  }',
]) {
  await assert.rejects(mermaid.parse(code), code);
  assert.ok(await mermaid.parse(repair(code)), code);
}
for (const code of ['flowchart LR\nA["x"] --> B(["y"]) --> C[[z]]\nC --o D{{h}}', 'erDiagram\nA ||--o{ B : has\nA {\n string x\n}', 'classDiagram\nclass A {\n +x\n}', 'pie\n"A" : 1']) {
  assert.ok(await mermaid.parse(code), code);
  assert.ok(await mermaid.parse(repair(code)), `repair breaks ${code}`);
}

// The built panel is there, fits the package limit, names its licenses and cannot reach outside.
const panel = new URL('../plugins/diagram/', import.meta.url);
assert.ok(statSync(new URL('panel.js', panel)).size < 4_000_000);
assert.match(readFileSync(new URL('panel.js', panel), 'utf8').slice(0, 300), /MIT License/);
assert.match(readFileSync(new URL('NOTICES.txt', panel), 'utf8'), /d3-sankey[\s\S]*BSD 3-Clause/);
assert.doesNotMatch(readFileSync(new URL('panel.html', panel), 'utf8'), /https?:/);
console.log('Diagram checks passed.');
