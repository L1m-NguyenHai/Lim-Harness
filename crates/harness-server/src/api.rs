//! `/api` for the phone client: sign-in by cookie, chats, and the events of an answer.
use crate::{
    accounts::{self, check_password, hash_password, label, name_key, password_matches, Activity, Person, Via},
    answer::{fits, supervise, Ask},
    chats::NewImage,
    error::{json_response, ApiError, ApiResult},
    limits::Attempt,
    runs::{Job, Reason, Run},
    App,
};
use axum::{
    body::Body,
    extract::{FromRequestParts, Path, Request, State},
    http::{header, request::Parts, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::{stream, StreamExt};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

const COOKIE: &str = "oh_session";
const SMALL: usize = 64 * 1024;
const MAX_TEXT: usize = 32 * 1024;
const MAX_IMAGES: usize = 4;
const MAX_IMAGE: usize = 5 * 1024 * 1024;
/// Four pictures in base64, the text (escaped) and some room.
const MAX_MESSAGE: usize = 28 * 1024 * 1024;
/// A body has to arrive within this time.
const BODY_TIME: Duration = Duration::from_secs(120);
const PING: Duration = Duration::from_secs(15);
/// How often a device that is reading events is checked to be signed in still.
const RECHECK: Duration = Duration::from_secs(3);

pub async fn read_body(body: Body, limit: usize) -> ApiResult<Vec<u8>> {
    let read = async {
        let mut bytes = Vec::new();
        let mut parts = body.into_data_stream();
        while let Some(part) = parts.next().await {
            let part = part.map_err(|_| ApiError::bad("The request was cut off."))?;
            if bytes.len() + part.len() > limit {
                return Err(ApiError::too_large(format!("At most {} KB.", limit / 1024)));
            }
            bytes.extend_from_slice(&part);
        }
        Ok(bytes)
    };
    tokio::time::timeout(BODY_TIME, read).await.map_err(|_| ApiError::bad("The request took too long to arrive."))?
}

async fn read_json<T: DeserializeOwned>(body: Body, limit: usize) -> ApiResult<T> {
    let bytes = read_body(body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|e| ApiError::bad(format!("The request is not JSON of the expected shape (column {}).", e.column())))
}

/// Everything but reading needs a header no form or link can set, so another site cannot act
/// with a person's cookie even where `SameSite` is not honoured.
pub async fn guard(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if (path.starts_with("/api/") || path == "/api") && !reads && request.headers().get("x-open-harness").is_none_or(|v| v != "1") {
        return ApiError::forbidden("The X-Open-Harness header is missing.").into_response();
    }
    next.run(request).await
}

/// The other end of the connection, set by `net`.
#[derive(Clone, Copy)]
pub struct Peer(pub SocketAddr);

/// Who a rate limit counts against. The proxy's header is read only with `--behind-proxy`, and
/// only its last entry: that one the proxy wrote, the ones before came from the client.
pub struct Client(IpAddr);

impl FromRequestParts<App> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Infallible> {
        let peer = parts.extensions.get::<Peer>().map_or(IpAddr::from([0, 0, 0, 0]), |p| p.0.ip());
        let forwarded = || {
            let last = parts.headers.get_all("x-forwarded-for").iter().last()?.to_str().ok()?.rsplit(',').next()?.trim();
            last.parse().ok().or_else(|| last.parse::<SocketAddr>().ok().map(|a| a.ip()))
        };
        Ok(Self(if app.config.behind_proxy { forwarded().unwrap_or(peer) } else { peer }))
    }
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE && value.len() == 64).then(|| value.to_string())
    })
}

async fn signed_in(app: &App, headers: &HeaderMap) -> ApiResult<Option<Person>> {
    let Some(token) = session_token(headers) else { return Ok(None) };
    let accounts = app.accounts.clone();
    app.blocking(move || accounts.by_session(&token)).await
}

/// The person a session cookie belongs to. Access keys are not looked at.
impl FromRequestParts<App> for Person {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> ApiResult<Self> {
        signed_in(app, &parts.headers).await?.ok_or_else(ApiError::signed_out)
    }
}

