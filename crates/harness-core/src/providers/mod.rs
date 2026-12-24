//! Model providers next to Ollama: ChatGPT through the user's plan, OpenCode Zen, OpenAI,
//! OpenRouter, and servers the user enters by address (`server`). Turns keep Ollama's request and frame shape (see `stream`), so callers swap
//! `Ollama::stream` for `Backend::stream` and nothing else changes.
pub mod catalog;
pub mod chatgpt;
pub mod server;
pub mod stream;

pub use catalog::{is_remote, provider, split, Login, Provider, RemoteModel, PROVIDERS};
pub use stream::Api;

use crate::ollama::Ollama;
use harness_privacy::network;
use futures_util::Stream;
use serde_json::Value;
use std::{pin::Pin, time::Duration};

/// Where a remote model's turns go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub base: String,
    pub api: Api,
    /// The provider's own model id, without the `<provider>:` prefix.
    pub model: String,
}

pub type Frames = Pin<Box<dyn Stream<Item = Result<Value, String>> + Send>>;

/// The model a turn talks to.
pub enum Backend<'a> {
    Ollama(&'a Ollama),
    Remote { client: reqwest::Client, route: Route, token: String },
}

impl Backend<'_> {
    /// Ollama; a server the user entered is `Remote` even when it runs here.
    pub fn is_local(&self) -> bool {
        matches!(self, Backend::Ollama(_))
    }

    /// One streamed round. `request` is an Ollama `/api/chat` body; Ollama-only options are
    /// dropped for remote providers (only `num_predict` carries over as the output limit).
    /// A model that does not run here is refused in local-only mode and logged otherwise
    /// (`harness_privacy::network`), with the kinds of placeholders the request carries.
    pub async fn stream(&self, request: &Value) -> Result<Frames, String> {
        let model = request["model"].as_str().unwrap_or_default();
        let target = match self {
            Backend::Ollama(ollama) if harness_privacy::is_online(model, ollama.base()) => Some(model.to_string()),
            Backend::Ollama(_) => None,
            // A server on this machine: the name says it is not masked, the address that it is here.
            Backend::Remote { route, .. } if model.starts_with(server::LOCAL) && !harness_privacy::is_online(model, &route.base) => None,
            Backend::Remote { route, .. } => Some(format!("{} · {}", network::host(&route.base), route.model)),
        };
        if let Some(target) = target {
            network::allow(network::Purpose::Model, &target, "model")?;
            let text = request.to_string();
            network::record(network::Entry {
                purpose: Some(network::Purpose::Model),
                target,
                via: "model".into(),
                bytes: text.len() as u64,
                kinds: network::masked_kinds(&text),
                outcome: "sent".into(),
                ..Default::default()
            });
        }
        match self {
            Backend::Ollama(ollama) => Ok(Box::pin(ollama.stream("/api/chat", request).await?)),
            Backend::Remote { client, route, token } => {
                let body = stream::body(route.api, &route.model, request);
                let url = format!("{}{}", route.base.trim_end_matches('/'), stream::path(route.api));
                Ok(Box::pin(stream::stream(client, &url, token, &body, route.api, Duration::from_secs(300)).await?))
            }
        }
    }
}

/// HTTP client for providers: no redirects, generous timeout for long answers. Every call to
/// another machine (sign-in, model list, turns) starts here, so none starts in local-only mode.
pub fn client() -> Result<reqwest::Client, String> {
    network::allow(network::Purpose::Model, "nhà cung cấp model", "provider")?;
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Không khởi tạo được kết nối HTTPS.".into())
}
