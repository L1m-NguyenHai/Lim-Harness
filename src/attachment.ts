/** A text file attached in the composer; its text travels inside the user's message. */
export type Attachment = { name: string; text: string };

// Same marker as runtime turn.rs question_without_attachment.
const MARK = "Tệp: ";

export function messageText(draft: string, attachment: Attachment | null) {
  return [draft.trim(), attachment ? `${MARK}${attachment.name}\n${attachment.text}` : ""].filter(Boolean).join("\n\n").trim();
}

/** Name the text read from images travels under (runtime image_text.rs MARK). */
export const IMAGE_TEXT = "Nội dung ảnh (đọc trên máy)";

/** A message for an online model: what a local model read from its images, never the images. */
export function withImageText(question: string, text: string) {
  return messageText(question, { name: IMAGE_TEXT, text: `(Bạn không nhận ảnh gốc. Đây là chữ và mô tả do một model trên máy người dùng đọc, có thể có chỗ sai.)\n${text.trim()}` });
}

/** The question and the attached file's name, so a message shows the file as a chip, not its text. */
export function splitAttachment(text: string): { question: string; fileName: string | null } {
  const at = text.startsWith(MARK) ? 0 : text.indexOf(`\n\n${MARK}`);
  if (at < 0) return { question: text, fileName: null };
  const rest = text.slice(at).replace(/^\n\n/, "").slice(MARK.length);
  return { question: text.slice(0, at).trim(), fileName: rest.split("\n", 1)[0].trim() };
}

/** Context one image takes (runtime images.rs IMAGE_TOKENS; qwen3.5: 1024×1024 ≈ 1.026 tokens). */
export const IMAGE_TOKENS = 1040;
export const MAX_IMAGES = 4;
/** Image chosen in the composer, already shrunk; `url` is a data: URL. */
export type ImageDraft = { name: string; url: string };

/** Size that keeps the long side within `max` px; small images stay as they are. */
export function fitSize(width: number, height: number, max = 1024) {
  const scale = Math.min(1, max / Math.max(width, height));
  return { width: Math.round(width * scale), height: Math.round(height * scale) };
}

/** Same rule as runtime new_message_fits: the text's tokens, every image and a small margin within `room`. */
export function imagesFit(textTokens: number, images: number, room: number) {
  return images === 0 || textTokens + images * IMAGE_TOKENS + 16 <= room;
}

/** A photo shrunk to at most 1024 px and re-encoded as JPEG, as a data URL. */
export async function shrinkImage(file: File): Promise<string> {
  const bitmap = await createImageBitmap(file);
  const { width, height } = fitSize(bitmap.width, bitmap.height);
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("canvas");
  // JPEG has no transparency: paint transparent areas white rather than black.
  context.fillStyle = "#fff";
  context.fillRect(0, 0, width, height);
  context.drawImage(bitmap, 0, 0, width, height);
  bitmap.close();
  return canvas.toDataURL("image/jpeg", 0.85);
}
