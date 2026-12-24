//! The providers `/connect` offers and their model lists. A remote model is named
//! `<provider>:<model>` (`chatgpt:gpt-6.2-sol`, `opencode:big-pickle`); a name without a known
//! provider prefix is an Ollama model, as before.
use super::{chatgpt, server, stream::Api, Route};
use reqwest::Client;
use serde::Serialize;
use serde_json::Value;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Login {
    /// An API key typed once and kept in the system's credential store.
    ApiKey,
    /// The user's ChatGPT plan, signed in through the browser.
    ChatGpt,
    /// An address the user types, with a key when the server wants one (`server`).
    Server,
}

#[derive(Debug, Serialize)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub login: Login,
    /// Base URL of the API turns are sent to (models may name their own).
    pub base: &'static str,
    pub models: &'static str,
    pub api: Api,
    /// What the user needs, shown in `/connect`.
    pub hint: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider { id: "chatgpt", name: "ChatGPT (gói Plus/Pro)", login: Login::ChatGpt, base: chatgpt::RESOURCE, models: "https://api.openai.com/v1/models", api: Api::Responses,
        hint: "Đăng nhập bằng tài khoản ChatGPT trong trình duyệt; dùng hạn mức của gói." },
    Provider { id: "opencode", name: "OpenCode Zen", login: Login::ApiKey, base: "https://opencode.ai/inference/openai/v1", models: "https://opencode.ai/inference/v1/models", api: Api::ChatCompletions,
        hint: "API key tạo ở opencode.ai/console; có model miễn phí." },
    Provider { id: "openai", name: "OpenAI API", login: Login::ApiKey, base: "https://api.openai.com/v1", models: "https://api.openai.com/v1/models", api: Api::Responses,
        hint: "API key ở platform.openai.com (trả theo lượt dùng)." },
    Provider { id: "openrouter", name: "OpenRouter", login: Login::ApiKey, base: "https://openrouter.ai/api/v1", models: "https://openrouter.ai/api/v1/models", api: Api::ChatCompletions,
        hint: "API key ở openrouter.ai/keys; có model miễn phí." },
    Provider { id: server::LOCAL, name: "Máy chủ trên máy này", login: Login::Server, base: "", models: "", api: Api::ChatCompletions,
        hint: "vLLM, LM Studio, llama.cpp… chạy trên máy này. Nội dung không bị che vì không rời máy." },
    Provider { id: server::REMOTE, name: "Máy chủ khác", login: Login::Server, base: "", models: "", api: Api::ChatCompletions,
        hint: "Máy chủ kiểu OpenAI ở máy khác, kể cả trong mạng nội bộ. Nội dung luôn được che trước khi gửi." },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// `opencode:big-pickle` -> (OpenCode Zen, "big-pickle"); None for Ollama names.
pub fn split(model: &str) -> Option<(&'static Provider, &str)> {
    let (id, rest) = model.split_once(':')?;
    provider(id).filter(|_| !rest.is_empty()).map(|p| (p, rest))
}

pub fn is_remote(model: &str) -> bool {
    split(model).is_some()
}

#[derive(Clone, Debug, Serialize)]
pub struct RemoteModel {
    /// `<provider>:<model>`.
    pub id: String,
    pub name: String,
    pub provider: &'static str,
    /// None: the model only speaks an API this app does not support yet.
    pub api: Option<Api>,
    pub base: String,
    pub tools: bool,
    pub free: bool,
    /// The window the server was started with, when it says so.
    #[serde(skip)]
    pub context: Option<u64>,
}

impl RemoteModel {
    fn route(&self) -> Result<Route, String> {
        let api = self.api.ok_or_else(|| format!("{} dùng API chưa được hỗ trợ (Anthropic/Google).", self.name))?;
        let model = self.id.split_once(':').map_or(self.id.as_str(), |(_, m)| m).to_string();
        Ok(Route { base: self.base.clone(), api, model })
    }
}

/// The Zen catalog is public and changes rarely: kept for ten minutes per process.
static ZEN: Mutex<Option<(Instant, Vec<RemoteModel>)>> = Mutex::new(None);

fn free(cost: &Value) -> bool {
    ["input", "output"].iter().all(|side| cost["text"][side]["price"].as_f64() == Some(0.0))
}

fn zen(catalog: &Value) -> Vec<RemoteModel> {
    catalog["data"].as_array().into_iter().flatten().filter(|m| m["type"].as_str().is_none_or(|t| t == "chat")).filter_map(|m| {
        let id = m["id"].as_str()?;
        let pick = |key: &str, api: Api| m["api"][key]["base_url"].as_str().map(|base| (api, base.trim_end_matches('/').to_string()));
        let preferred = match m["recommended_api"].as_str() {
            Some("responses") => pick("responses", Api::Responses),
            Some("chat-completions") => pick("chat-completions", Api::ChatCompletions),
            _ => None,
        };
        let route = preferred.or_else(|| pick("chat-completions", Api::ChatCompletions)).or_else(|| pick("responses", Api::Responses));
        Some(RemoteModel {
            id: format!("opencode:{id}"),
            name: m["name"].as_str().unwrap_or(id).to_string(),
            provider: "opencode",
            api: route.as_ref().map(|(api, _)| *api),
            base: route.map(|(_, base)| base).unwrap_or_default(),
            tools: m["capabilities"]["tools"]["supported"].as_bool().unwrap_or(false),
            free: free(&m["cost"]),
            context: None,
        })
    }).collect()
}

