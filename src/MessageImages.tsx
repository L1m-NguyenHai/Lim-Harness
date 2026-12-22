import { useEffect, useState } from "react";
import { core } from "./core";
import { t } from "./i18n";

// Images already fetched this session, by "messageId/index".
const fetched = new Map<string, string>();

/** The images of a sent message: local copies right after sending, otherwise read from the runtime. */
export function MessageImages({ messageId, count, urls }: { messageId: string; count: number; urls?: string[] }) {
  const pick = () => Array.from({ length: count }, (_, index) => urls?.[index] ?? fetched.get(`${messageId}/${index}`));
  const [shown, setShown] = useState(pick);
  const [large, setLarge] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setShown(pick());
    for (let index = 0; index < count; index++) {
      const key = `${messageId}/${index}`;
      if (urls?.[index] || fetched.has(key)) continue;
      core.messageImage(messageId, index).then((url) => {
        fetched.set(key, url);
        if (live) setShown(pick());
      }).catch(() => {});
    }
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [messageId, count, urls]);
  return (
    <div className="message-images">
      {shown.map((url, index) => url
        ? <button key={index} type="button" className="message-image" title={t("Xem ảnh lớn")} onClick={() => setLarge(url)}><img src={url} alt={t("Ảnh {0}", index + 1)} /></button>
        : <div key={index} className="message-image message-image-loading" aria-label={t("Đang tải ảnh")} />)}
      {large && (
        <button type="button" className="image-viewer" aria-label={t("Đóng ảnh")} onClick={() => setLarge(null)}>
          <img src={large} alt={t("Ảnh đã gửi")} />
        </button>
      )}
    </div>
  );
}
