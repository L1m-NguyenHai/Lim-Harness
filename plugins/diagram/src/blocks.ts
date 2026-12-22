/** A mermaid code block of an answer; `done` once its closing fence was written. */
export type Block = { code: string; done: boolean };

/** The mermaid blocks of an answer that may still be streaming. */
export function mermaidBlocks(text: string): Block[] {
  const blocks: Block[] = [];
  let open: { fence: string; indent: number; lines: string[]; mermaid: boolean } | null = null;
  for (const line of text.split("\n")) {
    if (open) {
      const close = line.trim();
      if (close.startsWith(open.fence) && /^(`+|~+)$/.test(close)) {
        if (open.mermaid) blocks.push({ code: open.lines.join("\n").trim(), done: true });
        open = null;
      } else {
        // A block inside a list is indented like its fence.
        open.lines.push(line.slice(0, open.indent).trim() ? line : line.slice(open.indent));
      }
      continue;
    }
    const start = line.match(/^(\s*)(?:[-*+]\s+|\d+[.)]\s+)?(`{3,}|~{3,})\s*([\w-]*)/);
    if (start) open = { fence: start[2], indent: start[1].length, lines: [], mermaid: start[3].toLowerCase() === "mermaid" };
  }
  if (open?.mermaid) blocks.push({ code: open.lines.join("\n").trim(), done: false });
  return blocks.filter((block) => block.code);
}

/** Mistakes small models often make, mended. Used only when the code as written does not parse. */
export function repair(code: string): string {
  const [head = "", ...body] = code.split("\n");
  if (/^\s*(flowchart|graph)\b/i.test(head)) {
    // Brackets and quotes inside a label: the whole label goes in quotes.
    const quoted = (label: string) => `"${label.trim().replace(/^"|"$/g, "").replaceAll('"', "'")}"`;
    return [head, ...body.map((line) => line
      .replace(/\b(\w+)\[(?![[(/\\])(.*?)\](?=\s*(?:$|;|&|:::|[-=.<ox]))/g, (_, id: string, label: string) => `${id}[${quoted(label)}]`)
      .replace(/\b(\w+)\{(?!\{)(.*?)\}(?=\s*(?:$|;|&|:::|[-=.<ox]))/g, (_, id: string, label: string) => `${id}{${quoted(label)}}`)
      .replace(/\|([^|\n]+)\|/g, (_, label: string) => `|${quoted(label)}|`))].join("\n");
  }
  if (/^\s*erDiagram\b/.test(head)) {
    // "ORDER : date" is a class diagram's way to write an attribute.
    const attributes = new Map<string, Set<string>>();
    const kept = body.filter((line) => {
      const match = line.match(/^\s*(\w+)\s*:\s*\+?\s*(\w+)\s*$/);
      if (match) attributes.set(match[1], (attributes.get(match[1]) ?? new Set()).add(match[2]));
      return !match;
    });
    return [head, ...kept, ...[...attributes].map(([name, list]) => `${name} {\n${[...list].map((item) => `  string ${item}`).join("\n")}\n}`)].join("\n");
  }
  if (/^\s*classDiagram\b/.test(head)) return [head, ...body.map((line) => line.replace(/^(\s*)class\s+"(\w+)"/i, "$1class $2").replace(/^(\s*)Class\b/, "$1class"))].join("\n");
  return code;
}
