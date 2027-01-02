import { language, tr } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import FloatingWindow from "./FloatingWindow";
import type { WindowMode } from "./FloatingWindow";
import { subscribe, takeCode } from "./panel-bridge";
import type { PanelInfo } from "./panel-bridge";

// Plugin panels (src-tauri/src/panels.rs): each is a plugin's page in an app window, framed with
// `sandbox="allow-scripts"` so it has an opaque origin and no Tauri IPC. Messages both ways go
// through postMessage; the app checks that a message comes from that panel's own frame.
//
// App → panel: {type: "harness:hello", id, theme, language, file?}, {type: "harness:theme", theme},
//   {type: "harness:turn", phase: "start" | "delta" | "end", text?}, {type: "harness:cue", cue},
//   {type: "harness:file", key, data: ArrayBuffer | null, error?},
//   ({type: "harness:clip"…} and {type: "harness:loaded"…}: see Characters.tsx),
//   {type: "harness:code", language, code}, {type: "harness:saved", name, saved, error?}.
// Panel → app: {type: "harness:ready"}, {type: "harness:pickFile", key, extensions},
//   {type: "harness:loadFile", key}, {type: "harness:saveFile", name, data: base64}.

type Props = {
  panels: PanelInfo[];
  modes: Record<string, WindowMode>;
  theme: string;
  /** The model file each panel plays: the chosen character's, else the panel's own. */
  files: Record<string, string | undefined>;
  onMode: (id: string, mode: WindowMode) => void;
};

function Panel({ panel, mode, theme, file, zIndex, offset, onMode }: { panel: PanelInfo; mode: WindowMode; theme: string; file?: string; zIndex: number; offset: number; onMode: (mode: WindowMode) => void }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const ready = useRef(false);
  const saving = useRef(false);

  function post(message: Record<string, unknown>, transfer: Transferable[] = []) {
    // The sandboxed page has an opaque origin, so "*" is the only target origin that reaches it.
    if (ready.current) frame.current?.contentWindow?.postMessage(message, "*", transfer);
  }

  async function sendFile(key: string, work: Promise<ArrayBuffer>) {
    try {
      const data = await work;
      post({ type: "harness:file", key, data: data.byteLength ? data : null }, data.byteLength ? [data] : []);
    } catch (error) {
      post({ type: "harness:file", key, data: null, error: tr(String(error)) });
    }
  }

  function sendCode() {
    if (!ready.current) return;
    const block = takeCode(panel.id);
    if (block) post({ type: "harness:code", ...block });
  }

  // One save dialog at a time, whatever the panel asks for.
  async function saveFile(name: string, data: string) {
    if (saving.current) return;
    saving.current = true;
    try {
      post({ type: "harness:saved", name, saved: await invoke<boolean>("plugin_panel_save", { id: panel.id, name, data }) });
    } catch (error) {
      post({ type: "harness:saved", name, saved: false, error: tr(String(error)) });
    } finally {
      saving.current = false;
    }
  }

  // Closing removes the page; the next one says when it is ready.
  useEffect(() => { if (mode === "closed") ready.current = false; }, [mode]);

  useEffect(() => {
    function receive(event: MessageEvent) {
      if (!frame.current || event.source !== frame.current.contentWindow) return;
      const message = event.data as { type?: unknown; key?: unknown; extensions?: unknown; name?: unknown; data?: unknown };
      if (!message || typeof message.type !== "string") return;
      if (message.type === "harness:ready") {
        ready.current = true;
        post({ type: "harness:hello", id: panel.id, theme, language, file });
        sendCode();
      } else if (message.type === "harness:pickFile" && typeof message.key === "string" && Array.isArray(message.extensions)) {
        const extensions = message.extensions.filter((item): item is string => typeof item === "string");
        void sendFile(message.key, invoke<ArrayBuffer>("plugin_panel_pick", { id: panel.id, key: message.key, extensions }));
      } else if (message.type === "harness:loadFile" && typeof message.key === "string") {
        void sendFile(message.key, invoke<ArrayBuffer>("plugin_panel_file", { id: panel.id, key: message.key }));
      } else if (message.type === "harness:saveFile" && typeof message.name === "string" && typeof message.data === "string") {
        void saveFile(message.name, message.data);
      }
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [panel.id, theme, file]);

  useEffect(() => subscribe((event) => {
    if (event.type === "cue") post({ type: "harness:cue", cue: event.cue });
    else if (event.type === "code") { if (event.panel === panel.id) sendCode(); }
    else post({ type: "harness:turn", phase: event.phase, text: event.text });
  }), []);

  useEffect(() => { post({ type: "harness:theme", theme }); }, [theme]);

  // The model is told about the cues only while the panel is open.
  useEffect(() => {
    void invoke("plugin_panel_open", { id: panel.id, open: mode !== "closed" }).catch(() => undefined);
  }, [panel.id, mode]);
  useEffect(() => () => { void invoke("plugin_panel_open", { id: panel.id, open: false }).catch(() => undefined); }, [panel.id]);

  if (mode === "closed") return null;
  return <FloatingWindow id={`panel-${panel.id}`} title={tr(panel.title)} mode={mode} zIndex={zIndex} width={420} height={560} side="right" offset={offset}
    onFocus={() => undefined} onClose={() => onMode("closed")} onMinimize={() => onMode("minimized")}>
    <iframe key={file} ref={frame} className="plugin-panel-frame" src={panel.url} title={tr(panel.title)}
      sandbox="allow-scripts" referrerPolicy="no-referrer" allow="" />
  </FloatingWindow>;
}

/** The open panels of enabled plugins. */
export function PluginPanels({ panels, modes, theme, files, onMode }: Props) {
  return <>{panels.map((panel, index) =>
    <Panel key={panel.id} panel={panel} mode={modes[panel.id] ?? "closed"} theme={theme} file={files[panel.id]} zIndex={150 + index} offset={24 * index} onMode={(mode) => onMode(panel.id, mode)} />)}</>;
}
