import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { call, onSignedOut, onWake, type ApiError } from "./api.ts";
import { currentLanguage, errorText, onLanguage, t } from "./i18n.ts";
import { forgetPerson, noticeRead, openDrafts, setNoticeRead } from "./storage.ts";
import { heldPhotos } from "./photos.ts";
import { watchForUpdate } from "./viewport.ts";
import type { ChatRow, Me, Model } from "./types.ts";
import { Dialog, Logo } from "./parts.tsx";
import Account from "./Account.tsx";
import Chat from "./Chat.tsx";
import ChatList from "./ChatList.tsx";
import SignIn from "./SignIn.tsx";

export type Route = { view: "list" } | { view: "account" } | { view: "chat"; id: string | null };

// The page address holds the screen after "#", so the phone's back gesture works and the
// server never sees which chat is open from the address.
function readRoute(): Route {
  const [view, id] = location.hash.replace(/^#\/?/, "").split("/");
  if (view === "account") return { view };
  if (view === "chat" && id) return { view, id: id === "new" ? null : decodeURIComponent(id) };
  return { view: "list" };
}

export default function App() {
  useSyncExternalStore(onLanguage, currentLanguage);
  const [stage, setStage] = useState<"opening" | "unreachable" | "out" | "in">("opening");
  const [sessionEnded, setSessionEnded] = useState(false);
  const [me, setMe] = useState<Me | null>(null);
  const [version, setVersion] = useState("");
  const [notice, setNotice] = useState(false);
  const [update, setUpdate] = useState<(() => void) | null>(null);
  const [route, setRoute] = useState(readRoute);
  const [chats, setChats] = useState<ChatRow[] | null>(null);
  const [listProblem, setListProblem] = useState("");
  const [models, setModels] = useState<{ models: Model[]; default: string } | null>(null);
  const lastPerson = useRef("");

  const refreshMe = useCallback(async () => setMe(await call<Me>("GET", "/api/me")), []);
  const refreshChats = useCallback(async () => {
    try {
      setChats((await call<{ chats: ChatRow[] }>("GET", "/api/chats")).chats);
      setListProblem("");
    } catch (error) {
      if ((error as ApiError).code !== "signed_out") setListProblem(errorText(error));
    }
  }, []);
  const refreshModels = useCallback(() => call<{ models: Model[]; default: string }>("GET", "/api/models").then(setModels, () => {}), []);

  const goHome = useCallback(() => { history.replaceState(null, "", "#/"); setRoute({ view: "list" }); }, []);
  const enter = useCallback(async (joined = false) => {
    const person = await call<Me>("GET", "/api/me");
    openDrafts(person.name);
    if (lastPerson.current !== person.name) heldPhotos.clear();
    // The open chat belongs to whoever used this phone before.
    if (joined || (lastPerson.current && lastPerson.current !== person.name)) goHome();
    lastPerson.current = person.name;
    setMe(person);
    setSessionEnded(false);
    setNotice(joined || !noticeRead());
    setStage("in");
    void refreshChats();
    void refreshModels();
  }, [refreshChats, refreshModels, goHome]);

  const start = useCallback(async () => {
    try {
      const info = await call<{ version: string; signed_in: boolean }>("GET", "/api/info", undefined, 15);
      setVersion(info.version);
      if (info.signed_in) await enter();
      else setStage("out");
    } catch (error) {
      if ((error as ApiError).code !== "signed_out") setStage("unreachable");
    }
  }, [enter]);

  const leave = useCallback((ended: boolean) => {
    setMe(null);
    setChats(null);
    setModels(null);
    setSessionEnded(ended);
    setStage("out");
  }, []);

  useEffect(() => {
    onSignedOut(() => leave(true));
    watchForUpdate((use) => setUpdate(() => use));
    void start();
    const moved = () => setRoute(readRoute());
    addEventListener("hashchange", moved);
    return () => removeEventListener("hashchange", moved);
  }, [start, leave]);

  useEffect(() => {
    if (stage === "unreachable") return onWake(() => void start());
    if (stage === "in") return onWake(() => { void refreshChats(); void refreshModels(); });
  }, [stage, start, refreshChats, refreshModels]);

  const someRunning = chats?.some((chat) => chat.running) ?? false;
  useEffect(() => {
    if (stage !== "in" || !someRunning) return;
    const timer = setInterval(() => { if (!document.hidden) void refreshChats(); }, 6000);
    return () => clearInterval(timer);
  }, [stage, someRunning, refreshChats]);

  // A new chat keeps its screen when the server gives it an id with the first message.
  const fresh = useRef({ count: 0, id: "" });
  const chatKey = route.view !== "chat" || route.id === null ? `new-${fresh.current.count}`
    : route.id === fresh.current.id ? `new-${fresh.current.count - 1}` : route.id;
  const created = (id: string) => {
    fresh.current = { count: fresh.current.count + 1, id };
    history.replaceState(null, "", `#/chat/${encodeURIComponent(id)}`);
    setRoute({ view: "chat", id });
  };

  const place = route.view === "chat" ? chatKey : route.view;
  const lastPlace = useRef(place);
  useEffect(() => {
    if (stage !== "in" || lastPlace.current === place) return;
    lastPlace.current = place;
    // Screen readers continue from the top of the screen that just opened.
    const titles = [...document.querySelectorAll<HTMLElement>(route.view === "list" ? ".pane-list h1" : ".pane-main h1")];
    titles.find((title) => title.offsetParent)?.focus({ preventScroll: true });
    if (route.view === "list") void refreshChats();
  }, [stage, place, route.view, refreshChats]);

  const banner = update && <div className="update" role="status"><span>{t("app.update")}</span><button type="button" className="quiet" onClick={update}>{t("app.reload")}</button></div>;

  if (stage === "opening") return <div className="screen"><main className="gate"><div className="gate-mark" role="status" aria-label={t("app.loading")}><Logo /></div></main></div>;
  if (stage === "unreachable") return <div className="screen">{banner}<main className="gate"><div className="gate-box centred" role="alert">
    <div className="gate-mark still"><Logo /></div>
    <h1>{t("app.unreachable")}</h1>
    <p className="help">{t("app.unreachable.help")}</p>
    <button type="button" className="primary" onClick={() => { setStage("opening"); void start(); }}>{t("app.retry")}</button>
  </div></main></div>;
  if (stage === "out" || !me) return <div className="screen">{banner}<SignIn ended={sessionEnded} onDone={enter} /></div>;

  return <div className="screen">
    {banner}
    <div className="app" data-view={route.view}>
      <ChatList chats={chats} problem={listProblem} route={route} onRefresh={refreshChats} />
      <main className="pane-main">
        {route.view === "account"
          ? <Account me={me} version={version} onRefresh={refreshMe}
              onWiped={() => { openDrafts(""); openDrafts(me.name); void refreshChats(); }}
              onLeave={() => { forgetPerson(); heldPhotos.clear(); lastPerson.current = ""; goHome(); leave(false); }} />
          : <Chat key={chatKey} id={route.view === "chat" ? route.id : null} models={models} onCreated={created} onChanged={refreshChats} />}
      </main>
    </div>
    {notice && <Dialog firm title={t("notice.title", me.name)} onClose={() => {}}>
      <p>{t("notice.name", me.name)}</p>
      <h3>{t("notice.heading")}</h3>
      <Notice />
      <button type="button" className="primary wide" autoFocus onClick={() => { setNoticeRead(); setNotice(false); }}>{t("notice.ok")}</button>
    </Dialog>}
  </div>;
}

export const Notice = () => <>
  <p>{t("notice.stored")}</p>
  <p><strong>{t("notice.readable")}</strong></p>
  <p>{t("notice.web")}</p>
</>;
