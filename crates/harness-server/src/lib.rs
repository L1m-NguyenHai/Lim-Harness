//! Open Harness Server: one machine runs the models, people use it from a phone, the desktop app
//! or the CLI. `docs/server.md` is the contract with the clients.
//!
//! - `net`, `lib` (router): connections, security headers. `files`: the phone client.
//! - `accounts`: people, sessions, keys, join codes, activity log. `limits`: sign-in limits.
//! - `chats`: one encrypted database per person.
//! - `api`: `/api`. `openai`: `/v1`. `upstream`: the server that runs the models.
//! - `check`: tells the administrator whether the model server is set up well.
//! - `queue`: whose turn it is. `runs`: answers and their events. `answer`, `tools`: writing one.
mod accounts;
mod answer;
mod api;
mod chats;
mod check;
pub mod cli;
mod error;
mod files;
mod limits;
pub mod net;
mod openai;
mod queue;
mod runs;
mod tools;
mod upstream;

use accounts::Accounts;
use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Router,
};
use error::{ApiError, ApiResult};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

#[derive(Clone, Debug)]
pub struct Config {
    pub data: PathBuf,
    pub listen: SocketAddr,
    pub upstream: String,
    pub upstream_key: Option<String>,
    pub web: PathBuf,
    /// None: 1 for Ollama, 8 for other servers.
    pub parallel: Option<usize>,
    pub tls: Option<(PathBuf, PathBuf)>,
    pub behind_proxy: bool,
    /// Tokens a chat may use (`num_ctx`).
    pub context: u64,
    /// Lets models of an Ollama think before a phone answer. Off: the queue is shared, and thinking
    /// makes a short answer take many times as long.
    pub think: bool,
    /// The model offered first.
    pub model: Option<String>,
    /// Silence allowed from the upstream in a chat, and through `/v1`, where a client may let the
    /// model write a long file in one tool call.
    pub idle: Duration,
    pub v1_idle: Duration,
    /// The longest one answer may hold its turn.
    pub longest: Duration,
    /// How long the events of a finished answer are kept.
    pub keep: Duration,
}

impl Config {
    pub fn new(data: PathBuf) -> Self {
        Self {
            data,
            listen: ([127, 0, 0, 1], 8740).into(),
            upstream: upstream::DEFAULT.into(),
            upstream_key: None,
            web: std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("web"))).unwrap_or_else(|| "web".into()),
            parallel: None,
            tls: None,
            behind_proxy: false,
            context: 8192,
            think: false,
            model: None,
            idle: Duration::from_secs(120),
            v1_idle: Duration::from_secs(300),
            longest: Duration::from_secs(20 * 60),
            keep: Duration::from_secs(10 * 60),
        }
    }

    /// Passwords and chats never cross a network in the clear.
    pub fn check(&self) -> Result<(), String> {
        if self.tls.is_some() && self.behind_proxy {
            return Err("Chọn một trong hai: --cert/--key hoặc --behind-proxy.".into());
        }
        if !self.listen.ip().is_loopback() && self.tls.is_none() && !self.behind_proxy {
            return Err(format!("{} không chỉ nghe trên máy này: cần --cert và --key, hoặc --behind-proxy khi đã có proxy HTTPS phía trước.", self.listen));
        }
        Ok(())
    }

    /// Whether browsers reach this server over HTTPS.
    fn secure(&self) -> bool {
        self.tls.is_some() || self.behind_proxy
    }
}

pub struct Inner {
    config: Config,
    accounts: Accounts,
    people: Arc<chats::People>,
    upstream: upstream::Upstream,
    queue: Arc<queue::Queue>,
    runs: runs::Runs,
    jobs: runs::Jobs,
    limits: limits::Limits,
    files: files::Files,
    /// For search engines; pages are read by a client of their own.
    web: reqwest::Client,
    /// Passwords hashed at once: each takes 19 MB and a core.
    hashing: Semaphore,
    /// A password hash nobody has, checked for names without one.
    nobody: String,
    /// One server per data folder; the lock ends with the process.
    _lock: std::fs::File,
}

#[derive(Clone)]
pub struct App(Arc<Inner>);

