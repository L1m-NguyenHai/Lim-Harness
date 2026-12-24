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
/// How long an answer about tools or pictures is kept: the server may be started again with
/// other options. One that did not come is asked for again sooner.
const KNOWN: Duration = Duration::from_secs(10 * 60);
const UNSURE: Duration = Duration::from_secs(60);
/// A list of models waits this long to hear which of them see.
const LOOK: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// None, here and for `tools`: the server does not say; asked when it is needed.
    pub vision: Option<bool>,
    pub tools: Option<bool>,
    /// Thinks before it answers unless told not to. Only Ollama says so.
    pub thinks: bool,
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
    /// What Ollama said about each model.
    capabilities: Mutex<HashMap<String, Value>>,
    /// What other servers answered when asked about tools and pictures, by question and model.
    asked: Mutex<HashMap<(&'static str, String), (Option<bool>, Instant)>>,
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
            asked: Default::default(),
        })
    }

    /// Known after `models` or `find` worked once.
    pub fn is_ollama(&self) -> bool {
        self.is_ollama.get().copied().unwrap_or(true)
    }

    pub async fn recognise(&self) -> ApiResult<bool> {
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
            out.push(Model { id: name.into(), name: name.trim_end_matches(":latest").into(), vision: Some(has("vision")), tools: Some(has("tools")), thinks: has("thinking"), context: None });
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
        let mut list = self.v1_list().await.map_err(|_| unreachable())?;
        // vLLM gives the window of an adapter (LoRA) only with the model it belongs to.
        let windows: HashMap<String, Value> = list["data"].as_array().into_iter().flatten().filter_map(|m| Some((m["id"].as_str()?.to_string(), m["max_model_len"].clone()))).collect();
        for model in list["data"].as_array_mut().into_iter().flatten().filter(|m| m["max_model_len"].is_null()) {
            if let Some(window) = model["parent"].as_str().and_then(|parent| windows.get(parent)) {
                model["max_model_len"] = window.clone();
            }
        }
        Ok(server::listed(self.provider(), &self.v1, &list).into_iter().map(|m| {
            let id = m.id.split_once(':').map_or(m.id.as_str(), |(_, id)| id).to_string();
            Model { id, name: m.name, vision: None, tools: None, thinks: false, context: m.context }
        }).collect())
    }

    /// The upstream's own `GET /v1/models`; else the HTTP status it gave, if any.
    pub async fn v1_list(&self) -> Result<Value, Option<u16>> {
        let response = self.client.get(format!("{}/models", self.v1)).timeout(Duration::from_secs(20)).send().await.map_err(|_| None)?;
        let status = Some(response.status().as_u16());
        response.error_for_status().map_err(|_| status)?.json::<Value>().await.ok().filter(|list| list["data"].is_array()).ok_or(status)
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

    /// The kept answer to a question about a model, or a new one. Not knowing counts as no, and
    /// does not replace what was known.
    async fn known(&self, about: &'static str, model: &Model, ask: impl std::future::Future<Output = Option<bool>>) -> bool {
        let key = (about, model.id.clone());
        let held = self.asked.lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied();
        if let Some((answer, _)) = held.filter(|(answer, at)| at.elapsed() < if answer.is_some() { KNOWN } else { UNSURE }) {
            return answer.unwrap_or(false);
        }
        let fresh = ask.await;
        let answer = fresh.or(held.and_then(|(answer, _)| answer));
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (answer, Instant::now()));
        answer.unwrap_or(false)
    }

    /// Asks an OpenAI-compatible server with a one-token request; None when it is not clear.
    pub async fn ask_tools(&self, model: &Model) -> Option<bool> {
        server::supports_tools(&self.client, &self.route(&model.id), None).await
    }

    pub async fn ask_vision(&self, model: &Model) -> Option<bool> {
        server::supports_images(&self.client, &self.route(&model.id), None).await
    }

    /// Whether the model reads pictures.
    pub async fn sees(&self, model: &Model) -> bool {
        match model.vision {
            Some(known) => known,
            None => self.known("pictures", model, async { tokio::time::timeout(LOOK, self.ask_vision(model)).await.ok().flatten() }).await,
        }
    }

    /// Whether the model takes tools.
    pub async fn takes_tools(&self, model: &Model) -> bool {
        match model.tools {
            Some(known) => known,
            None => self.known("tools", model, self.ask_tools(model)).await,
        }
    }

    /// `GET /v1/models` of the upstream, without what this server does not offer.
    pub async fn v1_models(&self) -> ApiResult<Value> {
        let offered = self.models().await?;
        // Ollama without models says `"data": null`.
        let mut list = match self.v1_list().await {
            Ok(list) => list,
            Err(Some(200)) => json!({"object": "list", "data": []}),
            Err(_) => return Err(unreachable()),
        };
        if let Some(models) = list["data"].as_array_mut() {
            models.retain(|m| offered.iter().any(|o| Some(o.id.as_str()) == m["id"].as_str()));
        }
        Ok(list)
    }
}
