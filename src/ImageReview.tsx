import { useEffect, useState } from "react";
import { withImageText } from "./attachment";
import { core } from "./core";
import { locale, t, tr } from "./i18n";
import { utf8Bytes } from "./context-usage";

/** What a local model read from the images of a message for an online model (image_text.rs). */
export type ImageReading = { session: string; model: string; images: unknown; question: string; text: string; reader: string };
type Preview = { of: string; text: string; masked: Record<string, number>; ner: boolean };

/** Before images "go" to an online model: the text sent instead of them, to check and correct. */
export function ImageReview({ reading, modelLabel, limit, onSend, onCancel }: { reading: ImageReading; modelLabel: string; limit: number; onSend: (message: string) => void; onCancel: () => void }) {
  const [text, setText] = useState(reading.text);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState("");
  const message = withImageText(reading.question, text);
  const tooLong = utf8Bytes(message) > limit;

  // The filter runs on every edit; sending waits for the result of the text on screen.
  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      core.onlinePreview(reading.session, message)
        .then((result) => { if (live) { setPreview({ of: message, ...result }); setError(""); } })
        .catch((reason) => { if (live) { setPreview(null); setError(tr(String(reason))); } });
    }, 300);
    return () => { live = false; clearTimeout(timer); };
  }, [message, reading.session]);

  const ready = preview?.of === message && !error && !tooLong && !!text.trim();
  return <section className="cloud-review" aria-labelledby="image-review-title">
    <strong id="image-review-title">{t("Nội dung gửi thay cho ảnh tới {0}", modelLabel)}</strong>
    <p>{t("{0} đã đọc ảnh ngay trên máy. Ảnh gốc không được gửi. Hãy sửa chỗ đọc sai và xoá phần cần giữ kín.", reading.reader)}</p>
    <textarea aria-label={t("Nội dung đọc từ ảnh")} value={text} rows={5} onChange={(event) => setText(event.target.value)} />
    {error ? <p role="alert">{error}</p>
      : tooLong ? <p role="alert">{t("Nội dung dùng {0} / {1} byte UTF-8. Hãy rút gọn trước khi gửi.", utf8Bytes(message).toLocaleString(locale), limit.toLocaleString(locale))}</p>
      : preview && <details open>
        <summary>{t("Model online sẽ nhận · đã che {0}", Object.entries(preview.masked).map(([kind, n]) => `${n} ${kind}`).join(", ") || t("không mục nào"))}</summary>
        <pre>{preview.text}</pre>
        {!preview.ner && <p>{t("Tên người, tổ chức và địa chỉ chưa được che vì NER đang tắt.")}</p>}
      </details>}
    <div className="vault-controls">
      <button type="button" className="primary-button" disabled={!ready} onClick={() => onSend(message)}>{t("Gửi nội dung này")}</button>
      <button type="button" className="secondary-button" onClick={onCancel}>{t("Huỷ")}</button>
    </div>
  </section>;
}
