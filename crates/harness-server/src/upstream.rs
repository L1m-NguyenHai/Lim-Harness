//! The machine that runs the models: Ollama, or another OpenAI-compatible server (vLLM).
use crate::error::{ApiError, ApiResult};
use harness_core::{
    ollama::Ollama,
    providers::{server, stream::Api, Backend, Route},
};
use harness_privacy::network;
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const DEFAULT: &str = "http://127.0.0.1:11434";
/// How long a model list is reused.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub vision: bool,
    /// None: the server does not say; asked when a chat needs it.
    pub tools: Option<bool>,
    /// The window the server was started with, when it says.
    pub context: Option<u64>,
}

pub struct Upstream {
    ollama: Ollama,
    /// Whether it is Ollama; asked once it answers.
    is_ollama: OnceLock<bool>,
    /// Up to and including `/v1`.
    pub v1: String,
    pub client: Client,
    here: bool,
    models: tokio::sync::Mutex<Option<(Instant, Arc<Vec<Model>>)>>,
    /// Answers asked once per model: capabilities (Ollama), tool support (others).
    capabilities: Mutex<HashMap<String, Value>>,
    tools: Mutex<HashMap<String, bool>>,
}

fn unreachable() -> ApiError {
    ApiError::upstream("The model server cannot be reached.")
}

/// Runs elsewhere through the Ollama account of whoever set it up. This server only offers
/// models of its own network.
fn hosted(model: &Value) -> bool {
    let name = model["name"].as_str().unwrap_or_default().to_ascii_lowercase();
    name.ends_with(":cloud") || name.ends_with("-cloud") || ["remote_host", "remote_model"].iter().any(|k| model[*k].as_str().is_some_and(|v| !v.is_empty()))
}

impl Upstream {
    /// `typed` as given on the command line. The key goes along with every request to it.
    pub fn new(typed: &str, key: Option<&str>) -> Result<Self, String> {
        let v1 = server::address(server::REMOTE, typed)?;
        let mut headers = reqwest::header::HeaderMap::new();
        if let Some(key) = key {
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "OPEN_HARNESS_UPSTREAM_KEY không hợp lệ.")?;
            value.set_sensitive(true);
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .default_headers(headers)
            .build()
            .map_err(|e| e.to_string())?;
        let root = v1.trim_end_matches("/v1").to_string();
        Ok(Self {
            ollama: Ollama::at(&client, &root),
            is_ollama: OnceLock::new(),
            here: harness_privacy::is_loopback(&v1),
            v1,
            client,
            models: Default::default(),
            capabilities: Default::default(),
            tools: Default::default(),
        })
    }

    /// Known after `models` or `find` worked once.
    pub fn is_ollama(&self) -> bool {
        self.is_ollama.get().copied().unwrap_or(true)
    }

    async fn recognise(&self) -> ApiResult<bool> {
        if let Some(known) = self.is_ollama.get() {
            return Ok(*known);
        }
        let response = self.client.get(format!("{}/api/version", self.ollama.base())).timeout(Duration::from_secs(5)).send().await.map_err(|_| unreachable())?;
        // A server that is only starting is asked again next time.
        if response.status().is_server_error() {
            return Err(unreachable());
        }
        let ollama = response.status().is_success() && response.json::<Value>().await.is_ok_and(|v| v["version"].is_string());
        Ok(*self.is_ollama.get_or_init(|| ollama))
    }

    /// The machine's "local only" switch also covers a model server on another machine.
    pub fn check_network(&self) -> ApiResult<()> {
        if self.here {
            return Ok(());
        }
        network::allow(network::Purpose::Model, &self.v1, "server").map_err(|_| ApiError::upstream("This server is set to local only, and its model server is another machine."))
    }

    pub async fn models(&self) -> ApiResult<Arc<Vec<Model>>> {
        let mut cached = self.models.lock().await;
        if let Some((at, models)) = cached.as_ref() {
            if at.elapsed() < FRESH {
                return Ok(models.clone());
            }
        }
        self.check_network()?;
        let models = Arc::new(if self.recognise().await? { self.ollama_models().await? } else { self.openai_models().await? });
        *cached = Some((Instant::now(), models.clone()));
        Ok(models)
    }