fn openai(catalog: &Value) -> Vec<RemoteModel> {
    let skip = ["audio", "realtime", "transcribe", "tts", "image", "search", "embedding", "moderation", "instruct"];
    let mut models: Vec<RemoteModel> = catalog["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).filter(|id| {
        (id.starts_with("gpt-") || id.starts_with("chatgpt-") || (id.starts_with('o') && id.chars().nth(1).is_some_and(|c| c.is_ascii_digit())))
            && !skip.iter().any(|s| id.contains(s))
    }).map(|id| RemoteModel { id: format!("openai:{id}"), name: id.to_string(), provider: "openai", api: Some(Api::Responses), base: "https://api.openai.com/v1".into(), tools: true, free: false, context: None }).collect();
    models.sort_by(|a, b| b.name.cmp(&a.name));
    models
}

fn openrouter(catalog: &Value) -> Vec<RemoteModel> {
    // Models that answer with audio, images or video want extra request fields ("modalities");
    // a chat turn here only takes text back.
    let text_only = |m: &Value| m["architecture"]["output_modalities"].as_array().is_none_or(|out| out.iter().all(|o| o == "text"));
    catalog["data"].as_array().into_iter().flatten().filter(|m| text_only(m)).filter_map(|m| {
        let id = m["id"].as_str()?;
        let price = |key: &str| m["pricing"][key].as_str().and_then(|p| p.parse::<f64>().ok());
        Some(RemoteModel {
            id: format!("openrouter:{id}"),
            name: m["name"].as_str().unwrap_or(id).to_string(),
            provider: "openrouter",
            api: Some(Api::ChatCompletions),
            base: "https://openrouter.ai/api/v1".into(),
            tools: m["supported_parameters"].as_array().is_some_and(|p| p.iter().any(|v| v == "tools")),
            free: price("prompt") == Some(0.0) && price("completion") == Some(0.0),
            context: None,
        })
    }).collect()
}

async fn get_json(client: &Client, url: &str, token: Option<&str>, what: &str) -> Result<Value, String> {
    let mut request = client.get(url).timeout(Duration::from_secs(30));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    chatgpt::read_json(request, what).await
}

/// The models a provider offers this account. `token`: API key, or the ChatGPT access token.
pub async fn list(client: &Client, provider: &Provider, token: Option<&str>) -> Result<Vec<RemoteModel>, String> {
    match provider.id {
        "chatgpt" => {
            let token = token.ok_or("Chưa đăng nhập ChatGPT.")?;
            Ok(chatgpt::models(client, token).await?.into_iter().map(|m| RemoteModel {
                id: format!("chatgpt:{}", m.slug), name: m.display_name, provider: "chatgpt", api: Some(Api::Responses),
                base: chatgpt::RESOURCE.into(), tools: true, free: false, context: None,
            }).collect())
        }
        "opencode" => {
            if let Some((at, models)) = ZEN.lock().ok().and_then(|z| z.clone()) {
                if at.elapsed() < Duration::from_secs(600) {
                    return Ok(models);
                }
            }
            let models = zen(&get_json(client, provider.models, None, "Tải danh mục OpenCode Zen").await?);
            if let Ok(mut cache) = ZEN.lock() {
                *cache = Some((Instant::now(), models.clone()));
            }
            Ok(models)
        }
        "openai" => Ok(openai(&get_json(client, provider.models, Some(token.ok_or("Chưa có API key OpenAI.")?), "Tải model OpenAI").await?)),
        "openrouter" => Ok(openrouter(&get_json(client, provider.models, None, "Tải danh mục OpenRouter").await?)),
        _ => Err("Nhà cung cấp không được hỗ trợ.".into()),
    }
}

/// Where `model`'s turns go. Zen models name their own API and base URL in the catalog.
pub async fn route(client: &Client, model: &str, token: Option<&str>) -> Result<Route, String> {
    let (provider, name) = split(model).filter(|(p, _)| p.login != Login::Server).ok_or("Không phải model của nhà cung cấp đã kết nối.")?;
    if provider.id == "opencode" {
        let models = list(client, provider, token).await?;
        return models.iter().find(|m| m.id == model).ok_or_else(|| format!("OpenCode Zen không còn model {name}."))?.route();
    }
    Ok(Route { base: provider.base.into(), api: provider.api, model: name.into() })
}

