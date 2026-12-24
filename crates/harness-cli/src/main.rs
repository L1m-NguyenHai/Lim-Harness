mod connect;
mod cookbook;
mod privacy;
mod rules;
mod engine;
mod leak_eval;
mod memory;
mod mcp;
mod plugins;
mod project;
mod store;
mod tasks;
mod tui;
mod workspace;

use engine::{Event, Turn};
use harness_core::ollama::{Ollama, BASE};
use serde_json::json;
use std::{
    env,
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};
use store::Store;
use tokio::sync::{mpsc, oneshot};
use tui::{Command, Update};

const HELP: &str = "\
Open Harness CLI v0.1
  open-harness [--workspace PATH] [--model NAME] [--theme dark|light|auto]
                                                     Mở giao diện terminal
  open-harness run --stdin [--jsonl] [--model NAME] Đọc prompt UTF-8 từ stdin
  open-harness run [--model NAME] \"prompt\"         Chạy một lượt chỉ đọc
  open-harness models                              Xem model Ollama đã tải
  open-harness doctor                              Kiểm tra Ollama
  open-harness tasks add NAME -- EXE [ARGS...]      Đăng ký tác vụ của workspace
  open-harness tasks list                          Xem tác vụ của workspace
  open-harness memory …                            Bộ nhớ dùng chung với app (xem memory --help)
  open-harness mcp [--allow-write]                 MCP server qua stdio cho agent khác
  open-harness rules [on|off]                      Xem, dùng hoặc bỏ AGENTS.md của workspace
  open-harness project [on|off]                    Xem, dùng hoặc bỏ agent và skill của workspace
  open-harness run --agent ID …                    Chạy với một agent của workspace
  open-harness privacy …                           Bộ lọc cho model online (xem privacy --help)
  open-harness connect [PROVIDER]                  Kết nối ChatGPT, OpenCode Zen… (xem providers --help)
";

struct Args {
    workspace: Option<String>,
    model: Option<String>,
    theme: Option<String>,
    agent: Option<String>,
    command: Vec<String>,
}

fn parse() -> Result<Args, String> {
    let mut args = env::args().skip(1);
    let mut workspace = None;
    let mut model = None;
    let mut theme = None;
    let mut agent = None;
    let mut command = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" => workspace = Some(args.next().ok_or("Thiếu giá trị --workspace.")?),
            "--model" => model = Some(args.next().ok_or("Thiếu giá trị --model.")?),
            "--theme" => theme = Some(args.next().ok_or("Thiếu giá trị --theme (dark, light, auto).")?),
            "--agent" => agent = Some(args.next().ok_or("Thiếu giá trị --agent.")?),
            "--" => {
                command.push(arg);
                command.extend(args);
                break;
            }
            _ => command.push(arg),
        }
    }
    Ok(Args {
        workspace,
        model,
        theme,
        agent,
        command,
    })
}

fn root(path: Option<&str>) -> Result<PathBuf, String> {
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let path = path.map(PathBuf::from).unwrap_or_else(|| cwd.clone());
    // Resolve spellings such as "." without canonicalizing through junctions.
    let absolute = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    harness_core::workspace::workspace_root(
        absolute.to_str().ok_or("Tên workspace không phải UTF-8.")?,
    )
}

/// "12 phút trước" for a session's last change.
fn ago(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339).map_or_else(|_| String::new(), |at| privacy::when(at.timestamp()))
}

/// Tells whether a conversation changed since it was last shown.
fn fingerprint(entries: &[store::Entry]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for entry in entries {
        (&entry.role, &entry.text, &entry.model).hash(&mut hash);
    }
    hash.finish()
}

/// Current branch for the footer; empty when git is missing or this is not a repository.
fn git_branch(root: &Path) -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|branch| branch.trim().chars().take(80).collect())
        .unwrap_or_default()
}

fn display(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string()
}

async fn choose(ollama: &Ollama, model: Option<&str>) -> Result<String, String> {
    if let Some(model) = model.filter(|value| !value.trim().is_empty()) {
        return validate_model(model).map(str::to_string);
    }
    let names = ollama.answering_model_names().await?;
    match names.as_slice() {
        [model] => Ok(model.clone()),
        [] => Err("Ollama chưa có model. Hãy tải model hỗ trợ công cụ.".into()),
        // Several installed: the one Ollama has loaded right now (e.g. the desktop app's) is the
        // likely choice, and answers without a reload.
        _ => {
            let running = ollama.running_model_names().await.unwrap_or_default();
            running
                .into_iter()
                .find(|model| names.contains(model))
                .ok_or_else(|| "Chọn model bằng /models hoặc --model NAME.".into())
        }
    }
}

fn validate_model(model: &str) -> Result<&str, String> {
    let model = model.trim();
    if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
        return Err("Tên model không hợp lệ.".into());
    }
    Ok(model)
}

