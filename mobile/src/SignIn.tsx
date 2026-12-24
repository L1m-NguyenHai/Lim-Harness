import { useState, type FormEvent } from "react";
import { call, deviceName } from "./api.ts";
import { errorText, setLanguage, t, currentLanguage } from "./i18n.ts";
import { Field, Logo, Problem } from "./parts.tsx";

export const goodPassword = (password: string) => { const length = [...password].length; return length >= 10 && length <= 128; };

export default function SignIn({ ended, onDone }: { ended: boolean; onDone: (joined: boolean) => Promise<void> }) {
  const [joining, setJoining] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const password = String(form.get("password"));
    if (joining && !goodPassword(password)) { setProblem(t("password.length")); return; }
    setBusy(true);
    setProblem("");
    try {
      if (joining) await call("POST", "/api/join", { code: String(form.get("code")).trim(), password, device: deviceName() });
      else await call("POST", "/api/login", { name: String(form.get("name")).trim(), password, device: deviceName() });
      await onDone(joining);
    } catch (error) {
      const code = (error as { code?: string }).code ?? "";
      setProblem(code === "wrong_login" ? t(joining ? "join.wrong" : "login.wrong")
        : joining && code === "not_found" ? t("join.wrong") : errorText(error));
      setBusy(false);
    }
  };

  return <main className="gate">
    <div className="gate-box">
      <div className="brand"><Logo /><span>Open Harness</span></div>
      <h1>{t(joining ? "join.title" : "login.title")}</h1>
      {ended && !joining && <p className="note" role="status">{t("login.ended")}</p>}
      {joining && <p className="help">{t("join.intro")}</p>}
      <form key={joining ? "join" : "login"} onSubmit={submit}>
        {joining
          ? <Field label={t("join.code")} name="code" required autoComplete="one-time-code" autoCapitalize="characters" autoCorrect="off" spellCheck={false} className="mono" />
          : <Field label={t("login.name")} name="name" required autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} />}
        {joining
          ? <Field label={t("join.password")} help={t("join.password.help")} name="password" secret required autoComplete="new-password" />
          : <Field label={t("login.password")} name="password" secret required autoComplete="current-password" />}
        <Problem>{problem}</Problem>
        <button className="primary wide" disabled={busy}>{busy ? t(joining ? "join.busy" : "login.busy") : t(joining ? "join.submit" : "login.submit")}</button>
      </form>
      <button type="button" className="quiet wide" disabled={busy} onClick={() => { setJoining(!joining); setProblem(""); }}>{t(joining ? "join.to-login" : "login.to-join")}</button>
      {!joining && <p className="help centred">{t("login.help")}</p>}
    </div>
    <LanguageSwitch />
  </main>;
}

const LanguageSwitch = () => {
  const other = currentLanguage() === "vi" ? "en" : "vi";
  return <button type="button" className="quiet" lang={other} onClick={() => setLanguage(other)}>{other === "vi" ? "Tiếng Việt" : "English"}</button>;
};
