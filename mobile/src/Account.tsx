import { useState, type FormEvent, type ReactNode } from "react";
import { ArrowLeft, KeyRound, Laptop, LogOut, Plus, Smartphone, Trash2 } from "lucide-react";
import { call } from "./api.ts";
import { currentLanguage, errorText, setLanguage, t, when, type Language } from "./i18n.ts";
import { savedTheme, saveTheme, type Theme } from "./storage.ts";
import type { Me } from "./types.ts";
import { Notice } from "./App.tsx";
import { goodPassword } from "./SignIn.tsx";
import { CopyButton, Dialog, Field, Problem } from "./parts.tsx";

type Asked = { title: string; text: string; action: string; secret?: boolean; run: (password: string) => Promise<void> };

export default function Account({ me, version, onRefresh, onWiped, onLeave }: {
  me: Me; version: string; onRefresh: () => Promise<void>; onWiped: () => void; onLeave: () => void;
}) {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [naming, setNaming] = useState(false);
  const [newKey, setNewKey] = useState("");
  const [theme, setTheme] = useState(savedTheme);
  const [said, setSaid] = useState("");

  return <div className="page">
    <header className="bar">
      <a className="icon back" href="#/" aria-label={t("common.back")}><ArrowLeft /></a>
      <h1 tabIndex={-1}>{t("account.title")}</h1>
    </header>
    <div className="scroll"><div className="account">
      <p className="person">{me.name}</p>
      <p role="status" className={said ? "note" : ""}>{said}</p>

      <Section title={t("account.privacy")}><div className="padded"><Notice /></div></Section>

      <Section title={t("account.look")}>
        <label className="row"><span>{t("account.language")}</span>
          <select value={currentLanguage()} onChange={(event) => setLanguage(event.target.value as Language)}>
            <option value="vi" lang="vi">Tiếng Việt</option><option value="en" lang="en">English</option>
          </select></label>
        <label className="row"><span>{t("account.theme")}</span>
          <select value={theme} onChange={(event) => { const next = event.target.value as Theme; setTheme(next); saveTheme(next); }}>
            <option value="auto">{t("account.theme.auto")}</option><option value="light">{t("account.theme.light")}</option><option value="dark">{t("account.theme.dark")}</option>
          </select></label>
      </Section>

      <Section title={t("account.devices")}>
        <ul>{me.devices.map((item) => <li className="row" key={item.id}>
          {/iPhone|iPad|Android/.test(item.device) ? <Smartphone aria-hidden="true" /> : <Laptop aria-hidden="true" />}
          <div className="what"><span>{item.device}</span><small>{item.current ? t("account.device.current") : t("account.device.used", when(item.last_used))}</small></div>
          {!item.current && <button type="button" className="quiet" aria-label={`${t("account.device.out")}: ${item.device}`} onClick={() => setAsked({
            title: t("account.device.out"), text: t("account.device.confirm", item.device), action: t("account.device.out"),
            run: async () => { await call("DELETE", `/api/devices/${encodeURIComponent(item.id)}`); await onRefresh(); },
          })}>{t("account.device.out")}</button>}
        </li>)}</ul>
      </Section>

      <Section title={t("account.keys")} help={t("account.keys.help")}>
        {me.keys.length === 0 && <p className="row help">{t("account.keys.none")}</p>}
        <ul>{me.keys.map((item) => <li className="row" key={item.id}>
          <KeyRound aria-hidden="true" />
          <div className="what"><span>{item.label}</span><small>{item.last_used ? t("account.key.used", when(item.created), when(item.last_used)) : t("account.key.unused", when(item.created))}</small></div>
          <button type="button" className="icon" aria-label={`${t("account.key.delete")}: ${item.label}`} onClick={() => setAsked({
            title: t("account.key.delete"), text: t("account.key.confirm", item.label), action: t("common.delete"),
            run: async () => { await call("DELETE", `/api/keys/${encodeURIComponent(item.id)}`); await onRefresh(); },
          })}><Trash2 /></button>
        </li>)}</ul>
        <button type="button" className="row action" onClick={() => setNaming(true)}><Plus aria-hidden="true" />{t("account.key.new")}</button>
      </Section>

      <Section title={t("account.password")}><PasswordForm name={me.name} onChanged={onRefresh} /></Section>

      <Section title={t("account.wipe")} help={t("account.wipe.help")}>
        <button type="button" className="row action danger-text" onClick={() => setAsked({
          title: t("account.wipe"), text: t("account.wipe.confirm"), action: t("account.wipe.submit"), secret: true,
          run: async (password) => { await call("DELETE", "/api/me/data", { password }, 120); onWiped(); setSaid(t("account.wiped")); },
        })}><Trash2 aria-hidden="true" />{t("account.wipe")}</button>
      </Section>

      <button type="button" className="secondary wide" onClick={() => setAsked({
        title: t("account.logout"), text: t("account.logout.confirm"), action: t("account.logout"),
        run: async () => { await call("POST", "/api/logout"); onLeave(); },
      })}><LogOut aria-hidden="true" />{t("account.logout")}</button>
      <p className="help centred">{t("account.version", version)}</p>
    </div></div>

    {asked && <Ask {...asked} onClose={() => setAsked(null)} />}
    {naming && <NameKey onClose={() => setNaming(false)} onMade={(key) => { setNaming(false); setNewKey(key); void onRefresh().catch(() => {}); }} />}
    {newKey && <Dialog firm title={t("account.key.new")} onClose={() => {}}>
      <p className="note">{t("account.key.once")}</p>
      <Shown label={t("account.key.address")} value={`${location.origin}/v1`} />
      <Shown label={t("account.key.value")} value={newKey} />
      <button type="button" className="primary wide" onClick={() => setNewKey("")}>{t("account.key.done")}</button>
    </Dialog>}
  </div>;
}