fn safe_terminal(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

async fn one_shot(
    ollama: &Ollama,
    root: &Path,
    model: &str,
    prompt: &str,
    jsonl: bool,
    agent: Option<&str>,
) -> Result<u8, String> {
    let agent = agent.map(|id| project::Picked::find(root, id)).transpose()?;
    let (tx, mut rx) = mpsc::channel(24);
    let shield = privacy::shield();
    let online = privacy::online(model);
    let store = Store::open(root).ok();
    let recalled = match &store {
        Some(store) => memory::recall_for_turn(store, ollama.client(), prompt).await,
        None => None,
    };
    let hits = recalled.as_ref().map_or(&[][..], |(_, hits)| hits.as_slice());
    let mut answer = String::new();
    if online && !jsonl {
        eprintln!("{}", privacy::ONLINE_NOTICE);
    }
    if let Some(notice) = rules::notice(root) {
        eprintln!("{notice} Xem bằng open-harness rules.");
    }
    if let Some(notice) = project::notice(root) {
        eprintln!("{notice} Xem bằng open-harness project.");
    }
    let project = project::with_skills(rules::for_turn(root, online), root, online, agent.as_ref());
    let accounts = connect::Accounts::system();
    let backend = accounts.backend(ollama, model).await?;
    let job = engine::generate(
        &backend,
        Turn {
            root,
            model,
            history: &[],
            prompt,
            files: &[],
            build: false,
            tasks: &[],
            shield: online.then_some((&shield, "run")),
            memory: hits,
            rules: &project,
            agent: agent.as_ref(),
        },
        tx,
    );
    tokio::pin!(job);
    let mut stdout = io::stdout().lock();
    let mut open = true;
    let mut metrics = None;
    let mut completed = None;
    let result = loop {
        if !open {
            if let Some(result) = completed.take() {
                break result;
            }
        }
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => break Ok(130),
            update = rx.recv(), if open => match update {
                Some(Event::FirstChunk(_) | Event::Activity(_) | Event::Thinking(_)) => {},
                Some(Event::Delta(text)) => {
                    answer.push_str(&text);
                    let text = safe_terminal(&text);
                    if jsonl { writeln!(stdout, "{}", json!({"type":"delta","text":text})) }
                    else { write!(stdout, "{text}") }.map_err(|e| e.to_string())?;
                    stdout.flush().map_err(|e| e.to_string())?;
                }
                Some(Event::Metrics { context_tokens, tokens_per_sec }) => metrics=Some((context_tokens,tokens_per_sec)),
                Some(Event::Approval { reply, .. }) => { let _ = reply.send(false); }
                Some(Event::Masked(report, _)) => {
                    let _ = Store::open(root).and_then(|store| store.log_privacy(model, &report));
                    if jsonl { writeln!(stdout, "{}", json!({"type":"masked","counts":report.counts,"ner":report.ner})).map_err(|e| e.to_string())?; }
                    else { eprintln!("Đã che trước khi gửi: {}", report.summary()); }
                }
                None => open = false,
            },
            result = &mut job, if completed.is_none() => completed = Some(result.map(|_| 0)),
        }
    };
    if let (Some(store), Some((target, hits)), Ok(0)) = (&store, &recalled, &result) {
        memory::note_usage(store, target, hits, &answer);
    }
    match result {
        Ok(code) => {
            if jsonl {
                writeln!(
                    stdout,
                    "{}",
                    json!({"type":"done","cancelled":code==130,
                    "context_tokens":metrics.map(|m|m.0),"tokens_per_sec":metrics.map(|m|m.1)})
                )
                .map_err(|e| e.to_string())?;
            } else {
                writeln!(stdout).map_err(|e| e.to_string())?;
            }
            Ok(code)
        }
        Err(error) if jsonl => {
            writeln!(stdout, "{}", json!({"type":"error","message":error}))
                .map_err(|e| e.to_string())?;
            Ok(1)
        }
        Err(error) => Err(error),
    }
}

struct Interactive {
    root: PathBuf,
    store: Store,
    ollama: Ollama,
    session: String,
    model: String,
    build: bool,
    shield: harness_privacy::Shield,
    /// Connected providers (ChatGPT, OpenCode Zen…), `/connect`.
    accounts: std::sync::Arc<connect::Accounts>,
    /// Sessions already told that their model runs online.
    warned: std::collections::HashSet<String>,
    /// The Discord bot started with `/discordbot`.
    bot: Option<plugins::Background>,
    /// Fingerprint of the conversation on screen, to notice what the app adds to it.
    shown: u64,
    /// The AGENTS.md text last printed by `/rules`; only that text can be allowed.
    rules_shown: Option<String>,
    /// The same for `/project`.
    project_shown: Option<String>,
    /// The project's agent picked with `/agent`.
    agent: Option<String>,
}

impl Interactive {
    fn load(&mut self) -> Result<Vec<store::Entry>, String> {
        let entries = self.store.entries(&self.session)?;
        self.shown = fingerprint(&entries);
        Ok(entries)
    }

