//! `/connect` and `open-harness connect`: remote providers next to Ollama (after opencode's
//! `/connect`; no code copied). API keys and the ChatGPT refresh token live in the system's
//! credential store (Windows Credential Manager), never in a file. The ChatGPT access token is
//! kept for this process only and renewed from the refresh token.
use harness_core::{
    ollama::Ollama,
    providers::{self, catalog, chatgpt, server::{self, Server}, Backend, Login, Provider, RemoteModel, PROVIDERS},
};
use harness_plugins::secrets::{SecretStore, SystemSecrets};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Write},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub const HELP: &str = "\
Nhà cung cấp model (ngoài Ollama trên máy):
  open-harness connect [PROVIDER]                 Kết nối: chatgpt, opencode, openai, openrouter,
                                                  local-server, remote-server (vLLM, LM Studio, llama.cpp)
  open-harness providers                          Xem nhà cung cấp và trạng thái kết nối
  open-harness providers models PROVIDER          Xem model của một nhà cung cấp
  open-harness providers test PROVIDER            Gửi một câu thử
  open-harness providers logout PROVIDER          Ngắt kết nối và xoá thông tin đăng nhập
  Trong giao diện terminal: /connect, rồi /models để chọn model (ví dụ opencode:big-pickle).
";

fn secret(provider: &str, key: &str) -> String {
    format!("OpenHarness/Providers/{provider}/{key}")
}

#[derive(Serialize, Deserialize)]
struct Account {
    client_id: String,
    subject: String,
    email: Option<String>,
}

struct Access {
    token: String,
    until: Instant,
}

pub struct Accounts {
    secrets: Arc<dyn SecretStore>,
    chatgpt: Mutex<Option<Access>>,
}

impl Accounts {
    pub fn system() -> Self {
        Self::with(Arc::new(SystemSecrets))
    }

