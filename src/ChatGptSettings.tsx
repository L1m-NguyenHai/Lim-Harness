import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { native } from "./core";
import { t, tr } from "./i18n";

type Connection = { email: string | null; planEnabled: boolean; expired: boolean };
type TestResult = { model: string; text: string };
type Action = "sign_in" | "sign_out" | "test";

export function ChatGptSettings({ visible, modelError, onConnectionChange }: {
  visible: boolean; modelError: string; onConnectionChange: () => void;
}) {
  const [connection, setConnection] = useState<Connection | null>(null);
  const [action, setAction] = useState<Action | null>(null);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    if (!native || !visible) return;
    let active = true;
    void invoke<Connection | null>("chatgpt_status").then(
      (current) => { if (active) setConnection(current); },
      (failure: unknown) => { if (active) setError(tr(String(failure))); },
    );
    return () => { active = false; };
  }, [visible]);

  async function run(next: Action) {
    setAction(next);
    setNotice("");
    setError("");
    try {
      if (next === "sign_in") {
        setConnection(await invoke<Connection>("chatgpt_sign_in"));
        onConnectionChange();
      } else if (next === "sign_out") {
        const revoked = await invoke<boolean>("chatgpt_sign_out");
        setConnection(null);
        onConnectionChange();
        setNotice(revoked
          ? t("Đã ngắt kết nối.")
          : t("Đã ngắt trên máy. Kiểm tra kết nối này trong Cài đặt ChatGPT để thu hồi quyền."));
      } else {
        const result = await invoke<TestResult>("chatgpt_test");
        setNotice(t("{0} trả lời: {1}", result.model, result.text));
      }
    } catch (failure) {
      setError(tr(String(failure)));
      try {
        setConnection(await invoke<Connection | null>("chatgpt_status"));
      } catch {
        // Keep the original error visible.
      }
    } finally {
      setAction(null);
    }
  }

  const canTest = connection?.planEnabled && !connection.expired;

  return (
    <section className="chatgpt-connection" aria-labelledby="chatgpt-settings-heading">
      <h2 id="chatgpt-settings-heading">{t("Kết nối ChatGPT")}</h2>
      <p>{native
        ? t("Thử dùng hạn mức gói ChatGPT từ ứng dụng desktop. Phiên kết nối kết thúc khi thoát ứng dụng.")
        : t("Mở ứng dụng desktop để đăng nhập với ChatGPT.")}</p>
      {connection && <p>
        {connection.email || t("Tài khoản ChatGPT")} · {connection.expired
          ? t("Phiên đã hết hạn")
          : connection.planEnabled ? t("Đã cấp quyền dùng gói") : t("Chưa cấp quyền dùng gói")}
      </p>}
      {canTest && <p>{t("Câu thử dùng hạn mức gói và chỉ gửi nội dung “Reply with exactly: OK”.")}</p>}
      <div className="chatgpt-connection-actions">
        {!canTest && <button className="primary-button" disabled={!native || !!action}
          onClick={() => void run("sign_in")}>Continue with ChatGPT</button>}
        {canTest && <button className="primary-button" disabled={!!action}
          onClick={() => void run("test")}>{t("Gửi câu thử")}</button>}
        {canTest && <button className="secondary-button" disabled={!!action}
          onClick={onConnectionChange}>{t("Tải lại model")}</button>}
        {connection && <button className="secondary-button" disabled={!!action}
          onClick={() => void run("sign_out")}>{t("Ngắt kết nối")}</button>}
      </div>
      <p className="settings-status" role="status">
        {action === "sign_in" ? t("Hoàn tất đăng nhập trong trình duyệt hệ thống.") :
          action === "test" ? t("Đang gửi câu thử…") :
            action === "sign_out" ? t("Đang ngắt kết nối…") : notice}
      </p>
      {error && <p role="alert">{error}</p>}
      {canTest && modelError && <p role="alert">{modelError}</p>}
      {connection && <p><a href="https://chatgpt.com/settings/usage" target="_blank" rel="noreferrer">{t("Quản lý hạn mức ChatGPT")}</a></p>}
    </section>
  );
}