    /// Shows what the app wrote to this session since it was last loaded.
    async fn follow_app(&mut self, ui: &mpsc::Sender<Update>) -> Result<(), String> {
        if !self.store.changed()? {
            return Ok(());
        }
        let before = self.shown;
        let entries = self.load()?;
        if self.shown == before {
            return Ok(());
        }
        if entries.is_empty() {
            let (id, title) = self.store.create_session()?;
            self.session = id;
            self.load()?;
            let _ = ui.send(Update::Session { title, history: Vec::new() }).await;
            let _ = ui.send(Update::Notice("Phiên vừa mở đã bị xoá trong app; đây là phiên mới.".into())).await;
        } else {
            let _ = ui.send(Update::History(entries)).await;
        }
        Ok(())
    }

    /// Opens the model picker with one provider's models.
    async fn provider_models(&self, provider: &harness_core::providers::Provider, ui: &mpsc::Sender<Update>) {
        match self.accounts.models(provider).await {
            Ok(models) => { let _ = ui.send(Update::Models(connect::rows(provider, &models))).await; }
            Err(error) => { let _ = ui.send(Update::Notice(safe_terminal(&error))).await; }
        }
    }
}

enum Exit {
    Finished,
    Cancelled,
    Quit,
}

impl Interactive {
    async fn turn(
        &mut self,
        text: String,
        files: Vec<String>,
        commands: &mut mpsc::Receiver<Command>,
        ui: &mpsc::Sender<Update>,
    ) -> Result<Exit, String> {
        if text.trim().is_empty() || text.len() > 8000 {
            return Err("Nhập yêu cầu từ 1 đến 8.000 byte UTF-8.".into());
        }
        let agent = self.agent.as_deref().map(|id| project::Picked::find(&self.root, id)).transpose()?;
        let was_unset = self.model.is_empty();
        self.model = choose(&self.ollama, Some(&self.model)).await?;
        if was_unset {
            self.store.set_model(&self.model)?;
            let _ = ui.send(Update::Model(self.model.clone())).await;
        }
        let online = privacy::online(&self.model);
        if online && self.warned.insert(self.session.clone()) {
            let _ = ui.send(Update::Notice(privacy::ONLINE_NOTICE.into())).await;
        }
        // Read again: the app may have answered in this session meanwhile.
        let entries = self.store.entries(&self.session)?;
        let behind = fingerprint(&entries) != self.shown;
        let history: Vec<_> = entries.into_iter().map(|entry| (entry.role, entry.text)).collect();
        let registered = self.store.tasks()?;
        let mut steps: Vec<String> = Vec::new();
        let recalled = memory::recall_for_turn(&self.store, self.ollama.client(), &text).await;
        if let Some((_, hits)) = &recalled {
            let label = format!("Dùng {} ghi nhớ liên quan", hits.len());
            steps.push(label.clone());
            let _ = ui.send(Update::Activity(label)).await;
        }
        // Before the turn is stored: a provider that is not connected fails here, cleanly.
        let backend = self.accounts.backend(&self.ollama, &self.model).await?;
        let project = rules::for_turn(&self.root, online);
        if !project.is_empty() {
            steps.push(rules::USED.into());
            let _ = ui.send(Update::Activity(rules::USED.into())).await;
        }
        let project = project::with_skills(project, &self.root, online, agent.as_ref());
        if let Some(agent) = &agent {
            let label = format!("Agent của dự án: {}", agent.name());
            steps.push(label.clone());
            let _ = ui.send(Update::Activity(label)).await;
        }
        let id = self.store.begin(&self.session, &self.model, &text)?;
        let started = Instant::now();
        let mut speed = 0.0;
        let (tx, mut rx) = mpsc::channel(24);
        let mut written = Instant::now();
        let mut output = String::new();
        let mut pending: Option<(String, oneshot::Sender<bool>)> = None;
        let (exit, status, error) = {
            let generate = engine::generate(
                &backend,
                Turn {
                    root: &self.root,
                    model: &self.model,
                    history: &history,
                    prompt: &text,
                    files: &files,
                    build: self.build,
                    tasks: &registered,
                    shield: online.then_some((&self.shield, self.session.as_str())),
                    memory: recalled.as_ref().map_or(&[][..], |(_, hits)| hits.as_slice()),
                    rules: &project,
                    agent: agent.as_ref(),
                },
                tx,
            );
            tokio::pin!(generate);
            let mut open = true;
            let mut completed = None;
            loop {
                if !open {
                    if let Some(result) = completed.take() {
                        break result;
                    }
                }
                tokio::select! {
                    biased;
                    command = commands.recv() => match command {
                        Some(Command::Cancel) => break (Exit::Cancelled, "cancelled", None),
                        Some(Command::Approve(value)) => {
                            if let Some((title, reply)) = pending.take() {
                                steps.push(format!("{} · {title}", if value { "Đã duyệt" } else { "Đã từ chối" }));
                                let _ = reply.send(value);
                            }
                        }
                        Some(Command::Quit) | None => break (Exit::Quit, "interrupted", None),
                        _ => {}
                    },
                    event = rx.recv(), if open => match event {
                        Some(Event::Activity(label)) => {
                            let label = safe_terminal(&label);
                            if label != engine::THINKING && steps.last() != Some(&label) { steps.push(label.clone()); }
                            let _ = ui.send(Update::Activity(label)).await;
                        }
                        Some(Event::Thinking(text)) => { let _ = ui.send(Update::Thinking(text)).await; }
                        Some(Event::FirstChunk(at)) => { let _ = ui.send(Update::FirstChunk(at)).await; }
                        Some(Event::Delta(text)) => {
                            let text = safe_terminal(&text);
                            output.push_str(&text);
                            if written.elapsed() >= Duration::from_millis(750) {
                                // The answer is written whole at the end; a missed copy is not a failure.
                                let _ = self.store.checkpoint(&id, &output);
                                written = Instant::now();
                            }
                            if ui.send(Update::Delta(text)).await.is_err() { break (Exit::Quit, "interrupted", None); }
                        }
                        Some(Event::Approval { title, detail, reply }) => {
                            let title = safe_terminal(&title);
                            pending = Some((title.clone(), reply));
                            if ui.send(Update::Approval { title, detail: safe_terminal(&detail) }).await.is_err() {
                                break (Exit::Quit, "interrupted", None);
                            }
                        }
                        Some(Event::Metrics { context_tokens, tokens_per_sec }) => {
                            speed = tokens_per_sec;
                            let _ = ui.send(Update::Metrics { context_tokens, tokens_per_sec }).await;
                        }
                        Some(Event::Masked(report, sent)) => {
                            // Not `?`: that would leave the turn marked as running, and the session busy.
                            if let Err(error) = self.store.save_sent(&id, &sent).and_then(|()| self.store.log_privacy(&self.model, &report)) {
                                break (Exit::Finished, "error", Some(error));
                            }
                            if report.total() > 0 {
                                let label = format!("Đã che trước khi gửi: {}", report.summary());
                                if !steps.contains(&label) { steps.push(label.clone()); }
                                let _ = ui.send(Update::Activity(label)).await;
                            }
                        }
                        None => open = false,
                    },
                    result = &mut generate, if completed.is_none() => {
                        completed = Some(match result {
                            Ok(()) => (Exit::Finished, "done", None),
                            Err(error) => (Exit::Finished, "error", Some(error)),
                        });
                    }
                }
            }
        };
        let details = store::Details {
            error: error.as_deref(),
            build: self.build,
            seconds: started.elapsed().as_secs_f64(),
            tokens_per_sec: speed,
            steps: &steps,
        };
        self.store.finish(&id, &output, status, &details)?;
        let entries = self.load()?;
        if behind {
            let _ = ui.send(Update::Done).await;
            let _ = ui.send(Update::History(entries)).await;
        }
        if let (Some((target, hits)), "done") = (&recalled, status) {
            memory::note_usage(&self.store, target, hits, &output);
        }
        if let Some(error) = error {
            return Err(error);
        }
        Ok(exit)
    }