const Section = ({ title, help, children }: { title: string; help?: string; children: ReactNode }) => <section>
  <h2 className="label">{title}</h2>
  {help && <p className="help">{help}</p>}
  <div className="card">{children}</div>
</section>;

const Shown = ({ label, value }: { label: string; value: string }) => <div className="shown">
  <Field label={label} value={value} readOnly className="mono" onFocus={(event) => event.target.select()} />
  <CopyButton text={value} className="secondary" />
</div>;

function Ask({ title, text, action, secret, run, onClose }: Asked & { onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const password = String(new FormData(event.currentTarget).get("password") ?? "");
    setBusy(true);
    setProblem("");
    try { await run(password); onClose(); } catch (error) { setProblem(errorText(error)); setBusy(false); }
  };
  return <Dialog title={title} onClose={onClose}><form onSubmit={submit}>
    <p>{text}</p>
    {secret && <Field label={t("login.password")} name="password" secret required autoComplete="current-password" />}
    <Problem>{problem}</Problem>
    <div className="buttons">
      <button type="button" className="secondary" onClick={onClose}>{t("common.cancel")}</button>
      <button className="danger" disabled={busy}>{action}</button>
    </div>
  </form></Dialog>;
}

function NameKey({ onClose, onMade }: { onClose: () => void; onMade: (key: string) => void }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  return <Dialog title={t("account.key.new")} onClose={onClose}><form onSubmit={async (event) => {
    event.preventDefault();
    const label = String(new FormData(event.currentTarget).get("label")).trim();
    if (!label) return;
    setBusy(true);
    setProblem("");
    try { onMade((await call<{ key: string }>("POST", "/api/keys", { label })).key); } catch (error) { setProblem(errorText(error)); setBusy(false); }
  }}>
    <Field label={t("account.key.label")} name="label" placeholder={t("account.key.label.hint")} required maxLength={60} autoFocus autoComplete="off" />
    <Problem>{problem}</Problem>
    <button className="primary wide" disabled={busy}>{t("account.key.new")}</button>
  </form></Dialog>;
}

function PasswordForm({ name, onChanged }: { name: string; onChanged: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [changed, setChanged] = useState(false);
  return <form className="padded" onSubmit={async (event) => {
    event.preventDefault();
    const element = event.currentTarget;
    const form = new FormData(element);
    setChanged(false);
    if (!goodPassword(String(form.get("new")))) { setProblem(t("password.length")); return; }
    setBusy(true);
    setProblem("");
    try {
      await call("POST", "/api/password", { old: form.get("old"), new: form.get("new") });
      element.reset();
      setChanged(true);
      void onChanged().catch(() => {});
    } catch (error) {
      setProblem((error as { code?: string }).code === "wrong_login" ? t("account.password.wrong") : errorText(error));
    }
    setBusy(false);
  }}>
    {/* Lets the phone's password manager know whose password changes. */}
    <input className="unseen" type="text" autoComplete="username" value={name} readOnly tabIndex={-1} aria-hidden="true" />
    <Field label={t("account.password.old")} name="old" secret required autoComplete="current-password" />
    <Field label={t("account.password.new")} help={t("join.password.help")} name="new" secret required autoComplete="new-password" />
    <Problem>{problem}</Problem>
    <p role="status" className={changed ? "note" : ""}>{changed && t("account.password.changed")}</p>
    <button className="secondary" disabled={busy}>{t("account.password.submit")}</button>
  </form>;
}
