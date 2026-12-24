// Shapes of docs/server.md, "Web API".
export type ErrorCode = "bad_request" | "signed_out" | "wrong_login" | "forbidden" | "not_found" | "busy" | "too_large" | "too_many" | "upstream" | "internal";
export type Source = { title: string; url: string };
export type Message = {
  id: string;
  role: "user" | "assistant";
  text: string;
  model?: string;
  status: "done" | "stopped" | "failed" | "running";
  error?: { code: string; message: string };
  sources?: Source[];
  images?: number;
  created: number;
};
export type RunEvent =
  | { type: "queued"; position: number }
  | { type: "started" }
  | { type: "step"; kind: "search" | "read"; text: string }
  | { type: "thinking" }
  | { type: "delta"; text: string }
  | { type: "sources"; items: Source[] }
  | { type: "done"; message: Message }
  | { type: "failed"; error: { code: string; message: string } };
export type Model = { id: string; name: string; vision: boolean };
export type ChatRow = { id: string; title: string; updated: number; running: boolean };
export type Chat = { id: string; title: string; messages: Message[]; run: string | null };
export type Me = {
  name: string;
  devices: { id: string; device: string; last_used: number; current: boolean }[];
  keys: { id: string; label: string; created: number; last_used: number | null }[];
};
