// The clip half of a character panel (docs/plugins.md, "Panel nhân vật"): the app asks for a cue
// and gets one picture holding every frame of a short loop, which it stores and plays next to
// the answer. A picture needs no video codec, keeps transparency and never runs live 3D.

export type ClipRequest = { type: "harness:clip"; cue: string; size: number; columns: number; rows: number };

/** Draws one frame on a square of `size` pixels; `phase` runs 0 → 1 over the loop. */
export type DrawFrame = (ctx: CanvasRenderingContext2D, phase: number, size: number) => void;

export function post(data: Record<string, unknown>, transfer: Transferable[] = []) {
  window.parent.postMessage(data, "*", transfer);
}

/** Tells the app the character is ready to be drawn, or why it is not. */
export function loaded(error?: string) {
  post({ type: "harness:loaded", ok: !error, error });
}

/** Draws the loop and sends it to the app. */
export async function sendClip({ cue, size, columns, rows }: ClipRequest, draw: DrawFrame) {
  try {
    const sheet = document.createElement("canvas");
    sheet.width = size * columns;
    sheet.height = size * rows;
    const ctx = sheet.getContext("2d");
    if (!ctx) throw new Error("no 2D canvas");
    const count = columns * rows;
    for (let frame = 0; frame < count; frame++) {
      ctx.save();
      ctx.translate((frame % columns) * size, Math.floor(frame / columns) * size);
      ctx.beginPath();
      ctx.rect(0, 0, size, size);
      ctx.clip();
      draw(ctx, frame / count, size);
      ctx.restore();
      // A pause now and then keeps the app's window responsive.
      if (frame % 6 === 5) await new Promise((done) => setTimeout(done, 0));
    }
    const blob = await new Promise<Blob | null>((done) => sheet.toBlob(done, "image/webp", 0.86));
    if (!blob) throw new Error("no picture");
    const data = await blob.arrayBuffer();
    post({ type: "harness:clip", cue, data }, [data]);
  } catch (error) {
    console.error(error);
    post({ type: "harness:clip", cue, data: null, error: "Không vẽ được nhân vật trên máy này." });
  }
}
