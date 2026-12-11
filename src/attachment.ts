/** A text file attached in the composer; its text travels inside the user's message. */
export type Attachment = { name: string; text: string };

// Same marker as runtime turn.rs question_without_attachment.
const MARK = "Tệp: ";

export function messageText(draft: string, attachment: Attachment | null) {
  return [draft.trim(), attachment ? `${MARK}${attachment.name}\n${attachment.text}` : ""].filter(Boolean).join("\n\n").trim();
}

/** The question and the attached file's name, so a message shows the file as a chip, not its text. */
export function splitAttachment(text: string): { question: string; fileName: string | null } {
  const at = text.startsWith(MARK) ? 0 : text.indexOf(`\n\n${MARK}`);
  if (at < 0) return { question: text, fileName: null };
  const rest = text.slice(at).replace(/^\n\n/, "").slice(MARK.length);
  return { question: text.slice(0, at).trim(), fileName: rest.split("\n", 1)[0].trim() };
}
