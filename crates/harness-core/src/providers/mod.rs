//! Remote model providers next to Ollama: ChatGPT through the user's plan, OpenCode Zen, OpenAI
//! and OpenRouter. Turns keep Ollama's request and frame shape (see `stream`), so callers swap
//! `Ollama::stream` for `Backend::stream` and nothing else changes.
pub mod catalog;
pub mod chatgpt;
pub mod stream;

pub use catalog::{is_remote, provider, split, Login, Provider, RemoteModel, PROVIDERS};
pub use stream::Api;

use crate::ollama::Ollama;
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
    pub fn is_local(&self) -> bool {
        matches!(self, Backend::Ollama(_))
    }

    /// One streamed round. `request` is an Ollama `/api/chat` body; Ollama-only options are
    /// dropped for remote providers (only `num_predict` carries over as the output limit).
    pub async fn stream(&self, request: &Value) -> Result<Frames, String> {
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

/// HTTP client for providers: no redirects, generous timeout for long answers.
pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Không khởi tạo được kết nối HTTPS.".into())
}