fn cookie(app: &App, token: &str, seconds: i64) -> HeaderValue {
    let secure = if app.config.secure() { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={seconds}{secure}")).expect("ASCII")
}

fn ok(body: Value) -> Response {
    json_response(StatusCode::OK, &body)
}

fn done() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

fn found(found: bool) -> ApiResult<Response> {
    if found { Ok(done()) } else { Err(ApiError::not_found()) }
}

pub async fn info(State(app): State<App>, headers: HeaderMap) -> ApiResult<Response> {
    let signed_in = signed_in(&app, &headers).await?.is_some();
    Ok(ok(json!({"name": "Open Harness Server", "version": env!("CARGO_PKG_VERSION"), "signed_in": signed_in})))
}

// ── signing in ──

fn take(app: &App, attempt: &Attempt) -> ApiResult<()> {
    app.limits.take(attempt).map_err(|wait| ApiError::too_many("Too many attempts. Try again later.", wait))
}

fn opened(app: &App, person: &Person, token: &str) -> Response {
    let mut response = ok(json!({"name": person.name}));
    response.headers_mut().insert(header::SET_COOKIE, cookie(app, token, accounts::SESSION_LIFE / 1000));
    response
}

#[derive(Deserialize)]
struct Join {
    code: String,
    password: String,
    #[serde(default)]
    device: String,
}

pub async fn join(State(app): State<App>, client: Client, body: Body) -> ApiResult<Response> {
    let wanted: Join = read_json(body, SMALL).await?;
    check_password(&wanted.password)?;
    let attempt = Attempt::at(client.0);
    take(&app, &attempt)?;
    let wrong = || ApiError::wrong_login("This code is wrong, used or expired. Ask for a new one.");
    let (accounts, code) = (app.accounts.clone(), wanted.code.clone());
    if app.blocking(move || accounts.code_owner(&code)).await?.is_none() {
        return Err(wrong());
    }
    let (accounts, device) = (app.accounts.clone(), label(&wanted.device, "Unknown device"));
    let joined = app.hashing(move || {
        let hash = hash_password(&wanted.password).map_err(|_| ApiError::internal())?;
        accounts.join(&wanted.code, &hash, &device)
    }).await?;
    let (person, token) = joined.ok_or_else(wrong)?;
    app.limits.refund(&attempt);
    app.accounts.log(&person.id, &Activity { kind: "join", outcome: "done", ..Default::default() });
    Ok(opened(&app, &person, &token))
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
    #[serde(default)]
    device: String,
}

pub async fn login(State(app): State<App>, client: Client, body: Body) -> ApiResult<Response> {
    let wanted: Login = read_json(body, SMALL).await?;
    let attempt = Attempt::at(client.0).name(&name_key(&wanted.name));
    take(&app, &attempt)?;
    let inner = app.clone();
    let session = app.hashing(move || {
        let row = inner.accounts.login_row(&wanted.name)?;
        // A name without a password (unknown, or not joined yet) takes the same time.
        let stored = row.as_ref().and_then(|(_, hash, _)| hash.clone());
        let right = wanted.password.chars().count() <= 128 && password_matches(&wanted.password, stored.as_deref().unwrap_or(&inner.nobody));
        let session = match (&row, &stored) {
            (Some((id, _, true)), Some(hash)) if right => inner.accounts.sign_in(id, hash, &label(&wanted.device, "Unknown device"))?,
            _ => None,
        };
        if let Some((id, _, _)) = &row {
            inner.accounts.log(id, &Activity { kind: "login", outcome: if session.is_some() { "done" } else { "failed" }, ..Default::default() });
        }
        Ok(session)
    }).await?;
    let (person, token) = session.ok_or_else(|| ApiError::wrong_login("Wrong name or password."))?;
    app.limits.refund(&attempt);
    Ok(opened(&app, &person, &token))
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(Person { id, via: Via::Session(session), .. }) = signed_in(&app, &headers).await? {
        let accounts = app.accounts.clone();
        app.blocking(move || accounts.end_session(&id, &session)).await?;
    }
    let mut response = done();
    response.headers_mut().insert(header::SET_COOKIE, cookie(&app, "", 0));
    Ok(response)
}

/// Checks the password of someone already signed in, with the same limits as a sign-in.
/// Returns its stored hash.
async fn confirm(app: &App, client: &Client, person: &Person, password: String) -> ApiResult<String> {
    let attempt = Attempt::at(client.0).name(&name_key(&person.name));
    take(app, &attempt)?;
    let (accounts, id) = (app.accounts.clone(), person.id.clone());
    let right = app.hashing(move || {
        let stored = accounts.password_hash(&id)?.unwrap_or_default();
        Ok((password.chars().count() <= 128 && password_matches(&password, &stored)).then_some(stored))
    }).await?;
    let stored = right.ok_or_else(|| ApiError::wrong_login("Wrong password."))?;
    app.limits.refund(&attempt);
    Ok(stored)
}

// ── a person's account ──

pub async fn me(State(app): State<App>, person: Person) -> ApiResult<Response> {
    let accounts = app.accounts.clone();
    Ok(ok(app.blocking(move || accounts.me(&person)).await?))
}

#[derive(Deserialize)]
struct NewPassword {
    old: String,
    new: String,
}

pub async fn password(State(app): State<App>, client: Client, person: Person, body: Body) -> ApiResult<Response> {
    let wanted: NewPassword = read_json(body, SMALL).await?;
    check_password(&wanted.new)?;
    let old = confirm(&app, &client, &person, wanted.old).await?;
    let accounts = app.accounts.clone();
    let changed = app.hashing(move || {
        let new = hash_password(&wanted.new).map_err(|_| ApiError::internal())?;
        accounts.change_password(&person, &old, &new)
    }).await?;
    if changed { Ok(done()) } else { Err(ApiError::signed_out()) }
}

pub async fn delete_device(State(app): State<App>, person: Person, Path(id): Path<String>) -> ApiResult<Response> {
    let accounts = app.accounts.clone();
    found(app.blocking(move || accounts.end_session(&person.id, &id)).await?)
}

#[derive(Deserialize)]
struct NewKey {
    #[serde(default)]
    label: String,
}

pub async fn create_key(State(app): State<App>, person: Person, body: Body) -> ApiResult<Response> {
    let wanted: NewKey = read_json(body, SMALL).await?;
    let (accounts, label) = (app.accounts.clone(), label(&wanted.label, "Access key"));
    let shown = label.clone();
    let (id, key) = app.blocking(move || accounts.create_key(&person, &label)).await?;
    Ok(ok(json!({"id": id, "label": shown, "key": key})))
}

pub async fn delete_key(State(app): State<App>, person: Person, Path(id): Path<String>) -> ApiResult<Response> {
    let accounts = app.accounts.clone();
    found(app.blocking(move || accounts.delete_key(&person.id, &id)).await?)
}

#[derive(Deserialize)]
struct Confirmed {
    password: String,
}

pub async fn delete_data(State(app): State<App>, client: Client, person: Person, body: Body) -> ApiResult<Response> {
    let wanted: Confirmed = read_json(body, SMALL).await?;
    confirm(&app, &client, &person, wanted.password).await?;
    app.runs.drop_chats(&person.id, None);
    let people = app.people.clone();
    app.blocking(move || people.chats(&person.id)?.delete_all()).await?;
    Ok(done())
}

// ── chats ──

fn default_model(app: &App, models: &[crate::upstream::Model]) -> String {
    let wanted = app.config.model.as_deref().and_then(|name| models.iter().find(|m| m.id == name || m.name == name));
    wanted.or(models.first()).map(|m| m.id.clone()).unwrap_or_default()
}

pub async fn models(State(app): State<App>, _: Person) -> ApiResult<Response> {
    let models = app.upstream.models().await?;
    let sees = futures_util::future::join_all(models.iter().map(|m| app.upstream.sees(m))).await;
    let list: Vec<Value> = models.iter().zip(sees).map(|(m, sees)| json!({"id": m.id, "name": m.name, "vision": sees})).collect();
    Ok(ok(json!({"models": list, "default": default_model(&app, &models)})))
}

pub async fn chats(State(app): State<App>, person: Person) -> ApiResult<Response> {
    let active = app.runs.active(&person.id);
    let people = app.people.clone();
    let list = app.blocking(move || people.chats(&person.id)?.list()).await?;
    let list: Vec<Value> = list.into_iter().map(|(id, title, updated)| json!({"running": active.contains_key(&id), "id": id, "title": title, "updated": updated})).collect();
    Ok(ok(json!({"chats": list})))
}

pub async fn create_chat(State(app): State<App>, person: Person) -> ApiResult<Response> {
    let people = app.people.clone();
    Ok(ok(json!({"id": app.blocking(move || people.chats(&person.id)?.create()).await?})))
}

pub async fn read_chat(State(app): State<App>, person: Person, Path(id): Path<String>) -> ApiResult<Response> {
    // Looked up first: an answer that ends in between is then read as finished, not as lost.
    let run = app.runs.active(&person.id).remove(&id);
    let (people, chat) = (app.people.clone(), id.clone());
    let (title, messages) = app.blocking(move || people.chats(&person.id)?.read(&chat)).await?;
    Ok(ok(json!({"id": id, "title": title, "messages": messages, "run": run})))
}

#[derive(Deserialize)]
struct Title {
    title: String,
}

pub async fn rename_chat(State(app): State<App>, person: Person, Path(id): Path<String>, body: Body) -> ApiResult<Response> {
    let wanted: Title = read_json(body, SMALL).await?;
    let title: String = wanted.title.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(200).collect();
    if title.is_empty() {
        return Err(ApiError::bad("The title is empty."));
    }
    let people = app.people.clone();
    found(app.blocking(move || people.chats(&person.id)?.rename(&id, &title)).await?)
}

pub async fn delete_chat(State(app): State<App>, person: Person, Path(id): Path<String>) -> ApiResult<Response> {
    app.runs.drop_chats(&person.id, Some(&id));
    let people = app.people.clone();
    found(app.blocking(move || people.chats(&person.id)?.delete(&id)).await?)
}

#[derive(Deserialize)]
struct NewMessage {
    #[serde(default)]
    text: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    web: bool,
    #[serde(default)]
    images: Vec<SentImage>,
}

#[derive(Deserialize)]
struct SentImage {
    #[serde(rename = "type")]
    kind: String,
    data: String,
}

impl SentImage {
    /// The picture, when it is what its type says.
    fn read(self) -> ApiResult<NewImage> {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(self.data.as_bytes()).map_err(|_| ApiError::bad("An image is not valid base64."))?;
        if bytes.len() > MAX_IMAGE {
            return Err(ApiError::too_large("An image is over 5 MB."));
        }
        let fits = match self.kind.as_str() {
            "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
            "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
            _ => false,
        };
        if !fits {
            return Err(ApiError::bad("Images must be JPEG, PNG or WebP."));
        }
        Ok(NewImage { kind: self.kind, bytes })
    }
}

pub async fn send(State(app): State<App>, person: Person, Path(chat): Path<String>, body: Body) -> ApiResult<Response> {
    let (people, id, of) = (app.people.clone(), person.id.clone(), chat.clone());
    let chats = app.blocking(move || {
        let chats = people.chats(&id)?;
        if chats.exists(&of)? { Ok(chats) } else { Err(ApiError::not_found()) }
    }).await?;
    let NewMessage { text, model, web, images } = read_json(body, MAX_MESSAGE).await?;
    if text.len() > MAX_TEXT {
        return Err(ApiError::too_large("A message can have at most 32 KB of text."));
    }
    if images.len() > MAX_IMAGES {
        return Err(ApiError::too_large("At most 4 images in one message."));
    }
    if text.trim().is_empty() && images.is_empty() {
        return Err(ApiError::bad("The message is empty."));
    }
    let images = app.blocking(move || images.into_iter().map(SentImage::read).collect::<ApiResult<Vec<_>>>()).await?;
    let mut model = match model.filter(|m| !m.is_empty()) {
        Some(model) => app.upstream.find(&model).await?,
        None => app.upstream.find(&default_model(&app, &app.upstream.models().await?)).await?,
    };
    let sees = app.upstream.sees(&model).await;
    model.vision = Some(sees);
    if !images.is_empty() && !sees {
        return Err(ApiError::bad("This model cannot read images. Pick one that can."));
    }
    if !fits(&app, &model, &text, images.len()) {
        return Err(ApiError::too_large("This message is too long for the model."));
    }

    // On a task of its own: a phone that goes away now must not leave the chat half taken.
    let started = tokio::spawn(async move {
        let run = app.runs.claim(&person.id, &chat)?;
        let ready = async {
            let ticket = app.enter_queue(&person.id)?;
            let (into, name) = (chats.clone(), model.id.clone());
            let answer = app.blocking(move || into.ask(&chat, &text, &name, &images)).await?;
            ApiResult::Ok((ticket, answer))
        };
        let (ticket, answer) = ready.await.inspect_err(|_| app.runs.forget(&run.id))?;
        let job = app.jobs.add(Job { person: person.id.clone(), epoch: person.epoch, via: None, stop: run.stop.clone() });
        let id = run.id.clone();
        tokio::spawn(supervise(app, run, chats, ticket, job, Ask { person: person.id, answer, model, web }));
        ApiResult::Ok(id)
    });
    let id = started.await.map_err(|_| ApiError::internal())??;
    Ok(json_response(StatusCode::ACCEPTED, &json!({"run": id})))
}

// ── answers ──

pub async fn stop(State(app): State<App>, person: Person, Path(id): Path<String>) -> ApiResult<Response> {
    app.runs.get(&person.id, &id)?.stop.now(Reason::Person);
    Ok(done())
}

struct Reader {
    app: App,
    run: Arc<Run>,
    person: Person,
    next: usize,
    ended: bool,
    /// When the session was last seen to be valid.
    checked: Instant,
}

pub async fn events(State(app): State<App>, person: Person, Path(id): Path<String>, uri: Uri, headers: HeaderMap) -> ApiResult<Response> {
    let run = app.runs.get(&person.id, &id)?;
    let from = uri.query().into_iter().flat_map(|q| q.split('&')).find_map(|p| p.strip_prefix("from="));
    let from = from.map_or(Ok(0), |n| n.parse::<usize>().map_err(|_| ApiError::bad("`from` is not a number.")))?;
    // A browser that reconnects by itself repeats the old address and adds this header.
    let last = headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).map_or(0, |n| n.saturating_add(1));
    let reader = Reader { app, run, person, next: from.max(last), ended: false, checked: Instant::now() };
    let body = Body::from_stream(stream::unfold(reader, |mut reader| async move {
        let part = reader.part().await?;
        Some((Ok::<_, Infallible>(part), reader))
    }));
    Ok(([(header::CONTENT_TYPE, "text/event-stream; charset=utf-8"), (HeaderName::from_static("x-accel-buffering"), "no")], body).into_response())
}

impl Reader {
    /// A device that was signed out hears no more.
    async fn allowed(&mut self) -> bool {
        self.checked = Instant::now();
        let (accounts, person) = (self.app.accounts.clone(), self.person.clone());
        self.app.blocking(move || accounts.still_allowed(&person.id, person.epoch, Some(&person.via))).await.unwrap_or(false)
    }

    /// The next piece of the stream; None when it is over.
    async fn part(&mut self) -> Option<String> {
        if self.ended || self.checked.elapsed() > RECHECK && !self.allowed().await {
            return None;
        }
        let mut changed = self.run.watch();
        loop {
            changed.borrow_and_update();
            let (events, last) = self.run.since(self.next);
            self.ended = last;
            if !events.is_empty() {
                let mut out = String::new();
                for event in events {
                    out.push_str(&format!("id: {}\ndata: {event}\n\n", self.next));
                    self.next += 1;
                }
                return Some(out);
            }
            if last {
                return None;
            }
            if tokio::time::timeout(PING, changed.changed()).await.is_err() {
                return self.allowed().await.then(|| ": still here\n\n".into());
            }
        }
    }
}