    async fn idle(
        &mut self,
        command: Command,
        commands: &mut mpsc::Receiver<Command>,
        ui: &mpsc::Sender<Update>,
    ) -> Result<bool, String> {
        match command {
            Command::Quit => return Ok(false),
            Command::New | Command::SwitchSession(_) => {
                let (id, title) = match command {
                    Command::SwitchSession(id) => self.store.switch_session(&id)?,
                    _ => self.store.create_session()?,
                };
                self.session = id;
                self.build = false;
                let history = self.load()?;
                let _ = ui.send(Update::Session { title, history }).await;
            }
            Command::Sessions => {
                let rows: Vec<_> = self.store.list_sessions()?.into_iter()
                    .map(|row| {
                        let place = if row.here { "" } else { "  · app" };
                        (row.id, format!("{}  · {}{place}", tui::pad(&row.title, 48), ago(&row.updated)))
                    })
                    .collect();
                if rows.is_empty() {
                    let _ = ui.send(Update::Notice("Chưa có phiên nào. Hỏi một câu để bắt đầu.".into())).await;
                } else {
                    let _ = ui.send(Update::Sessions(rows)).await;
                }
            }
            Command::Memory(id) => {
                let (command, rows) = match id {
                    Some(id) => (format!("/memory show {id}"), memory::panel_one(&self.store, &id)?),
                    None => ("/memory".into(), memory::panel(&self.store)?),
                };
                let _ = ui.send(Update::Panel { command, rows }).await;
            }
            Command::MemoryAsk(id) => {
                let record = memory::lookup(&self.store, &id)?;
                let _ = ui.send(Update::AskForget { id: record.id, title: record.title }).await;
            }
            Command::MemoryForget(id) => {
                let title = memory::forget(&self.store, &id)?;
                let _ = ui.send(Update::Notice(safe_terminal(&format!("Đã thu hồi: {title}. Lịch sử vẫn còn trong kho.")))).await;
            }
            Command::Privacy(local_only) => {
                if let Some(on) = local_only {
                    harness_privacy::network::set_local_only(on)?;
                }
                let _ = ui.send(Update::Panel { command: "/privacy".into(), rows: privacy::panel() }).await;
            }
            Command::Rules(allowed) => {
                let rows = rules::panel(&self.root, allowed, &mut self.rules_shown)?;
                let _ = ui.send(Update::Panel { command: "/rules".into(), rows }).await;
            }
            Command::Project(allowed) => {
                let rows = project::panel(&self.root, allowed, &mut self.project_shown)?;
                let _ = ui.send(Update::Panel { command: "/project".into(), rows }).await;
            }
            Command::Agent(id) => match id.as_deref() {
                None => {
                    let rows = project::agents_panel(&self.root, self.agent.as_deref());
                    let _ = ui.send(Update::Panel { command: "/agent".into(), rows }).await;
                }
                Some("off") => {
                    self.agent = None;
                    let _ = ui.send(Update::Notice("Không dùng agent của dự án.".into())).await;
                }
                Some(id) => {
                    let agent = project::Picked::find(&self.root, id)?;
                    let _ = ui.send(Update::Notice(format!("Đang dùng agent {} của dự án. /agent off để bỏ.", agent.name()))).await;
                    self.agent = Some(id.to_string());
                }
            },
            Command::Models => {
                // Ollama on this machine, then every connected provider; one that fails is named.
                let mut rows: Vec<(String, String)> = match self.ollama.answering_model_names().await {
                    Ok(names) => names.into_iter().map(|n| (n.clone(), format!("Ollama · {n}"))).collect(),
                    Err(_) => Vec::new(),
                };
                let mut failed = Vec::new();
                for provider in harness_core::providers::PROVIDERS.iter().filter(|p| self.accounts.connected(p)) {
                    match self.accounts.models(provider).await {
                        Ok(models) => rows.extend(connect::rows(provider, &models)),
                        Err(error) => failed.push(format!("{}: {}", connect::provider_name(provider.id), error)),
                    }
                }
                if rows.is_empty() && failed.is_empty() {
                    let _ = ui.send(Update::Notice("Chưa có model. Mở Ollama hoặc dùng /connect.".into())).await;
                } else {
                    let _ = ui.send(Update::Models(rows)).await;
                }
                if !failed.is_empty() {
                    let _ = ui.send(Update::Notice(safe_terminal(&failed.join(" · ")))).await;
                }
            }
            Command::Providers => {
                let rows = harness_core::providers::PROVIDERS.iter().map(|p| {
                    let connected = self.accounts.connected(p);
                    let mark = if connected { "✓" } else { " " };
                    (p.id.to_string(), format!("{mark} {:<24} {}", p.name, if connected { self.accounts.describe(p) } else { p.hint.to_string() }), connected)
                }).collect();
                let _ = ui.send(Update::Providers(rows)).await;
            }
            Command::Connect(id) => {
                let Some(provider) = harness_core::providers::provider(&id) else { return Ok(true) };
                if provider.login != harness_core::providers::Login::ChatGpt {
                    let _ = ui.send(Update::AskKey { provider: id, title: provider.name.into(), server: provider.login == harness_core::providers::Login::Server }).await;
                    return Ok(true);
                }
                let _ = ui.send(Update::Working("Đang chờ đăng nhập ChatGPT trong trình duyệt · Ctrl+C huỷ".into())).await;
                let link = ui.clone();
                let accounts = self.accounts.clone();
                let job = accounts.chatgpt_login(move |url| {
                    if connect::open_in_browser(url).is_err() {
                        let _ = link.try_send(Update::Notice(format!("Mở link này để đăng nhập: {url}")));
                    }
                    Ok(())
                });
                tokio::pin!(job);
                let outcome = loop {
                    tokio::select! {
                        result = &mut job => break Some(result),
                        command = commands.recv() => match command {
                            Some(Command::Cancel) => break None,
                            Some(Command::Quit) | None => return Ok(false),
                            _ => {}
                        },
                    }
                };
                let _ = ui.send(Update::Done).await;
                match outcome {
                    Some(Ok(email)) => {
                        let _ = ui.send(Update::Notice(safe_terminal(&format!("Đã kết nối ChatGPT: {email}. Chọn model:")))).await;
                        self.provider_models(provider, ui).await;
                    }
                    Some(Err(error)) => { let _ = ui.send(Update::Notice(safe_terminal(&error))).await; }
                    None => { let _ = ui.send(Update::Notice("Đã huỷ đăng nhập ChatGPT.".into())).await; }
                }
            }
            Command::ConnectKey { provider, key } => {
                let Some(provider) = harness_core::providers::provider(&provider) else { return Ok(true) };
                let _ = ui.send(Update::Working(format!("Kiểm tra {}", provider.name))).await;
                let result = self.accounts.connect_key(provider, &key).await;
                drop(key);
                let _ = ui.send(Update::Done).await;
                match result {
                    Ok(()) => {
                        let _ = ui.send(Update::Notice(format!("Đã kết nối {} (lưu trong Credential Manager). Chọn model:", provider.name))).await;
                        self.provider_models(provider, ui).await;
                    }
                    Err(error) => { let _ = ui.send(Update::Notice(safe_terminal(&error))).await; }
                }
            }
            Command::ProviderModels(id) => {
                if let Some(provider) = harness_core::providers::provider(&id) {
                    self.provider_models(provider, ui).await;
                }
            }
            Command::ProviderTest(id) => {
                let Some(provider) = harness_core::providers::provider(&id) else { return Ok(true) };
                let _ = ui.send(Update::Working(format!("Gửi câu thử tới {}", provider.name))).await;
                let result = self.accounts.test(&self.ollama, provider).await;
                let _ = ui.send(Update::Done).await;
                let notice = match result {
                    Ok((model, text)) => format!("{} trả lời qua {model}: {text}", connect::provider_name(&id)),
                    Err(error) => error,
                };
                let _ = ui.send(Update::Notice(safe_terminal(&notice))).await;
            }
            Command::ProviderLogout(id) => {
                let Some(provider) = harness_core::providers::provider(&id) else { return Ok(true) };
                let notice = match self.accounts.logout(provider).await {
                    Ok(()) => format!("Đã ngắt kết nối {}.", provider.name),
                    Err(error) => error,
                };
                let _ = ui.send(Update::Notice(safe_terminal(&notice))).await;
            }
            Command::SetModel(model) => {
                let model = validate_model(&model)?;
                self.store.set_model(model)?;
                self.model = model.to_string();
                plugins::set_model(&self.model);
                let _ = ui.send(Update::Model(self.model.clone())).await;
            }
            Command::SetTheme(theme) => {
                let theme = tui::Theme::parse(&theme).ok_or("Theme không hợp lệ.")?;
                self.store.set_setting("theme", Some(theme.id()))?;
            }
            Command::Listener(id) => {
                let running = self.bot.as_ref().filter(|bot| bot.running()).and_then(|bot| bot.id());
                if running.as_deref() == Some(id.as_str()) {
                    let _ = ui.send(Update::Notice("Đang dừng bot…".into())).await;
                    if let Some(bot) = self.bot.take() {
                        bot.stop().await?;
                    }
                } else if let Some(other) = running {
                    return Err(format!("Bot {other} đang chạy; gõ /{other}bot để tắt trước."));
                } else {
                    let listeners = tokio::task::spawn_blocking(plugins::listeners).await.map_err(|e| e.to_string())?;
                    let name = listeners.iter().find(|(lid, _)| *lid == id).map(|(_, name)| name.clone()).ok_or("Plugin này không còn bật. Xem /plugins.")?;
                    let bot = plugins::Background::start(&id, &name, &self.root, &self.model, ui.clone())?;
                    self.bot = Some(bot);
                    let hint = if id == "discord" { "mention bot, nhắn riêng hoặc dùng /ask trong Discord. " } else { "" };
                    let _ = ui.send(Update::Notice(format!("Đã bật bot {name}: {hint}Gõ /{id}bot lần nữa để tắt."))).await;
                }
            }
            Command::Plugins => {
                let rows = tokio::task::spawn_blocking(plugins::rows).await.map_err(|e| e.to_string())?;
                let _ = ui.send(Update::Plugins(rows)).await;
            }
            Command::PluginAction { id, action } => {
                // A plugin that is switched off or removed stops its bot first.
                if matches!(action.as_str(), "disable" | "remove") && self.bot.as_ref().and_then(|bot| bot.id()).as_deref() == Some(id.as_str()) {
                    if let Some(bot) = self.bot.take() {
                        let _ = bot.stop().await;
                    }
                }
                let done = tokio::task::spawn_blocking(move || plugins::act(&id, &action)).await.map_err(|e| e.to_string())??;
                let listeners = tokio::task::spawn_blocking(plugins::listeners).await.map_err(|e| e.to_string())?;
                let _ = ui.send(Update::Listeners(listeners)).await;
                let _ = ui.send(Update::Notice(safe_terminal(&done))).await;
            }
            Command::PluginInstall(path) => {
                let done = tokio::task::spawn_blocking(move || plugins::install(&path)).await.map_err(|e| e.to_string())??;
                let listeners = tokio::task::spawn_blocking(plugins::listeners).await.map_err(|e| e.to_string())?;
                let _ = ui.send(Update::Listeners(listeners)).await;
                let _ = ui.send(Update::Notice(safe_terminal(&done))).await;
            }
            Command::Cookbook => {
                let rows = cookbook::menu_rows(self.ollama.client()).await?;
                let _ = ui.send(Update::Cookbook(rows)).await;
            }
            Command::CookbookLoad(model) => {
                let (progress, mut lines) = mpsc::unbounded_channel::<String>();
                let job = cookbook::prepare(self.ollama.client(), &model, move |line| {
                    let _ = progress.send(line);
                });
                tokio::pin!(job);
                let _ = ui.send(Update::Working(format!("Chuẩn bị {}", safe_terminal(&model)))).await;
                // Ctrl+C drops the request; Ollama keeps what it has downloaded for next time.
                let outcome = loop {
                    tokio::select! {
                        result = &mut job => break Some(result),
                        Some(line) = lines.recv() => { let _ = ui.send(Update::Working(safe_terminal(&line))).await; }
                        command = commands.recv() => match command {
                            Some(Command::Cancel) => break None,
                            Some(Command::Quit) | None => return Ok(false),
                            _ => {}
                        },
                    }
                };
                let notice = match outcome {
                    Some(Ok(name)) => {
                        self.store.set_model(&name)?;
                        self.model = name;
                        let _ = ui.send(Update::Model(self.model.clone())).await;
                        format!("Đã nạp {} và chuyển sang model này.", safe_terminal(&self.model))
                    }
                    Some(Err(error)) => safe_terminal(&error),
                    None => "Đã dừng. Ollama giữ phần đã tải để lần sau tải tiếp.".into(),
                };
                let _ = ui.send(Update::Done).await;
                let _ = ui.send(Update::Notice(notice)).await;
            }
            Command::SetBuild(build) => self.build = build,
            Command::FindFiles(query) => {
                let root = self.root.clone();
                let found = tokio::task::spawn_blocking(move || {
                    let paths = workspace::files(&root, &query);
                    (query, paths)
                })
                .await
                .map_err(|e| e.to_string())?;
                let _ = ui
                    .send(Update::Files {
                        query: found.0,
                        paths: found.1,
                    })
                    .await;
            }
            Command::Prompt { text, files } => {
                let _ = ui.send(Update::Busy(true)).await;
                match self.turn(text, files, commands, ui).await {
                    Ok(Exit::Quit) => return Ok(false),
                    Ok(Exit::Cancelled) => {
                        let _ = ui.send(Update::Notice("Đã dừng lượt.".into())).await;
                    }
                    Ok(Exit::Finished) => {}
                    Err(error) => {
                        let _ = ui.send(Update::Notice(safe_terminal(&error))).await;
                    }
                }
                let _ = ui.send(Update::Done).await;
            }
            Command::Cancel | Command::Approve(_) => {}
        }
        Ok(true)
    }
}

