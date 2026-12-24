import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { native } from "./core";
import { t, tr } from "./i18n";

type Provider = { id: string; name: string; hint: string; connected: boolean; server: boolean; address: string | null };
type TestResult = { model: string; text: string };

/** Cookbook → Gói AI: OpenCode Zen, OpenAI API and OpenRouter by API key, and OpenAI-style servers
 *  (vLLM, LM Studio, llama.cpp) by address. What is typed is checked with the provider, then kept
 *  in Windows Credential Manager, shared with the CLI's /connect. */
export function ProviderSettings({ visible, modelError, onConnectionChange }: {
  visible: boolean; modelError: string; onConnectionChange: () => void;
}) {
  const [providers, setProviders] = useState<Provider[]>([]);
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [addresses, setAddresses] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState("");
  const [notice, setNotice] = useState<Record<string, string>>({});
  const [error, setError] = useState<Record<string, string>>({});

  useEffect(() => {
    if (!native || !visible) return;
    let active = true;
    void invoke<Provider[]>("provider_list").then((list) => { if (active) setProviders(list); }, () => {});
    return () => { active = false; };
  }, [visible]);

  async function run(id: string, action: "connect" | "logout" | "test") {
    setBusy(`${id}:${action}`);
    setNotice((c) => ({ ...c, [id]: "" }));
    setError((c) => ({ ...c, [id]: "" }));
    try {
      if (action === "test") {
        const result = await invoke<TestResult>("provider_test", { id });
        setNotice((c) => ({ ...c, [id]: t("{0} trả lời: {1}", result.model, result.text) }));
        return;
      }
      const next = action === "connect"
        ? await invoke<Provider>("provider_connect", { id, key: keys[id] ?? "", address: addresses[id] ?? null })
        : await invoke<Provider>("provider_logout", { id });
      setProviders((c) => c.map((p) => p.id === id ? next : p));
      setKeys((c) => ({ ...c, [id]: "" }));
      setNotice((c) => ({ ...c, [id]: action === "connect" ? t("Đã kết nối. Model của nhà cung cấp này có trong ô chọn model.") : next.server ? t("Đã ngắt kết nối và xoá địa chỉ.") : t("Đã ngắt kết nối và xoá API key.") }));
      onConnectionChange();
    } catch (failure) {
      setError((c) => ({ ...c, [id]: tr(String(failure)) }));
    } finally {
      setBusy("");
    }
  }

  if (!native) return null;
  const row = (provider: Provider) => {
    const typed = provider.server ? addresses[provider.id] : keys[provider.id];
    return (
      <div key={provider.id} className="provider-row">
        <strong>{tr(provider.name)}</strong> · {provider.connected ? t("đã kết nối") : t("chưa kết nối")}{provider.address && ` · ${provider.address}`}
        <small>{tr(provider.hint)}</small>
        {!provider.connected && <form className="provider-key" onSubmit={(event) => { event.preventDefault(); void run(provider.id, "connect"); }}>
          {provider.server && <input type="text" autoComplete="off" spellCheck={false} aria-label={t("Địa chỉ {0}", tr(provider.name))}
            placeholder={provider.id === "local-server" ? "http://127.0.0.1:8000/v1" : "https://…/v1"}
            value={addresses[provider.id] ?? ""} onChange={(event) => setAddresses((c) => ({ ...c, [provider.id]: event.target.value }))} />}
          <input type="password" autoComplete="off" spellCheck={false} aria-label={`API key ${tr(provider.name)}`} placeholder={provider.server ? t("API key (nếu cần)") : "API key"}
            value={keys[provider.id] ?? ""} onChange={(event) => setKeys((c) => ({ ...c, [provider.id]: event.target.value }))} />
          <button type="submit" className="primary-button" disabled={!!busy || !(typed ?? "").trim()}>
            {busy === `${provider.id}:connect` ? t("Đang kiểm tra…") : t("Kết nối")}</button>
        </form>}
        {provider.connected && <div className="chatgpt-connection-actions">
          <button className="primary-button" disabled={!!busy} onClick={() => void run(provider.id, "test")}>
            {busy === `${provider.id}:test` ? t("Đang gửi câu thử…") : t("Gửi câu thử")}</button>
          <button className="secondary-button" disabled={!!busy} onClick={onConnectionChange}>{t("Tải lại model")}</button>
          <button className="secondary-button" disabled={!!busy} onClick={() => void run(provider.id, "logout")}>{t("Ngắt kết nối")}</button>
        </div>}
        {notice[provider.id] && <p className="settings-status" role="status">{notice[provider.id]}</p>}
        {error[provider.id] && <p role="alert">{error[provider.id]}</p>}
      </div>
    );
  };
  return (
    <section className="chatgpt-connection provider-connections" aria-labelledby="provider-settings-heading">
      <h2 id="provider-settings-heading">{t("Nhà cung cấp dùng API key")}</h2>
      <p>{t("Nội dung gửi tới các model này qua bộ lọc riêng tư như model online khác, và bị chặn khi bật \"chỉ chạy trên máy\". API key được kiểm tra với nhà cung cấp rồi cất trong Windows Credential Manager, dùng chung với CLI (")}<code>open-harness connect</code>).</p>
      {providers.filter((p) => !p.server).map(row)}
      <h2>{t("Máy chủ kiểu OpenAI")}</h2>
      <p>{t("Nhập địa chỉ của vLLM, LM Studio, llama.cpp hoặc máy chủ tương tự. Máy chủ trên máy này nhận nguyên văn nội dung; nếu chính nó chuyển tiếp ra ngoài (ví dụ LiteLLM, đường hầm SSH), hãy nhập ở \"Máy chủ khác\" để nội dung được che.")}</p>
      {providers.filter((p) => p.server).map(row)}
      {modelError && <p role="alert">{modelError}</p>}
    </section>
  );
}
