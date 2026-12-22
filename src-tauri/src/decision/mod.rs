//! The decision slot: which model reads what a request asks for (open a page, look something up,
//! work with files, talk). The app's own way is granite4:3b writing JSON (agent/intent.rs). A
//! plugin can put a decision model there instead: one that picks answers with probabilities and
//! writes nothing, in the System One format shared by Ollama, Ollaya and TypeSafe's Jev.
//!
//! Nothing depends on the plugin: when it is off, removed, or its model fails, the app's own way
//! answers. Such a model cannot write the search query: the chat model does (granite4:3b when the
//! chat model is online), and only for requests that look something up.
//!
//! Where the model runs is read from its address and name, never from what the plugin says. An
//! online one gets the message masked, is refused in local-only mode, and is in the network log.
//!
//! Measured 2026-12-23 on `cases.json` (84 requests, mostly Vietnamese), action right:
//!   granite4:3b (JSON)       66/84   ~0.3 s GPU, 4-5 s CPU
//!   kev:4b-q4_K_M            82/84   ~0.08 s GPU, ~1.7 s CPU
//! The order of the options hardly matters: 81/84 sorted by name or reversed.
//! On the first 52 only: kev:0.8b-q8_0 41, laya:322m-multilingual 24 (questions in English).
//! The questions are asked in English: kev:4b got 52/52 that way and 49/52 in Vietnamese. The 32
//! others were written afterwards, to check a choice made on the first 52 (30/32 against 23/32).
mod ordered;

use crate::runtime::Runtime;
use ordered::Json;
use harness_plugins::DecisionModel;
use harness_privacy::{locality::is_loopback, network::{self, Purpose}, Report};
use serde::Serialize;
use serde_json::{json, Value};
use std::{sync::{Arc, OnceLock}, time::Duration};
use tauri::State;

/// The plugin whose model reads requests; empty: the app's own way.
const SETTING: &str = "decision_plugin";
const OLLAMA: &str = harness_core::ollama::BASE;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    pub action: String,
    pub kind: String,
    pub current: bool,
    /// Probability of the action; None from a model that gives none.
    pub probability: Option<f64>,
}

/// In this order: it is the one measured.
const QUESTIONS: &str = r#"{
        "action": {"type": "choice", "instructions": "What does the user want the assistant to do?", "criteria": {
            "open_page": "Open, watch, listen to, play or visit a page, song, video or map in the browser",
            "find_info": "Answer a factual question that needs looking up: who, what, how many, when, where",
            "use_computer": "Work with files or folders, or run a command, on the computer",
            "chat": "Greet, talk, translate, write, edit text, or explain a concept; nothing to look up"}},
        "kind": {"type": "choice", "instructions": "What kind of thing does the user want?", "criteria": {
            "video_or_music": "A song, video, music or film", "product": "A product, its price, or shopping", "news": "News",
            "map": "A map or directions", "homepage": "The home page of a website or organisation",
            "document": "An article or document to read", "other": "Something else"}},
        "current": {"type": "noul", "instructions": "Does the answer depend on the present moment (prices, weather, latest news, who holds an office now)?"}
    }"#;

/// The answers, or None when any is missing or not one of ours.
fn parse(reply: &Json) -> Option<Choice> {
    let answers = reply.get("answers")?;
    let pick = |name: &str, allowed: &[&str]| answers.get(name)?.get("choice")?.as_str().filter(|c| allowed.contains(c)).map(str::to_string);
    let action = pick("action", &crate::agent::INTENT_ACTIONS)?;
    Some(Choice {
        probability: answers.get("action").and_then(|a| a.get("probabilities")?.get(&action)?.as_f64()),
        kind: pick("kind", &crate::agent::INTENT_KINDS)?,
        current: answers.get("current")?.get("noul")?.as_f64()? >= 0.5,
        action,
    })
}

fn online(model: &DecisionModel) -> bool {
    // An Ollama on this machine passes its `:cloud` models on; another local server's names say nothing.
    !is_loopback(&model.url) || harness_privacy::is_online(&model.model, OLLAMA)
}

fn on_ollama(model: &DecisionModel) -> bool {
    model.url.trim_end_matches('/').strip_suffix("/v1/systemone").is_some_and(|base| base == OLLAMA || base == "http://localhost:11434")
}

/// Ollama takes no context size with a decision request and opens the model's whole window: 6.6 GB
/// for kev:4b on the GPU. A model derived from it (same files, other defaults) keeps it small.
/// A long request gets a wider one.
fn derived(model: &DecisionModel, long: bool) -> String {
    let name: String = model.model.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c.to_ascii_lowercase() } else { '-' }).collect();
    format!("{}{name}-{}{}", harness_core::ollama::DERIVED, if model.gpu { "gpu" } else { "cpu" }, if long { "-long" } else { "" })
}

