import { t } from "./i18n.ts";
/** One turn's request to an online model, as the runtime kept it (Shield::sent). */
export type SentRequest = {
  parts: { role: string; text: string }[];
  /** Placeholder → real value; empty for a key or password, which is never stored. */
  values: Record<string, string>;
  tools: number;
  /** False: the model never began to answer, so the request may not have arrived. */
  answered: boolean;
};
export type Segment = { sent: string; original: string; masked: boolean };

/** Splits a sent text so both versions can be shown with the masked places marked. */
export function segments(text: string, values: Record<string, string>): Segment[] {
  return text.split(/(\[[A-Z]+_\d+\])/).filter(Boolean).map((piece) => Object.hasOwn(values, piece)
    ? { sent: piece, original: values[piece] || t("khoá hoặc mật khẩu, không lưu lại"), masked: true }
    : { sent: piece, original: piece, masked: false });
}

/** The user's newest message first; the rest of the request in the order sent. */
export function splitParts(parts: SentRequest["parts"]) {
  const at = parts.map((part) => part.role).lastIndexOf("user");
  return { question: parts[at], rest: parts.filter((_, index) => index !== at) };
}
