// Reads a text/event-stream body: bytes in, whole events out, wherever the network cut them.

export type StreamEvent = { id: number | null; data: string };

export function sseParser(): (chunk: Uint8Array) => StreamEvent[] {
  const decoder = new TextDecoder();
  let rest = "";
  let id: number | null = null;
  let data: string[] = [];
  return (chunk) => {
    rest += decoder.decode(chunk, { stream: true });
    const events: StreamEvent[] = [];
    let start = 0;
    for (;;) {
      const rn = /\r\n|\n|\r/g;
      rn.lastIndex = start;
      const end = rn.exec(rest);
      // A lone \r at the very end may be half of \r\n.
      if (!end || (end[0] === "\r" && end.index === rest.length - 1)) break;
      const line = rest.slice(start, end.index);
      start = end.index + end[0].length;
      if (line === "") {
        if (data.length) events.push({ id, data: data.join("\n") });
        data = [];
        id = null;
        continue;
      }
      const colon = line.indexOf(":");
      if (colon === 0) continue; // a comment that keeps the connection open
      const field = colon < 0 ? line : line.slice(0, colon);
      const value = colon < 0 ? "" : line.slice(colon + 1).replace(/^ /, "");
      if (field === "data") data.push(value);
      else if (field === "id" && /^\d+$/.test(value)) id = Number(value);
    }
    rest = rest.slice(start);
    return events;
  };
}
