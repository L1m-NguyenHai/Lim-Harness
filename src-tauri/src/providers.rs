//! OpenCode Zen, OpenAI API, OpenRouter and the user's own servers (vLLM, LM Studio, llama.cpp) on the desktop, as the CLI's `/connect` offers them
//! (`harness_core::providers`). API keys live in Windows Credential Manager under the CLI's names
//! (`OpenHarness/Providers/<id>/apiKey`), so a provider connected in one is connected in the other.
//!
//! A turn with `<provider>:<model>` goes through the same path as an online Ollama model: the
//! request is masked (`privacy::guard`), streamed in Ollama's frame shape (`Backend::stream`,
//! which also checks "local only" and logs the connection) and the answer restored here. A server
//! on this machine (`local-server:`) takes the same path without masking, like a local Ollama model.
//! ChatGPT keeps its own sign-in and review flow (`chatgpt.rs`).
use harness_core::providers::{self, catalog, server::{self, Server}, Backend, Login, Provider, RemoteModel, PROVIDERS};
use harness_plugins::secrets::{SecretStore, SystemSecrets};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Mutex};
use tauri::Webview;

fn secret(provider: &str) -> String {
    format!("OpenHarness/Providers/{provider}/apiKey")
}

fn key(provider: &Provider) -> Option<String> {
    SystemSecrets.get(&secret(provider.id)).ok().flatten().filter(|k| !k.is_empty())
}

fn server_secret(provider: &str) -> String {
    format!("OpenHarness/Providers/{provider}/server")
}

/// The address (and key) typed for one of the two server entries.
fn saved_server(provider: &Provider) -> Option<Server> {
    SystemSecrets.get(&server_secret(provider.id)).ok().flatten().and_then(|text| serde_json::from_str(&text).ok())
}

fn not_connected(provider: &Provider) -> String {
    if provider.login == Login::Server {
        format!("Chưa kết nối {}. Mở Cookbook → Gói AI để nhập địa chỉ.", provider.name)
    } else {
        format!("Chưa kết nối {}. Mở Cookbook → Gói AI để nhập API key.", provider.name)
    }
}

fn connected(provider: &Provider) -> bool {
    if provider.login == Login::Server { saved_server(provider).is_some() } else { key(provider).is_some() }
}

/// The providers of this file; ChatGPT is not one of them.
fn handled(id: &str) -> Result<&'static Provider, String> {
    PROVIDERS.iter().find(|p| p.id == id && p.login != Login::ChatGpt).ok_or_else(|| "Nhà cung cấp không hợp lệ.".into())
}

/// `opencode:…`, `openrouter:…`, `local-server:…`; not `chatgpt:…` and not Ollama names.
pub(crate) fn is_provider_model(model: &str) -> bool {
    providers::split(model).is_some_and(|(p, _)| p.login != Login::ChatGpt)
}

/// Models listed last, by id: what each can do (tools) without asking the provider again.
fn listed() -> &'static Mutex<HashMap<String, RemoteModel>> {
    static LISTED: std::sync::OnceLock<Mutex<HashMap<String, RemoteModel>>> = std::sync::OnceLock::new();
    LISTED.get_or_init(Default::default)
}

/// Whether a server's model takes tools, asked once until the list is read again.
fn tool_answers() -> &'static Mutex<HashMap<String, bool>> {
    static ANSWERS: std::sync::OnceLock<Mutex<HashMap<String, bool>>> = std::sync::OnceLock::new();
    ANSWERS.get_or_init(Default::default)
}

fn forget(provider: &Provider) {
    let prefix = format!("{}:", provider.id);
    listed().lock().unwrap_or_else(|e| e.into_inner()).retain(|id, _| !id.starts_with(&prefix));
    tool_answers().lock().unwrap_or_else(|e| e.into_inner()).retain(|id, _| !id.starts_with(&prefix));
}

async fn list(provider: &'static Provider) -> Result<Vec<RemoteModel>, String> {
    let models: Vec<RemoteModel> = if provider.login == Login::Server {
        let server = saved_server(provider).ok_or_else(|| not_connected(provider))?;
        server::list(&server::client(provider)?, provider, &server).await?
    } else {
        let token = key(provider).ok_or_else(|| not_connected(provider))?;
        catalog::list(&providers::client()?, provider, Some(&token)).await?.into_iter().filter(|m| m.api.is_some()).collect()
    };
    forget(provider);
    let mut saved = listed().lock().unwrap_or_else(|e| e.into_inner());
    saved.extend(models.iter().map(|m| (m.id.clone(), m.clone())));
    Ok(models)
}

