import { language, t, tr } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Check, FolderOpen, Plus, Trash2, UserRound } from "lucide-react";
import { CLIP, clipsOf, clipType, dataUrl, feeling, forgetClips, keepClips, modelKey, onClips, removeCharacter, saveCharacter, selectCharacter, signature } from "./character-clips";
import type { Character, CharacterState, Clips } from "./character-clips";
import type { PanelInfo } from "./panel-bridge";

/** Seconds a panel has to load the model and draw every cue. */
const STUDIO_TIMEOUT = 120;

function useClips(id: string | undefined) {
  return useSyncExternalStore(onClips, () => id ? clipsOf(id) : null);
}

/** One feeling of a character, playing while `live`, else standing still. */
export function CharacterClip({ id, cue, live, className = "", label }: { id: string; cue: string; live: boolean; className?: string; label?: string }) {
  const stored = useClips(id);
  const url = stored?.clips[cue] ?? stored?.clips.neutral;
  if (!url) return null;
  return <span className={`character-clip ${live ? "live" : ""} ${className}`} style={{ backgroundImage: `url("${url}")` }}
    role={label ? "img" : undefined} aria-label={label} aria-hidden={label ? undefined : true} />;
}

/** What the character shows next to an answer: the last feeling the model wrote in `text`. */
export function MessageCharacter({ character, text, live }: { character: Character; text: string; live: boolean }) {
  const stored = useClips(character.id);
  if (!stored) return null;
  const cue = feeling(text, Object.keys(stored.clips));
  return <div className="message-character"><CharacterClip id={character.id} cue={cue} live={live} label={`${character.name}: ${cue}`} /></div>;
}

/** Whether this character has pictures to show. */
export function useHasClips(id: string | undefined) {
  return !!useClips(id);
}

/**
 * Loads the panel that plays the character out of sight, asks for every cue once and keeps the
 * pictures. Same frame rules as an open panel (PluginPanels.tsx): opaque origin, no Tauri, no network.
 */
function ClipStudio({ character, panel, onError }: { character: Character; panel: PanelInfo; onError: (message: string) => void }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const failed = useRef(onError);
  failed.current = onError;
  useEffect(() => {
    const key = modelKey(character.id), clips: Clips = {}, queue = [...new Set(["neutral", ...panel.cues])];
    let alive = true;
    const post = (message: Record<string, unknown>, transfer: Transferable[] = []) => frame.current?.contentWindow?.postMessage(message, "*", transfer);
    const stop = (message: string) => { if (alive) { alive = false; failed.current(message); } };
    const next = () => {
      if (queue.length) post({ type: "harness:clip", cue: queue[0], ...CLIP });
      else { alive = false; keepClips(character.id, { signature: signature(panel), clips }); }
    };
    async function receive(event: MessageEvent) {
      if (!alive || !frame.current || event.source !== frame.current.contentWindow) return;
      const message = event.data as { type?: unknown; key?: unknown; cue?: unknown; data?: unknown; ok?: unknown; error?: unknown };
      if (!message || typeof message.type !== "string") return;
      if (message.type === "harness:ready") post({ type: "harness:hello", id: panel.id, theme: "light", language, file: key, clips: true });
      else if (message.type === "harness:loadFile" && message.key === key) {
        try {
          const data = await invoke<ArrayBuffer>("plugin_panel_file", { id: panel.id, key });
          post({ type: "harness:file", key, data: data.byteLength ? data : null }, data.byteLength ? [data] : []);
        } catch (error) { stop(tr(String(error))); }
      } else if (message.type === "harness:loaded") {
        if (message.ok) next(); else stop(typeof message.error === "string" ? tr(message.error.slice(0, 300)) : t("Không nạp được mô hình nhân vật."));
      } else if (message.type === "harness:clip" && message.cue === queue[0]) {
        const type = clipType(message.data);
        if (!type) return stop(t("Plugin trả về hình không hợp lệ."));
        const url = await dataUrl(message.data as ArrayBuffer, type).catch(() => "");
        if (!alive) return;
        if (!url) return stop(t("Plugin trả về hình không hợp lệ."));
        clips[queue.shift() as string] = url;
        next();
      }
    }
    const listener = (event: MessageEvent) => { void receive(event); };
    window.addEventListener("message", listener);
    const timer = setTimeout(() => stop(t("Dựng hình nhân vật quá lâu nên đã dừng.")), STUDIO_TIMEOUT * 1000);
    return () => { alive = false; clearTimeout(timer); window.removeEventListener("message", listener); };
  }, [character.id, panel]);
  return <iframe ref={frame} className="clip-studio" src={panel.url} title={t("Dựng hình nhân vật")} aria-hidden="true" tabIndex={-1}
    sandbox="allow-scripts" referrerPolicy="no-referrer" allow="" />;
}