async fn derive(runtime: &Runtime, model: &DecisionModel, long: bool) -> Result<(), String> {
    let mut parameters = json!({"num_ctx": if long { 8192 } else { 2048 }});
    if !model.gpu {
        parameters["num_gpu"] = json!(0);
    }
    let body = json!({"model": derived(model, long), "from": model.model, "parameters": parameters, "stream": false});
    let reply = runtime.client.post(format!("{OLLAMA}/api/create")).timeout(Duration::from_secs(60)).json(&body).send().await.map_err(|_| "Không kết nối được Ollama.")?;
    if reply.status().is_success() { Ok(()) } else { Err(format!("Ollama không chuẩn bị được model {} (HTTP {}).", model.model, reply.status())) }
}

/// No redirects: a request goes to the address that was checked, or nowhere.
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().unwrap_or_default())
}

/// Every text of a request masked for an online model: values, option names and numbers (a phone
/// number can be one). The names of questions come back as keys and must stay plain.
struct Mask<'a> {
    runtime: &'a Runtime,
    session: &'a str,
    found: Report,
}

impl Mask<'_> {
    async fn text(&mut self, text: &str) -> Result<String, String> {
        self.runtime.privacy.shield.protect_text(self.session, text, true, &mut self.found).await
    }

    fn value<'b>(&'b mut self, value: &'b Json) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Json, String>> + Send + 'b>> {
        Box::pin(async move {
            Ok(match value {
                Json::Leaf(Value::String(text)) => Json::text(self.text(text).await?),
                Json::Leaf(Value::Number(number)) => {
                    let plain = number.to_string();
                    let masked = self.text(&plain).await?;
                    if masked == plain { value.clone() } else { Json::text(masked) }
                }
                Json::Leaf(_) => value.clone(),
                Json::Array(items) => {
                    let mut list = Vec::with_capacity(items.len());
                    for item in items {
                        list.push(self.value(item).await?);
                    }
                    Json::Array(list)
                }
                Json::Object(fields) => {
                    let mut list = Vec::with_capacity(fields.len());
                    for (key, item) in fields {
                        let key = self.text(key).await?;
                        list.push((key, self.value(item).await?));
                    }
                    Json::Object(list)
                }
            })
        })
    }

    async fn questions(&mut self, questions: &Json) -> Result<Json, String> {
        let mut list = Vec::new();
        for (name, question) in questions.fields() {
            if self.text(name).await? != *name {
                return Err("Tên câu hỏi có thông tin riêng. Đặt tên khác, ví dụ cau_1.".into());
            }
            let mut fields = Vec::new();
            for (field, value) in question.fields() {
                let value = if field == "type" { value.clone() } else { self.value(value).await? };
                fields.push((field.clone(), value));
            }
            list.push((name.clone(), Json::Object(fields)));
        }
        Ok(Json::Object(list))
    }
}

/// Puts the real values back in every text of a reply.
fn restore(runtime: &Runtime, session: &str, value: &Json) -> Json {
    let real = |text: &str| runtime.privacy.shield.unmask(session, text);
    match value {
        Json::Leaf(Value::String(text)) => Json::text(real(text)),
        Json::Leaf(_) => value.clone(),
        Json::Array(items) => Json::Array(items.iter().map(|item| restore(runtime, session, item)).collect()),
        Json::Object(fields) => Json::Object(fields.iter().map(|(key, item)| (real(key), restore(runtime, session, item))).collect()),
    }
}

/// The request as it leaves the app; the report says what was masked (None: nothing leaves).
async fn prepare(runtime: &Runtime, model: &DecisionModel, session: &str, state: &Json, questions: &Json) -> Result<(Json, Option<Report>), String> {
    let (state, questions, report) = if online(model) {
        let mut mask = Mask { runtime, session, found: Report::default() };
        let (state, questions) = (mask.value(state).await?, mask.questions(questions).await?);
        (state, questions, Some(mask.found))
    } else {
        (state.clone(), questions.clone(), None)
    };
    let body = Json::Object(vec![("model".into(), Json::text(&model.model)), ("state".into(), state), ("questions".into(), questions)]);
    Ok((body, report))
}