/// What the turn code reads from Ollama's `/api/show`, for a provider model: its capabilities.
pub(crate) async fn info(model: &str) -> Option<Value> {
    let (provider, _) = providers::split(model).filter(|(p, _)| p.login != Login::ChatGpt)?;
    let known = listed().lock().unwrap_or_else(|e| e.into_inner()).get(model).cloned();
    let found = match known {
        Some(found) => found,
        None => list(provider).await.ok()?.into_iter().find(|m| m.id == model)?,
    };
    let mut capabilities = vec!["completion"];
    if found.tools && (provider.login != Login::Server || server_takes_tools(provider, model).await) {
        capabilities.push("tools");
    }
    let mut info = json!({"capabilities": capabilities, "remote": true});
    if let Some(context) = found.context {
        info["model_info"] = json!({"server.context_length": context});
    }
    Some(info)
}

/// Only a fixed one-word message is sent. A server that does not answer is taken to have tools:
/// the turn itself then says what is wrong.
async fn server_takes_tools(provider: &'static Provider, model: &str) -> bool {
    if let Some(known) = tool_answers().lock().unwrap_or_else(|e| e.into_inner()).get(model) {
        return *known;
    }
    let answer = async {
        let Backend::Remote { client, route, token } = backend(model).await.ok()? else { return None };
        if harness_privacy::is_online(model, &route.base) {
            harness_privacy::network::connect(harness_privacy::network::Purpose::Model, &route.base, provider.id).ok()?;
        }
        server::supports_tools(&client, &route, Some(token.as_str()).filter(|t| !t.is_empty())).await
    }
    .await;
    if let Some(answer) = answer {
        tool_answers().lock().unwrap_or_else(|e| e.into_inner()).insert(model.to_string(), answer);
    }
    answer.unwrap_or(true)
}

/// The backend a turn with a provider model talks to.
pub(crate) async fn backend(model: &str) -> Result<Backend<'static>, String> {
    let (provider, name) = providers::split(model).filter(|(p, _)| p.login != Login::ChatGpt).ok_or("Model không thuộc nhà cung cấp đã hỗ trợ.")?;
    if provider.login == Login::Server {
        let server = saved_server(provider).ok_or_else(|| not_connected(provider))?;
        let route = server::route(provider, &server, name)?;
        return Ok(Backend::Remote { client: server::client(provider)?, route, token: server.key.unwrap_or_default() });
    }
    let token = key(provider).ok_or_else(|| not_connected(provider))?;
    let client = providers::client()?;
    let route = catalog::route(&client, model, Some(&token)).await?;
    Ok(Backend::Remote { client, route, token })
}

/// A whole answer from a provider model, in `/api/chat`'s non-streamed shape.
pub(crate) async fn complete(request: &Value) -> Result<Value, String> {
    use futures_util::StreamExt;
    let model = request["model"].as_str().unwrap_or_default();
    let mut streamed = request.clone();
    streamed["stream"] = json!(true);
    let mut frames = backend(model).await?.stream(&streamed).await?;
    let mut content = String::new();
    while let Some(frame) = frames.next().await {
        let frame = frame?;
        content.push_str(frame["message"]["content"].as_str().unwrap_or_default());
        if frame["done"] == true {
            break;
        }
    }
    Ok(json!({"model": model, "message": {"role": "assistant", "content": content}, "done": true}))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    id: &'static str,
    name: &'static str,
    hint: &'static str,
    connected: bool,
    /// Connected by an address (with a key when the server wants one), not by a key alone.
    server: bool,
    address: Option<String>,
}

fn status(provider: &'static Provider) -> ProviderStatus {
    let address = saved_server(provider).map(|s| s.base);
    ProviderStatus { id: provider.id, name: provider.name, hint: provider.hint, connected: connected(provider), server: provider.login == Login::Server, address }
}

#[tauri::command]
pub fn provider_list(view: Webview) -> Result<Vec<ProviderStatus>, String> {
    crate::chatgpt::main_view(&view)?;
    Ok(PROVIDERS.iter().filter(|p| p.login != Login::ChatGpt).map(status).collect())
}

