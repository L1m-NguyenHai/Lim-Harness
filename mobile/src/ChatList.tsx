import { useState } from "react";
import { CircleUserRound, Ellipsis, Pencil, Plus, Trash2 } from "lucide-react";
import { call } from "./api.ts";
import { errorText, t, when } from "./i18n.ts";
import { setDraft } from "./storage.ts";
import type { ChatRow } from "./types.ts";
import type { Route } from "./App.tsx";
import { Dialog, Field, Logo, Problem } from "./parts.tsx";

export default function ChatList({ chats, problem, route, onRefresh }: {
  chats: ChatRow[] | null; problem: string; route: Route; onRefresh: () => Promise<void>;
}) {
  const [chosen, setChosen] = useState<ChatRow | null>(null);
  const open = route.view === "chat" ? route.id : null;
  return <nav className="pane-list" aria-label={t("chats.title")}>
    <header className="bar">
      <Logo />
      <h1 tabIndex={-1}>Open Harness</h1>
      <a className={`icon${route.view === "account" ? " on" : ""}`} href="#/account" aria-label={t("chats.account")}><CircleUserRound /></a>
    </header>
    <a className="new-chat" href="#/chat/new"><Plus aria-hidden="true" />{t("chats.new")}</a>
    <div className="scroll">
      <h2 className="label">{t("chats.recent")}</h2>
      <Problem>{problem}</Problem>
      {chats?.length === 0 && <p className="help inset">{t("chats.empty")}</p>}
      <ul className="chats">{chats?.map((chat) => {
        const title = chat.title || t("chats.untitled");
        return <li key={chat.id} className={chat.id === open ? "selected" : ""}>
          <a href={`#/chat/${encodeURIComponent(chat.id)}`} aria-current={chat.id === open ? "page" : undefined}>
            <span className="chat-title">{title}</span>
            {chat.running
              ? <span className="running"><i className="dot" aria-hidden="true" />{t("chats.running")}</span>
              : <time dateTime={new Date(chat.updated).toISOString()}>{when(chat.updated)}</time>}
          </a>
          <button type="button" className="icon" aria-label={t("chats.options", title)} onClick={() => setChosen(chat)}><Ellipsis /></button>
        </li>;
      })}</ul>
    </div>
    {chosen && <ChatOptions chat={chosen} onClose={() => setChosen(null)} onDone={async (deleted) => {
      setChosen(null);
      if (deleted && chosen.id === open) location.hash = "#/";
      await onRefresh();
    }} />}
  </nav>;
}

export function ChatOptions({ chat, onClose, onDone }: {
  chat: { id: string; title: string }; onClose: () => void; onDone: (deleted: boolean, title: string) => void | Promise<void>;
}) {
  const [title, setTitle] = useState(chat.title);
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const run = async (work: () => Promise<void>, deleted: boolean) => {
    setBusy(true);
    setProblem("");
    try {
      await work();
      await onDone(deleted, title.trim());
    } catch (error) {
      setProblem(errorText(error));
      setBusy(false);
    }
  };
  const path = `/api/chats/${encodeURIComponent(chat.id)}`;
  if (deleting) return <Dialog title={t("chats.delete")} onClose={onClose}>
    <p>{t("chats.delete.confirm", chat.title || t("chats.untitled"))}</p>
    <Problem>{problem}</Problem>
    <div className="buttons">
      <button type="button" className="secondary" onClick={onClose}>{t("common.cancel")}</button>
      <button type="button" className="danger" disabled={busy} onClick={() => run(async () => { await call("DELETE", path); setDraft(chat.id, ""); }, true)}>{t("common.delete")}</button>
    </div>
  </Dialog>;
  return <Dialog title={chat.title || t("chats.untitled")} onClose={onClose}>
    <form onSubmit={(event) => { event.preventDefault(); void run(() => call("PATCH", path, { title: title.trim() }), false); }}>
      <Field label={t("chats.name")} value={title} maxLength={200} required onChange={(event) => setTitle(event.target.value)} />
      <Problem>{problem}</Problem>
      <button className="primary wide" disabled={busy || !title.trim() || title.trim() === chat.title}><Pencil aria-hidden="true" />{t("chats.rename")}</button>
    </form>
    <button type="button" className="quiet danger-text wide" onClick={() => { setProblem(""); setDeleting(true); }}><Trash2 aria-hidden="true" />{t("chats.delete")}</button>
  </Dialog>;
}
