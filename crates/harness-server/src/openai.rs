//! `/v1` for the desktop app, the CLI and other OpenAI clients: access keys only, the same queue
//! as the chats, and the upstream's answer passed on byte for byte. Nothing of it is kept.
use crate::{
    accounts::{Accounts, Activity, Person},
    api::read_body,
    error::{json_response, ApiError},
    queue::Ticket,
    runs::{Job, JobGuard, Stop},
    App,
};
use axum::{
    body::{Body, Bytes},
    extract::{FromRequestParts, State},
    http::{header, request::Parts, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::{stream, StreamExt};
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use std::{io, time::Duration};
use tokio::{sync::mpsc, time::Instant};

const MAX_BODY: usize = 32 * 1024 * 1024;
/// A client that does not read for this long gives up its turn.
const STALLED: Duration = Duration::from_secs(60);
/// End of an answer searched for its token counts.
const TAIL: usize = 16 * 1024;

/// An error in OpenAI's shape.
pub struct OpenAiError(ApiError);

impl IntoResponse for OpenAiError {
    fn into_response(self) -> Response {
        self.0.openai()
    }
}

impl From<ApiError> for OpenAiError {
    fn from(error: ApiError) -> Self {
        Self(error)
    }
}

/// The person an access key belongs to. The cookie is not looked at.
pub struct KeyHolder(Person);

impl FromRequestParts<App> for KeyHolder {
    type Rejection = OpenAiError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let wrong = || ApiError { message: "Wrong or missing access key.".into(), ..ApiError::signed_out() };
        let value = parts.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let key = value.split_once(' ').filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map(|(_, key)| key.trim().to_string());
        let key = key.filter(|k| k.starts_with("oh_") && k.len() == 67).ok_or_else(wrong)?;
        let accounts = app.accounts.clone();
        let person = app.blocking(move || accounts.by_key(&key)).await?;
        Ok(Self(person.ok_or_else(wrong)?))
    }
}

pub async fn models(State(app): State<App>, KeyHolder(_): KeyHolder) -> Result<Response, OpenAiError> {
    Ok(json_response(StatusCode::OK, &app.upstream.v1_models().await?))
}

/// What this server reads of a request. The body goes on as it came, so it must mean the same to
/// the upstream: Ollama's JSON reader ignores case and lets a second "Model" win.
#[derive(Default)]
struct Head {
    model: Option<String>,
    stream: bool,
    /// A picture, sound or video is given by an address to fetch.
    remote_media: bool,
}

/// Messages, content parts, a part, its `image_url`, the `url` in it: nothing is fetched deeper.
const MEDIA_DEPTH: u8 = 8;

/// Whether a piece of `messages` names media that is not in the request itself. vLLM and others
/// fetch such addresses (also `file:`) from where they run, so a client could reach the company's
/// inner network through them. `media`: the piece is the value of a field like `image_url`.
fn remote_media(json: &str, media: bool, depth: u8) -> bool {
    match json.as_bytes().first() {
        // As written: an escaped "data:" is refused as well.
        Some(b'"') => media && !json.get(1..6).is_some_and(|start| start.eq_ignore_ascii_case("data:")),
        Some(b'{' | b'[') if depth < MEDIA_DEPTH => {
            // What cannot be read is not let through.
            serde_json::Deserializer::from_str(json).deserialize_any(MediaScan { media, depth: depth + 1 }).unwrap_or(true)
        }
        _ => false,
    }
}

struct MediaScan {
    media: bool,
    depth: u8,
}

impl<'de> Visitor<'de> for MediaScan {
    type Value = bool;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("messages")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(item) = seq.next_element::<&RawValue>()? {
            found = found || remote_media(item.get(), self.media, self.depth);
        }
        Ok(found)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value::<&RawValue>()?.get();
            let key = key.to_lowercase();
            // The arguments of a past tool call are nobody's media.
            if key != "tool_calls" {
                let media = key.ends_with("_url") || (self.media && key == "url");
                found = found || remote_media(value, media, self.depth);
            }
        }
        Ok(found)
    }
}

impl<'de> serde::Deserialize<'de> for Head {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Head;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a chat completion request")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Head, A::Error> {
                use serde::de::Error;
                let mut head = Head::default();
                let mut streams = 0;
                while let Some(key) = map.next_key::<String>()? {
                    match key.to_lowercase().as_str() {
                        "model" if key == "model" && head.model.is_none() => head.model = Some(map.next_value()?),
                        "stream" if key == "stream" && streams == 0 => {
                            streams += 1;
                            head.stream = map.next_value::<Option<bool>>()?.unwrap_or(false);
                        }
                        "messages" => head.remote_media |= remote_media(map.next_value::<&RawValue>()?.get(), false, 0),
                        "model" | "stream" => return Err(A::Error::custom("repeated field")),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(head)
            }
        }
        deserializer.deserialize_map(Fields)
    }
}