async fn interactive(
    ollama: Ollama,
    root: PathBuf,
    requested: Option<String>,
    theme: Option<String>,
) -> Result<u8, String> {
    if !is_interactive() {
        return Err("Mở trong Windows Terminal, hoặc dùng run --stdin.".into());
    }
    let store = Store::open_interactive(&root)?;
    let (session, title) = store.session()?;
    let model = match requested {
        Some(model) => {
            store.set_model(validate_model(&model)?)?;
            model
        }
        None => match store.model()?.filter(|model| !model.trim().is_empty()) {
            Some(model) => model,
            // Pick one now so the status line names the model before the first question.
            None => match choose(&ollama, None).await {
                Ok(model) => {
                    store.set_model(&model)?;
                    model
                }
                Err(_) => String::new(),
            },
        },
    };
    let mut ui = tui::UiState::new(
        display(&root),
        model.clone(),
        title,
        Vec::new(),
    );
    ui.set_branch(&git_branch(&root));
    // --theme for this run (and kept), otherwise the last /theme choice.
    let theme = match theme {
        Some(value) => {
            let parsed = tui::Theme::parse(&value).ok_or("--theme nhận dark, light hoặc auto.")?;
            store.set_setting("theme", Some(parsed.id()))?;
            parsed
        }
        None => store.setting("theme")?.and_then(|value| tui::Theme::parse(&value)).unwrap_or(tui::Theme::Auto),
    };
    ui.set_theme(theme);
    let mut app = Interactive {
        root,
        store,
        ollama,
        session,
        model,
        build: false,
        shield: privacy::shield(),
        accounts: std::sync::Arc::new(connect::Accounts::system()),
        warned: Default::default(),
        bot: None,
        shown: 0,
        rules_shown: None,
        project_shown: None,
        agent: None,
    };
    // One line at the bottom of the screen, so both are told together.
    let waiting: Vec<String> = [(rules::notice(&app.root), "/rules"), (project::notice(&app.root), "/project")]
        .into_iter()
        .filter_map(|(notice, command)| Some(format!("{} Gõ {command} để xem.", notice?)))
        .collect();
    ui.load(app.load()?);
    let (tx, mut commands) = mpsc::channel(20);
    let (updates, rx) = mpsc::channel(48);
    let terminal = tui::run(ui, tx, rx);
    let controller = async move {
        // Plugin commands (/discordbot…) appear once the plugin list is read.
        if let Ok(listeners) = tokio::task::spawn_blocking(plugins::listeners).await {
            let _ = updates.send(Update::Listeners(listeners)).await;
        }
        if !waiting.is_empty() {
            let _ = updates.send(Update::Notice(waiting.join(" "))).await;
        }
        let mut look = tokio::time::interval(Duration::from_secs(2));
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let command = tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => command,
                    None => break,
                },
                _ = look.tick() => {
                    // A database busy for a moment is looked at again on the next tick.
                    let _ = app.follow_app(&updates).await;
                    continue;
                }
            };
            match app.idle(command, &mut commands, &updates).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    let _ = updates.send(Update::Notice(safe_terminal(&error))).await;
                }
            }
        }
        if let Some(bot) = app.bot.take() {
            let _ = bot.stop().await;
        }
    };
    let (result, ()) = tokio::join!(terminal, controller);
    result.map_err(|e| e.to_string())?;
    Ok(0)
}