    pub fn with(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets, chatgpt: Mutex::new(None) }
    }

    fn get(&self, provider: &str, key: &str) -> Option<String> {
        self.secrets.get(&secret(provider, key)).ok().flatten().filter(|v| !v.is_empty())
    }

    fn account(&self) -> Option<Account> {
        self.get("chatgpt", "account").and_then(|text| serde_json::from_str(&text).ok())
    }

    /// The address (and key) typed for a server entry; the desktop app reads the same one.
    fn server(&self, provider: &Provider) -> Option<Server> {
        self.get(provider.id, "server").and_then(|text| serde_json::from_str(&text).ok())
    }

    pub fn connected(&self, provider: &Provider) -> bool {
        match provider.login {
            Login::ApiKey => self.get(provider.id, "apiKey").is_some(),
            Login::ChatGpt => self.get("chatgpt", "refresh").is_some(),
            Login::Server => self.server(provider).is_some(),
        }
    }

    /// One line per provider for lists: name and who or what is connected.
    pub fn describe(&self, provider: &Provider) -> String {
        match (provider.login, self.connected(provider)) {
            (Login::ChatGpt, true) => format!("đã kết nối · {}", self.account().and_then(|a| a.email).unwrap_or_else(|| "tài khoản ChatGPT".into())),
            (Login::ApiKey, true) => "đã kết nối · API key".into(),
            (Login::Server, true) => format!("đã kết nối · {}", self.server(provider).map(|s| s.base).unwrap_or_default()),
            _ => "chưa kết nối".into(),
        }
    }

    pub fn save_key(&self, provider: &Provider, key: &str) -> Result<(), String> {
        self.secrets.set(&secret(provider.id, "apiKey"), key.trim())
    }

    /// Forgets the provider; the ChatGPT refresh token is revoked at OpenAI first (best effort).
    pub async fn logout(&self, provider: &Provider) -> Result<(), String> {
        if provider.login == Login::ChatGpt {
            if let (Some(account), Some(refresh)) = (self.account(), self.get("chatgpt", "refresh")) {
                let _ = chatgpt::revoke(&account.client_id, &refresh, true).await;
            }
            *self.chatgpt.lock().await = None;
            for key in ["refresh", "account"] {
                self.secrets.delete(&secret("chatgpt", key))?;
            }
            return Ok(());
        }
        self.secrets.delete(&secret(provider.id, if provider.login == Login::Server { "server" } else { "apiKey" }))
    }

    fn host_id(&self) -> Result<String, String> {
        if let Some(id) = self.get("chatgpt", "host") {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().urn().to_string();
        self.secrets.set(&secret("chatgpt", "host"), &id)?;
        Ok(id)
    }

    /// Browser sign-in to the ChatGPT plan; keeps the refresh token. Returns the email.
    pub async fn chatgpt_login(&self, open: impl FnOnce(&str) -> Result<(), String>) -> Result<String, String> {
        harness_privacy::network::connect(harness_privacy::network::Purpose::SignIn, "https://auth.openai.com", "chatgpt")?;
        // The client OpenAI issued on an earlier attempt is reused, even one whose exchange failed.
        let client = self.account().map(|a| a.client_id).or_else(|| self.get("chatgpt", "client"));
        let secrets = &self.secrets;
        let login = chatgpt::sign_in(&self.host_id()?, client.as_deref(), open, |id| {
            let _ = secrets.set(&secret("chatgpt", "client"), id);
        })
        .await
        .map_err(|e| if e.contains("invalid_grant") { format!("{e} OpenAI không cấp phiên dùng gói: kết nối này cần tài khoản ChatGPT Plus/Pro còn hạn. Nếu tài khoản có gói, chạy /connect để thử lại.") } else { e })?;
        if !chatgpt::has_plan_permission(&login.scope) {
            return Err("Tài khoản chưa cấp quyền dùng gói ChatGPT cho Open Harness.".into());
        }
        let refresh = login.refresh_token.clone().ok_or("OpenAI không trả refresh token; không giữ được phiên cho CLI.")?;
        let account = Account { client_id: login.client_id.clone(), subject: login.subject.clone(), email: login.email.clone() };
        self.secrets.set(&secret("chatgpt", "refresh"), &refresh)
            .map_err(|e| format!("Không lưu được phiên ChatGPT vào Credential Manager: {e}"))?;
        self.secrets.set(&secret("chatgpt", "account"), &serde_json::to_string(&account).map_err(|e| e.to_string())?)?;
        *self.chatgpt.lock().await = Some(Access { token: login.access_token, until: Instant::now() + Duration::from_secs(login.expires_in.saturating_sub(60)) });
        Ok(login.email.unwrap_or_else(|| "tài khoản ChatGPT".into()))
    }

    async fn chatgpt_token(&self) -> Result<String, String> {
        let mut access = self.chatgpt.lock().await;
        if let Some(saved) = access.as_ref().filter(|a| Instant::now() < a.until) {
            return Ok(saved.token.clone());
        }
        let account = self.account().ok_or("Chưa kết nối ChatGPT. Chạy /connect.")?;
        let refresh = self.get("chatgpt", "refresh").ok_or("Chưa kết nối ChatGPT. Chạy /connect.")?;
        let renewed = chatgpt::refresh(&account.client_id, &refresh).await
            .map_err(|e| format!("{e} Phiên ChatGPT có thể đã hết hạn; chạy /connect để đăng nhập lại."))?;
        if !chatgpt::has_plan_permission(&renewed.scope) && !renewed.scope.is_empty() {
            return Err("Phiên ChatGPT không còn quyền dùng gói. Chạy /connect để cấp lại.".into());
        }
        if let Some(rotated) = renewed.refresh_token.as_deref().filter(|t| *t != refresh) {
            self.secrets.set(&secret("chatgpt", "refresh"), rotated)?;
        }
        let token = renewed.access_token.clone();
        *access = Some(Access { token: renewed.access_token, until: Instant::now() + Duration::from_secs(renewed.expires_in.saturating_sub(60)) });
        Ok(token)
    }

    /// The bearer token for a provider's API.
    pub async fn token(&self, provider: &Provider) -> Result<String, String> {
        match provider.login {
            Login::ChatGpt => self.chatgpt_token().await,
            Login::ApiKey => self.get(provider.id, "apiKey").ok_or_else(|| format!("Chưa kết nối {}. Chạy /connect.", provider.name)),
            Login::Server => Ok(self.saved(provider)?.key.unwrap_or_default()),
        }
    }

    fn saved(&self, provider: &Provider) -> Result<Server, String> {
        self.server(provider).ok_or_else(|| format!("Chưa kết nối {}. Chạy /connect.", provider.name))
    }

    pub async fn models(&self, provider: &Provider) -> Result<Vec<RemoteModel>, String> {
        if provider.login == Login::Server {
            return server::list(&server::client(provider)?, provider, &self.saved(provider)?).await;
        }
        let token = match provider.login {
            Login::ChatGpt => Some(self.token(provider).await?),
            _ => self.get(provider.id, "apiKey"),
        };
        catalog::list(&providers::client()?, provider, token.as_deref()).await
    }

    /// The backend a turn with `model` talks to: Ollama, or a connected provider.
    pub async fn backend<'a>(&self, ollama: &'a Ollama, model: &str) -> Result<Backend<'a>, String> {
        let Some((provider, name)) = providers::split(model) else {
            return Ok(Backend::Ollama(ollama));
        };
        if provider.login == Login::Server {
            let server = self.saved(provider)?;
            let route = server::route(provider, &server, name)?;
            return Ok(Backend::Remote { client: server::client(provider)?, route, token: server.key.unwrap_or_default() });
        }
        let token = self.token(provider).await?;
        let client = providers::client()?;
        let route = catalog::route(&client, model, Some(&token)).await?;
        Ok(Backend::Remote { client, route, token })
    }

    /// Checks a key with the provider, then keeps it. For a server: its address, then a space
    /// and the key when it wants one.
    pub async fn connect_key(&self, provider: &Provider, key: &str) -> Result<(), String> {
        if provider.login == Login::Server {
            let (address, key) = key.trim().split_once(char::is_whitespace).unwrap_or((key.trim(), ""));
            let server = server::connect(provider, address, key).await?;
            return self.secrets.set(&secret(provider.id, "server"), &serde_json::to_string(&server).map_err(|e| e.to_string())?);
        }
        let key = key.trim();
        if key.len() < 8 || key.len() > 400 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("API key không hợp lệ.".into());
        }
        catalog::check_key(&providers::client()?, provider, key).await?;
        self.save_key(provider, key)
    }

    /// A one-line test answer from the provider's first usable model (a free one if any).
    pub async fn test(&self, ollama: &Ollama, provider: &Provider) -> Result<(String, String), String> {
        let models = self.models(provider).await?;
        let model = models.iter().filter(|m| m.api.is_some()).min_by_key(|m| !m.free).ok_or("Không có model dùng được.")?;
        let backend = self.backend(ollama, &model.id).await?;
        let request = serde_json::json!({"model": model.id, "stream": true, "options": {"num_predict": 64},
            "messages": [{"role": "user", "content": chatgpt::TEST_PROMPT}]});
        let mut frames = backend.stream(&request).await?;
        let mut text = String::new();
        use futures_util::StreamExt;
        while let Some(frame) = frames.next().await {
            let frame = frame?;
            text.push_str(frame["message"]["content"].as_str().unwrap_or_default());
            if frame["done"] == true {
                break;
            }
        }
        Ok((model.name.clone(), text.trim().to_string()))
    }
}

