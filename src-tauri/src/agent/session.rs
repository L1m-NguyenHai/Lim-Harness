//! The agent turn loop (after anomalyco/opencode's session loop, MIT; no code copied).
//!
//! One turn: prepare it (agent only: the decision, the clock, the recent context, a first
//! lookup), then rounds of "ask the model → run its tool calls" until it answers. The small-model
//! rules live in agent/guards and are asked at fixed points of each round; what stays here runs
//! for every agent (repairing calls written as text, permissions, approvals, the context budget).
use crate::agent::agents::AgentInfo;
use crate::agent::guards::{self, Check, Flow, Reply, Turn};
use crate::agent::permission::Effect;
use crate::agent::decide;
use crate::runtime::{completed, emit, input_budget, stream_chat, Counts, Runtime, Step};
use crate::storage::{ChatMetrics, InferenceSettings, Message};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::ipc::Channel;
use uuid::Uuid;

/// A new agent turn is prepared; a continued answer (steps already there) and chat are not.
pub(crate) fn needs_setup(steps: &[Value], agent: &AgentInfo) -> bool {
    agent.guards && steps.is_empty()
}

/// The app runs a tool itself (shown as a step) when the model could not, e.g. opening the page
/// an open request asked for.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn app_runs(client: &reqwest::Client, cap: usize, tool: &str, args: Value, channel: &Channel<Value>, run: &str, session: &str, sequence: &mut u64) -> Value {
    let mut step = json!({"id":Uuid::new_v4().to_string(),"tool":tool,"title":crate::agent::title(tool, &args),"args":args,"status":"running","output":""});
    let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
    let (status, result) = match crate::agent::run(client, tool, &step["args"], cap, None, "agent").await {
        Ok(text) => ("done", text),
        Err(error) => ("error", format!("Lỗi: {error}")),
    };
    step["status"] = json!(status);
    step["output"] = json!(crate::agent::truncate(&result, 4_000));
    let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
    step
}

pub(crate) fn chat_lookup(question: &str) -> (&'static str, Value) {
    if let Some(url) = crate::agent::supplied_url(question) {
        ("fetch_url", json!({"url": url}))
    } else {
        ("web_search", json!({"query": crate::agent::plain_query(question)}))
    }
}

/// The last `count` user/assistant pairs before the current message, as plain text.
pub(crate) fn recent_turns(messages: &[Value], count: usize) -> Vec<(String, String)> {
    let last_user = messages.iter().rposition(|m| m["role"] == "user").unwrap_or(messages.len());
    let mut pairs = Vec::new();
    let mut pending: Option<String> = None;
    for m in &messages[..last_user] {
        let text = m["content"].as_str().unwrap_or_default();
        match m["role"].as_str() {
            Some("user") => pending = Some(text.rsplit("Current user message:\n").next().unwrap_or(text).trim().to_string()),
            Some("assistant") if !text.trim().is_empty() => {
                if let Some(user) = pending.take() {
                    pairs.push((user, text.trim().to_string()));
                }
            }
            _ => {}
        }
    }
    let skip = pairs.len().saturating_sub(count);
    pairs.into_iter().skip(skip).collect()
}

/// An approval card on screen: its wait is left out of the turn limit, also while it lasts.
pub(crate) struct PendingApproval<'a> {
    runtime: &'a Runtime,
    id: &'a str,
    run: &'a str,
}

impl<'a> PendingApproval<'a> {
    pub(crate) fn new(runtime: &'a Runtime, id: &'a str, run: &'a str) -> Self {
        if let Ok(mut wait) = runtime.approval_wait.lock() {
            wait.entry(run.to_string()).or_default().1 = Some(std::time::Instant::now());
        }
        Self { runtime, id, run }
    }
}

impl Drop for PendingApproval<'_> {
    fn drop(&mut self) {
        if let Ok(mut approvals) = self.runtime.approvals.lock() {
            approvals.remove(self.id);
        }
        if let Ok(mut questions) = self.runtime.questions.lock() {
            questions.remove(self.id);
        }
        if let Ok(mut wait) = self.runtime.approval_wait.lock() {
            let entry = wait.entry(self.run.to_string()).or_default();
            if let Some(since) = entry.1.take() {
                entry.0 += since.elapsed();
            }
        }
    }
}

/// Shows `entry` as an approval card and waits for the person's answer; no answer is a no.
async fn person_allows(runtime: &Runtime, run: &str, entry: &mut Value, mut show: impl FnMut(&Value)) -> Result<bool, String> {
    let id = entry["id"].as_str().unwrap_or_default().to_string();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    runtime.approvals.lock().map_err(|_| "Runtime không khả dụng")?.insert(id.clone(), sender);
    entry["status"] = json!("waiting");
    entry["approvalId"] = json!(id);
    show(entry);
    let pending = PendingApproval::new(runtime, &id, run);
    let answer = tokio::time::timeout(Duration::from_secs(240), receiver).await;
    drop(pending);
    entry.as_object_mut().map(|o| o.remove("approvalId"));
    if answer.is_err() {
        entry["expired"] = json!(true);
    }
    Ok(matches!(answer, Ok(Ok(true))))
}

/// Shows `entry` as a question and waits for the person's words; None: skipped or not answered.
async fn person_answers(runtime: &Runtime, run: &str, entry: &mut Value, mut show: impl FnMut(&Value)) -> Result<Option<String>, String> {
    let id = entry["id"].as_str().unwrap_or_default().to_string();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    runtime.questions.lock().map_err(|_| "Runtime không khả dụng")?.insert(id.clone(), sender);
    entry["status"] = json!("waiting");
    entry["approvalId"] = json!(id);
    show(entry);
    let pending = PendingApproval::new(runtime, &id, run);
    let answer = tokio::time::timeout(Duration::from_secs(240), receiver).await;
    drop(pending);
    entry.as_object_mut().map(|o| o.remove("approvalId"));
    Ok(answer.ok().and_then(Result::ok).flatten())
}

/// What the model is told about a step that was not allowed.
fn refusal(entry: &Value) -> &'static str {
    if entry["expired"] == true { EXPIRED } else { DENIED }
}

const EXPIRED: &str = "Hết thời gian chờ mà người dùng chưa cho phép, nên thao tác này chưa chạy. Không thử lại; hãy trả lời với thông tin hiện có và nói rõ việc nào chưa làm.";
const DENIED: &str = "Người dùng đã từ chối thao tác này. Không thử lại; hãy trả lời với thông tin hiện có hoặc hỏi người dùng.";

/// Ok(true): stopped at the output limit (the answer can be continued); Ok(false): finished.
pub(crate) fn outcome(step: Step, content: &str) -> Result<bool, String> {
    match step {
        Step::Length => Ok(true),
        _ => completed(content).map(|()| false),
    }
}

