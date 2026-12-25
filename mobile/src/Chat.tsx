import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowDown, ArrowLeft, ArrowUp, Camera, Ellipsis, Globe, ImageIcon, ImagePlus, Search, FileText, PencilLine, Square, WifiOff, X } from "lucide-react";
import { call, onWake, open, type ApiError } from "./api.ts";
import { errorText, t } from "./i18n.ts";
import { draft, setDraft } from "./storage.ts";
import { heldPhotos, MAX_PHOTOS, readPhoto, type Photo } from "./photos.ts";
import { followRun, newRun, settled, withMessage, type Run } from "./run.ts";
import type { Chat as ChatData, Message, Model, Source } from "./types.ts";
import { CopyButton, Dialog, Logo, Problem } from "./parts.tsx";
import Markdown, { WebLink } from "./Markdown.tsx";
import { ChatOptions } from "./ChatList.tsx";

type Shown = Message & { photos?: Photo[] };
const NEW = "new";
const MAX_TEXT = 32 * 1024;

export default function Chat({ id: givenId, models, onCreated, onChanged }: {
  id: string | null; models: { models: Model[]; default: string } | null; onCreated: (id: string) => void; onChanged: () => Promise<void>;
}) {
  const [id, setId] = useState(givenId);
  const [title, setTitle] = useState("");
  const [messages, setMessages] = useState<Shown[] | null>(givenId ? null : []);
  const [runId, setRunId] = useState<string | null>(null);
  const [run, setRun] = useState<Run>(newRun);
  const [connected, setConnected] = useState(true);
  const [stopping, setStopping] = useState(false);
  const [missing, setMissing] = useState(false);
  const [problem, setProblem] = useState("");
  const [options, setOptions] = useState(false);
  const [said, setSaid] = useState("");
  const [compose, setCompose] = useState<{ text: string } | null>(null);
  const [chosenModel, setChosenModel] = useState("");

  const turn = useRef(0);
  const sending = useRef(false);

  const load = useCallback(async (chat: string) => {
    const mine = ++turn.current;
    const data = await call<ChatData>("GET", `/api/chats/${encodeURIComponent(chat)}`);
    if (mine !== turn.current) return data; // a message went out or a newer copy was asked for meanwhile
    setTitle(data.title);
    setMessages((old) => settled(data.messages, data.run).map((message) => {
      // Photos sent from this screen stay visible; the server gives back only their number.
      const photos = message.images ? old?.find((item) => item.photos && item.text === message.text)?.photos : undefined;
      return photos ? { ...message, photos } : message;
    }));
    setRunId(data.run);
    return data;
  }, []);

  const reload = useCallback((chat: string) => load(chat).then(() => setProblem(""), (error: ApiError) => {
    if (error.code === "not_found") setMissing(true);
    else setProblem(errorText(error));
  }), [load]);
  useEffect(() => { if (givenId) void reload(givenId); }, []); // eslint-disable-line -- a chat made here is already on screen
  // Another device may have gone on with this chat while the phone slept.
  useEffect(() => { if (id && !runId && !missing) return onWake(() => { if (!sending.current) void reload(id); }); }, [id, runId, missing, reload]);

  useEffect(() => {
    if (!runId || !id) return;
    const stop = new AbortController();
    let latest = newRun(), timer = 0;
    setRun(latest);
    setConnected(true);
    setStopping(false);
    void followRun(runId, {
      open, onWake, signal: stop.signal, onLink: setConnected,
      onChange: (next) => {
        latest = next;
        // Drawing a few times a second is enough and keeps long answers smooth.
        timer ||= window.setTimeout(() => { timer = 0; if (!stop.signal.aborted) setRun(latest); }, 80);
      },
    }).then((end) => {
      clearTimeout(timer);
      if (stop.signal.aborted) return;
      if (!end) { setRunId(null); void reload(id); return; }
      const message: Message = end.message ?? {
        id: `run-${runId}`, role: "assistant", text: end.text, status: "failed", error: end.error, sources: end.sources, created: Date.now(),
      };
      setMessages((old) => withMessage(old ?? [], message));
      setRunId(null);
      setSaid(message.status === "failed" ? "" : t("chat.finished", spoken(message.text)));
      void onChanged();
    }, (error) => { if (!stop.signal.aborted) { setProblem(errorText(error)); setRunId(null); } });
    return () => { stop.abort(); clearTimeout(timer); };
  }, [runId, id, reload, onChanged]);

  const list = models?.models ?? [];
  const lastModel = messages?.findLast((message) => message.model)?.model;
  const known = (model?: string) => list.find((item) => item.id === model);
  const model = known(chosenModel) ?? known(lastModel) ?? known(models?.default) ?? list[0];

  /** true when the server took the message. */
  const send = async (text: string, photos: Photo[], web: boolean): Promise<boolean> => {
    setProblem("");
    setSaid("");
    let chat = id;
    const before = messages?.filter((message) => message.role === "user").length ?? 0;
    sending.current = true;
    turn.current++;
    try {
      if (!chat) {
        chat = (await call<{ id: string }>("POST", "/api/chats")).id;
        setId(chat);
        onCreated(chat);
      }
      const { run: started } = await call<{ run: string }>("POST", `/api/chats/${encodeURIComponent(chat)}/messages`, {
        text, model: model!.id, web, images: photos.map((photo) => ({ type: "image/jpeg", data: photo.data })),
      }, 180);
      setMessages((old) => [...old ?? [], { id: `sent-${started}`, role: "user", text, status: "done", created: Date.now(), images: photos.length, photos }]);
      setRunId(started);
      if (!title) setTitle(text.split("\n")[0].slice(0, 80));
      void onChanged();
      return true;
    } catch (error) {
      const { code } = error as ApiError;
      if ((code === "offline" || code === "busy") && chat) {
        // The reply got lost, but the request may have arrived; browsers may even have sent it
        // a second time on their own, which then finds the chat busy.
        try {
          const now = (await load(chat)).messages.filter((message) => message.role === "user");
          if (now.length > before && now.at(-1)!.text === text) { void onChanged(); return true; }
        } catch {
          setProblem(code === "busy" ? errorText(error) : t("chat.unsure"));
          return false;
        }
      }
      setProblem(errorText(error));
      return false;
    } finally {
      sending.current = false;
    }
  };

  const stop = async () => {
    setStopping(true);
    try { await call("POST", `/api/runs/${encodeURIComponent(runId!)}/stop`); } catch (error) {
      if ((error as ApiError).code === "not_found") return; // it ended meanwhile
      setStopping(false);
      setProblem(errorText(error));
    }
  };

  const phase = !runId ? "" : !connected ? t("chat.reconnecting") : stopping ? t("chat.stopping")
    : run.phase === "queued" ? run.position > 1 ? t("chat.queued", run.position - 1) : t("chat.queued.next")
    : t(({ connecting: "chat.connecting", started: "chat.started", thinking: "chat.thinking", search: "chat.searching", read: "chat.reading", answering: "chat.answering" } as const)[run.phase]);

  // Keeps to the end of the answer unless the person scrolled up to read.
  const scroller = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const [away, setAway] = useState(false);
  const lastTop = useRef(0);
  const toEnd = () => { const box = scroller.current; if (box) { box.scrollTop = box.scrollHeight; lastTop.current = box.scrollTop; } };
  // The least move up stops the following, or new text would pull a dragging finger back down.
  const noteScroll = () => {
    const box = scroller.current!, gap = box.scrollHeight - box.scrollTop - box.clientHeight;
    if (box.scrollTop < lastTop.current && gap > 2) following.current = false;
    else if (gap < 30) following.current = true;
    lastTop.current = box.scrollTop;
  };
  useLayoutEffect(() => {
    if (scroller.current!.scrollTop < lastTop.current - 2) noteScroll(); // moved, but not reported yet
    if (following.current) toEnd();
  }, [messages, run, runId, problem]); // eslint-disable-line
  useEffect(() => {
    const watcher = new ResizeObserver(() => { if (following.current) toEnd(); });
    watcher.observe(scroller.current!);
    return () => watcher.disconnect();
  }, []);

  const lastQuestion = messages?.findLast((message) => message.role === "user");
  const again = useCallback(() => setCompose({ text: lastQuestion?.text ?? "" }), [lastQuestion?.text]);

  return <div className="page chat">
    <header className="bar">
      <a className="icon back" href="#/" aria-label={t("common.back")}><ArrowLeft /></a>
      <h1 tabIndex={-1}>{title || t("chats.untitled")}</h1>
      {id && !missing && <button type="button" className="icon" aria-label={t("chats.options", title || t("chats.untitled"))} onClick={() => setOptions(true)}><Ellipsis /></button>}
    </header>
    <div className="scroll" ref={scroller} onScroll={() => { noteScroll(); setAway(!following.current); }}>
      {missing ? <p className="empty help">{t("chat.missing")}</p>
        : messages === null ? !problem && <p className="empty help" role="status">{t("chat.loading")}</p>
        : messages.length === 0 && !runId ? <div className="empty welcome"><Logo /><p>{t("chat.welcome")}</p></div>
        : <div className="messages">
          {messages.map((message, index) => <Bubble key={message.id} message={message} onAgain={index === messages.length - 1 && message.status === "failed" ? again : undefined} />)}
          {runId && <article className="message assistant" aria-busy="true">
            <h2 className="unseen">{t("chat.assistant")}</h2>
            <Steps steps={run.steps} />
            {run.text && <Markdown text={run.text} />}
            {(run.phase !== "answering" || !connected || stopping) && <p className={`phase${connected ? "" : " lost"}`} aria-hidden="true">{connected ? <i className="dot" /> : <WifiOff />}{phase}</p>}
          </article>}
        </div>}
    </div>
    <p className="unseen" role="status">{runId ? phase : said}</p>
    {!missing && <div className="foot">
      {away && <button type="button" className="to-end" aria-label={t("chat.bottom")} onClick={() => { following.current = true; setAway(false); toEnd(); }}><ArrowDown /></button>}
      <Problem>{problem && <>{problem}{messages === null && id && <button type="button" className="quiet" onClick={() => void reload(id)}>{t("app.retry")}</button>}</>}</Problem>
      <Composer place={id ?? NEW} preset={compose} model={model} models={models && list} onModel={setChosenModel}
        running={Boolean(runId)} stopping={stopping} ready={messages !== null} onStop={stop}
        onSend={(text, photos, web) => { following.current = true; return send(text, photos, web); }} />
    </div>}
    {options && id && <ChatOptions chat={{ id, title }} onClose={() => setOptions(false)} onDone={(deleted, name) => {
      setOptions(false);
      if (deleted) location.hash = "#/";
      else setTitle(name);
      void onChanged();
    }} />}
  </div>;
}

