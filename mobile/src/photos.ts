// Photos are made smaller and written again as JPEG on the phone. Drawing on a canvas keeps
// only the pixels, so the place, time and camera stored in the file never leave the device.

export type Photo = { id: number; data: string; preview: HTMLCanvasElement };
export const MAX_PHOTOS = 4;
const MAX_SIDE = 1600;
const MAX_BYTES = 5 * 1024 * 1024;

/** Size after shrinking to fit; never larger than the photo. */
export function fit(width: number, height: number, side: number): [number, number] {
  const scale = Math.min(1, side / Math.max(width, height));
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
}

function draw(source: CanvasImageSource, width: number, height: number): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d")!;
  context.fillStyle = "#fff"; // JPEG has no transparency
  context.fillRect(0, 0, width, height);
  context.imageSmoothingQuality = "high";
  context.drawImage(source, 0, 0, width, height);
  return canvas;
}

/** Photos chosen but not sent, by chat; kept in memory only, so they survive signing in again. */
export const heldPhotos = new Map<string, Photo[]>();

let count = 0;
export async function readPhoto(file: File): Promise<Photo> {
  const bitmap = await createImageBitmap(file); // also turns the photo upright
  try {
    const full = draw(bitmap, ...fit(bitmap.width, bitmap.height, MAX_SIDE));
    const preview = draw(full, ...fit(full.width, full.height, 320));
    for (const quality of [0.85, 0.7, 0.5]) {
      const blob = await new Promise<Blob | null>((resolve) => full.toBlob(resolve, "image/jpeg", quality));
      if (!blob || blob.type !== "image/jpeg") break;
      if (blob.size > MAX_BYTES) continue;
      const bytes = new Uint8Array(await blob.arrayBuffer());
      let text = "";
      for (let at = 0; at < bytes.length; at += 0x8000) text += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
      return { id: ++count, data: btoa(text), preview };
    }
    throw new Error("the photo could not be written as JPEG");
  } finally {
    bitmap.close();
  }
}