/// Ends the turn with `text`; `reset` first clears what the model wrote.
/// Asking again after a reply with neither text nor a call: without thinking, and with the same
/// tools unless this is the last round, so a file the model writes on the retry still runs.
pub(crate) fn answer_retry(request: &Value, thinks: bool, last_round: bool) -> Value {
    let mut retry = json!({"model":request["model"],"messages":request["messages"],"stream":true,"options":request["options"]});
    if thinks {
        retry["think"] = json!(false);
    }
    if !last_round {
        if let Some(tools) = request.get("tools") {
            retry["tools"] = tools.clone();
        }
    }
    retry
}

/// The calls of the retry: Ollama's, or ones a weak model wrote as JSON text.
pub(crate) fn retry_calls(tool_calls: Vec<Value>, text: &str) -> Vec<Value> {
    if tool_calls.is_empty() { crate::agent::calls_from_text(text) } else { tool_calls }
}

/// Output tokens a round may use: the context left after the request. Estimated from bytes, which
/// over-counts, so Ollama stops before the window is full instead of dropping earlier tokens.
pub(crate) fn output_room(context_size: usize, request: &Value) -> usize {
    let input = crate::images::messages_tokens(&request["messages"]) + crate::storage::estimate_tokens(&request["tools"].to_string());
    context_size.saturating_sub(input + 256).max(512)
}

/// Bytes for a page read before the model is asked: 45% of the input budget, below the share at
/// which the loop starts to shorten tool results.
pub(crate) fn page_room(budget_bytes: usize, cap: usize) -> usize {
    (budget_bytes * 9 / 20).clamp(cap, 24_000)
}

fn finish(turn: &mut Turn<'_>, assistant: &mut Message, counts: &Counts, metrics: &mut Option<ChatMetrics>, total_output: u64, text: String, reset: bool) -> Result<bool, String> {
    if reset {
        turn.content.clear();
        turn.emit(json!({"type":"text_reset","text":""}));
        if let Some(m) = metrics.as_mut() {
            m.output_tokens = Some(total_output);
        }
    }
    turn.content.push_str(&text);
    turn.emit(json!({"type":"text_delta","delta":text}));
    assistant.steps = Some(turn.steps.clone());
    turn.emit(counts.usage());
    Ok(false)
}

/// What the app does before the model is asked about the person's own browser: lists the tabs and
/// asks to read the one the message means, or asks to open the address it gives. Small models
/// answered from nothing instead of calling a tool, and picked a wrong number. Each step's whole
/// result is in `full`.
#[allow(clippy::too_many_arguments)]
async fn tab_steps(runtime: &Runtime, client: &reqwest::Client, agent: &AgentInfo, wish: &crate::webext::tabs::Wish, question: &str, room: usize, cap: usize, channel: &Channel<Value>, run: &str, session: &str, sequence: &mut u64) -> Result<Vec<Value>, String> {
    use crate::webext::{tabs, Want};
    let mut done = Vec::new();
    let (tool, mut args) = match wish {
        tabs::Wish::Open(Some(url)) => ("tab_open", json!({"url": url})),
        tabs::Wish::Look => {
            let mut step = app_runs(client, cap, "tab_list", json!({}), channel, run, session, sequence).await;
            step["full"] = step["output"].clone();
            let ok = step["status"] == "done";
            done.push(step);
            match tabs::pick(question, &tabs::listed()).filter(|_| ok) {
                Some(index) => ("tab_read", json!({"tab": index + 1})),
                None => {
                    // Small models took the names for the pages and wrote about them.
                    if let Some(step) = done.last_mut().filter(|_| ok) {
                        let note = "\nChưa đọc nội dung tab nào. Nếu người dùng muốn nội dung của một tab mà không rõ là tab nào, hãy hỏi lại.";
                        step["full"] = json!(format!("{}{note}", step["full"].as_str().unwrap_or_default()));
                    }
                    return Ok(done);
                }
            }
        }
        _ => return Ok(done),
    };
    let found = crate::agent::tool::Registry::builtin().get(tool).ok_or("Công cụ không khả dụng")?;
    let known = |text: &str| runtime.privacy.shield.known(session, text);
    let blocked = match crate::privacy::outbound(tool, &args, known).and_then(|()| found.prepare(&args, None)) {
        Ok(Value::Object(extra)) => {
            for (key, value) in extra {
                args[key] = value;
            }
            None
        }
        Ok(_) => None,
        Err(error) => Some(error),
    };
    let resource = found.resource(&args);
    let mut effect = agent.effect(found.permission(&args), &resource);
    if effect == Effect::Ask && tabs::allowed(tool, &args, question) {
        effect = agent.tighten(Effect::Allow, found.permission(&args), &resource);
    }
    let mut step = json!({"id":Uuid::new_v4().to_string(),"tool":tool,"title":crate::agent::title(tool, &args),"args":args,"status":"running","output":""});
    let mut show = |step: &Value| { let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step})); };
    let blocked = blocked.or_else(|| (effect == Effect::Deny).then(|| "Thao tác này bị chặn theo luật quyền.".to_string()));
    let (status, result) = if let Some(error) = blocked {
        ("error", format!("Lỗi: {error}"))
    } else if effect == Effect::Ask && !person_allows(runtime, run, &mut step, &mut show).await? {
        ("denied", refusal(&step).to_string())
    } else {
        step["status"] = json!("running");
        show(&step);
        let ran = if tool == "tab_read" { tabs::read(&step["args"], room, Want::About(question.into())).await } else { tabs::open(step["args"]["url"].as_str().unwrap_or_default()).await };
        match ran {
            Ok(text) => ("done", text),
            Err(error) => ("error", format!("Lỗi: {error}")),
        }
    };
    step["status"] = json!(status);
    step["output"] = json!(crate::agent::truncate(&result, 4_000));
    show(&step);
    step["full"] = json!(result);
    done.push(step);
    Ok(done)
}

/// Whether a request to open a page also asks something about it.
fn asks_more(question: &str) -> bool {
    let text = question.to_lowercase();
    crate::agent::asks_for_info(question) || question.contains('?')
        || [" rồi ", " và ", ", ", " xem có", " and ", " then "].iter().any(|word| text.contains(word))
}

/// The answer when the last step about the person's browser leaves nothing for the model: they said
/// no, the app's own first step failed (`first`; later the model may try another tab), or a page was
/// opened and nothing was asked about it (`turn_asks`).
fn tab_answer(step: &Value, first: bool, turn_asks: bool) -> Option<String> {
    let tool = step["tool"].as_str().filter(|t| t.starts_with("tab_"))?;
    let what = step["title"].as_str().unwrap_or_default();
    let why = if step["expired"] == true { "Hết thời gian chờ bạn cho phép" } else { "Bạn không cho phép" };
    match step["status"].as_str()? {
        "denied" if tool == "tab_open" => Some(format!("{why} nên tôi chưa mở trang này ({what}).")),
        "denied" => Some(format!("{why} nên tôi chưa đọc tab này ({what}) và chưa thể trả lời từ nội dung của nó.")),
        // Opening was all that was asked; granite4:3b answered with the list of steps left.
        "done" if first && tool == "tab_open" && !turn_asks => Some("Đã mở trang trong trình duyệt của bạn.".into()),
        "error" if first => Some(step["output"].as_str().unwrap_or_default().trim_start_matches("Lỗi: ").to_string()),
        _ => None,
    }
}