/// Prints the URL (it may be opened on another device) and tries the system browser.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    let opened = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let opened = std::process::Command::new("xdg-open").arg(url).spawn();
    opened.map(|_| ()).map_err(|_| "Không tự mở được trình duyệt.".into())
}

/// The short name of a provider for menus ("ChatGPT", "OpenCode Zen").
pub fn provider_name(id: &str) -> String {
    providers::provider(id).map_or(id.to_string(), |p| p.name.split(" (").next().unwrap_or(p.name).to_string())
}

/// Model picker rows for one provider: usable models only.
pub fn rows(provider: &Provider, models: &[RemoteModel]) -> Vec<(String, String)> {
    models.iter().filter(|m| m.api.is_some()).map(|m| (m.id.clone(), label(provider, m))).collect()
}

/// A label for model pickers: "OpenCode Zen · Big Pickle · miễn phí".
pub fn label(provider: &Provider, model: &RemoteModel) -> String {
    let mut label = format!("{} · {}", provider.name.split(" (").next().unwrap_or(provider.name), model.name);
    if model.free {
        label.push_str(" · miễn phí");
    }
    if model.api.is_none() {
        label.push_str(" · chưa hỗ trợ");
    } else if !model.tools {
        label.push_str(" · không có tool");
    }
    label
}