/// Checks the key (or the server's address) with the provider, then keeps it in Credential Manager.
#[tauri::command]
pub async fn provider_connect(view: Webview, id: String, key: String, address: Option<String>) -> Result<ProviderStatus, String> {
    crate::chatgpt::main_view(&view)?;
    let provider = handled(&id)?;
    let key = key.trim();
    if provider.login == Login::Server {
        let server = server::connect(provider, address.as_deref().unwrap_or_default(), key).await?;
        SystemSecrets.set(&server_secret(provider.id), &serde_json::to_string(&server).map_err(|e| e.to_string())?)?;
        forget(provider);
        return Ok(status(provider));
    }
    if key.len() < 8 || key.len() > 400 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("API key không hợp lệ.".into());
    }
    catalog::check_key(&providers::client()?, provider, key).await?;
    SystemSecrets.set(&secret(provider.id), key)?;
    Ok(status(provider))
}

#[tauri::command]
pub fn provider_logout(view: Webview, id: String) -> Result<ProviderStatus, String> {
    crate::chatgpt::main_view(&view)?;
    let provider = handled(&id)?;
    SystemSecrets.delete(&if provider.login == Login::Server { server_secret(provider.id) } else { secret(provider.id) })?;
    forget(provider);
    Ok(status(provider))
}

#[derive(Serialize)]
pub struct ProviderModels {
    models: Vec<RemoteModel>,
    /// One line per connected provider whose list could not be read.
    errors: Vec<String>,
}

/// Models of every connected provider that this app can talk to.
#[tauri::command]
pub async fn provider_models(view: Webview) -> Result<ProviderModels, String> {
    crate::chatgpt::main_view(&view)?;
    let mut out = ProviderModels { models: Vec::new(), errors: Vec::new() };
    for provider in PROVIDERS.iter().filter(|p| p.login != Login::ChatGpt && connected(p)) {
        match list(provider).await {
            Ok(models) => out.models.extend(models),
            Err(e) => out.errors.push(format!("{}: {e}", provider.name)),
        }
    }
    Ok(out)
}

#[derive(Serialize)]
pub struct TestResult {
    model: String,
    text: String,
}

/// A one-line answer from the provider's first usable model (a free one when there is one).
/// Only the fixed test sentence is sent.
#[tauri::command]
pub async fn provider_test(view: Webview, id: String) -> Result<TestResult, String> {
    crate::chatgpt::main_view(&view)?;
    let provider = handled(&id)?;
    let models = list(provider).await?;
    let mut last = "Không có model dùng được.".to_string();
    for model in test_models(&models) {
        // Room for reasoning models, which spend tokens thinking before the answer.
        let request = json!({"model": model.id, "options": {"num_predict": 1024},
            "messages": [{"role": "user", "content": providers::chatgpt::TEST_PROMPT}]});
        match complete(&request).await {
            Ok(answer) => {
                let text = answer["message"]["content"].as_str().unwrap_or_default().trim().to_string();
                if !text.is_empty() {
                    return Ok(TestResult { model: model.name.clone(), text });
                }
                last = format!("{}: model trả về câu rỗng.", model.name);
            }
            Err(e) => last = format!("{}: {e}", model.name),
        }
    }
    Err(last)
}

/// Up to three models for the test sentence: OpenRouter's own free router first, then free
/// models, then the rest. Some free models are busy or only answer with tool calls.
fn test_models(models: &[RemoteModel]) -> Vec<&RemoteModel> {
    let mut picked: Vec<&RemoteModel> = models.iter().collect();
    picked.sort_by_key(|m| (m.id != "openrouter:openrouter/free", !m.free));
    picked.truncate(3);
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chatgpt_and_ollama_are_not_handled_here() {
        assert!(is_provider_model("local-server:Qwen/Qwen3-8B") && is_provider_model("remote-server:qwen3"));
        assert!(is_provider_model("opencode:big-pickle") && is_provider_model("openrouter:qwen/qwen3-coder:free"));
        assert!(!is_provider_model("chatgpt:gpt-5") && !is_provider_model("qwen3:8b") && !is_provider_model("gpt-oss:120b-cloud"));
        assert!(handled("chatgpt").is_err() && handled("openai").is_ok() && handled("local-server").is_ok());
        assert_eq!(secret("opencode"), "OpenHarness/Providers/opencode/apiKey", "same name as the CLI (connect.rs)");
    }
}