/// Agent mode: Ollama tool calling in a loop. Each round streams the model; tool calls are
/// executed (risky ones after the user's approval) and their results appended as `tool`
/// messages, until the model answers without tools or MAX_STEPS is reached.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_turn(
    runtime: &Runtime,
    session: &str,
    run: &str,
    model: &str,
    mut messages: Vec<Value>,
    options: Value,
    mut tools: Value,
    question: &str,
    context_size: usize,
    settings: &InferenceSettings,
    info: Option<&Value>,
    assistant: &mut Message,
    channel: &Channel<Value>,
    sequence: &mut u64,
    content: &mut String,
    thinking: &mut String,
    metrics: &mut Option<ChatMetrics>,
    agent: &AgentInfo,
) -> Result<bool, String> {
    let client = crate::agent::client()?;
    let budget_bytes = input_budget(context_size, settings) * 3;
    // Each tool result is capped; old results shrink when they crowd the window.
    let cap = (budget_bytes / 3).clamp(1_500, 6_000);
    let mut steps: Vec<Value> = assistant.steps.clone().unwrap_or_default();
    let mut counts = Counts { thinking: 0, answer: 0, budget: settings.num_predict as u64, agent: true, tool_calls: Vec::new(), silence: agent.silence() };
    let mut total_output = 0u64;
    let thinks = info.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "thinking")));
    let _ = emit(channel, run, session, sequence, counts.usage());
    let question = question.to_string();
    let workspace = if agent.base != "chat" && !settings.agent_workspace.is_empty() {
        crate::agent::workspace_root(&settings.agent_workspace).ok()
    } else { None };
    // The page the person shares from their browser is read before the model is asked: small
    // models answered "tóm tắt trang này" from nothing instead of calling the tool.
    let shared_page = steps.is_empty() && agent.base != "code"
        && crate::agent::tool_enabled(&tools, "shared_page") && crate::webext::wanted(&question);
    // A message about the person's own browser: its tabs are listed, and the one meant is asked for.
    let wish = if steps.is_empty() && !shared_page && crate::agent::tool_enabled(&tools, "tab_read") { crate::webext::tabs::wish(&question) } else { None };
    let no_browser = (steps.is_empty() && !shared_page && agent.base != "code").then(|| crate::webext::tabs::missing(&question)).flatten();
    let in_browser = shared_page || no_browser.is_some() || matches!(wish, Some(crate::webext::tabs::Wish::Look | crate::webext::tabs::Wish::Open(_)));
    // What is asked is then known already: deciding it took about 15 s with the 3B model.
    let setup = !in_browser && needs_setup(&steps, agent);
    // Every decision about the request comes from the decision model (see agent/intent.rs).
    let history = recent_turns(&messages, 2);
    let mut intent = if setup {
        decide(runtime, session, model, thinks, context_size, &question, &history).await
    } else {
        None
    }
    .unwrap_or_else(crate::agent::Intent::none);
    // The decision model also marks plain pages as home pages ("mở trang thời tiết Đà Nẵng"), and
    // "official website" in the query then found a stale weather page. Checked by meaning.
    if intent.opens() && intent.kind == "homepage" && crate::embed::wants_homepage(&client, &question).await == Some(false) {
        intent.kind = "other".into();
    }
    // Something to play is looked up on YouTube; the decision model missed songs asked for without
    // "bài" or with a filler word ("mở gội đầu của thằng ngọt đê" opened a Q&A page).
    if intent.opens() && !matches!(intent.kind.as_str(), "video_or_music" | "homepage") && intent.site.trim().is_empty()
        && crate::embed::wants_media(&client, &question).await == Some(true) {
        intent.kind = "video_or_music".into();
    }
    // A DOI or arXiv id is read by the papers plugin. "Viết BibTeX cho arXiv:1706.03762" was marked
    // as an open request: granite4:3b tried eight browser addresses and then made up the entry.
    if intent.looks_up() && crate::plugins::is_plugin_tool("papers_get")
        && crate::agent::intent::names_paper(&question) && !crate::agent::intent::says_open(&question) {
        intent.action = "chat".into();
    }
    // A plugin or MCP server is named: its tools do the work. "Tra kho xem còn bao nhiêu tai nghe"
    // was marked as an open request, and granite4:3b tried made-up addresses instead of the tool.
    if agent.base == "agent" && !crate::agent::intent::says_open(&question) && crate::agent::supplied_url(&question).is_none()
        && crate::plugins::named(&question, &tools) {
        if intent.looks_up() {
            intent.action = "chat".into();
        }
        if let Some(list) = tools.as_array_mut() {
            list.retain(|tool| !tool["function"]["name"].as_str().is_some_and(|name| name.starts_with("browser_")));
        }
    }
    if setup {
        // A new request is handled on its own, so the last song/page does not leak into it.
        messages = crate::agent::focus_messages(messages, intent.refers_to_previous);
        // Agent mode starts every new turn by checking the clock, so questions about "current"
        // facts are searched and dated against today rather than the model's training cutoff.
        let args = json!({});
        let now = crate::agent::run(&client, "current_time", &args, cap, None, agent.base).await?;
        let step = json!({"id":Uuid::new_v4().to_string(),"tool":"current_time","title":crate::agent::title("current_time", &args),"args":args,"status":"done","output":now});
        let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
        steps.push(step);
        messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"current_time","arguments":{}}}]}));
        messages.push(json!({"role":"tool","tool_name":"current_time","content":now}));
        // Follow-ups like "mở bài khác" / "mở đi" need what earlier turns found: history only
        // keeps answer text, so the open tabs and the real links tools returned are added here.
        let mut recent = crate::agent::recent_context(&runtime.store.messages(session)?, &crate::browser::tab_lines(), &question, intent.refers_to_previous);
        recent.push('\n');
        recent.push_str(&intent.note(&question));
        if !recent.is_empty() {
            let args = json!({});
            let step = json!({"id":Uuid::new_v4().to_string(),"tool":"recent_context","title":crate::agent::title("recent_context", &args),"args":args,"status":"done","output":recent});
            let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
            steps.push(step);
            messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"recent_context","arguments":{}}}]}));
            messages.push(json!({"role":"tool","tool_name":"recent_context","content":recent}));
        }
    }
    // A code turn starts from the project's folders and files: small models rarely look around
    // on their own before editing.
    if agent.base == "code" && steps.is_empty() {
        if let Some(root) = &workspace {
            let args = json!({});
            let tree = crate::agent::tool::code::tree(root, 2, 100);
            let step = json!({"id":Uuid::new_v4().to_string(),"tool":"project_tree","title":crate::agent::title("project_tree", &args),"args":args,"status":"done","output":tree});
            let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
            steps.push(step);
            messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"project_tree","arguments":{}}}]}));
            messages.push(json!({"role":"tool","tool_name":"project_tree","content":tree}));
        }
    }
    // A model on this machine gets the skill the request plainly asks for; it often did not call it.
    if let Some(root) = workspace.as_ref().filter(|_| !crate::privacy::online(model)) {
        let skills = crate::runtime::project_skills(settings);
        let skill = harness_plugins::project::matching(&skills, &question);
        if let Some(skill) = skill.filter(|s| agent.effect("skill", &s.name) == Effect::Allow) {
            let args = json!({"name": skill.name});
            let read = harness_plugins::project::read_skill(root, &args, cap)?;
            let step = json!({"id":Uuid::new_v4().to_string(),"tool":"skill","title":crate::agent::title("skill", &args),"args":args,"status":"done","output":crate::agent::truncate(&read, 4_000)});
            let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
            messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"skill","arguments":step["args"]}}]}));
            messages.push(json!({"role":"tool","tool_name":"skill","content":read}));
            steps.push(step);
        }
    }
    let mut page_text = String::new();
    if shared_page {
        let args = json!({});
        let mut step = json!({"id":Uuid::new_v4().to_string(),"tool":"shared_page","title":crate::agent::title("shared_page", &args),"args":args,"status":"running","output":""});
        let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
        // The turn is about this page, so it gets more room than an ordinary tool result.
        let (status, result) = match crate::webext::read(page_room(budget_bytes, cap), crate::webext::Want::About(question.clone())).await {
            Ok(text) => ("done", text),
            Err(error) => ("error", format!("Lỗi: {error}")),
        };
        step["status"] = json!(status);
        step["output"] = json!(crate::agent::truncate(&result, 4_000));
        let _ = emit(channel, run, session, sequence, json!({"type":"agent_step","step":step}));
        steps.push(step);
        messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"shared_page","arguments":{}}}]}));
        messages.push(json!({"role":"tool","tool_name":"shared_page","content":result}));
        if status == "done" {
            page_text = result;
        }
    }
    let mut denied = false;
    if let (Some(wish), true) = (&wish, in_browser) {
        let done = tab_steps(runtime, &client, agent, wish, &question, page_room(budget_bytes, cap), cap, channel, run, session, sequence).await?;
        for step in done {
            let (tool, status) = (step["tool"].as_str().unwrap_or_default(), step["status"].as_str().unwrap_or_default());
            let args = match tool { "tab_read" => json!({"tab": step["args"]["tab"]}), "tab_open" => json!({"url": step["args"]["url"]}), _ => json!({}) };
            messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":tool,"arguments":args}}]}));
            messages.push(json!({"role":"tool","tool_name":tool,"content":step["full"]}));
            denied |= status == "denied";
            if status == "done" {
                page_text.push('\n');
                page_text.push_str(step["full"].as_str().unwrap_or_default());
            }
            let mut step = step;
            step.as_object_mut().map(|o| o.remove("full"));
            steps.push(step);
        }
    }
    let lookup = if in_browser || !settings.web_search || question.is_empty() || !agent.searches_first() {
        None
    } else if agent.guards {
        intent.pre_search(&question, thinks).map(|query| ("web_search", json!({"query": query})))
    } else {
        match chat_lookup(&question) {
            // A follow-up: the model decides whether the search needs the earlier turns' subject.
            ("web_search", _) if !history.is_empty() => {
                Some(("web_search", json!({"query": crate::agent::search_query(runtime, model, thinks, context_size, &question, &history).await})))
            }
            lookup => Some(lookup),
        }
    };
    if let Some((tool, args)) = lookup {
        let step = app_runs(&client, cap.min(2_000), tool, args.clone(), channel, run, session, sequence).await;
        messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":tool,"arguments":args}}]}));
        messages.push(json!({"role":"tool","tool_name":tool,"content":step["output"]}));
        steps.push(step);
    }
    if !steps.is_empty() {
        assistant.steps = Some(steps.clone());
    }
    let mut seen = format!("{question}\n{page_text}");
    for step in &steps {
        if step["status"] == "done" {
            seen.push('\n');
            seen.push_str(step["output"].as_str().unwrap_or_default());
        }
    }
    let site = intent.site_label(&question);
    // A question is answered from web_search (SearXNG) and fetch_url; the browser is for opening.
    let mut tools = crate::agent::tools_for(&intent, &tools);
    // The person means their own browser, so the app's is not offered beside it.
    if let Some(list) = tools.as_array_mut().filter(|_| in_browser && !shared_page) {
        list.retain(|t| !t["function"]["name"].as_str().unwrap_or_default().starts_with("browser_"));
    }
    let user_url = crate::agent::supplied_url(&question);
    let open_before: Vec<String> = crate::browser::tab_lines()
        .lines()
        .filter_map(|line| line.rsplit(" — ").next().map(|u| u.trim().to_string()))
        .filter(|u| !u.is_empty() && Some(u) != user_url.as_ref())
        .collect();
    // "mở https://…": the user gave the page, so the app opens it before asking the model
    // (qwen3.5:2b searched twice before opening vnexpress.net it was given). Done when it opened.
    if agent.guards && intent.opens() && crate::agent::tool_enabled(&tools, "browser_open") {
        if let Some(url) = &user_url {
            let step = app_runs(&client, cap, "browser_open", json!({"url": url}), channel, run, session, sequence).await;
            if step["status"] == "done" {
                seen.push('\n');
                seen.push_str(step["output"].as_str().unwrap_or_default());
            }
            messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"browser_open","arguments":{"url": url}}}]}));
            messages.push(json!({"role":"tool","tool_name":"browser_open","content":step["output"]}));
            steps.push(step);
        }
    }
    // "mở trang … và thống kê", "có những gì trong này": the page is opened to answer from it.
    // Decided by meaning (embed.rs); the short word list only without the embedding model.
    let wants_info = if agent.guards && intent.opens() {
        crate::embed::answers_from_page(&client, &question).await.unwrap_or_else(|| crate::agent::asks_for_info(&question))
    } else {
        false
    };
    let mut turn = Turn {
        channel, run, session, sequence, content, client, cap, question,
        web_search: settings.web_search, thinks, messages, steps, seen, intent, site, user_url, open_before, wants_info,
        // After a denial the next round gets no tools, so the model answers instead of retrying.
        force_answer: denied,
        nudged: false,
        refused: 0,
        workspace: workspace.clone(),
    };
    let mut guards = guards::all(agent);
    let mut format_retries = 0;
    'rounds: for round in 0..=agent.max_rounds {
        if let Some(text) = no_browser {
            return finish(&mut turn, assistant, &counts, metrics, total_output, text.into(), true);
        }
        // Nothing of the tab was read: the app says so. granite4:3b made up ticket prices after a no.
        if let Some(text) = turn.steps.last().and_then(|step| tab_answer(step, round == 0, asks_more(&turn.question))) {
            return finish(&mut turn, assistant, &counts, metrics, total_output, text, true);
        }
        for guard in guards.iter_mut() {
            if let Flow::Finish { text, reset } = guard.before_round(&mut turn, round).await {
                return finish(&mut turn, assistant, &counts, metrics, total_output, text, reset);
            }
        }
        let last_round = round == agent.max_rounds || turn.force_answer;
        let mut request = json!({"model":model,"messages":turn.messages,"stream":true,"options":options});
        // The final round has no tools so the model must answer with what it has.
        if !last_round && tools.as_array().is_some_and(|tools| !tools.is_empty()) {
            request["tools"] = tools.clone();
        }
        if agent.fills_context() {
            let room = output_room(context_size, &request);
            request["options"]["num_predict"] = json!(room);
            counts.budget = room as u64;
        }
        let before = turn.content.len();
        let mut step = match stream_chat(runtime, &request, assistant, channel, run, session, &mut *turn.sequence, &mut *turn.content, thinking, metrics, model, context_size, &mut counts).await {
            // A tool call Ollama could not parse: drop the round and ask again (twice per turn).
            Err(error) if crate::agent::recoverable_tool_error(&error) && format_retries < 2 && !last_round => {
                format_retries += 1;
                counts.tool_calls.clear();
                turn.content.truncate(before);
                let text = turn.content.clone();
                turn.emit(json!({"type":"text_reset","text":text}));
                turn.messages.push(json!({"role":"user","content":crate::agent::FORMAT_REMINDER}));
                continue 'rounds;
            }
            result => result?,
        };
        total_output += metrics.as_ref().and_then(|m| m.output_tokens).unwrap_or(0);
        let mut calls = std::mem::take(&mut counts.tool_calls);
        // A weak model may write the call as JSON text: run it as a call and hide that text.
        if calls.is_empty() && !last_round {
            let parsed = crate::agent::calls_from_text(&turn.content[before..]);
            if !parsed.is_empty() {
                calls = parsed;
                turn.content.truncate(before);
                let text = turn.content.clone();
                turn.emit(json!({"type":"text_reset","text":text}));
            }
        }
        let reply = Reply { round, before, calls_empty: calls.is_empty(), last_round, done: matches!(step, Step::Done) };
        for guard in guards.iter_mut() {
            if let Flow::Retry { reminder, draft } = guard.on_reply(&mut turn, &reply).await {
                turn.content.truncate(before);
                let text = turn.content.clone();
                turn.emit(json!({"type":"text_reset","text":text}));
                if let Some(draft) = draft {
                    turn.messages.push(json!({"role":"assistant","content":draft}));
                }
                turn.messages.push(json!({"role":"user","content":reminder}));
                continue 'rounds;
            }
        }
        // Small models sometimes write the final answer inside an unclosed reasoning block, so
        // Ollama returns it as thinking with empty content. Ask once more for the answer only.
        if (calls.is_empty() || last_round) && matches!(step, Step::Done) && turn.content[before..].trim().is_empty() {
            let retry = answer_retry(&request, thinks, last_round);
            step = stream_chat(runtime, &retry, assistant, channel, run, session, &mut *turn.sequence, &mut *turn.content, thinking, metrics, model, context_size, &mut counts).await?;
            total_output += metrics.as_ref().and_then(|m| m.output_tokens).unwrap_or(0);
            let retried = std::mem::take(&mut counts.tool_calls);
            if !last_round {
                let from_text = retried.is_empty();
                calls = retry_calls(retried, &turn.content[before..]);
                // A call written as text is run, not shown.
                if from_text && !calls.is_empty() {
                    turn.content.truncate(before);
                    let text = turn.content.clone();
                    turn.emit(json!({"type":"text_reset","text":text}));
                }
            }
        }
        if calls.is_empty() || last_round || matches!(step, Step::Length) {
            let reply = Reply { done: matches!(step, Step::Done), ..reply };
            for guard in guards.iter_mut() {
                if let Flow::NextRound = guard.on_stop(&mut turn, &reply).await {
                    assistant.steps = Some(turn.steps.clone());
                    continue 'rounds;
                }
            }
            // An answer that is only a broken call written as text is no answer.
            if crate::agent::looks_like_call_text(turn.content.get(before..).unwrap_or_default()) {
                turn.content.truncate(before);
                let text = turn.content.clone();
                turn.emit(json!({"type":"text_reset","text":text}));
            }
            // The work is done (e.g. the song is open) but the small model wrote nothing, even on
            // the retry: say what was done instead of failing the whole turn.
            if matches!(step, Step::Done) && turn.content.trim().is_empty() && !turn.steps.is_empty() {
                let note = crate::agent::fallback_answer(&turn.steps);
                turn.content.push_str(&note);
                turn.emit(json!({"type":"text_delta","delta":note}));
            }
            // Links no tool returned are flagged, so a made-up address does not look verified.
            let unverified = crate::agent::unverified_links(turn.content.get(before..).unwrap_or(turn.content), &turn.seen);
            if !unverified.is_empty() {
                let note = format!("\n\n> ⚠️ Link chưa kiểm chứng (không có trong kết quả tra cứu, có thể sai): {}", unverified.join(", "));
                turn.content.push_str(&note);
                turn.emit(json!({"type":"text_delta","delta":note}));
            }
            if let Some(note) = crate::agent::denied_note(&turn.steps) {
                turn.content.push_str(&note);
                turn.emit(json!({"type":"text_delta","delta":note}));
            }
            if let Some(note) = agent.unwritten_note(&turn.content[before..]) {
                turn.content.push_str(note);
                turn.emit(json!({"type":"text_delta","delta":note}));
            }
            if let Some(m) = metrics.as_mut() {
                m.output_tokens = Some(total_output);
            }
            assistant.steps = (!turn.steps.is_empty()).then(|| turn.steps.clone());
            turn.emit(counts.usage());
            return outcome(step, turn.content);
        }
        let text = turn.content[before..].to_string();
        turn.messages.push(json!({"role":"assistant","content":text,"tool_calls":calls}));
        for call in calls {
            let tool = call["function"]["name"].as_str().unwrap_or_default().to_string();
            // Weak models send the parameter schema instead of values; fix the call first.
            if !crate::agent::tool_enabled(&tools, &tool) || turn.force_answer {
                turn.messages.push(json!({"role":"tool","tool_name":tool,"content":"Công cụ này không khả dụng cho lượt hiện tại."}));
                continue;
            }
            let raw = crate::agent::arguments(&call);
            // Coder model families name and nest arguments differently (agent/repair.rs).
            let raw = if agent.base == "code" { crate::agent::lenient_args(raw) } else { raw };
            let (tool, mut args, _repaired) = crate::agent::repair_call(&tool, raw, &turn.intent.query(&turn.question));
            if !crate::agent::tool_enabled(&tools, &tool) {
                turn.messages.push(json!({"role":"tool","tool_name":tool,"content":"Công cụ này không khả dụng cho lượt hiện tại."}));
                continue;
            }
            let mut blocked = None;
            let mut reused = None;
            for guard in guards.iter_mut() {
                match guard.before_tool(&mut turn, &tool, &args).await {
                    Check::Reuse(output) => {
                        reused = Some(output);
                        break;
                    }
                    Check::Block(reason) => blocked = Some(reason),
                    Check::Run => {}
                }
            }
            if let Some(output) = reused {
                turn.messages.push(json!({"role":"tool","tool_name":tool,"content":output}));
                turn.force_answer = true;
                continue;
            }
            if crate::agent::file_tool(&tool) {
                let path = args["path"].as_str().unwrap_or_default();
                match workspace.as_deref().ok_or_else(|| "Chọn thư mục làm việc trong Cài đặt.".to_string())
                    .and_then(|root| crate::agent::workspace_path(root, &tool, path)) {
                    Ok(target) => args["path"] = json!(target.display().to_string()),
                    Err(error) => blocked = Some(error),
                }
            }
            // A search or address carrying a private value does not leave; text typed into a page
            // says so on its approval card (crate::privacy::outbound).
            if blocked.is_none() {
                let known = |text: &str| runtime.privacy.shield.known(session, text);
                if let Err(error) = crate::privacy::outbound(&tool, &args, known) {
                    blocked = Some(error);
                } else if tool == "browser_type" {
                    let text = args["text"].as_str().unwrap_or_default().to_string();
                    if let Some(warning) = crate::privacy::typed_warning(&text, runtime.privacy.shield.known(session, &text)) {
                        args["warning"] = json!(warning);
                    }
                }
            }
            // What the approval card needs (an edit's diff), or why the call cannot run at all.
            if blocked.is_none() {
                match crate::agent::tool::Registry::builtin().get(&tool).map(|t| t.prepare(&args, workspace.as_deref())) {
                    Some(Ok(Value::Object(extra))) => {
                        for (key, value) in extra {
                            args[key] = value;
                        }
                    }
                    Some(Err(error)) => blocked = Some(error),
                    _ => {}
                }
            }
            let id = Uuid::new_v4().to_string();
            // Which calls ask first comes from the agent's permission rules (agent/permission.rs).
            let found = crate::agent::tool::Registry::builtin().get(&tool);
            let action = found.map_or("*", |t| t.permission(&args));
            let plugin = crate::plugins::is_plugin_tool(&tool);
            let effect = if plugin {
                // A plugin's write tools ask first; its own checks run before the person is asked.
                if blocked.is_none() {
                    if let Err(error) = crate::plugins::validate(&tool, &args, session, workspace.as_deref()).await {
                        blocked = Some(error);
                    }
                }
                agent.tighten(if crate::plugins::needs_approval(&tool) { Effect::Ask } else { Effect::Allow }, "plugin", &tool)
            } else {
                found.map_or(Effect::Ask, |t| agent.effect(action, &t.resource(&args)))
            };
            // A tab of the person's browser: allowed for good, or already read in this turn (the
            // next part of a long page). A plugin agent's stricter rule still holds.
            let effect = if action == "tab" && effect == Effect::Ask && blocked.is_none()
                && (crate::webext::tabs::allowed(&tool, &args, &turn.question)
                    || tool == "tab_read" && turn.steps.iter().any(|s| s["tool"] == "tab_read" && s["status"] == "done" && s["args"]["target"] == args["target"] && s["args"]["page"] == args["page"])) {
                agent.tighten(Effect::Allow, action, args["page"].as_str().unwrap_or("*"))
            } else {
                effect
            };
            // These only touch the chat and commands the person already allowed.
            let effect = if effect == Effect::Ask && matches!(tool.as_str(), "update_todos" | "ask_user" | "background_job") { Effect::Allow } else { effect };
            if tool == "ask_user" && blocked.is_none() && turn.steps.iter().filter(|s| s["tool"] == "ask_user" && s["status"] == "done").count() >= crate::agent::tool::ask::MOST {
                blocked = Some(format!("Đã hỏi {} câu trong lượt này. Tự chọn cách an toàn nhất, làm tiếp và nói rõ đã chọn gì.", crate::agent::tool::ask::MOST));
            }
            if effect == Effect::Deny && blocked.is_none() {
                blocked = Some("Thao tác này bị chặn theo luật quyền.".into());
            }
            // Acting on the page the user sees needs that page open, and the approval names it.
            let browser_approval = action == "browser_act";
            let browser_target = if browser_approval { crate::browser::active_target().ok() } else { None };
            if let Some((_, location)) = &browser_target {
                args["page"] = json!(location);
            } else if browser_approval {
                blocked = Some("Mở trang trong trình duyệt trước khi thao tác.".into());
            }
            let approval = blocked.is_none() && effect == Effect::Ask;
            let shown = |text: String| match &workspace { Some(root) if agent.base == "code" => crate::agent::relative_display(root, &text), _ => text };
            let mut entry = json!({"id":id,"tool":tool,"title":shown(crate::agent::title(&tool, &args)),"args":args,"status":if approval { "waiting" } else { "running" },"output":""});
            turn.steps.push(entry.clone());
            let index = turn.steps.len() - 1;
            // Once the user denied something this round, further risky calls are denied too.
            let allowed = if approval {
                if let Some(review) = crate::plugins::review(&tool, &args, session) {
                    entry["review"] = review;
                }
                person_allows(runtime, run, &mut entry, |step| {
                    turn.steps[index] = step.clone();
                    turn.emit(json!({"type":"agent_step","step":step}));
                })
                .await?
            } else {
                turn.emit(json!({"type":"agent_step","step":entry}));
                true
            };
            let (status, result) = if let Some(error) = blocked {
                turn.refused += usize::from(matches!(tool.as_str(), "browser_open" | "fetch_url"));
                ("error", format!("Lỗi: {error}"))
            } else if !allowed {
                if plugin {
                    crate::plugins::record_denied(&tool, &args, session);
                }
                turn.force_answer = true;
                ("denied", refusal(&entry).to_string())
            } else if tool == "ask_user" {
                let answer = person_answers(runtime, run, &mut entry, |step| {
                    turn.steps[index] = step.clone();
                    turn.emit(json!({"type":"agent_step","step":step}));
                })
                .await?;
                ("done", crate::agent::tool::ask::told(answer.as_deref()))
            } else {
                entry["status"] = json!("running");
                turn.emit(json!({"type":"agent_step","step":entry}));
                let ran = if browser_target.as_ref().is_some_and(|approved| crate::browser::active_target().as_ref() != Ok(approved)) {
                    Err("Trang đã thay đổi kể từ lúc xin phép. Hãy đọc lại trang trước khi thao tác.".into())
                } else if plugin {
                    crate::plugins::call(&tool, &args, session, workspace.as_deref())
                        .await
                        .map(|text| crate::agent::truncate(&text, cap))
                } else {
                    crate::agent::run(&turn.client, &tool, &args, cap, workspace.as_deref(), agent.base).await
                };
                match ran {
                    Ok(text) => ("done", text),
                    Err(error) => ("error", format!("Lỗi: {error}")),
                }
            };
            entry["status"] = json!(status);
            let result = match &workspace { Some(root) if agent.base == "code" => crate::agent::relative_header(root, &result), _ => result };
            entry["output"] = json!(crate::agent::truncate(&result, 4_000));
            entry.as_object_mut().map(|o| o.remove("review"));
            turn.steps[index] = entry.clone();
            assistant.steps = Some(turn.steps.clone());
            turn.emit(json!({"type":"agent_step","step":entry}));
            // Only real results count: an error (e.g. the refusal of a made-up URL) quotes that
            // URL, and must not make it "seen" for the model's next try.
            // A plugin tool's own result (e.g. discord_send's message link) is a real result too.
            if status == "done" && (plugin || matches!(tool.as_str(), "web_search" | "fetch_url" | "browser_open" | "browser_read" | "browser_search" | "browser_click" | "browser_back" | "browser_tabs" | "shared_page" | "tab_list" | "tab_read")) {
                turn.see(&result);
            }
            // A plugin answered: the page the decision model asked for is not what was wanted, unless
            // the person said so. "Tạo trích dẫn IEEE cho 10.1038/…" was taken for an open request,
            // and the right citation was dropped to open the paper (Qwen3-VL 8B).
            if status == "done" && plugin && turn.intent.opens() && !crate::agent::intent::says_open(&turn.question) {
                turn.intent.action = "find_info".into();
            }
            turn.messages.push(json!({"role":"tool","tool_name":tool,"content":result}));
        }
        for guard in guards.iter_mut() {
            if let Flow::Finish { text, reset } = guard.after_round(&mut turn).await {
                return finish(&mut turn, assistant, &counts, metrics, total_output, text, reset);
            }
        }
        // Keep tool results within ~60% of the input budget: shrink the oldest first.
        let mut tool_bytes: usize = turn.messages.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().map_or(0, str::len)).sum();
        for message in turn.messages.iter_mut().filter(|m| m["role"] == "tool") {
            if tool_bytes * 10 <= budget_bytes * 6 {
                break;
            }
            let size = message["content"].as_str().map_or(0, str::len);
            message["content"] = json!("[Kết quả cũ đã được rút gọn để tiết kiệm context]");
            tool_bytes = tool_bytes.saturating_sub(size);
        }
        if !turn.content.is_empty() && !turn.content.ends_with('\n') {
            turn.content.push_str("\n\n");
        }
    }
    unreachable!("the last round always returns")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::agents::by_id;
    use serde_json::json;

    #[test]
    fn chat_lookup_uses_the_user_question_and_detects_direct_links() {
        let prompt = crate::runtime::question_without_attachment("Mở https://example.com\n\nTệp: ghi-chu.txt\nprivate");
        let (tool, args) = chat_lookup(prompt);
        assert_eq!(tool, "fetch_url");
        assert_eq!(args["url"], "https://example.com");
        assert_eq!(crate::runtime::question_without_attachment("Tệp: ghi-chu.txt\nprivate"), "");
        assert_eq!(chat_lookup("thủ đô nước Úc").0, "web_search");
    }

    #[test]
    fn session_skips_setup_when_steps_exist() {
        assert!(needs_setup(&[], &by_id("agent")));
        assert!(!needs_setup(&[json!({"tool": "current_time"})], &by_id("agent")));
        assert!(!needs_setup(&[], &by_id("chat")));
    }

    #[test]
    fn code_turns_start_with_the_project_tree() {
        assert_eq!(crate::agent::title("project_tree", &json!({})), "Xem thư mục dự án");
    }

    /// Code steps name files relative to the project (the resolved `\\?\C:\…` paths were long and
    /// the model copied them back).
    #[test]
    fn code_paths_are_shown_relative() {
        let root = std::path::Path::new(r"\\?\C:\work\dự án");
        assert_eq!(crate::agent::relative_display(root, r"Sửa tệp: \\?\C:\work\dự án\src\calc.py"), "Sửa tệp: src/calc.py");
        assert_eq!(crate::agent::relative_display(root, r"Đã ghi 3 byte vào \\?\C:\work\dự án\a.py"), "Đã ghi 3 byte vào a.py");
        assert_eq!(crate::agent::relative_display(root, r"C:\work\dự án\b.py (dòng 1–2 / 2)"), "b.py (dòng 1–2 / 2)");
        assert_eq!(crate::agent::relative_display(root, "Mã thoát: 0"), "Mã thoát: 0");
        assert_eq!(crate::agent::relative_display(root, r"Xem thư mục: \\?\C:\work\dự án"), "Xem thư mục: .");
        assert_eq!(crate::agent::relative_display(root, r"C:\work\dự án2\x"), r"C:\work\dự án2\x");
        // Results: only the header line; file contents and command output stay as they are.
        let read = "\\\\?\\C:\\work\\dự án\\a.py (dòng 1–1 / 1)\n1│ DATA = r\"C:\\work\\dự án\\data\\in.csv\"";
        assert_eq!(crate::agent::relative_header(root, read), "a.py (dòng 1–1 / 1)\n1│ DATA = r\"C:\\work\\dự án\\data\\in.csv\"");
    }

    /// "Tiếp tục" on a code turn runs the tools again, told what was done and what the folder
    /// holds now (10/12: it only wrote more code into the chat).
    #[test]
    fn code_continuation_says_what_was_done() {
        let base = std::env::temp_dir().join(format!("lim-cont-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("index.html"), "<html></html>").unwrap();
        let root = crate::agent::workspace_root(base.to_str().unwrap()).unwrap();
        let steps = vec![
            json!({"tool": "project_tree", "status": "done", "title": "Xem thư mục dự án"}),
            json!({"tool": "write_file", "status": "done", "title": "Ghi tệp: index.html"}),
            json!({"tool": "run_command", "status": "denied", "title": "Chạy lệnh: start index.html"}),
        ];
        let note = crate::agent::code_continuation(&steps, &root);
        assert!(note.contains("- Ghi tệp: index.html") && note.contains("(bị từ chối) Chạy lệnh: start index.html"), "{note}");
        assert!(!note.contains("Xem thư mục dự án"), "{note}");
        assert!(note.contains("index.html") && note.contains("write_file") && note.contains("Các tệp trong thư mục dự án"), "{note}");
        let _ = std::fs::remove_dir_all(base);
    }

    /// The turn limit leaves out the time a card waits, while it waits too (a card shown at 800 s
    /// of a 900 s turn limit must not be cancelled under the user).
    #[test]
    fn approval_wait_counts_while_waiting() {
        let dir = std::env::temp_dir().join(format!("lim-wait-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let pending = PendingApproval::new(&runtime, "a", "r");
        std::thread::sleep(Duration::from_millis(200));
        assert!(runtime.waited("r") >= Duration::from_millis(150), "{:?}", runtime.waited("r"));
        drop(pending);
        let after = runtime.waited("r");
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(runtime.waited("r"), after, "no longer counting once decided");
        assert_eq!(runtime.waited("other"), Duration::ZERO);
    }

    /// qwen3.5:4b on 10/12 answered "Đã sửa lỗi … tất cả test đều qua" after the user denied the
    /// edit: the answer gets a note naming what was denied, so it is not taken as done.
    #[test]
    fn denied_steps_are_noted_under_the_answer() {
        let steps = vec![
            json!({"tool": "read_file", "status": "done", "title": "Đọc tệp: calc.py"}),
            json!({"tool": "edit", "status": "denied", "title": "Sửa tệp: calc.py"}),
            json!({"tool": "run_command", "status": "denied", "title": "Chạy lệnh: python -m unittest"}),
        ];
        let note = crate::agent::denied_note(&steps).expect("note");
        assert!(note.contains("Sửa tệp: calc.py") && note.contains("Chạy lệnh: python -m unittest") && note.contains("từ chối"), "{note}");
        assert!(crate::agent::denied_note(&steps[..1]).is_none());
        // Nobody answered the card in time: that is not a refusal.
        let expired = json!({"tool": "edit", "status": "denied", "expired": true, "title": "Sửa tệp: calc.py"});
        let note = crate::agent::denied_note(&[expired]).expect("note");
        assert!(note.contains("hết thời gian chờ") && !note.contains("từ chối"), "{note}");
    }

    /// Ollama ends the stream when a model's tool call does not parse (qwen3.5:4b on 10/12:
    /// "XML syntax error … element <function> closed by </parameter>"): the round is asked again.
    #[test]
    fn broken_tool_call_format_is_retried() {
        assert!(crate::agent::recoverable_tool_error("Ollama: XML syntax error on line 5: element <function> closed by </parameter>"));
        assert!(crate::agent::recoverable_tool_error("Ollama: error parsing tool call: raw='{…'"));
        assert!(!crate::agent::recoverable_tool_error("Không kết nối được Ollama."));
    }

    #[test]
    fn code_rounds_may_use_the_rest_of_the_context() {
        let request = json!({"messages":[{"role":"user","content":"x".repeat(3000)}],"tools":[]});
        let room = output_room(8192, &request);
        assert!(room > 6000 && room < 8192 - 1000, "room {room}");
        let full = json!({"messages":[{"role":"user","content":"x".repeat(30000)}]});
        assert_eq!(output_room(8192, &full), 512, "a full window still lets the model answer");
    }

    #[test]
    fn asking_again_keeps_the_tools() {
        let request = json!({"model":"m","messages":[{"role":"user","content":"hi"}],"stream":true,"options":{"num_predict":900},"tools":[{"type":"function"}]});
        let retry = answer_retry(&request, true, false);
        assert_eq!(retry["tools"], request["tools"], "a file written on the retry must still run");
        assert_eq!(retry["think"], json!(false));
        assert_eq!(retry["options"]["num_predict"], json!(900));
        assert!(answer_retry(&request, false, true).get("tools").is_none(), "the last round has no tools");
        assert!(answer_retry(&request, false, true).get("think").is_none());
    }

    #[test]
    fn calls_on_the_retry_are_kept() {
        let call = json!({"function":{"name":"write_file","arguments":{"path":"script.js","content":"x"}}});
        assert_eq!(retry_calls(vec![call.clone()], ""), vec![call]);
        let text = r#"{"name":"write_file","arguments":{"path":"script.js","content":"x"}}"#;
        assert_eq!(retry_calls(Vec::new(), text).len(), 1, "a call written as text runs too");
        assert!(retry_calls(Vec::new(), "Xong.").is_empty());
    }

    #[test]
    fn a_plugin_answer_is_replaced_by_a_page_only_when_asked() {
        use crate::agent::intent::says_open;
        for text in ["Mở bài đó giúp tớ", "tìm bài về RAG rồi mở trang arXiv", "Open the paper", "bật nhạc", "Truy cập repo này"] {
            assert!(says_open(text), "{text}");
        }
        for text in ["Tạo trích dẫn IEEE cho 10.1038/nature14539", "Liệt kê PR đang mở của a/b", "open issues of a/b", "Có issue mở nào không?", "bài về mô hình mở rộng", "openai/whisper làm gì?"] {
            assert!(!says_open(text), "{text}");
        }
        use crate::agent::intent::names_paper;
        for text in ["Viết BibTeX cho arXiv:1706.03762", "Ai viết https://doi.org/10.18653/v1/N19-1423?", "tóm tắt arxiv.org/abs/1706.03762", "bài arXiv 1706.03762"] {
            assert!(names_paper(text), "{text}");
        }
        for text in ["phiên bản 10.2/3", "tìm bài trên arXiv về RAG", "giá 1706.03", "ngày 10.12.2026"] {
            assert!(!names_paper(text), "{text}");
        }
    }

    /// The person's words reach the turn; skipped is no answer, and nothing is left waiting.
    #[test]
    fn a_question_waits_for_the_persons_words() {
        let dir = std::env::temp_dir().join(format!("lim-ask-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        for given in [Some("SQLite".to_string()), None] {
            let mut entry = json!({"id": "q", "tool": "ask_user", "status": "running"});
            let mut shown = Value::Null;
            let answer = tauri::async_runtime::block_on(async {
                let reply = async {
                    loop {
                        if let Some(sender) = runtime.questions.lock().unwrap().remove("q") {
                            return sender.send(given.clone()).unwrap();
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                };
                tokio::join!(person_answers(&runtime, "r", &mut entry, |step| shown = step.clone()), reply).0
            }).unwrap();
            assert_eq!(answer, given);
            assert_eq!((shown["status"].as_str(), shown["approvalId"].as_str()), (Some("waiting"), Some("q")));
            assert!(entry.get("approvalId").is_none() && runtime.questions.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn guards_follow_agent() {
        assert_eq!(crate::agent::guards::all(&by_id("chat")).len(), 2, "chat keeps the universal checks");
        assert_eq!(crate::agent::guards::all(&by_id("agent")).len(), 6);
        assert_eq!(crate::agent::guards::all(&by_id("code")).len(), 6, "duplicate, grounding, read_first, code_in_files, act_first, todos");
    }
}