async fn app() -> Result<u8, String> {
    let args = parse()?;
    let cmd: Vec<&str> = args.command.iter().map(String::as_str).collect();
    if matches!(cmd.first(), Some(&"--help" | &"-h" | &"help")) {
        print!("{HELP}");
        print!("{}", cookbook::HELP);
        print!("{}", plugins::HELP);
        print!("{}", memory::HELP);
        print!("{}", privacy::HELP);
        print!("{}", connect::HELP);
        return Ok(0);
    }
    if let ["plugins", rest @ ..] = cmd.as_slice() {
        if matches!(rest, ["--help" | "-h" | "help"]) {
            print!("{}", plugins::HELP);
            return Ok(0);
        }
        let root = root(args.workspace.as_deref())?;
        let model = match args.model {
            Some(model) => Some(model),
            None => Store::open(&root).ok().and_then(|store| store.model().ok().flatten()),
        };
        let rest: Vec<String> = rest.iter().map(|arg| arg.to_string()).collect();
        return tokio::task::spawn_blocking(move || {
            let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
            plugins::command(&rest, &root, model.as_deref())
        })
            .await
            .map_err(|error| error.to_string())?;
    }
    if matches!(cmd.first(), Some(&"--version" | &"-V")) {
        println!("open-harness {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let ollama = Ollama::new()?;
    match cmd.as_slice() {
        ["cookbook", "--help" | "-h" | "help"] => {
            print!("{}", cookbook::HELP);
            Ok(0)
        }
        ["cookbook", rest @ ..] => cookbook::command(rest, &root(args.workspace.as_deref())?, &ollama).await,
        ["rules", rest @ ..] => rules::command(rest, &root(args.workspace.as_deref())?),
        ["project", rest @ ..] => project::command(rest, &root(args.workspace.as_deref())?),
        ["privacy", rest @ ..] => privacy::command(rest, &root(args.workspace.as_deref())?).await,
        ["connect" | "providers", ..] if cmd.iter().any(|a| matches!(*a, "--help" | "-h" | "help")) => {
            print!("{}", connect::HELP);
            Ok(0)
        }
        ["connect" | "providers", ..] => connect::command(&cmd, &ollama).await,
        ["memory", rest @ ..] => memory::command(rest, &root(args.workspace.as_deref())?, ollama.client()).await,
        ["mcp", rest @ ..] => mcp::run(rest, &root(args.workspace.as_deref())?, ollama.client().clone()).await,
        ["models"] | ["doctor"] => {
            let names = ollama.answering_model_names().await?;
            if cmd[0] == "doctor" {
                println!("Ollama sẵn sàng ở {BASE} · {} model", names.len());
            } else {
                for name in names {
                    println!("{}", safe_terminal(&name));
                }
            }
            Ok(0)
        }
        ["tasks", action, rest @ ..] => {
            let root = root(args.workspace.as_deref())?;
            let store = Store::open(&root)?;
            match (*action, rest) {
                ("list", []) => {
                    for task in store.tasks()? {
                        println!(
                            "{}\n{}",
                            safe_terminal(&task.name),
                            safe_terminal(&task.detail(&root))
                        );
                    }
                }
                ("add", [name, "--", exe, parameters @ ..]) => {
                    let task = tasks::Task::new(
                        name,
                        exe,
                        parameters.iter().map(|arg| arg.to_string()).collect(),
                    )?;
                    store.add_task(&task)?;
                    println!("Đã đăng ký {}", safe_terminal(&task.name));
                }
                _ => return Err("Dùng tasks list hoặc tasks add NAME -- EXE [ARGS...].".into()),
            }
            Ok(0)
        }
        ["run", rest @ ..] => {
            let root = root(args.workspace.as_deref())?;
            let input: Vec<_> = rest
                .iter()
                .copied()
                .filter(|s| !matches!(*s, "--stdin" | "--jsonl"))
                .collect();
            let from_stdin = rest.contains(&"--stdin");
            let jsonl = rest.contains(&"--jsonl");
            let prompt = match (from_stdin, input.as_slice()) {
                (true, []) => {
                    let mut value = String::new();
                    io::stdin()
                        .take(8001)
                        .read_to_string(&mut value)
                        .map_err(|e| format!("Prompt UTF-8 không hợp lệ: {e}"))?;
                    value
                }
                (false, [text]) => text.to_string(),
                _ => return Err("Dùng run --stdin hoặc run \"prompt\".".into()),
            };
            let model = if args.model.is_some() {
                args.model
            } else {
                Store::open(&root)?.model()?
            };
            let name = choose(&ollama, model.as_deref()).await?;
            one_shot(&ollama, &root, &name, &prompt, jsonl, args.agent.as_deref()).await
        }
        [] | ["chat"] => interactive(ollama, root(args.workspace.as_deref())?, args.model, args.theme).await,
        _ => Err("Lệnh không hợp lệ. Dùng open-harness --help.".into()),
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    match app().await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{}", safe_terminal(&error));
            ExitCode::FAILURE
        }
    }
}