/** Draws the clips of `character` when they are missing or were drawn by something else. One at a time: App.tsx has the only one. */
export function CharacterStudio({ character, panels, onError }: { character: Character | undefined; panels: PanelInfo[]; onError: (message: string) => void }) {
  const stored = useClips(character?.id);
  const [failed, setFailed] = useState("");
  const panel = panels.find((item) => item.character && item.id === character?.panel);
  // `stored` is undefined while it is read. A failure is not tried again until something changes.
  if (!character || !panel || stored === undefined || stored?.signature === signature(panel)) return null;
  const attempt = `${character.id}:${signature(panel)}`;
  if (failed === attempt) return null;
  return <ClipStudio key={attempt} character={character} panel={panel} onError={(message) => { setFailed(attempt); onError(message); }} />;
}

const blank = (panel: string | null): Character => ({ id: "", name: "", persona: "", greeting: "", panel });
const sample = (panel: string | null): Character => ({
  id: "", name: "Linh", panel,
  persona: t("Cô bạn cùng lớp vui vẻ, tò mò, thích giải thích bằng ví dụ đời thường. Xưng \"mình\", gọi người dùng là \"bạn\". Câu ngắn, thân thiện, thẳng thắn khi không biết."),
  greeting: t("Chào bạn, mình là Linh. Hôm nay mình cùng làm gì nhỉ?"),
});

type ManagerProps = {
  state: CharacterState; panels: PanelInfo[]; available: boolean;
  /** Why the clips of the open card could not be drawn. */
  drawError: string;
  onState: (state: CharacterState) => void;
  /** Another card is open, or its model file changed: its clips are drawn (again). */
  onOpen: (id: string | null) => void;
  notify: (message: string) => void; openPlugins: () => void;
};