fn read_secret_line(prompt: &str) -> Result<String, String> {
    eprint!("{prompt}");
    io::stderr().flush().ok();
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(line.trim().to_string())
}

/// `open-harness connect …` and `open-harness providers …`.
pub async fn command(args: &[&str], ollama: &Ollama) -> Result<u8, String> {
    let accounts = Accounts::system();
    let find = |id: &str| providers::provider(id).ok_or_else(|| format!("Không có nhà cung cấp {id}. Chọn: {}", PROVIDERS.iter().map(|p| p.id).collect::<Vec<_>>().join(", ")));
    match args {
        ["providers"] | ["providers", "list"] => {
            for p in PROVIDERS {
                println!("{:<11} {:<24} {}", p.id, p.name, accounts.describe(p));
            }
            println!("\nKết nối: open-harness connect PROVIDER · trong giao diện terminal: /connect");
            Ok(0)
        }
        ["providers", "models", id] => {
            let provider = find(id)?;
            let models = accounts.models(provider).await?;
            for m in &models {
                println!("{:<48} {}", m.id, label(provider, m));
            }
            println!("{} model", models.len());
            Ok(0)
        }
        ["providers", "test", id] => {
            let provider = find(id)?;
            let (model, text) = accounts.test(ollama, provider).await?;
            println!("{model}: {text}");
            Ok(0)
        }
        ["providers", "logout", id] => {
            let provider = find(id)?;
            accounts.logout(provider).await?;
            println!("Đã ngắt kết nối {}.", provider.name);
            Ok(0)
        }
        ["connect"] => {
            for (i, p) in PROVIDERS.iter().enumerate() {
                println!("{}. {:<24} {} — {}", i + 1, p.name, accounts.describe(p), p.hint);
            }
            let pick = read_secret_line("Chọn số: ")?;
            let provider = pick.parse::<usize>().ok().and_then(|n| PROVIDERS.get(n.wrapping_sub(1))).ok_or("Lựa chọn không hợp lệ.")?;
            connect_one(&accounts, provider).await
        }
        ["connect", id] => connect_one(&accounts, find(id)?).await,
        _ => {
            print!("{HELP}");
            Ok(2)
        }
    }
}

