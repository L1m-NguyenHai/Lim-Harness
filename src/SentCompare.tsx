import { useState } from "react";
import { core } from "./core";
import { segments, splitParts } from "./sent";
import type { SentRequest } from "./sent";

const ROLE: Record<string, string> = {
  system: "Hướng dẫn hệ thống", prompt: "Nội dung", user: "Tin của bạn", assistant: "Câu trả lời trước",
  thinking: "Phần suy nghĩ trước", tool: "Kết quả công cụ", tool_calls: "Lệnh gọi công cụ",
};

function Pair({ text, values }: { text: string; values: SentRequest["values"] }) {
  const pieces = segments(text, values);
  return <div className="sent-pair">
    <p><span className="sr-only">Trên máy bạn: </span>{pieces.map((piece, i) => piece.masked ? <mark key={i}>{piece.original}</mark> : piece.original)}</p>
    <p><span className="sr-only">Đã gửi: </span>{pieces.map((piece, i) => piece.masked ? <mark key={i} className="is-sent">{piece.sent}</mark> : piece.sent)}</p>
  </div>;
}

/** Under an answer from an online model: the user's text next to what actually left the machine. */
export default function SentCompare({ runId, model }: { runId: string; model: string }) {
  const [sent, setSent] = useState<SentRequest | null>();
  const [error, setError] = useState("");
  function load() {
    if (sent) return;
    setError("");
    core.sentRequest(runId).then(setSent).catch((reason) => setError(String(reason)));
  }
  const { question, rest } = splitParts(sent?.parts ?? []);
  const count = Object.keys(sent?.values ?? {}).length;
  return <details className="message-sources sent-compare" onToggle={(event) => { if (event.currentTarget.open) load(); }}>
    <summary>Xem bản đã gửi ra ngoài</summary>
    {error ? <p role="alert">Không đọc được bản đã gửi: {error}</p>
      : sent === undefined ? <p role="status">Đang đọc…</p>
      : sent === null ? <p>Bản gửi của lượt này không còn được lưu.</p>
      : <>
        <p>{count ? `Đã che ${count} giá trị trước khi gửi.` : "Bộ lọc không thấy gì cần che, nên nội dung được gửi nguyên văn."}{!sent.answered && " Model chưa trả lời, nên không chắc nội dung đã tới nơi."}</p>
        <div className="sent-pair sent-head" aria-hidden="true"><strong>Trên máy bạn</strong><strong>Đã gửi tới {model}</strong></div>
        {question && <Pair text={question.text} values={sent.values} />}
        {(rest.length > 0 || sent.tools > 0) && <details className="sent-rest">
          <summary>Phần gửi kèm{rest.length > 0 && ` · ${rest.length} đoạn`}{sent.tools > 0 && ` · mô tả ${sent.tools} công cụ`}</summary>
          {rest.map((part, i) => <section key={i}><small>{ROLE[part.role] ?? part.role}</small><Pair text={part.text} values={sent.values} /></section>)}
        </details>}
      </>}
  </details>;
}