/** The start of an answer without its formatting marks, for screen readers. */
const spoken = (text: string) => text.replace(/\]\([^)]*\)|[*_`#|[\]]|-{3,}/g, " ").replace(/\s+/g, " ").slice(0, 800);

const Steps = ({ steps }: { steps: Run["steps"] }) => steps.length === 0 ? null : <ul className="steps">{steps.map((step, index) => <li key={index}>
  {step.kind === "search" ? <Search aria-hidden="true" /> : <FileText aria-hidden="true" />}<span>{t(step.kind === "search" ? "chat.step.search" : "chat.step.read", step.text)}</span>
</li>)}</ul>;

const host = (url: string) => { try { return new URL(url).hostname.replace(/^www\./, ""); } catch { return url; } };
const Sources = ({ items }: { items: Source[] }) => <details className="sources">
  <summary>{t("chat.sources", items.length)}</summary>
  <ol>{items.map((item, index) => <li key={index}><WebLink href={item.url}>{item.title || host(item.url)}</WebLink> <small>{host(item.url)}</small></li>)}</ol>
</details>;

const Bubble = memo(function Bubble({ message, onAgain }: { message: Shown; onAgain?: () => void }) {
  const mine = message.role === "user";
  return <article className={`message ${message.role}`}>
    <h2 className="unseen">{t(mine ? "chat.you" : "chat.assistant")}</h2>
    {mine ? <>
      {message.photos?.length ? <div className="photos">{message.photos.map((photo, index) => <Thumb key={photo.id} photo={photo} label={t("chat.photo.alt", index + 1)} />)}</div>
        : message.images ? <p className="photo-count"><ImageIcon aria-hidden="true" />{t("chat.photo.count", message.images)}</p> : null}
      {message.text && <p className="bubble">{message.text}</p>}
    </> : <>
      {message.model && <p className="author">{message.model}</p>}
      {message.text && <Markdown text={message.text} />}
      {message.error && <p className="problem" role="alert">{errorText(message.error)}</p>}
      {message.sources && message.sources.length > 0 && <Sources items={message.sources} />}
      <div className="after">
        {message.text && <CopyButton text={message.text} />}
        {message.status === "stopped" && <span className="help">{t("chat.stopped")}</span>}
        {onAgain && <button type="button" className="quiet" onClick={onAgain}><PencilLine aria-hidden="true" />{t("chat.again")}</button>}
      </div>
    </>}
  </article>;
});

/** Shows the pixels on a canvas, so the page needs no blob: or data: addresses. */
function Thumb({ photo, label }: { photo: Photo; label: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => { ref.current!.getContext("2d")!.drawImage(photo.preview, 0, 0); }, [photo]);
  return <canvas ref={ref} role="img" aria-label={label} width={photo.preview.width} height={photo.preview.height} />;
}

function Composer({ place, preset, model, models, running, stopping, ready, onModel, onSend, onStop }: {
  place: string; preset: { text: string } | null; model?: Model; models: Model[] | null; running: boolean; stopping: boolean; ready: boolean;
  onModel: (id: string) => void; onSend: (text: string, photos: Photo[], web: boolean) => Promise<boolean>; onStop: () => void;
}) {
  const [text, setText] = useState(() => draft(place));
  const [photos, setPhotos] = useState<Photo[]>(() => heldPhotos.get(place) ?? []);
  const [web, setWeb] = useState(false);
  const [sending, setSending] = useState(false);
  const [reading, setReading] = useState(false);
  const [picking, setPicking] = useState(false);
  const [problem, setProblem] = useState("");
  const area = useRef<HTMLTextAreaElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const library = useRef<HTMLInputElement>(null);

  // A new chat gets its id while its first message is on the way; what is unsent moves along.
  const spot = useRef(place);
  const change = (next: string) => { setText(next); setDraft(spot.current, next); };
  const hold = (next: Photo[]) => { setPhotos(next); next.length ? heldPhotos.set(spot.current, next) : heldPhotos.delete(spot.current); };
  useLayoutEffect(() => {
    if (spot.current === place) return;
    change("");
    hold([]);
    spot.current = place;
    change(text);
    hold(photos);
  }, [place]); // eslint-disable-line
  useEffect(() => { if (preset) { change(preset.text); area.current?.focus(); } }, [preset]); // eslint-disable-line
  useLayoutEffect(() => {
    const box = area.current!;
    box.style.height = "auto";
    box.style.height = `${box.scrollHeight}px`;
  }, [text]);

  const tooLong = text.length * 3 > MAX_TEXT && new TextEncoder().encode(text).length > MAX_TEXT;
  const blind = photos.length > 0 && model !== undefined && !model.vision;
  const warning = tooLong ? t("chat.too-long") : blind ? t("chat.photo.blind") : problem;
  const can = ready && !running && !sending && !reading && !tooLong && !blind && model && text.trim() !== "";

  const send = async () => {
    if (!can) return;
    setSending(true);
    setProblem("");
    if (await onSend(text.trim(), photos, web)) { change(""); hold([]); }
    setSending(false);
  };
  const add = async (input: HTMLInputElement) => {
    const files = [...input.files ?? []];
    input.value = "";
    setPicking(false);
    if (!files.length) return;
    setReading(true);
    setProblem(files.length + photos.length > MAX_PHOTOS ? t("chat.photo.limit", MAX_PHOTOS) : "");
    let next = photos;
    for (const file of files.slice(0, MAX_PHOTOS - photos.length)) {
      try { next = [...next, await readPhoto(file)]; hold(next); } catch { setProblem(t("chat.photo.failed")); }
    }
    setReading(false);
  };

  return <form className="composer-area" onSubmit={(event) => { event.preventDefault(); void send(); }}>
    <Problem>{warning}</Problem>
    <div className="composer">
      {photos.length > 0 && <div className="photos">{photos.map((photo, index) => <div className="held" key={photo.id}>
        <Thumb photo={photo} label={t("chat.photo.alt", index + 1)} />
        <button type="button" aria-label={t("chat.photo.remove", index + 1)} disabled={sending} onClick={() => hold(photos.filter((item) => item !== photo))}><X /></button>
      </div>)}</div>}
      {reading && <p className="help" role="status">{t("chat.photo.reading")}</p>}
      <textarea ref={area} rows={1} aria-label={t("chat.message")} placeholder={t("chat.placeholder")} value={text} readOnly={sending} enterKeyHint="enter"
        onChange={(event) => change(event.target.value)}
        onKeyDown={(event) => {
          // Enter sends with a real keyboard; on a phone it starts a new line.
          if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && matchMedia("(pointer: fine)").matches) { event.preventDefault(); void send(); }
        }} />
      <div className="tools">
        {model?.vision && <button type="button" className="icon" aria-label={t("chat.photo")} disabled={sending || reading || photos.length >= MAX_PHOTOS} onClick={() => setPicking(true)}><ImagePlus /></button>}
        {models && models.length > 0 && <select aria-label={t("chat.model")} value={model?.id} onChange={(event) => onModel(event.target.value)}>
          {models.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>}
        <button type="button" className={`web${web ? " on" : ""}`} aria-label={t("chat.web")} aria-pressed={web} onClick={() => setWeb(!web)}><Globe aria-hidden="true" /><span>{t("chat.web")}</span></button>
        {running
          ? <button type="button" className="send stop" aria-label={t("chat.stop")} disabled={stopping} onClick={onStop}><Square /></button>
          : <button className="send" aria-label={t("chat.send")} disabled={!can}><ArrowUp /></button>}
      </div>
    </div>
    <p className={`hint${web ? " out" : ""}`} aria-live="polite">{models?.length === 0 ? t("chat.no-model") : t(web ? "chat.web.on" : "chat.web.off")}</p>
    {/* Named types make iPhones hand over HEIC photos as JPEG. */}
    <input ref={camera} hidden type="file" accept="image/*" capture="environment" onChange={(event) => void add(event.target)} />
    <input ref={library} hidden type="file" accept="image/jpeg,image/png,image/webp" multiple onChange={(event) => void add(event.target)} />
    {picking && <Dialog title={t("chat.photo")} onClose={() => setPicking(false)}>
      <p className="help">{t("chat.photo.help")}</p>
      <button type="button" className="secondary wide" onClick={() => camera.current!.click()}><Camera aria-hidden="true" />{t("chat.photo.camera")}</button>
      <button type="button" className="secondary wide" onClick={() => library.current!.click()}><ImageIcon aria-hidden="true" />{t("chat.photo.library")}</button>
    </Dialog>}
  </form>;
}