/// Sends a prepared request and returns the model's reply as it came.
async fn post(runtime: &Runtime, model: &DecisionModel, mut body: Json, report: Option<&Report>) -> Result<Json, String> {
    if model.key.as_deref() == Some("") {
        return Err(format!("{} cần API key. Nhập trong mục Plugin.", model.name));
    }
    if let Some(found) = report {
        network::allow(Purpose::Model, &model.model, &model.plugin)?;
        runtime.store.log_privacy(&model.plugin, &model.model, found, true)?;
        crate::privacy::sent_to_model(&model.model, &model.plugin, serde_json::to_string(&body).map_or(0, |b| b.len()), found);
    }
    let small = on_ollama(model) && report.is_none();
    let size = serde_json::to_string(&body).map_or(0, |b| b.len());
    // Vietnamese takes about 2.5 bytes a token, so this many stay well inside 2,048 tokens.
    let long = size > 3_000;
    if small {
        body.set("model", Json::text(derived(model, long)));
    }
    let call = || {
        let request = client().post(&model.url).timeout(Duration::from_secs(60)).json(&body);
        match &model.key {
            Some(key) => request.bearer_auth(key),
            None => request,
        }
        .send()
    };
    let unreachable = |_| format!("Không kết nối được {}.", model.name);
    let mut reply = call().await.map_err(unreachable)?;
    // First use, or the person changed the model: derive it, then ask again.
    if small && reply.status() == reqwest::StatusCode::NOT_FOUND {
        derive(runtime, model, long).await?;
        reply = call().await.map_err(unreachable)?;
    }
    let status = reply.status().as_u16();
    match status {
        200..=299 => {}
        401 | 403 => return Err(format!("{} từ chối API key.", model.name)),
        404 => return Err(format!("Chưa có model {}. Tải model rồi thử lại.", model.model)),
        _ => {
            // What the server says is wrong with the request, without a key it may repeat.
            let said: Value = reply.json().await.unwrap_or_default();
            let mut why = said["error"].as_str().or(said["error"]["message"].as_str()).unwrap_or_default().chars().take(300).collect::<String>();
            if why.contains("available context size") {
                return Err("Nội dung quá dài với model này. Rút ngắn rồi thử lại.".into());
            }
            if let Some(key) = model.key.as_deref().filter(|key| !key.is_empty()) {
                why = why.replace(key, "…");
            }
            return Err(if why.is_empty() { format!("{} trả HTTP {status}.", model.name) } else { format!("{} trả HTTP {status}: {why}", model.name) });
        }
    }
    let mut reply: Json = reply.json().await.map_err(|_| format!("{} trả lời không đúng định dạng.", model.name))?;
    if small {
        reply.set("model", Json::text(&model.model));
    }
    Ok(reply)
}

/// What `model` makes of the message. `session` holds the placeholders of an online call.
async fn ask(runtime: &Runtime, model: &DecisionModel, session: &str, text: &str) -> Result<Choice, String> {
    let (body, report) = prepare(runtime, model, session, &Json::text(text), &Json::parse(QUESTIONS)?).await?;
    let reply = post(runtime, model, body, report.as_ref()).await?;
    parse(&reply).ok_or_else(|| format!("{} trả lời không đúng định dạng.", model.name))
}

/// The plugin model in the slot, when one is chosen and its plugin is still there and on.
fn chosen(runtime: &Runtime) -> Option<DecisionModel> {
    let id = runtime.store.setting(SETTING).ok().filter(|id| !id.is_empty())?;
    crate::plugins::host()?.decisions().into_iter().find(|m| m.plugin == id)
}

pub(crate) fn in_use(runtime: &Runtime) -> bool {
    chosen(runtime).is_some()
}

/// The slot's reading of a message, or None: the app then decides its own way.
pub(crate) async fn read(runtime: &Runtime, session: &str, text: &str) -> Option<Choice> {
    let model = chosen(runtime)?;
    match ask(runtime, &model, session, text).await {
        Ok(choice) => Some(choice),
        Err(error) => {
            eprintln!("Model quyết định: {error}");
            None
        }
    }
}

// ───────────────────────────── Cookbook → Phòng thử ─────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Plugin id; empty for the app's own way.
    id: String,
    name: String,
    model: String,
    online: bool,
    selected: bool,
    /// None: cannot be told (online, or a server other than Ollama).
    installed: Option<bool>,
    needs_key: bool,
}

#[tauri::command]
pub async fn decision_models(state: State<'_, Arc<Runtime>>) -> Result<Vec<Candidate>, String> {
    let selected = chosen(&state).map(|m| m.plugin).unwrap_or_default();
    let names = state.ollama.model_names().await.ok();
    let has = |model: &str| names.as_ref().map(|n| n.iter().any(|name| name == model || name.strip_suffix(":latest") == Some(model)));
    let own = crate::agent::own_decision_model(&state);
    let mut list = vec![Candidate { id: String::new(), name: "Mặc định của app".into(), installed: has(&own), model: own, online: false, selected: selected.is_empty(), needs_key: false }];
    for model in crate::plugins::host().map(|h| h.decisions()).unwrap_or_default() {
        let online = online(&model);
        list.push(Candidate {
            online,
            selected: model.plugin == selected,
            installed: if on_ollama(&model) && !online { has(&model.model) } else { None },
            needs_key: model.key.as_deref() == Some(""),
            id: model.plugin,
            name: model.name,
            model: model.model,
        });
    }
    Ok(list)
}