async fn connect_one(accounts: &Accounts, provider: &Provider) -> Result<u8, String> {
    match provider.login {
        Login::ChatGpt => {
            eprintln!("Mở trình duyệt để đăng nhập ChatGPT (chờ tối đa 3 phút)…");
            let email = accounts.chatgpt_login(|url| {
                eprintln!("Nếu trình duyệt không tự mở, mở link này: {url}");
                open_in_browser(url).or(Ok(()))
            }).await?;
            println!("Đã kết nối ChatGPT: {email}");
        }
        Login::ApiKey => {
            eprintln!("{}", provider.hint);
            // The key is read from stdin; it is not echoed by the terminal only when piped.
            let key = read_secret_line(&format!("Dán API key {} rồi Enter: ", provider.name))?;
            accounts.connect_key(provider, &key).await?;
            println!("Đã lưu API key {} vào Credential Manager.", provider.name);
        }
        Login::Server => {
            eprintln!("{}", provider.hint);
            let typed = read_secret_line("Địa chỉ (ví dụ http://127.0.0.1:8000/v1), thêm dấu cách và API key nếu máy chủ cần: ")?;
            accounts.connect_key(provider, &typed).await?;
            println!("Đã lưu {} vào Credential Manager.", provider.name);
        }
    }
    let models = accounts.models(provider).await?;
    println!("{} model. Xem: open-harness providers models {}", models.len(), provider.id);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_plugins::secrets::MemorySecrets;

    #[test]
    fn every_provider_prefix_goes_through_the_privacy_filter() {
        for p in PROVIDERS {
            // The one exception only accepts an address of this machine.
            assert_eq!(harness_privacy::is_online(&format!("{}:x", p.id), harness_core::ollama::BASE), p.id != server::LOCAL, "{}", p.id);
        }
        assert!(!harness_privacy::is_online("qwen3.5:4b", harness_core::ollama::BASE));
    }

    #[tokio::test]
    async fn keys_live_in_the_secret_store_and_logout_forgets_them() {
        let store = Arc::new(MemorySecrets::default());
        let accounts = Accounts::with(store.clone());
        let zen = providers::provider("opencode").unwrap();
        assert!(!accounts.connected(zen));
        accounts.save_key(zen, "sk-test-123456").unwrap();
        assert!(accounts.connected(zen));
        assert_eq!(store.get("OpenHarness/Providers/opencode/apiKey").unwrap().as_deref(), Some("sk-test-123456"));
        assert_eq!(accounts.token(zen).await.unwrap(), "sk-test-123456");
        accounts.logout(zen).await.unwrap();
        assert!(!accounts.connected(zen));
        assert!(accounts.token(zen).await.unwrap_err().contains("/connect"));
        assert!(accounts.connect_key(zen, "short").await.is_err());
    }

    #[tokio::test]
    async fn a_server_is_kept_with_its_address_and_key() {
        let store = Arc::new(MemorySecrets::default());
        let accounts = Accounts::with(store.clone());
        let ollama = Ollama::new().unwrap();
        let local = providers::provider(server::LOCAL).unwrap();
        let save = |base: &str, key: Option<&str>| {
            let server = Server { base: base.into(), key: key.map(str::to_string) };
            store.set("OpenHarness/Providers/local-server/server", &serde_json::to_string(&server).unwrap()).unwrap();
        };
        assert!(accounts.backend(&ollama, "local-server:qwen3").await.err().unwrap().contains("/connect"));
        save("http://127.0.0.1:8000/v1", None);
        let Backend::Remote { route, token, .. } = accounts.backend(&ollama, "local-server:Qwen/Qwen3-8B").await.unwrap() else { panic!("not a server") };
        assert_eq!((route.base.as_str(), route.model.as_str(), token.as_str()), ("http://127.0.0.1:8000/v1", "Qwen/Qwen3-8B", ""));
        save("https://gpu.example.com/v1", Some("k"));
        assert!(accounts.backend(&ollama, "local-server:qwen3").await.is_err(), "an unmasked model never goes to another machine");
        assert!(accounts.connect_key(local, "http://192.168.1.9:8000").await.unwrap_err().contains("Máy chủ khác"));
        accounts.logout(local).await.unwrap();
        assert!(!accounts.connected(local));
    }

    #[tokio::test]
    async fn ollama_names_stay_local() {
        let accounts = Accounts::with(Arc::new(MemorySecrets::default()));
        let ollama = Ollama::new().unwrap();
        assert!(accounts.backend(&ollama, "qwen3.5:4b").await.unwrap().is_local());
        let error = accounts.backend(&ollama, "openrouter:qwen/qwen3-coder:free").await.err().unwrap();
        assert!(error.contains("/connect"));
    }
}
