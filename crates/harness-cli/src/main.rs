mod cookbook;
mod privacy;
mod engine;
mod memory;
mod mcp;
mod plugins;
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
  open-harness [--workspace PATH] [--model NAME]    Mở giao diện terminal
  open-harness run --stdin [--jsonl] [--model NAME] Đọc prompt UTF-8 từ stdin
  open-harness run [--model NAME] \"prompt\"         Chạy một lượt chỉ đọc
  open-harness models                              Xem model Ollama đã tải
  open-harness doctor                              Kiểm tra Ollama
  open-harness tasks add NAME -- EXE [ARGS...]      Đăng ký tác vụ của workspace
  open-harness tasks list                          Xem tác vụ của workspace
  open-harness memory …                            Bộ nhớ dùng chung với app (xem memory --help)
  open-harness mcp [--allow-write]                 MCP server qua stdio cho agent khác
  open-harness privacy …                           Bộ lọc cho model online (xem privacy --help)
";

struct Args {
    workspace: Option<String>,
    model: Option<String>,
    command: Vec<String>,
}

fn parse() -> Result<Args, String> {
    let mut args = env::args().skip(1);
    let mut workspace = None;
    let mut model = None;
    let mut command = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" => workspace = Some(args.next().ok_or("Thiếu giá trị --workspace.")?),
            "--model" => model = Some(args.next().ok_or("Thiếu giá trị --model.")?),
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
    let names = ollama.model_names().await?;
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
) -> Result<u8, String> {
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
    let job = engine::generate(
        ollama,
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
                Some(Event::Masked(report)) => {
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
    /// Sessions already told that their model runs online.
    warned: std::collections::HashSet<String>,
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
        let history = self.store.history(&self.session)?;
        let registered = self.store.tasks()?;
        let recalled = memory::recall_for_turn(&self.store, self.ollama.client(), &text).await;
        if let Some((_, hits)) = &recalled {
            let _ = ui.send(Update::Activity(format!("Dùng {} ghi nhớ liên quan", hits.len()))).await;
        }
        let id = self.store.begin(&self.session, &text)?;
        let (tx, mut rx) = mpsc::channel(24);
        let mut written = Instant::now();
        let mut output = String::new();
        let mut pending: Option<oneshot::Sender<bool>> = None;
        let (exit, status, error) = {
            let generate = engine::generate(
                &self.ollama,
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
                            if let Some(reply) = pending.take() { let _ = reply.send(value); }
                        }
                        Some(Command::Quit) | None => break (Exit::Quit, "interrupted", None),
                        _ => {}
                    },
                    event = rx.recv(), if open => match event {
                        Some(Event::Activity(label)) => { let _ = ui.send(Update::Activity(label)).await; }
                        Some(Event::Thinking(text)) => { let _ = ui.send(Update::Thinking(text)).await; }
                        Some(Event::FirstChunk(at)) => { let _ = ui.send(Update::FirstChunk(at)).await; }
                        Some(Event::Delta(text)) => {
                            let text = safe_terminal(&text);
                            output.push_str(&text);
                            if written.elapsed() >= Duration::from_millis(750) {
                                self.store.checkpoint(&id, &output)?;
                                written = Instant::now();
                            }
                            if ui.send(Update::Delta(text)).await.is_err() { break (Exit::Quit, "interrupted", None); }
                        }
                        Some(Event::Approval { title, detail, reply }) => {
                            pending = Some(reply);
                            if ui.send(Update::Approval { title: safe_terminal(&title), detail: safe_terminal(&detail) }).await.is_err() {
                                break (Exit::Quit, "interrupted", None);
                            }
                        }
                        Some(Event::Metrics { context_tokens, tokens_per_sec }) => {
                            let _ = ui.send(Update::Metrics { context_tokens, tokens_per_sec }).await;
                        }
                        Some(Event::Masked(report)) => {
                            self.store.log_privacy(&self.model, &report)?;
                            if report.total() > 0 {
                                let _ = ui.send(Update::Activity(format!("Đã che trước khi gửi: {}", report.summary()))).await;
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
        self.store.finish(&id, &output, status)?;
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
                let history = self.store.history(&self.session)?;
                let _ = ui.send(Update::Session { title, history }).await;
            }
            Command::Sessions => {
                let _ = ui.send(Update::Sessions(self.store.list_sessions()?)).await;
            }
            Command::Models => {
                let _ = ui
                    .send(Update::Models(self.ollama.model_names().await?))
                    .await;
            }
            Command::SetModel(model) => {
                let model = validate_model(&model)?;
                self.store.set_model(model)?;
                self.model = model.to_string();
                let _ = ui.send(Update::Model(self.model.clone())).await;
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
        store.history(&session)?,
    );
    ui.set_branch(&git_branch(&root));
    let mut app = Interactive {
        root,
        store,
        ollama,
        session,
        model,
        build: false,
        shield: privacy::shield(),
        warned: Default::default(),
    };
    let (tx, mut commands) = mpsc::channel(20);
    let (updates, rx) = mpsc::channel(48);
    let terminal = tui::run(ui, tx, rx);
    let controller = async move {
        while let Some(command) = commands.recv().await {
            match app.idle(command, &mut commands, &updates).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    let _ = updates.send(Update::Notice(safe_terminal(&error))).await;
                }
            }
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
        ["privacy", rest @ ..] => privacy::command(rest, &root(args.workspace.as_deref())?).await,
        ["memory", rest @ ..] => memory::command(rest, &root(args.workspace.as_deref())?, ollama.client()).await,
        ["mcp", rest @ ..] => mcp::run(rest, &root(args.workspace.as_deref())?, ollama.client().clone()).await,
        ["models"] | ["doctor"] => {
            let names = ollama.model_names().await?;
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
            one_shot(&ollama, &root, &name, &prompt, jsonl).await
        }
        [] | ["chat"] => interactive(ollama, root(args.workspace.as_deref())?, args.model).await,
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