#[tauri::command]
pub async fn decision_select(state: State<'_, Arc<Runtime>>, id: String) -> Result<(), String> {
    if !id.is_empty() && !crate::plugins::host().is_some_and(|h| h.decisions().iter().any(|m| m.plugin == id)) {
        return Err("Plugin này không có model quyết định hoặc đang tắt.".into());
    }
    state.store.set_setting(SETTING, &id)
}

/// The requests the test room asks, with the answers fixed before any model was measured.
#[tauri::command]
pub fn decision_cases() -> Result<Value, String> {
    serde_json::from_str(include_str!("cases.json")).map_err(|e| e.to_string())
}

/// One message read by the model with this id ("" for the app's own), and how long it took.
#[tauri::command]
pub async fn decision_try(state: State<'_, Arc<Runtime>>, id: String, text: String) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 2_000 {
        return Err("Câu thử cần từ 1 đến 2.000 byte.".into());
    }
    let started = std::time::Instant::now();
    let choice = if id.is_empty() {
        crate::agent::own_reading(&state, text).await?
    } else {
        let model = crate::plugins::host().and_then(|h| h.decisions().into_iter().find(|m| m.plugin == id)).ok_or("Plugin này không có model quyết định hoặc đang tắt.")?;
        let session = format!("decision-{}", uuid::Uuid::new_v4());
        let choice = ask(&state, &model, &session, text).await;
        state.privacy.shield.forget(&session);
        choice?
    };
    Ok(json!({"choice": choice, "ms": started.elapsed().as_millis() as u64}))
}

/// A request of the person's own: their text and their questions, to a plugin's model (`id`) or to
/// a decision model installed in Ollama (`ollama:NAME`). `request` is the JSON as written, with
/// `state` and `questions`. With `preview`, only what would be sent.
#[tauri::command]
pub async fn decision_send(state: State<'_, Arc<Runtime>>, id: String, request: String, preview: bool) -> Result<Outcome, String> {
    let model = match id.strip_prefix("ollama:") {
        Some(name) => {
            harness_core::cookbook::valid_model(name)?;
            DecisionModel { plugin: "ollama".into(), name: name.into(), url: format!("{OLLAMA}/v1/systemone"), model: name.into(), gpu: false, key: None }
        }
        None => crate::plugins::host().and_then(|h| h.decisions().into_iter().find(|m| m.plugin == id)).ok_or("Plugin này không có model quyết định hoặc đang tắt.")?,
    };
    send(&state, &model, &request, preview).await
}

/// What was sent, and what came back unless it was only a preview.
#[derive(Debug, Serialize)]
pub struct Outcome {
    sent: Json,
    /// Kinds and counts of what was masked; None for a model on this machine.
    masked: Option<Value>,
    /// The reply as it came, then its answers with the real values back.
    reply: Option<Json>,
    answers: Option<Json>,
    ms: u64,
}

async fn send(runtime: &Runtime, model: &DecisionModel, request: &str, preview: bool) -> Result<Outcome, String> {
    if request.len() > 100_000 {
        return Err("Yêu cầu dài quá 100.000 byte.".into());
    }
    let request = Json::parse(request)?;
    let questions = request.get("questions").filter(|q| (1..=64).contains(&q.fields().len()) && q.fields().iter().all(|(_, q)| matches!(q, Json::Object(_)))).ok_or("Cần từ 1 đến 64 câu hỏi.")?;
    let input = request.get("state").filter(|s| !matches!(s, Json::Leaf(Value::Null)) && s.as_str().is_none_or(|text| !text.trim().is_empty())).ok_or("Nhập nội dung cho model đọc.")?;
    let session = format!("decision-{}", uuid::Uuid::new_v4());
    let run = async {
        let (sent, report) = prepare(runtime, model, &session, input, questions).await?;
        let masked = report.as_ref().map(|r| json!(r.counts));
        if preview {
            return Ok(Outcome { sent, masked, reply: None, answers: None, ms: 0 });
        }
        let started = std::time::Instant::now();
        let reply = post(runtime, model, sent.clone(), report.as_ref()).await?;
        let ms = started.elapsed().as_millis() as u64;
        let answers = reply.get("answers").map(|answers| restore(runtime, &session, answers));
        Ok(Outcome { sent, masked, reply: Some(reply), answers, ms })
    };
    let result = run.await;
    runtime.privacy.shield.forget(&session);
    result
}

#[cfg(test)]
mod tests;