/// Checks a key before it is saved: a call that needs it, and costs nothing.
pub async fn check_key(client: &Client, provider: &Provider, key: &str) -> Result<(), String> {
    match provider.id {
        "openai" => list(client, provider, Some(key)).await.map(|_| ()),
        "openrouter" => get_json(client, "https://openrouter.ai/api/v1/key", Some(key), "Kiểm tra API key OpenRouter").await.map(|_| ()),
        "opencode" => {
            // The catalog is public; a one-token request to a free model shows whether the key works.
            // Free models are rate limited (429): then the next free model is tried.
            let models = list(client, provider, None).await?;
            let probes: Vec<&RemoteModel> = models.iter().filter(|m| m.free && m.api == Some(Api::ChatCompletions)).take(4).collect();
            if probes.is_empty() {
                return Err("Không tìm thấy model miễn phí để thử key.".into());
            }
            for probe in probes {
                let route = probe.route()?;
                let body = serde_json::json!({"model": route.model, "messages": [{"role": "user", "content": "ping"}], "max_tokens": 1});
                let response = client.post(format!("{}/chat/completions", route.base)).bearer_auth(key).json(&body).timeout(Duration::from_secs(45)).send().await
                    .map_err(|_| "Không kết nối được OpenCode Zen.".to_string())?;
                match response.status().as_u16() {
                    200..=299 => return Ok(()),
                    401 | 403 => return Err("API key OpenCode Zen không hợp lệ.".into()),
                    429 => continue,
                    code => return Err(format!("OpenCode Zen trả HTTP {code} khi thử key.")),
                }
            }
            Err("Các model miễn phí của OpenCode Zen đang bị giới hạn lượt gọi (HTTP 429), nên chưa thử được key. Thử lại sau ít phút.".into())
        }
        _ => Err("Nhà cung cấp này không dùng API key.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prefixes_pick_providers_and_leave_ollama_names_alone() {
        assert_eq!(split("chatgpt:gpt-6.2-sol").map(|(p, m)| (p.id, m)), Some(("chatgpt", "gpt-6.2-sol")));
        assert_eq!(split("openrouter:qwen/qwen3-coder:free").map(|(p, m)| (p.id, m)), Some(("openrouter", "qwen/qwen3-coder:free")));
        for local in ["qwen3.5:4b", "hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M", "gpt-oss:120b-cloud", "chatgpt:", "llama3"] {
            assert!(!is_remote(local), "{local}");
        }
    }

    #[test]
    fn zen_catalog_routes_by_recommended_api_and_marks_free_and_unsupported() {
        let catalog = json!({"data": [
            {"id": "big-pickle", "name": "Big Pickle", "type": "chat", "recommended_api": "chat-completions",
             "api": {"chat-completions": {"base_url": "https://opencode.ai/inference/openai/v1"}},
             "capabilities": {"tools": {"supported": true}}, "cost": {"text": {"input": {"price": 0}, "output": {"price": 0}}}},
            {"id": "gpt-6.1-sol", "name": "GPT 6.1 Sol", "type": "chat", "recommended_api": "responses",
             "api": {"responses": {"base_url": "https://opencode.ai/inference/openai/v1/"}}, "cost": {"text": {"input": {"price": 1.25}, "output": {"price": 10}}}},
            {"id": "claude-x", "name": "Claude X", "type": "chat", "recommended_api": "messages", "api": {"messages": {"base_url": "https://opencode.ai/inference/anthropic/v1"}}},
            {"id": "embed", "type": "embedding", "api": {"embeddings": {}}}
        ]});
        let models = zen(&catalog);
        assert_eq!(models.len(), 3, "embeddings are left out");
        assert_eq!((models[0].api, models[0].free, models[0].tools), (Some(Api::ChatCompletions), true, true));
        let gpt = models[1].route().unwrap();
        assert_eq!((gpt.api, gpt.base.as_str(), gpt.model.as_str()), (Api::Responses, "https://opencode.ai/inference/openai/v1", "gpt-6.1-sol"));
        assert!(!models[1].free);
        assert!(models[2].route().unwrap_err().contains("chưa được hỗ trợ"));
    }

    #[test]
    fn openai_and_openrouter_lists_keep_chat_models() {
        let ids = openai(&json!({"data": [{"id": "gpt-6.1"}, {"id": "o4-mini"}, {"id": "gpt-6-realtime"}, {"id": "text-embedding-3"}, {"id": "omni-moderation"}]}));
        let ids: Vec<&str> = ids.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(ids, ["o4-mini", "gpt-6.1"]);
        let routers = openrouter(&json!({"data": [{"id": "qwen/qwen3-coder:free", "name": "Qwen3 Coder (free)", "pricing": {"prompt": "0", "completion": "0"}, "supported_parameters": ["tools"]}]}));
        assert!(routers[0].free && routers[0].tools);
        assert_eq!(routers[0].id, "openrouter:qwen/qwen3-coder:free");
        let mixed = openrouter(&json!({"data": [
            {"id": "google/lyria-4", "architecture": {"output_modalities": ["text", "audio"]}},
            {"id": "some/image-model", "architecture": {"output_modalities": ["image", "text"]}},
            {"id": "some/chat-model", "architecture": {"output_modalities": ["text"]}}]}));
        assert_eq!(mixed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["openrouter:some/chat-model"], "audio/image output needs fields a chat turn does not send");
    }
}