    async fn ollama_models(&self) -> ApiResult<Vec<Model>> {
        let response = self.client.get(format!("{}/api/tags", self.ollama.base())).timeout(Duration::from_secs(8)).send().await.map_err(|_| unreachable())?;
        let list: Value = response.error_for_status().map_err(|_| unreachable())?.json().await.map_err(|_| unreachable())?;
        let mut out = Vec::new();
        for model in list["models"].as_array().into_iter().flatten() {
            let Some(name) = model["name"].as_str().filter(|n| !n.starts_with(harness_core::ollama::DERIVED)) else { continue };
            if hosted(model) {
                continue;
            }
            let can = match model["capabilities"].as_array() {
                Some(_) => model["capabilities"].clone(),
                None => self.shown(name, model["digest"].as_str().unwrap_or_default()).await,
            };
            let has = |what: &str| can.as_array().is_some_and(|c| c.iter().any(|v| v == what));
            // Embedding and decision models do not chat. An Ollama too old to say is trusted.
            if can.is_array() && !has("completion") {
                continue;
            }
            out.push(Model { id: name.into(), name: name.trim_end_matches(":latest").into(), vision: has("vision"), tools: Some(has("tools")), context: None });
        }
        Ok(out)
    }

    /// Capabilities from `/api/show`, for an Ollama that does not list them.
    async fn shown(&self, name: &str, digest: &str) -> Value {
        let key = format!("{name}@{digest}");
        if let Some(known) = self.capabilities.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return known.clone();
        }
        let Ok(info) = self.ollama.model_info(name).await else { return Value::Null };
        self.capabilities.lock().unwrap_or_else(|e| e.into_inner()).insert(key, info["capabilities"].clone());
        info["capabilities"].clone()
    }

    fn provider(&self) -> &'static harness_core::providers::Provider {
        harness_core::providers::provider(if self.here { server::LOCAL } else { server::REMOTE }).expect("built-in provider")
    }

    async fn openai_models(&self) -> ApiResult<Vec<Model>> {
        let provider = self.provider();
        let listed = server::list(&self.client, provider, &server::Server { base: self.v1.clone(), key: None }).await.map_err(|_| unreachable())?;
        Ok(listed.into_iter().map(|m| {
            let id = m.id.split_once(':').map_or(m.id.as_str(), |(_, id)| id).to_string();
            // The list does not say which models read images, so none is offered as such.
            Model { id, name: m.name, vision: false, tools: None, context: m.context }
        }).collect())
    }

    /// The model a client named. Ollama reads `qwen3` as `qwen3:latest` and ignores case.
    pub async fn find(&self, name: &str) -> ApiResult<Model> {
        let models = self.models().await?;
        let found = models.iter().find(|m| m.id == name).or_else(|| {
            let tagged = name.rsplit('/').next().is_some_and(|last| last.contains(':'));
            let full = if tagged { name.to_string() } else { format!("{name}:latest") };
            models.iter().find(|m| self.is_ollama() && m.id.eq_ignore_ascii_case(&full))
        });
        found.cloned().ok_or_else(|| ApiError::bad("This server does not have that model."))
    }

    /// Where a chat request goes, and the model name to put in it.
    pub fn backend(&self, model: &str) -> (Backend<'_>, String) {
        if self.is_ollama() {
            return (Backend::Ollama(&self.ollama), model.to_string());
        }
        let remote = Backend::Remote { client: self.client.clone(), route: self.route(model), token: String::new() };
        (remote, format!("{}:{model}", self.provider().id))
    }

    fn route(&self, model: &str) -> Route {
        Route { base: self.v1.clone(), api: Api::ChatCompletions, model: model.into() }
    }

    /// Whether the model takes tools; an OpenAI-compatible server is asked once per model.
    pub async fn takes_tools(&self, model: &Model) -> bool {
        if let Some(known) = model.tools.or_else(|| self.tools.lock().unwrap_or_else(|e| e.into_inner()).get(&model.id).copied()) {
            return known;
        }
        let answer = server::supports_tools(&self.client, &self.route(&model.id), None).await;
        if let Some(takes) = answer {
            self.tools.lock().unwrap_or_else(|e| e.into_inner()).insert(model.id.clone(), takes);
        }
        answer.unwrap_or(false)
    }

    /// `GET /v1/models` of the upstream, without what this server does not offer.
    pub async fn v1_models(&self) -> ApiResult<Value> {
        let offered = self.models().await?;
        let response = self.client.get(format!("{}/models", self.v1)).timeout(Duration::from_secs(20)).send().await.map_err(|_| unreachable())?;
        let mut list: Value = response.error_for_status().map_err(|_| unreachable())?.json().await.map_err(|_| unreachable())?;
        match list["data"].as_array_mut() {
            Some(models) => models.retain(|m| offered.iter().any(|o| Some(o.id.as_str()) == m["id"].as_str())),
            None => list = json!({"object": "list", "data": []}),
        }
        Ok(list)
    }
}
