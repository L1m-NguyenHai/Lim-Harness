import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { native } from "./core";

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
      (failure: unknown) => { if (active) setError(String(failure)); },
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
          ? "Đã ngắt kết nối."
          : "Đã ngắt trên máy. Kiểm tra kết nối này trong Cài đặt ChatGPT để thu hồi quyền.");
      } else {
        const result = await invoke<TestResult>("chatgpt_test");
        setNotice(`${result.model} trả lời: ${result.text}`);
      }
    } catch (failure) {
      setError(String(failure));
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
      <h2 id="chatgpt-settings-heading">Kết nối ChatGPT</h2>
      <p>{native
        ? "Thử dùng hạn mức gói ChatGPT từ ứng dụng desktop. Phiên kết nối kết thúc khi thoát ứng dụng."
        : "Mở ứng dụng desktop để đăng nhập với ChatGPT."}</p>
      {connection && <p>
        {connection.email || "Tài khoản ChatGPT"} · {connection.expired
          ? "Phiên đã hết hạn"
          : connection.planEnabled ? "Đã cấp quyền dùng gói" : "Chưa cấp quyền dùng gói"}
      </p>}
      {canTest && <p>Câu thử dùng hạn mức gói và chỉ gửi nội dung “Reply with exactly: OK”.</p>}
      <div className="chatgpt-connection-actions">
        {!canTest && <button className="primary-button" disabled={!native || !!action}
          onClick={() => void run("sign_in")}>Continue with ChatGPT</button>}
        {canTest && <button className="primary-button" disabled={!!action}
          onClick={() => void run("test")}>Gửi câu thử</button>}
        {canTest && <button className="secondary-button" disabled={!!action}
          onClick={onConnectionChange}>Tải lại model</button>}
        {connection && <button className="secondary-button" disabled={!!action}
          onClick={() => void run("sign_out")}>Ngắt kết nối</button>}
      </div>
      <p className="settings-status" role="status">
        {action === "sign_in" ? "Hoàn tất đăng nhập trong trình duyệt hệ thống." :
          action === "test" ? "Đang gửi câu thử…" :
            action === "sign_out" ? "Đang ngắt kết nối…" : notice}
      </p>
      {error && <p role="alert">{error}</p>}
      {canTest && modelError && <p role="alert">{modelError}</p>}
      {connection && <p><a href="https://chatgpt.com/settings/usage" target="_blank" rel="noreferrer">Quản lý hạn mức ChatGPT</a></p>}
    </section>
  );
}
