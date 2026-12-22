import { useState } from "react";
import { core } from "./core";
import { segments, splitParts } from "./sent";
import type { SentRequest } from "./sent";
import { t, tr } from "./i18n";

const ROLE: Record<string, string> = {
  system: t("Hướng dẫn hệ thống"), prompt: t("Nội dung"), user: t("Tin của bạn"), assistant: t("Câu trả lời trước"),
  thinking: t("Phần suy nghĩ trước"), tool: t("Kết quả công cụ"), tool_calls: t("Lệnh gọi công cụ"),
};

function Pair({ text, values }: { text: string; values: SentRequest["values"] }) {
  const pieces = segments(text, values);
  return <div className="sent-pair">
    <p><span className="sr-only">{t("Trên máy bạn: ")}</span>{pieces.map((piece, i) => piece.masked ? <mark key={i}>{piece.original}</mark> : piece.original)}</p>
    <p><span className="sr-only">{t("Đã gửi: ")}</span>{pieces.map((piece, i) => piece.masked ? <mark key={i} className="is-sent">{piece.sent}</mark> : piece.sent)}</p>
  </div>;
}

/** Under an answer from an online model: the user's text next to what actually left the machine. */
export default function SentCompare({ runId, model }: { runId: string; model: string }) {
  const [sent, setSent] = useState<SentRequest | null>();
  const [error, setError] = useState("");
  function load() {
    if (sent) return;
    setError("");
    core.sentRequest(runId).then(setSent).catch((reason) => setError(tr(String(reason))));
  }
  const { question, rest } = splitParts(sent?.parts ?? []);
  const count = Object.keys(sent?.values ?? {}).length;
  return <details className="message-sources sent-compare" onToggle={(event) => { if (event.currentTarget.open) load(); }}>
    <summary>{t("Xem bản đã gửi ra ngoài")}</summary>
    {error ? <p role="alert">{t("Không đọc được bản đã gửi: ")}{error}</p>
      : sent === undefined ? <p role="status">{t("Đang đọc…")}</p>
      : sent === null ? <p>{t("Bản gửi của lượt này không còn được lưu.")}</p>
      : <>
        <p>{count ? t("Đã che {0} giá trị trước khi gửi.", count) : t("Bộ lọc không thấy gì cần che, nên nội dung được gửi nguyên văn.")}{!sent.answered && t(" Model chưa trả lời, nên không chắc nội dung đã tới nơi.")}</p>
        <div className="sent-pair sent-head" aria-hidden="true"><strong>{t("Trên máy bạn")}</strong><strong>{t("Đã gửi tới ")}{model}</strong></div>
        {question && <Pair text={question.text} values={sent.values} />}
        {(rest.length > 0 || sent.tools > 0) && <details className="sent-rest">
          <summary>{t("Phần gửi kèm")}{rest.length > 0 && t(" · {0} đoạn", rest.length)}{sent.tools > 0 && t(" · mô tả {0} công cụ", sent.tools)}</summary>
          {rest.map((part, i) => <section key={i}><small>{ROLE[part.role] ?? part.role}</small><Pair text={part.text} values={sent.values} /></section>)}
        </details>}
      </>}
  </details>;
}