/// Writes the activity line when the request is over, however it ends.
struct Logged {
    accounts: Accounts,
    person: String,
    model: String,
    prompt_tokens: Option<i64>,
    answer_tokens: Option<i64>,
    outcome: &'static str,
}

impl Drop for Logged {
    fn drop(&mut self) {
        self.accounts.log(&self.person, &Activity {
            kind: "api",
            model: Some(&self.model),
            prompt_tokens: self.prompt_tokens,
            answer_tokens: self.answer_tokens,
            outcome: self.outcome,
        });
    }
}

pub async fn completions(State(app): State<App>, KeyHolder(person): KeyHolder, body: Body) -> Result<Response, OpenAiError> {
    let bytes = read_body(body, MAX_BODY).await?;
    let head: Head = serde_json::from_slice(&bytes).map_err(|_| ApiError::bad("The body is not a chat completion request."))?;
    if head.remote_media {
        return Err(ApiError::bad("Pictures, audio and video must be sent inside the request as data: URLs. This server does not fetch addresses.").into());
    }
    let model = app.upstream.find(head.model.as_deref().unwrap_or_default()).await?;
    app.upstream.check_network()?;
    let mut ticket = app.enter_queue(&person.id)?;
    let stop = Stop::default();
    let job = app.jobs.add(Job { person: person.id.clone(), epoch: person.epoch, via: Some(person.via.clone()), stop: stop.clone() });
    let mut logged = Logged { accounts: app.accounts.clone(), person: person.id, model: model.id, prompt_tokens: None, answer_tokens: None, outcome: "stopped" };
    let ended = || ApiError { message: "This access key no longer works.".into(), ..ApiError::signed_out() };
    // If the client goes away here, this future is dropped and the ticket with it.
    tokio::select! { biased; _ = stop.wait() => return Err(ended().into()), _ = ticket.turn(|_| ()) => {} }

    let deadline = Instant::now() + app.config.longest;
    // A whole answer comes at once, after the time it takes to write it.
    let quiet = if head.stream { app.config.v1_idle } else { app.config.longest };
    let request = app.upstream.client.post(format!("{}/chat/completions", app.upstream.v1)).header(header::CONTENT_TYPE, "application/json").body(bytes);
    let sent = tokio::select! {
        biased;
        _ = stop.wait() => return Err(ended().into()),
        sent = tokio::time::timeout(quiet, request.send()) => sent,
    };
    logged.outcome = "failed";
    let answer = sent.map_err(|_| ApiError::upstream("The model server stopped responding."))?.map_err(|_| ApiError::upstream("The model server cannot be reached."))?;
    let status = answer.status();
    if matches!(status.as_u16(), 300..=399 | 401 | 403) {
        // Its own key is this server's business, not the client's.
        eprintln!("model server: refused a request (HTTP {})", status.as_u16());
        return Err(ApiError::upstream("The model server refused the request.").into());
    }
    let kind = answer.headers().get(header::CONTENT_TYPE).cloned().unwrap_or(HeaderValue::from_static("application/json"));
    let (send, receive) = mpsc::channel(16);
    tokio::spawn(pump(answer, send, Passing { _ticket: ticket, _job: job, logged, stop, quiet, deadline }));
    let body = Body::from_stream(stream::unfold(receive, |mut receive| async move { receive.recv().await.map(|part| (part, receive)) }));
    let headers = [(header::CONTENT_TYPE, kind), (HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"))];
    Ok((status, headers, body).into_response())
}

/// What an answer being passed on holds until it ends.
struct Passing {
    _ticket: Ticket,
    _job: JobGuard,
    logged: Logged,
    stop: Stop,
    quiet: Duration,
    deadline: Instant,
}

/// Passes the answer on; the turn ends with it, or as soon as the client is gone.
async fn pump(answer: reqwest::Response, send: mpsc::Sender<Result<Bytes, io::Error>>, mut held: Passing) {
    let success = answer.status().is_success();
    let mut parts = answer.bytes_stream();
    let mut tail: Vec<u8> = Vec::new();
    let outcome = loop {
        let next = tokio::select! {
            biased;
            _ = held.stop.wait() => break "stopped",
            _ = send.closed() => break "stopped",
            _ = tokio::time::sleep_until(held.deadline) => break "failed",
            next = tokio::time::timeout(held.quiet, parts.next()) => next,
        };
        match next {
            Ok(Some(Ok(bytes))) => {
                tail.extend_from_slice(&bytes);
                if tail.len() > 2 * TAIL {
                    tail.drain(..tail.len() - TAIL);
                }
                let passed = tokio::select! {
                    biased;
                    _ = held.stop.wait() => false,
                    sent = send.send_timeout(Ok(bytes), STALLED) => sent.is_ok(),
                };
                if !passed {
                    break "stopped";
                }
            }
            Ok(None) => break if success { "done" } else { "failed" },
            Ok(Some(Err(_))) | Err(_) => break "failed",
        }
    };
    let (prompt, answer) = usage(&tail);
    held.logged.outcome = outcome;
    held.logged.prompt_tokens = prompt;
    held.logged.answer_tokens = answer;
    let ended_early = outcome != "done" && success;
    drop((parts, held));
    if ended_early {
        // Breaks the connection, so half an answer is not taken for a whole one.
        let _ = send.send_timeout(Err(io::Error::other("ended early")), STALLED).await;
    }
}

/// Token counts from the last `usage` of an answer, when it has one.
fn usage(tail: &[u8]) -> (Option<i64>, Option<i64>) {
    let text = String::from_utf8_lossy(tail);
    let last = regex::Regex::new(r#""usage"\s*:\s*\{"#).expect("valid pattern").find_iter(&text).last().map(|m| m.end());
    let Some(at) = last else { return (None, None) };
    let count = |key: &str| {
        let pattern = regex::Regex::new(&format!(r#""{key}"\s*:\s*(\d+)"#)).expect("valid pattern");
        pattern.captures(&text[at..]).and_then(|c| c[1].parse().ok())
    };
    (count("prompt_tokens"), count("completion_tokens"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unambiguous_model_is_read() {
        let head = |text: &str| serde_json::from_str::<Head>(text);
        let read = head(r#"{"messages":[{"model":"x"}],"model":"a","stream":true}"#).unwrap();
        assert_eq!((read.model.as_deref(), read.stream), (Some("a"), true));
        assert!(!head(r#"{"model":"a","stream":null}"#).unwrap().stream);
        for bad in [r#"{"model":"a","model":"b"}"#, r#"{"model":"a","Model":"b"}"#, r#"{"MODEL":"b"}"#, r#"{"model":"a","\u006dodel":"b"}"#, r#"{"model":1}"#, "[]", "{"] {
            assert!(head(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn media_by_address_is_noticed() {
        let remote = |messages: &str| serde_json::from_str::<Head>(&format!(r#"{{"model":"a","messages":{messages}}}"#)).unwrap().remote_media;
        let part = |part: &str| remote(&format!(r#"[{{"role":"user","content":[{{"type":"text","text":"x"}},{part}]}}]"#));
        for refused in [
            r#"{"type":"image_url","image_url":{"url":"http://169.254.169.254/"}}"#,
            r#"{"type":"image_url","image_url":{"url":"file:///etc/passwd"}}"#,
            r#"{"type":"image_url","image_url":{"url":" http://10.0.0.1"}}"#,
            r#"{"image_url":"HTTPS://a.example/x.png"}"#,
            r#"{"type":"input_image","image_url":"http://a"}"#,
            r#"{"type":"audio_url","audio_url":{"url":"http://a"}}"#,
            r#"{"type":"video_url","uuid":"1","video_url":{"url":"http://a"}}"#,
            r#"{"type":"image_url","image_url":{"url":"data:image/png;base64,AA","url":"http://a"}}"#,
            r#"{"type":"image_url","image\u005furl":{"\u0075rl":"http:\/\/a"}}"#,
        ] {
            assert!(part(refused), "{refused}");
        }
        for fine in [
            r#"{"type":"image_url","image_url":{"url":"data:image/png;base64,AA","detail":"auto"}}"#,
            r#"{"type":"image_url","image_url":{"url":"DATA:image/png;base64,AA"}}"#,
            r#"{"type":"image_url","image_url":null,"uuid":"1"}"#,
            r#"{"type":"input_audio","input_audio":{"data":"AA","format":"wav"}}"#,
            r#"{"type":"text","text":"see http://a.example/x.png \ud83d"}"#,
        ] {
            assert!(!part(fine), "{fine}");
        }
        assert!(!remote(r#"[{"role":"assistant","content":null,"annotations":[{"type":"url_citation","url_citation":{"url":"https://a"}}],"tool_calls":[{"function":{"name":"f","arguments":{"image_url":"http://a"}}}]}]"#));
        assert!(!remote(r#""http://a""#) && !remote("null"));
        assert!(serde_json::from_str::<Head>(r#"{"model":"a","messages":[],"Messages":[{"content":[{"image_url":"http://a"}]}]}"#).unwrap().remote_media);
        let deep = "[".repeat(200_000) + &"]".repeat(200_000);
        let _ = serde_json::from_str::<Head>(&format!(r#"{{"model":"a","messages":{deep}}}"#));
    }

    #[test]
    fn counts_come_from_the_end_of_the_answer() {
        let whole = br#"{"choices":[{"message":{"content":"\"usage\":{\"prompt_tokens\":9}"}}],"usage":{"prompt_tokens":12,"completion_tokens":34,"total_tokens":46}}"#;
        assert_eq!(usage(whole), (Some(12), Some(34)));
        assert_eq!(usage(b"data: [DONE]\n\n"), (None, None));
    }
}