/** The "Nhân vật" window: the cards, the chosen one and its model file. */
export function CharacterManager({ state, panels, available, drawError, onState, onOpen, notify, openPlugins }: ManagerProps) {
  const players = panels.filter((panel) => panel.character);
  const [draft, setDraft] = useState<Character | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [removing, setRemoving] = useState(false);
  const stored = useClips(draft?.id || undefined);
  const saved = state.characters.find((item) => item.id === draft?.id);
  const player = players.find((panel) => panel.id === draft?.panel);
  const dirty = !!draft && (!saved || (["name", "persona", "greeting", "panel"] as const).some((key) => draft[key] !== saved[key]));

  async function run<T>(work: () => Promise<T>): Promise<T | undefined> {
    setBusy(true);
    setError("");
    try { return await work(); }
    catch (problem) { setError(tr(String(problem))); return undefined; }
    finally { setBusy(false); }
  }

  function edit(next: Character) {
    setDraft(next);
    setRemoving(false);
    setError("");
    onOpen(next.id || null);
  }

  /** Saves the card and returns it with its id. */
  async function save(card: Character) {
    const before = new Set(state.characters.map((item) => item.id));
    const next = await run(() => saveCharacter(card));
    if (!next) return undefined;
    onState(next);
    const kept = next.characters.find((item) => card.id ? item.id === card.id : !before.has(item.id));
    if (kept) { setDraft(kept); onOpen(kept.id); }
    return kept;
  }

  async function choose(id: string | null) {
    const next = await run(() => selectCharacter(id));
    if (next) onState(next);
  }

  async function start(card: Character) {
    const kept = await save(card);
    if (kept) await choose(kept.id);
  }

  async function pickModel() {
    if (!draft || !player?.character) return;
    const { extensions } = player.character;
    // The file belongs to a saved card.
    const card = dirty ? await save(draft) : saved;
    if (!card) return;
    const data = await run(() => invoke<ArrayBuffer>("plugin_panel_pick", { id: player.id, key: modelKey(card.id), extensions }));
    if (data?.byteLength) { forgetClips(card.id); onOpen(card.id); }
  }

  async function remove() {
    if (!draft?.id) return;
    const id = draft.id;
    const next = await run(() => removeCharacter(id));
    if (!next) return;
    forgetClips(id);
    onState(next);
    setDraft(null);
    onOpen(null);
    notify(t("Đã xoá nhân vật."));
  }

  const drawing = !!saved && !!player && stored?.signature !== signature(player) && !drawError;
  return <div className="characters">
    <aside className="character-list" aria-label={t("Danh sách nhân vật")}>
      <button className={`character-item ${state.active ? "" : "active"}`} disabled={!available || busy} aria-pressed={!state.active} onClick={() => void choose(null)}>
        <span className="character-face"><UserRound size={18} aria-hidden="true" /></span>
        <span>{t("Không dùng nhân vật")}</span>{!state.active && <Check size={15} aria-hidden="true" />}
      </button>
      {state.characters.map((item) => <button key={item.id} className={`character-item ${draft?.id === item.id ? "open" : ""}`} aria-pressed={state.active === item.id} onClick={() => edit(item)}>
        <Face id={item.id} />
        <span>{item.name}</span>{state.active === item.id && <Check size={15} aria-label={t("Đang dùng")} />}
      </button>)}
      <button className="secondary-button character-add" disabled={!available || busy} onClick={() => edit(blank(players[0]?.id ?? null))}><Plus size={15} aria-hidden="true" />{t("Nhân vật mới")}</button>
    </aside>
    {!draft ? <section className="character-empty">
      <h2>{t("Cho model một nhân vật")}</h2>
      <p>{t("Nhân vật có tên, tính cách và hình 3D. Mỗi câu trả lời kèm một đoạn hình động thể hiện cảm xúc của nhân vật lúc đó.")}</p>
      {players.length
        ? !state.characters.length && <button className="primary-button" disabled={!available || busy} onClick={() => void start(sample(players[0].id))}>{t("Dùng nhân vật mẫu")}</button>
        : <><p>{t("Cần bật một plugin diễn được nhân vật, ví dụ Avatar 3D.")}</p><button className="secondary-button" onClick={openPlugins}>{t("Mở trang Plugin")}</button></>}
      {error && <p className="character-error" role="alert">{error}</p>}
    </section> : <form className="character-form" onSubmit={(event) => { event.preventDefault(); void save(draft); }}>
      <label>{t("Tên")}<input type="text" required maxLength={40} value={draft.name} disabled={busy} onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></label>
      <label>{t("Tính cách và cách nói chuyện")}
        <textarea rows={5} maxLength={2000} value={draft.persona} disabled={busy} onChange={(event) => setDraft({ ...draft, persona: event.target.value })} />
        <small>{t("Chỉ đổi giọng điệu, không đổi quyền dùng công cụ hay bước xin phép. Khi chat với model online, phần này cũng được gửi đi.")}</small></label>
      <label>{t("Lời chào")}<textarea rows={2} maxLength={500} value={draft.greeting} disabled={busy} onChange={(event) => setDraft({ ...draft, greeting: event.target.value })} /></label>
      <label>{t("Hình nhân vật")}<select value={player ? player.id : ""} disabled={busy} onChange={(event) => setDraft({ ...draft, panel: event.target.value || null })}>
        <option value="">{t("Không có hình")}</option>
        {players.map((panel) => <option key={panel.id} value={panel.id}>{tr(panel.title)}</option>)}
      </select></label>
      {player?.character && <div className="character-model">
        <button type="button" className="secondary-button" disabled={busy || !draft.name.trim()} onClick={() => void pickModel()}><FolderOpen size={15} aria-hidden="true" />{t("Chọn mô hình ({0})…", player.character.extensions.map((item) => `.${item}`).join(", "))}</button>
        <small>{player.character.sample ? t("Chưa chọn tệp thì dùng nhân vật mẫu của plugin. Tệp chỉ được đọc trên máy này.") : t("Tệp chỉ được đọc trên máy này.")}</small>
      </div>}
      {saved && player && (stored?.signature === signature(player)
        ? <div className="character-feelings" role="group" aria-label={t("Các cảm xúc")}>{Object.keys(stored.clips).map((cue) => <figure key={cue}><CharacterClip id={saved.id} cue={cue} live /><figcaption>{cue}</figcaption></figure>)}</div>
        : drawing && <p className="character-status" role="status">{t("Đang dựng các cảm xúc của nhân vật…")}</p>)}
      {(error || (saved && drawError)) && <p className="character-error" role="alert">{error || drawError}</p>}
      <div className="character-actions">
        <button className="primary-button" type="submit" disabled={!available || busy || !dirty || !draft.name.trim()}>{t("Lưu")}</button>
        {saved && state.active !== saved.id && <button type="button" className="secondary-button" disabled={busy || dirty} onClick={() => void choose(saved.id)}>{t("Dùng nhân vật này")}</button>}
        {saved && (removing
          ? <><button type="button" className="secondary-button danger" disabled={busy} onClick={() => void remove()}>{t("Xoá hẳn nhân vật")}</button><button type="button" className="secondary-button" onClick={() => setRemoving(false)}>{t("Giữ lại")}</button></>
          : <button type="button" className="icon-button" aria-label={t("Xoá nhân vật")} title={t("Xoá nhân vật")} onClick={() => setRemoving(true)}><Trash2 size={16} /></button>)}
      </div>
    </form>}
  </div>;
}

/** The small round picture of a card. */
export function Face({ id }: { id: string }) {
  const has = useHasClips(id);
  return <span className="character-face">{has ? <CharacterClip id={id} cue="neutral" live={false} /> : <UserRound size={18} aria-hidden="true" />}</span>;
}