impl std::ops::Deref for App {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl App {
    /// The model server does not have to be up: it is looked for when a request needs it.
    pub fn start(config: Config) -> Result<Self, String> {
        config.check()?;
        std::fs::create_dir_all(&config.data).map_err(|e| format!("{}: {e}", config.data.display()))?;
        let lock = std::fs::File::create(config.data.join("server.lock")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| format!("Một open-harness-server khác đang dùng {}.", config.data.display()))?;
        let accounts = Accounts::open(&config.data)?;
        accounts.tidy().map_err(|e| e.to_string())?;
        let people = chats::People::open(&config.data)?;
        people.fail_unfinished()?;
        let web = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(5))
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| e.to_string())?;
        let app = Self(Arc::new(Inner {
            upstream: upstream::Upstream::new(&config.upstream, config.upstream_key.as_deref())?,
            files: files::Files::load(&config.web)?,
            queue: queue::Queue::new(config.parallel.unwrap_or(1)),
            runs: runs::Runs::new(config.keep),
            jobs: runs::Jobs::default(),
            limits: limits::Limits::default(),
            hashing: Semaphore::new(4),
            nobody: accounts::hash_password(&uuid::Uuid::new_v4().to_string())?,
            people: Arc::new(people),
            _lock: lock,
            config,
            accounts,
            web,
        }));
        app.spawn_upkeep();
        Ok(app)
    }

    /// Ends work of people who lost access (a `user` command is another process, so this looks
    /// in the database), and drops what is old.
    fn spawn_upkeep(&self) {
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let mut ticks = 0u64;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let Some(app) = weak.upgrade().map(App) else { return };
                ticks += 1;
                if !app.jobs.is_empty() {
                    let (jobs, accounts) = (app.jobs.clone(), app.accounts.clone());
                    let _ = app.blocking(move || { jobs.enforce(&accounts); Ok(()) }).await;
                }
                if ticks % 40 == 0 {
                    app.runs.tidy();
                }
                if ticks % (4 * 3600) == 0 {
                    let accounts = app.accounts.clone();
                    let _ = app.blocking(move || Ok(accounts.tidy()?)).await;
                }
            }
        });
    }

    /// Joins the queue. Called once the model was found, so what the upstream is is known.
    fn enter_queue(&self, person: &str) -> ApiResult<queue::Ticket> {
        let parallel = self.config.parallel.unwrap_or(if self.upstream.is_ollama() { 1 } else { 8 });
        self.queue.enter(person, parallel).ok_or_else(|| ApiError::too_many("You already have enough requests waiting. Try again when one is done.", 15))
    }

    /// Runs database work off the async threads.
    async fn blocking<T: Send + 'static>(&self, work: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
        tokio::task::spawn_blocking(work).await.map_err(|_| ApiError::internal())?
    }

    /// `blocking` for password hashing, a few at a time.
    async fn hashing<T: Send + 'static>(&self, work: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
        let _place = self.hashing.acquire().await.map_err(|_| ApiError::internal())?;
        self.blocking(work).await
    }

    pub fn has_client(&self) -> bool {
        self.files.has_client()
    }

    /// Ends every answer, keeping what it has, and waits a moment for that to be saved.
    pub async fn shut_down(&self) {
        self.jobs.stop_all(runs::Reason::Shutdown);
        for _ in 0..50 {
            if self.jobs.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/api/info", get(api::info))
        .route("/api/join", post(api::join))
        .route("/api/login", post(api::login))
        .route("/api/logout", post(api::logout))
        .route("/api/me", get(api::me))
        .route("/api/me/data", delete(api::delete_data))
        .route("/api/password", post(api::password))
        .route("/api/devices/{id}", delete(api::delete_device))
        .route("/api/keys", post(api::create_key))
        .route("/api/keys/{id}", delete(api::delete_key))
        .route("/api/models", get(api::models))
        .route("/api/chats", get(api::chats).post(api::create_chat))
        .route("/api/chats/{id}", get(api::read_chat).patch(api::rename_chat).delete(api::delete_chat))
        .route("/api/chats/{id}/messages", post(api::send))
        .route("/api/runs/{id}/events", get(api::events))
        .route("/api/runs/{id}/stop", post(api::stop))
        .route("/v1/models", get(openai::models))
        .route("/v1/chat/completions", post(openai::completions))
        .fallback(other)
        .layer(middleware::from_fn(api::guard))
        .layer(middleware::from_fn_with_state(app.clone(), headers))
        .with_state(app)
}

async fn other(State(app): State<App>, request: Request) -> Response {
    let path = request.uri().path();
    let under = |root: &str| path.strip_prefix(root).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    if under("/v1") {
        return ApiError::not_found().openai();
    }
    if under("/api") {
        return ApiError::not_found().into_response();
    }
    match *request.method() {
        Method::GET | Method::HEAD => app.files.serve(path, request.headers()),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// Style attributes are allowed (drawn math and diagrams use them); style sheets and scripts
/// only from this server.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data: blob:; \
    font-src 'self' data:; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

async fn headers(State(app): State<App>, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
        (HeaderName::from_static("permissions-policy"), "camera=(), microphone=(), geolocation=()"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
        (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if app.config.secure() {
        headers.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
    }
    // Answers of the API hold private text; the files set their own rule.
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    response
}
