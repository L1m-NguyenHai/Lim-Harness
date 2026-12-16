use std::{
    fs::File,
    io::{self, IsTerminal, Stdout, Write},
    time::{Duration, Instant},
};

use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph},
    Frame, Terminal,
};
use tokio::sync::mpsc;
use unicode_width::UnicodeWidthChar;

mod mascot;

const FRAME_INTERVAL: Duration = Duration::from_millis(34);
const MASCOT_INTERVAL: Duration = Duration::from_millis(240);
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_INTERVAL: Duration = Duration::from_millis(100);
const BLUE: Color = Color::Rgb(119, 177, 255);
const ORANGE: Color = Color::Rgb(255, 164, 99);
const MUTED: Color = Color::Rgb(162, 177, 197);
const MENU_SIZE: usize = 7;

const SLASH: [(&str, &str); 6] = [
    ("/new", "Tạo phiên"),
    ("/sessions", "Mở lại phiên"),
    ("/connect", "Kết nối ChatGPT, OpenCode Zen, OpenRouter…"),
    ("/models", "Chọn model (Ollama và nhà cung cấp đã kết nối)"),
    ("/cookbook", "Gợi ý model vừa máy, tải và dùng"),
    ("/mode", "Đổi chế độ Plan / Build"),
];

#[derive(Debug)]
pub enum Command {
    Prompt { text: String, files: Vec<String> },
    Cancel,
    Approve(bool),
    New,
    Sessions,
    SwitchSession(String),
    Models,
    SetModel(String),
    /// `/connect`: list the providers.
    Providers,
    /// Start connecting: the browser for ChatGPT, a key prompt for the others.
    Connect(String),
    /// A key typed into the hidden prompt.
    ConnectKey { provider: String, key: String },
    ProviderModels(String),
    ProviderTest(String),
    ProviderLogout(String),
    /// Cookbook: list catalog models that fit this machine.
    Cookbook,
    /// Download if missing, load and use this model.
    CookbookLoad(String),
    FindFiles(String),
    SetBuild(bool),
    Quit,
}

#[derive(Debug)]
pub enum Update {
    Activity(String),
    Thinking(String),
    FirstChunk(Instant),
    Delta(String),
    Busy(bool),
    Notice(String),
    Approval {
        title: String,
        detail: String,
    },
    Session {
        title: String,
        history: Vec<(String, String)>,
    },
    Sessions(Vec<(String, String)>),
    /// Model picker rows: (model id, label).
    Models(Vec<(String, String)>),
    /// `/connect` rows: (provider id, label, connected).
    Providers(Vec<(String, String, bool)>),
    /// Ask for a provider's API key in the hidden prompt.
    AskKey { provider: String, title: String },
    /// Cookbook menu rows: (model id, formatted label).
    Cookbook(Vec<(String, String)>),
    /// A non-chat job (download, load) is running; the text replaces "model is answering".
    Working(String),
    Model(String),
    Files {
        query: String,
        paths: Vec<String>,
    },
    Metrics {
        context_tokens: usize,
        tokens_per_sec: f64,
    },
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuKind {
    Slash,
    Files,
    Sessions,
    Models,
    Modes,
    Cookbook,
    /// `/connect`: providers.
    Providers,
    /// What to do with a connected provider.
    ProviderActions,
    /// Ctrl+P: every command, filtered by what is typed.
    Palette,
}

struct Choice {
    id: String,
    label: String,
}

struct Menu {
    kind: MenuKind,
    query: String,
    items: Vec<Choice>,
    selected: usize,
    /// Every row of a filterable picker (models, providers); `items` is what matches `query`.
    all: Vec<Choice>,
}

impl Menu {
    fn new(kind: MenuKind, query: String, items: Vec<Choice>) -> Self {
        Self {
            kind,
            query,
            items,
            selected: 0,
            all: Vec::new(),
        }
    }

    /// A picker narrowed by what is typed (long model lists: OpenRouter has hundreds).
    fn filtered(kind: MenuKind, items: Vec<Choice>) -> Self {
        let mut menu = Self::new(kind, String::new(), items);
        menu.all = menu.items.iter().map(|c| Choice { id: c.id.clone(), label: c.label.clone() }).collect();
        menu
    }

    fn refilter(&mut self) {
        let words: Vec<String> = self.query.to_lowercase().split_whitespace().map(str::to_string).collect();
        self.items = self.all.iter()
            .filter(|c| { let text = format!("{} {}", c.label, c.id).to_lowercase(); words.iter().all(|w| text.contains(w.as_str())) })
            .map(|c| Choice { id: c.id.clone(), label: c.label.clone() })
            .collect();
        self.selected = 0;
    }
}

/// The hidden prompt for an API key: typed characters show as dots, never in the prompt or history.
struct Secret {
    provider: String,
    title: String,
    value: String,
}

struct Approval {
    title: String,
    detail: String,
}

struct Transcript {
    role: String,
    text: String,
}

pub struct UiState {
    workspace: String,
    /// Git branch of the workspace, shown in the footer; empty outside a repository.
    branch: String,
    model: String,
    title: String,
    history: Vec<Transcript>,
    wrapped: Vec<Line<'static>>,
    wrapped_count: usize,
    wrap_width: usize,
    stream: String,
    activity: Vec<String>,
    thinking: String,
    show_thinking: bool,
    prompt: String,
    cursor: usize,
    files: Vec<String>,
    menu: Option<Menu>,
    file_search_at: Option<Instant>,
    notice: String,
    approval: Option<Approval>,
    show_approval: bool,
    approval_visible: bool,
    busy: bool,
    build: bool,
    context_tokens: usize,
    tokens_per_sec: f64,
    scroll: Option<usize>,
    last_top: usize,
    max_top: usize,
    page: usize,
    color: bool,
    mascot_phase: bool,
    /// Frame of the "model is answering" spinner; advances while busy.
    spinner: usize,
    first_chunk_at: Option<Instant>,
    cancel_at: Option<Instant>,
    /// When the running turn started, for the answer's duration.
    turn_started: Option<Instant>,
    /// What a running non-chat job is doing, e.g. download progress.
    working: Option<String>,
    /// An API key being typed for `/connect`.
    secret: Option<Secret>,
    /// Providers connected, from the last `/connect` list.
    connected: std::collections::HashSet<String>,
    /// Footer of answers finished in this window ("model · mode · time"), by history index.
    /// Answers loaded from storage show only the current model.
    answer_meta: std::collections::HashMap<usize, String>,
}

impl UiState {
    pub fn new(
        workspace: String,
        model: String,
        title: String,
        history: Vec<(String, String)>,
    ) -> Self {
        Self {
            workspace: safe(&workspace),
            branch: String::new(),
            model: safe(&model),
            title: safe(&title),
            history: history
                .into_iter()
                .map(|(role, text)| Transcript {
                    role,
                    text: safe(&text),
                })
                .collect(),
            wrapped: Vec::new(),
            wrapped_count: 0,
            wrap_width: 0,
            stream: String::new(),
            activity: Vec::new(),
            thinking: String::new(),
            show_thinking: false,
            prompt: String::new(),
            cursor: 0,
            files: Vec::new(),
            menu: None,
            file_search_at: None,
            notice: String::new(),
            approval: None,
            show_approval: false,
            approval_visible: false,
            busy: false,
            build: false,
            context_tokens: 0,
            tokens_per_sec: 0.0,
            scroll: None,
            last_top: 0,
            max_top: 0,
            page: 1,
            color: std::env::var_os("NO_COLOR").is_none()
                && !std::env::var("TERM").is_ok_and(|term| term == "dumb"),
            mascot_phase: false,
            spinner: 0,
            first_chunk_at: None,
            cancel_at: None,
            turn_started: None,
            working: None,
            secret: None,
            connected: Default::default(),
            answer_meta: std::collections::HashMap::new(),
        }
    }

    pub fn set_branch(&mut self, branch: &str) {
        self.branch = safe(branch.trim());
    }

    fn palette(&mut self) {
        let mut menu = Menu::new(MenuKind::Palette, String::new(), Vec::new());
        menu.items = palette_items("");
        self.menu = Some(menu);
    }

    fn spinner_frame(&self) -> &'static str {
        SPINNER[self.spinner % SPINNER.len()]
    }

    fn style(&self, c: Color) -> Style {
        if self.color {
            Style::default().fg(c)
        } else {
            Style::default()
        }
    }

    fn update(&mut self, event: Update) {
        match event {
            Update::FirstChunk(timestamp) => self.first_chunk_at = Some(timestamp),
            Update::Delta(text) => self.stream.push_str(&safe(&text)),
            Update::Thinking(text) => self.thinking.push_str(&safe(&text)),
            Update::Busy(value) => {
                self.busy = value;
                if value {
                    self.activity.clear();
                    self.thinking.clear();
                    self.turn_started = Some(Instant::now());
                    self.tokens_per_sec = 0.0;
                }
            }
            Update::Activity(value) => {
                let label = safe(&value).replace(['\n', '\t'], " ");
                if self.activity.last() != Some(&label) {
                    if self.activity.len() == 5 {
                        self.activity.remove(0);
                    }
                    self.activity.push(label);
                }
            }
            Update::Notice(value) => self.notice = safe(&value),
            Update::Approval { title, detail } => {
                self.menu = None;
                self.approval = Some(Approval {
                    title: safe(&title),
                    detail: safe(&detail),
                });
                self.show_approval = true;
                self.approval_visible = false;
            }
            Update::Session { title, history } => {
                self.title = safe(&title);
                self.build = false;
                self.answer_meta.clear();
                self.history = history
                    .into_iter()
                    .map(|(role, text)| Transcript {
                        role,
                        text: safe(&text),
                    })
                    .collect();
                self.wrapped.clear();
                self.wrapped_count = 0;
                self.stream.clear();
                self.activity.clear();
                self.thinking.clear();
                self.files.clear();
                self.menu = None;
                self.approval = None;
                self.scroll = None;
            }
            Update::Sessions(entries) => {
                let items = entries
                    .into_iter()
                    .map(|(id, label)| Choice {
                        id,
                        label: safe(&label),
                    })
                    .collect();
                self.menu = Some(Menu::new(MenuKind::Sessions, String::new(), items));
            }
            Update::Models(models) => {
                let items = models.into_iter().map(|(id, label)| Choice { label: safe(&label), id }).collect();
                self.notice.clear();
                self.menu = Some(Menu::filtered(MenuKind::Models, items));
            }
            Update::Providers(rows) => {
                self.connected = rows.iter().filter(|(_, _, on)| *on).map(|(id, _, _)| id.clone()).collect();
                let items = rows.into_iter().map(|(id, label, _)| Choice { label: safe(&label), id }).collect();
                self.notice.clear();
                self.menu = Some(Menu::filtered(MenuKind::Providers, items));
            }
            Update::AskKey { provider, title } => {
                self.menu = None;
                self.notice = "Dán hoặc gõ API key rồi Enter · Esc huỷ · key không hiện trên màn hình".into();
                self.secret = Some(Secret { provider, title: safe(&title), value: String::new() });
            }
            Update::Cookbook(rows) => {
                let items: Vec<Choice> = rows.into_iter().map(|(id, label)| Choice { id, label: safe(&label) }).collect();
                self.notice.clear();
                if items.is_empty() {
                    self.notice = "Danh mục không có model nào vừa máy lúc này.".into();
                } else {
                    self.menu = Some(Menu::new(MenuKind::Cookbook, String::new(), items));
                }
            }
            Update::Working(text) => {
                if self.working.is_none() {
                    self.turn_started = Some(Instant::now());
                }
                self.busy = true;
                self.working = Some(safe(&text));
            }
            Update::Model(model) => self.model = safe(&model),
            Update::Files { query, paths } => {
                if let Some(menu) = &mut self.menu {
                    if menu.kind == MenuKind::Files && menu.query == query {
                        menu.items = paths
                            .into_iter()
                            .map(|id| Choice {
                                label: safe(&id),
                                id,
                            })
                            .collect();
                        menu.selected = menu.selected.min(menu.items.len().saturating_sub(1));
                    }
                }
            }
            Update::Metrics {
                context_tokens,
                tokens_per_sec,
            } => {
                self.context_tokens = context_tokens;
                self.tokens_per_sec = tokens_per_sec;
            }
            Update::Done => {
                self.working = None;
                if !self.activity.is_empty() {
                    let text = self
                        .activity
                        .drain(..)
                        .map(|label| {
                            if label == "Model đang suy luận" {
                                "Suy luận".into()
                            } else {
                                label
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    self.history.push(Transcript {
                        role: "activity".into(),
                        text,
                    });
                }
                if !self.stream.is_empty() {
                    let mut meta = vec![short_model(&self.model), if self.build { "Build".into() } else { "Plan".into() }];
                    if let Some(started) = self.turn_started.take() {
                        meta.push(format!("{} giây", decimal(started.elapsed().as_secs_f64())));
                    }
                    if self.tokens_per_sec.is_finite() && self.tokens_per_sec > 0.0 {
                        meta.push(format!("{} tok/s", decimal(self.tokens_per_sec)));
                    }
                    self.answer_meta.insert(self.history.len(), meta.join(" · "));
                    self.history.push(Transcript {
                        role: "assistant".into(),
                        text: std::mem::take(&mut self.stream),
                    });
                }
                self.busy = false;
                self.approval = None;
            }
        }
    }

    fn dispatch(&mut self, commands: &mpsc::Sender<Command>, command: Command) -> bool {
        if let Err(error) = commands.try_send(command) {
            self.notice = match error {
                mpsc::error::TrySendError::Full(_) => "Đang xử lý yêu cầu. Thử lại.".into(),
                mpsc::error::TrySendError::Closed(_) => "Phiên đã đóng.".into(),
            };
            return false;
        }
        true
    }

    fn edit_picker(&mut self) {
        if self.prompt.starts_with('/') && !self.prompt.contains(char::is_whitespace) {
            let items = SLASH
                .iter()
                .filter(|(id, _)| id.starts_with(&self.prompt))
                .map(|(id, title)| Choice {
                    id: id.to_string(),
                    label: format!("{id:<11} {title}"),
                })
                .collect();
            let mut menu = Menu::new(MenuKind::Slash, self.prompt.clone(), items);
            menu.selected = menu
                .items
                .iter()
                .position(|item| item.id == self.prompt)
                .unwrap_or(0);
            self.menu = Some(menu);
        } else if let Some((_, query)) = self.file_query() {
            let query = query.to_string();
            let unchanged = self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.kind == MenuKind::Files && menu.query == query);
            if !unchanged {
                self.menu = Some(Menu::new(MenuKind::Files, query.clone(), Vec::new()));
                self.file_search_at = Some(Instant::now() + Duration::from_millis(65));
            }
        } else {
            self.menu = None;
        }
    }

    fn find_files(&mut self, commands: &mpsc::Sender<Command>) {
        if !self
            .file_search_at
            .is_some_and(|when| Instant::now() >= when)
        {
            return;
        }
        self.file_search_at = None;
        if let Some(menu) = self
            .menu
            .as_ref()
            .filter(|menu| menu.kind == MenuKind::Files)
        {
            let query = menu.query.clone();
            self.dispatch(commands, Command::FindFiles(query));
        }
    }

    fn file_query(&self) -> Option<(usize, &str)> {
        let before_cursor = &self.prompt[..self.cursor];
        let token_start = before_cursor.rfind(char::is_whitespace).map_or(0, |idx| {
            idx + before_cursor[idx..]
                .chars()
                .next()
                .map_or(0, char::len_utf8)
        });
        before_cursor[token_start..]
            .strip_prefix('@')
            .map(|query| (token_start, query))
    }

    fn clear_prompt(&mut self) {
        self.prompt.clear();
        self.cursor = 0;
        self.menu = None;
    }

    fn slash(&mut self, commands: &mpsc::Sender<Command>, cmd: &str) -> bool {
        match cmd.trim() {
            "/new" => self.dispatch(commands, Command::New),
            "/sessions" => self.dispatch(commands, Command::Sessions),
            "/models" => {
                self.notice = "Đang tải danh sách model…".into();
                self.dispatch(commands, Command::Models)
            }
            "/connect" => self.dispatch(commands, Command::Providers),
            "/cookbook" => {
                self.notice = "Đang đọc máy và danh mục model…".into();
                self.dispatch(commands, Command::Cookbook)
            }
            "/mode" => {
                self.menu = Some(Menu::new(
                    MenuKind::Modes,
                    String::new(),
                    vec![
                        Choice {
                            id: "plan".into(),
                            label: "Plan   · tìm và đọc mã".into(),
                        },
                        Choice {
                            id: "build".into(),
                            label: "Build  · duyệt chỉnh sửa và kiểm tra".into(),
                        },
                    ],
                ));
                true
            }
            "/mode plan" => self.set_mode(commands, false),
            "/mode build" => self.set_mode(commands, true),
            _ => {
                self.notice = "Lệnh không hợp lệ. Gõ / để xem các lệnh.".into();
                false
            }
        }
    }

    /// The label of a row in the providers list (before the menu closed), for submenu titles.
    fn menu_label_of(&self, id: &str) -> String {
        crate::connect::provider_name(id)
    }

    fn set_mode(&mut self, commands: &mpsc::Sender<Command>, build: bool) -> bool {
        if !self.dispatch(commands, Command::SetBuild(build)) {
            return false;
        }
        self.build = build;
        true
    }

    fn submit(&mut self, commands: &mpsc::Sender<Command>) {
        if let Some(menu) = &self.menu {
            let Some(selected) = menu.items.get(menu.selected) else {
                self.notice = "Không có mục phù hợp. Esc đóng danh sách.".into();
                return;
            };
            let (kind, id) = (menu.kind, selected.id.clone());
            self.menu = None;
            self.notice.clear();
            match kind {
                MenuKind::Slash => {
                    self.clear_prompt();
                    self.slash(commands, &id);
                }
                MenuKind::Files => {
                    if let Some((start, _)) = self.file_query() {
                        self.prompt.replace_range(start..self.cursor, "");
                        self.cursor = start;
                    }
                    if !self.files.contains(&id) {
                        self.files.push(id);
                    }
                }
                MenuKind::Sessions => {
                    self.dispatch(commands, Command::SwitchSession(id));
                }
                MenuKind::Models => {
                    self.dispatch(commands, Command::SetModel(id));
                }
                MenuKind::Cookbook => {
                    self.dispatch(commands, Command::CookbookLoad(id));
                }
                MenuKind::Providers if self.connected.contains(&id) => {
                    let name = self.menu_label_of(&id);
                    let actions = [("models", "Chọn model"), ("test", "Kiểm tra kết nối"), ("connect", "Kết nối lại"), ("logout", "Ngắt kết nối")];
                    let items = actions.iter().map(|(action, label)| Choice { id: format!("{action}:{id}"), label: format!("{label} · {name}") }).collect();
                    self.menu = Some(Menu::new(MenuKind::ProviderActions, String::new(), items));
                }
                MenuKind::Providers => {
                    self.dispatch(commands, Command::Connect(id));
                }
                MenuKind::ProviderActions => {
                    let (action, provider) = id.split_once(':').unwrap_or(("", ""));
                    let provider = provider.to_string();
                    let command = match action {
                        "models" => Command::ProviderModels(provider),
                        "test" => Command::ProviderTest(provider),
                        "logout" => Command::ProviderLogout(provider),
                        _ => Command::Connect(provider),
                    };
                    self.dispatch(commands, command);
                }
                MenuKind::Modes => {
                    self.set_mode(commands, id == "build");
                }
                MenuKind::Palette if id == "/quit" => {
                    self.dispatch(commands, Command::Quit);
                }
                MenuKind::Palette => {
                    self.slash(commands, &id);
                }
            }
            return;
        }
        let text = self.prompt.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.notice.clear();
        if text.starts_with('/') {
            self.clear_prompt();
            self.slash(commands, &text);
        } else if self.dispatch(
            commands,
            Command::Prompt {
                text: text.clone(),
                files: self.files.clone(),
            },
        ) {
            let display = if self.files.is_empty() {
                text
            } else {
                format!(
                    "{text}\nĐính kèm: {}",
                    self.files
                        .iter()
                        .map(|path| safe(path))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            self.history.push(Transcript {
                role: "user".into(),
                text: display,
            });
            self.files.clear();
            self.clear_prompt();
            self.scroll = None;
            self.busy = true;
        }
    }

    fn move_scroll(&mut self, delta: isize) {
        let next = self.last_top.saturating_add_signed(delta).min(self.max_top);
        self.scroll = if next == self.max_top {
            None
        } else {
            Some(next)
        };
        self.last_top = next;
    }

    /// Returns false when the UI should close.
    fn key(&mut self, key: KeyEvent, commands: &mpsc::Sender<Command>) -> bool {
        if key.kind == KeyEventKind::Release {
            return true;
        }
        if key.code == KeyCode::F(2) && !self.thinking.is_empty() && self.approval.is_none() {
            self.show_thinking = !self.show_thinking;
            self.scroll = None;
            return true;
        }
        if matches!(key.code, KeyCode::Char('c' | 'C'))
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            if self.busy || self.approval.is_some() {
                let at = Instant::now();
                if self.dispatch(commands, Command::Cancel) {
                    self.cancel_at = Some(at);
                    self.approval = None;
                    self.notice = "Đang dừng lượt…".into();
                }
                return true;
            }
            self.dispatch(commands, Command::Quit);
            return false;
        }
        let jump = (self.page.saturating_sub(2).max(1)) as isize;
        match key.code {
            KeyCode::PageUp => {
                self.move_scroll(-jump);
                return true;
            }
            KeyCode::PageDown => {
                self.move_scroll(jump);
                return true;
            }
            _ => {}
        }
        if self.approval.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Char('n' | 'N') | KeyCode::Esc
                    if self.approval_visible =>
                {
                    let allow = matches!(key.code, KeyCode::Char('y' | 'Y'));
                    if self.dispatch(commands, Command::Approve(allow)) {
                        if let Some(approval) = self.approval.take() {
                            let decision = if allow {
                                "Đã duyệt"
                            } else {
                                "Đã từ chối"
                            };
                            self.history.push(Transcript {
                                role: "tool".into(),
                                text: format!("{decision} · {}", approval.title),
                            });
                        }
                        self.scroll = None;
                    }
                }
                KeyCode::Up => self.move_scroll(-1),
                KeyCode::Down => self.move_scroll(1),
                _ => {}
            }
            return true;
        }
        if self.busy {
            return true;
        }
        if let Some(secret) = self.secret.as_mut() {
            match key.code {
                KeyCode::Esc => {
                    self.secret = None;
                    self.notice = "Đã huỷ nhập API key.".into();
                }
                KeyCode::Enter => {
                    if let Some(secret) = self.secret.take() {
                        self.notice = "Đang kiểm tra API key…".into();
                        self.dispatch(commands, Command::ConnectKey { provider: secret.provider, key: secret.value });
                    }
                }
                KeyCode::Backspace => {
                    secret.value.pop();
                }
                KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) && secret.value.len() < 400 => {
                    secret.value.push(c);
                }
                _ => {}
            }
            return true;
        }
        if matches!(key.code, KeyCode::Char('p' | 'P')) && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Palette) {
                self.menu = None;
            } else {
                self.palette();
            }
            return true;
        }
        if let Some(menu) = self.menu.as_mut().filter(|m| m.kind == MenuKind::Palette) {
            let typed = match key.code {
                KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) => {
                    menu.query.push(c);
                    true
                }
                KeyCode::Backspace => menu.query.pop().is_some(),
                _ => false,
            };
            if typed {
                menu.items = palette_items(&menu.query);
                menu.selected = 0;
                return true;
            }
        }
        if let Some(menu) = self.menu.as_mut().filter(|m| matches!(m.kind, MenuKind::Models | MenuKind::Providers)) {
            let typed = match key.code {
                KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) => {
                    menu.query.push(c);
                    true
                }
                KeyCode::Backspace => menu.query.pop().is_some(),
                _ => false,
            };
            if typed {
                menu.refilter();
                return true;
            }
        }
        if let Some(menu) = &mut self.menu {
            match key.code {
                KeyCode::Up => {
                    menu.selected = menu.selected.saturating_sub(1);
                    return true;
                }
                KeyCode::Down | KeyCode::Tab => {
                    menu.selected = (menu.selected + 1).min(menu.items.len().saturating_sub(1));
                    return true;
                }
                KeyCode::Esc => {
                    self.menu = None;
                    return true;
                }
                KeyCode::Enter => {
                    self.submit(commands);
                    return true;
                }
                // Typing in a picker used to be swallowed, so the app looked frozen; it now closes
                // the picker and the keys go to the prompt.
                _ if matches!(
                    menu.kind,
                    MenuKind::Sessions | MenuKind::Modes | MenuKind::ProviderActions
                ) =>
                {
                    self.menu = None;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Tab => {
                self.set_mode(commands, !self.build);
                return true;
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => self.insert("\n"),
            KeyCode::Enter => {
                self.submit(commands);
                return true;
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) =>
            {
                let mut bytes = [0; 4];
                self.insert(c.encode_utf8(&mut bytes));
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let start = self.prompt[..self.cursor]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(idx, _)| idx);
                self.prompt.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Delete if self.cursor < self.prompt.len() => {
                let len = self.prompt[self.cursor..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
                self.prompt.drain(self.cursor..self.cursor + len);
            }
            KeyCode::Left => {
                self.cursor = self.prompt[..self.cursor]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(idx, _)| idx)
            }
            KeyCode::Right => {
                self.cursor += self.prompt[self.cursor..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8)
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.prompt.len(),
            KeyCode::Up => {
                self.move_scroll(-1);
                return true;
            }
            KeyCode::Down => {
                self.move_scroll(1);
                return true;
            }
            KeyCode::Esc if !self.files.is_empty() => {
                self.files.pop();
            }
            _ => return true,
        }
        self.edit_picker();
        true
    }

    fn insert(&mut self, value: &str) {
        let value = safe(value);
        if self.prompt.len() + value.len() > 32 * 1024 {
            self.notice = "Yêu cầu vượt giới hạn 32 KiB.".into();
            return;
        }
        self.prompt.insert_str(self.cursor, &value);
        self.cursor += value.len();
    }

    fn tick<B: Backend>(&mut self, terminal: &mut Terminal<B>) -> io::Result<()> {
        terminal.draw(|frame| self.draw(frame))?;
        Ok(())
    }

    fn draw(&mut self, frame: &mut Frame) {
        let full = frame.area();
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let accent = if self.build { orange } else { blue };
        // The opening screen: brand and prompt in the middle, like a launcher.
        let home = self.history.is_empty()
            && self.stream.is_empty()
            && !self.busy
            && self.approval.is_none()
            && full.height >= 14;
        let prompt_width = if home { full.width.saturating_sub(4).min(84) } else { full.width };
        let text_rows = if self.approval.is_some() {
            0
        } else {
            wrap_at(&self.prompt, usize::from(prompt_width.saturating_sub(4)).max(1), self.cursor)
                .0
                .len()
                .clamp(1, 4)
        };
        let prompt_rows = if self.approval.is_some() {
            1
        } else {
            (text_rows + 2 + usize::from(!self.files.is_empty())) as u16
        };
        let menu_rows = if self.menu.as_ref().is_some_and(|m| m.kind != MenuKind::Palette) && full.height >= 12 {
            (self.menu.as_ref().map_or(0, |m| m.items.len()).clamp(1, MENU_SIZE) + 2) as u16
        } else {
            0
        };

        if home {
            self.draw_home(frame, prompt_rows, menu_rows, prompt_width);
        } else {
            let areas = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(menu_rows),
                    Constraint::Length(prompt_rows),
                    Constraint::Length(1),
                    Constraint::Length(1),
                ])
                .split(full);
            self.draw_header(frame, areas[0]);
            self.draw_transcript(frame, areas[1]);
            if menu_rows > 0 {
                self.draw_menu(frame, areas[2]);
            }
            if self.approval.is_some() {
                frame.render_widget(
                    Paragraph::new(Line::styled(" Y cho phép   N từ chối   PgUp/PgDn xem diff", orange)),
                    areas[3],
                );
                self.approval_visible = areas[3].height > 0;
            } else {
                self.draw_prompt(frame, areas[3]);
            }
            self.draw_hints(frame, areas[4]);
            self.draw_footer(frame, areas[5]);
        }
        if self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Palette) {
            self.draw_palette(frame);
        }
        let _ = (accent, muted);
    }

    fn draw_home(&mut self, frame: &mut Frame, prompt_rows: u16, menu_rows: u16, prompt_width: u16) {
        let full = frame.area();
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let brand = brand(full.width, self.busy, self.mascot_phase, self.color, blue, muted);
        let brand_rows = brand.len() as u16;
        let block = brand_rows + 2 + prompt_rows + 1 + menu_rows.max(1);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(0),
                Constraint::Length(block.min(full.height.saturating_sub(2))),
                Constraint::Min(0),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(full);
        let column = centered(rows[1], prompt_width);
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(brand_rows),
                Constraint::Length(2),
                Constraint::Length(prompt_rows),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .split(column);
        frame.render_widget(Paragraph::new(brand).alignment(Alignment::Center), parts[0]);
        self.draw_prompt(frame, parts[2]);
        if menu_rows > 0 {
            let menu_area = Rect { height: menu_rows.min(parts[4].height), ..parts[4] };
            self.draw_menu(frame, menu_area);
        } else {
            frame.render_widget(
                Paragraph::new(Line::styled("@ đính kèm tệp  ·  / lệnh  ·  tab Plan/Build  ·  ctrl+p bảng lệnh", muted))
                    .alignment(Alignment::Center),
                parts[3],
            );
        }
        self.page = 1;
        self.max_top = 0;
        self.last_top = 0;
        self.draw_hints(frame, rows[3]);
        self.draw_footer(frame, rows[4]);
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let muted = self.style(MUTED);
        let mut right = Vec::new();
        if self.context_tokens > 0 {
            right.push(Span::styled(format!("context ≈ {} token", self.context_tokens), muted));
        }
        right.push(Span::raw(" "));
        split_line(
            frame,
            area,
            Line::from(vec![Span::raw(" "), Span::styled(self.title.clone(), Style::default().add_modifier(Modifier::BOLD))]),
            Line::from(right),
        );
    }

    fn draw_transcript(&mut self, frame: &mut Frame, area: Rect) {
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let panel = self.panel();
        let wrap_width = usize::from(area.width.saturating_sub(4)).max(1);
        if self.wrap_width != wrap_width {
            self.wrapped.clear();
            self.wrapped_count = 0;
            self.wrap_width = wrap_width;
        }
        for (index, entry) in self.history.iter().enumerate().skip(self.wrapped_count) {
            let footer = self.answer_meta.get(&index).cloned().unwrap_or_else(|| short_model(&self.model));
            append_transcript(&mut self.wrapped, &entry.role, &footer, &entry.text, wrap_width, blue, muted, panel);
        }
        self.wrapped_count = self.history.len();
        let mut live = Vec::new();
        if let Some(latest) = self.activity.last() {
            let older = self.activity.len().saturating_sub(1);
            let label = if older == 0 { latest.clone() } else { format!("{latest}  ·  +{older} bước") };
            append_transcript(&mut live, "activity", "", &label, wrap_width, blue, muted, panel);
        }
        if self.show_thinking && !self.thinking.is_empty() && self.approval.is_none() {
            live.push(Line::styled("  Suy luận của model · bản xem trước", muted));
            live.extend(wrap(&self.thinking, wrap_width).into_iter().take(6).map(|line| Line::styled(format!("  {line}"), muted)));
        }
        // Until the first words arrive, show who is answering so a slow model does not look stuck.
        if let Some(working) = &self.working {
            let seconds = self.turn_started.map_or(0, |started| started.elapsed().as_secs());
            live.push(Line::from(vec![
                Span::styled(format!("  {} {working}", self.spinner_frame()), blue),
                Span::styled(format!(" · {seconds} giây"), muted),
            ]));
        } else if self.busy && self.approval.is_none() && self.stream.is_empty() {
            let doing = if self.thinking.is_empty() { "đang trả lời…" } else { "đang suy nghĩ…" };
            let seconds = self.turn_started.map_or(0, |started| started.elapsed().as_secs());
            live.push(Line::from(vec![
                Span::styled(format!("  {} {}", self.spinner_frame(), short_model(&self.model)), blue),
                Span::styled(format!(" {doing} {seconds} giây"), muted),
            ]));
        }
        if !self.stream.is_empty() {
            append_transcript(&mut live, "assistant", &format!("{} · đang viết…", short_model(&self.model)), &self.stream, wrap_width, blue, muted, panel);
        }
        let approval_top = self.wrapped.len() + live.len();
        if let Some(approval) = &self.approval {
            live.push(Line::styled("  Chờ duyệt", orange.add_modifier(Modifier::BOLD)));
            live.extend(wrap(&approval.title, wrap_width).into_iter().map(|line| Line::styled(format!("  {line}"), orange)));
            for line in approval.detail.split('\n') {
                let style = if line.starts_with('+') {
                    blue
                } else if line.starts_with('-') {
                    orange
                } else {
                    Style::default()
                };
                live.extend(wrap(line, wrap_width).into_iter().map(|text| Line::styled(format!("  {text}"), style)));
            }
            live.push(Line::styled("  Y  Cho phép     N  Từ chối", orange));
        }
        self.page = usize::from(area.height).max(1);
        self.max_top = (self.wrapped.len() + live.len()).saturating_sub(self.page);
        if self.show_approval {
            self.scroll = Some(approval_top.min(self.max_top));
            self.show_approval = false;
        }
        self.last_top = self.scroll.unwrap_or(self.max_top).min(self.max_top);
        let visible: Vec<_> = self.wrapped.iter().chain(&live).skip(self.last_top).take(self.page).cloned().collect();
        frame.render_widget(Paragraph::new(Text::from(visible)), area);
    }

    fn draw_menu(&self, frame: &mut Frame, area: Rect) {
        let Some(menu) = &self.menu else { return };
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let help = match menu.kind {
            MenuKind::Slash => "Lệnh",
            MenuKind::Files => "Tệp trong workspace",
            MenuKind::Sessions => "Phiên · ↑↓ chọn · Enter mở · Esc đóng",
            MenuKind::Models => "Model · gõ để lọc · ↑↓ chọn · Enter dùng · Esc đóng",
            MenuKind::Providers => "Kết nối nhà cung cấp · ↑↓ chọn · Enter · Esc đóng",
            MenuKind::ProviderActions => "Nhà cung cấp đã kết nối · Enter chọn · Esc đóng",
            MenuKind::Cookbook => "Cookbook · model vừa máy · Enter tải (nếu thiếu), nạp và dùng · Esc đóng",
            MenuKind::Modes => "Chế độ · ↑↓ chọn · Enter đổi · Esc đóng",
            MenuKind::Palette => "Bảng lệnh",
        };
        let title = if menu.query.is_empty() || !matches!(menu.kind, MenuKind::Models | MenuKind::Providers) {
            help.to_string()
        } else {
            format!("{help} · lọc: {} ({})", menu.query, menu.items.len())
        };
        frame.render_widget(
            Paragraph::new(menu_lines(menu, MENU_SIZE, blue, muted))
                .block(Block::default().title(title).borders(Borders::ALL).border_style(muted)),
            area,
        );
    }

    /// Ctrl+P: a box in the middle of the screen; typing filters the commands.
    fn draw_palette(&self, frame: &mut Frame) {
        let Some(menu) = &self.menu else { return };
        let full = frame.area();
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let width = full.width.saturating_sub(4).min(60);
        let height = (menu.items.len().clamp(1, MENU_SIZE) + 4) as u16;
        let width = width.max(20);
        let area = Rect {
            x: full.x + (full.width.saturating_sub(width)) / 2,
            y: full.y + full.height.saturating_sub(height) / 3,
            width,
            height: height.min(full.height),
        };
        // Blank the whole band behind the box, so chat text does not crowd its edges.
        frame.render_widget(
            Clear,
            Rect {
                x: full.x,
                y: area.y.saturating_sub(1).max(full.y),
                width: full.width,
                height: (area.height + 2).min(full.height.saturating_sub(area.y.saturating_sub(1) - full.y)),
            },
        );
        let area = Rect { x: area.x, width: area.width, ..area };
        let block = Block::default()
            .title(Line::styled(" Bảng lệnh ", blue.add_modifier(Modifier::BOLD)))
            .title_bottom(Line::styled(" ↑↓ chọn · Enter chạy · Esc đóng ", muted))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(blue)
            .padding(Padding::horizontal(1));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let query = if menu.query.is_empty() {
            Line::styled("Gõ để lọc…", muted)
        } else {
            Line::raw(menu.query.clone())
        };
        let mut lines = vec![query, Line::raw("")];
        lines.extend(menu_lines(menu, MENU_SIZE, blue, muted));
        frame.render_widget(Paragraph::new(lines), inner);
        let x = menu.query.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>() as u16;
        if x < inner.width {
            frame.set_cursor_position((inner.x + x, inner.y));
        }
    }

    fn draw_hints(&self, frame: &mut Frame, area: Rect) {
        let muted = self.style(MUTED);
        let left = if !self.notice.is_empty() {
            Line::styled(format!(" {}", self.notice), muted)
        } else if self.busy {
            Line::styled(" ctrl+c dừng lượt", muted)
        } else {
            Line::raw("")
        };
        let mut right = Vec::new();
        if !self.thinking.is_empty() && self.approval.is_none() {
            right.push(Span::styled("f2 suy luận  ", muted));
        }
        right.push(Span::styled("tab chế độ  ctrl+p lệnh  pgup cuộn ", muted));
        split_line(frame, area, left, Line::from(right));
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let muted = self.style(MUTED);
        let place = if self.branch.is_empty() {
            short_path(&self.workspace)
        } else {
            format!("{}:{}", short_path(&self.workspace), self.branch)
        };
        split_line(
            frame,
            area,
            Line::styled(format!(" {place}"), muted),
            Line::styled(format!("open-harness {} ", env!("CARGO_PKG_VERSION")), muted),
        );
    }

    fn draw_prompt(&self, frame: &mut Frame, area: Rect) {
        if area.height < 2 || area.width < 8 {
            return;
        }
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let accent = if self.build { orange } else { blue };
        // A bar in the mode's colour on the left, OpenCode-style.
        let bar: Vec<Line> = (0..area.height).map(|_| Line::styled("┃", accent)).collect();
        frame.render_widget(Paragraph::new(bar), Rect { width: 1, ..area });
        let inner = Rect {
            x: area.x + 2,
            y: area.y,
            width: area.width.saturating_sub(4),
            height: area.height.saturating_sub(2),
        };
        let attach = !self.files.is_empty();
        let mut lines = Vec::new();
        if attach {
            lines.push(Line::styled(
                format!("@ {}", self.files.iter().map(|path| safe(path)).collect::<Vec<_>>().join(" · ")),
                muted,
            ));
        }
        let rows = usize::from(inner.height).saturating_sub(usize::from(attach)).max(1);
        let width = usize::from(inner.width).max(1);
        let (wrapped, x, y) = wrap_at(&self.prompt, width, self.cursor);
        let top = y.saturating_sub(rows - 1);
        if let Some(secret) = &self.secret {
            let dots = "•".repeat(secret.value.chars().count().min(48));
            lines.push(Line::from(vec![Span::styled(format!("API key {}: ", secret.title), muted), Span::raw(dots)]));
        } else if self.prompt.is_empty() {
            lines.push(Line::styled("Hỏi về mã, gõ @ để đính kèm tệp hoặc / để xem lệnh", muted));
        } else {
            lines.extend(wrapped.into_iter().skip(top).take(rows).map(Line::raw));
        }
        frame.render_widget(Paragraph::new(lines), inner);
        // Build is the agent mode that may change files, so it says so next to its name.
        let (mode, scope, mode_style) = if self.build {
            ("Build", " agent: sửa tệp, chạy kiểm tra · hỏi Y/N trước", orange)
        } else {
            ("Plan", " chỉ đọc", blue)
        };
        let model = if self.model.is_empty() { "Chưa chọn model · /models".to_string() } else { short_model(&self.model) };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(mode, mode_style.add_modifier(Modifier::BOLD)),
                Span::styled(scope, muted),
                Span::styled("  ·  ", muted),
                Span::raw(model),
                if crate::privacy::online(&self.model) {
                    Span::styled("  online · lọc riêng tư", self.style(ORANGE))
                } else {
                    Span::styled("  Ollama", muted)
                },
            ])),
            Rect { y: area.y + area.height - 1, height: 1, ..inner },
        );
        let used = usize::from(attach);
        if self.secret.is_none() && !self.busy && self.menu.as_ref().is_none_or(|m| m.kind != MenuKind::Palette) && x < width && used + y - top < usize::from(inner.height) {
            frame.set_cursor_position((inner.x + x as u16, inner.y + (used + y - top) as u16));
        }
    }

    /// No background fill: the terminal may use a light or a dark theme, and a fixed panel
    /// colour looked heavy on light ones. Bars in the mode's colour carry the structure instead.
    fn panel(&self) -> Style {
        Style::default()
    }
}

fn palette_items(query: &str) -> Vec<Choice> {
    const ITEMS: [(&str, &str); 8] = [
        ("/new", "Phiên mới"),
        ("/sessions", "Mở lại phiên"),
        ("/connect", "Kết nối ChatGPT, OpenCode Zen…"),
        ("/models", "Chọn model"),
        ("/cookbook", "Cookbook · model vừa máy"),
        ("/mode plan", "Chuyển sang Plan · chỉ đọc"),
        ("/mode build", "Chuyển sang Build · sửa và chạy kiểm tra"),
        ("/quit", "Thoát"),
    ];
    let query = query.to_lowercase();
    ITEMS
        .iter()
        .filter(|(id, label)| query.is_empty() || label.to_lowercase().contains(&query) || id.contains(&query))
        .map(|(id, label)| Choice { id: id.to_string(), label: format!("{label:<41}{id:<12}") })
        .collect()
}

/// Logo for the opening screen: mascot and block letters when there is room, plain text otherwise.
fn brand(width: u16, busy: bool, phase: bool, color: bool, blue: Style, muted: Style) -> Vec<Line<'static>> {
    const GLYPHS: [(char, [&str; 3]); 8] = [
        ('O', ["█▀▀█", "█  █", "▀▀▀▀"]),
        ('P', ["█▀▀█", "█▀▀▀", "▀   "]),
        ('E', ["█▀▀▀", "█▀▀ ", "▀▀▀▀"]),
        ('N', ["█▀▀▄", "█  █", "▀  ▀"]),
        ('H', ["█  █", "█▀▀█", "▀  ▀"]),
        ('A', ["█▀▀█", "█▀▀█", "▀  ▀"]),
        ('R', ["█▀▀█", "█▀█▀", "▀ ▀▀"]),
        ('S', ["█▀▀▀", "▀▀▀█", "▀▀▀▀"]),
    ];
    let word = |text: &str, row: usize| {
        text.chars()
            .map(|c| GLYPHS.iter().find(|(g, _)| *g == c).map_or("    ", |(_, rows)| rows[row]))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if width < 60 {
        return vec![Line::from(vec![
            Span::styled("OPEN ", muted.add_modifier(Modifier::BOLD)),
            Span::styled("HARNESS", blue.add_modifier(Modifier::BOLD)),
        ])];
    }
    let mut lines: Vec<Line<'static>> = (0..3)
        .map(|row| Line::from(vec![Span::styled(word("OPEN", row), muted), Span::raw("  "), Span::styled(word("HARNESS", row), blue)]))
        .collect();
    if width >= 80 {
        let pet = mascot::draw(busy, false, phase, color);
        let pet_width = pet.iter().map(Line::width).max().unwrap_or(0);
        // Letters sit level with the mascot's face, one row below its top.
        let offset = usize::from(pet.len() > lines.len());
        let rows = pet.len().max(lines.len() + offset);
        lines = (0..rows)
            .map(|row| {
                let mut spans = pet.get(row).map(|line| line.spans.clone()).unwrap_or_default();
                let used: usize = spans.iter().map(|span| span.width()).sum();
                spans.push(Span::raw(" ".repeat(pet_width - used + 3)));
                match row.checked_sub(offset).and_then(|row| lines.get(row)) {
                    Some(text) => spans.extend(text.spans.clone()),
                    None => spans.push(Span::raw(" ".repeat(55))),
                }
                Line::from(spans)
            })
            .collect();
    }
    lines
}

fn menu_lines(menu: &Menu, size: usize, blue: Style, muted: Style) -> Vec<Line<'static>> {
    if menu.items.is_empty() {
        return vec![Line::styled("Chưa có mục phù hợp", muted)];
    }
    let start = menu.selected.saturating_sub(size - 1);
    menu.items
        .iter()
        .skip(start)
        .take(size)
        .enumerate()
        .map(|(row, item)| {
            let selected = row + start == menu.selected;
            if selected {
                Line::styled(format!(" {} ", item.label), blue.add_modifier(Modifier::REVERSED | Modifier::BOLD))
            } else {
                Line::raw(format!(" {} ", item.label))
            }
        })
        .collect()
}

/// One row with text on the left and right; the right side wins when space is short.
fn split_line(frame: &mut Frame, area: Rect, left: Line<'static>, right: Line<'static>) {
    let right_width = (right.width() as u16).min(area.width);
    frame.render_widget(Paragraph::new(left), Rect { width: area.width.saturating_sub(right_width), ..area });
    frame.render_widget(
        Paragraph::new(right).alignment(Alignment::Right),
        Rect { x: area.x + area.width - right_width, width: right_width, ..area },
    );
}

fn centered(area: Rect, width: u16) -> Rect {
    let width = width.min(area.width);
    Rect { x: area.x + (area.width - width) / 2, width, ..area }
}

/// `C:\Users\me\Documents\proj` → `~\Documents\proj`, keeping the last folders readable.
fn short_path(path: &str) -> String {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    match path.strip_prefix(&home).filter(|_| !home.is_empty()) {
        Some(rest) => format!("~{rest}"),
        None => path.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
/// Display name of a model: `hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M` becomes
/// `Qwen3-VL-8B-Instruct:Q4_K_M`; Ollama library tags such as `qwen3:4b` stay as they are.
fn short_model(model: &str) -> String {
    let (name, tag) = model.split_once(':').map_or((model, None), |(name, tag)| (name, Some(tag)));
    let name = name.rsplit('/').next().unwrap_or(name);
    let name = name.strip_suffix("-GGUF").or_else(|| name.strip_suffix("-gguf")).unwrap_or(name);
    match tag {
        Some(tag) if tag != "latest" => format!("{name}:{tag}"),
        _ => name.to_string(),
    }
}
fn decimal(value: f64) -> String {
    format!("{value:.1}").replace('.', ",")
}

/// How the person's turns are signed in the transcript.
const USER_LABEL: &str = "Bạn";

fn append_transcript(
    rows: &mut Vec<Line<'static>>,
    role: &str,
    model: &str,
    text: &str,
    width: usize,
    blue: Style,
    muted: Style,
    panel: Style,
) {
    match role {
        "activity" => {
            rows.extend(wrap(&format!("› {text}"), width).into_iter().map(|row| Line::styled(format!("  {row}"), muted)));
            return;
        }
        "user" => {
            // The person's turn: a bar in blue and bold text, readable on light and dark themes.
            let _ = panel;
            for line in text.split('\n') {
                for row in wrap(line, width) {
                    rows.push(Line::from(vec![Span::styled("┃ ", blue), Span::styled(row, Style::default().add_modifier(Modifier::BOLD))]));
                }
            }
            // Named like the answer's "▣ model" line, so each turn says who wrote it.
            rows.push(Line::from(vec![Span::styled("┃ ", blue), Span::styled(USER_LABEL, muted)]));
            rows.push(Line::raw(""));
            return;
        }
        "assistant" => {}
        _ => {
            rows.extend(wrap(&format!("• {text}"), width).into_iter().map(|row| Line::styled(format!("  {row}"), muted)));
            rows.push(Line::raw(""));
            return;
        }
    }
    markdown(rows, text, width, blue, muted);
    // `model` is the footer: "model · mode · time" for answers from this window.
    let name = if model.is_empty() { "model" } else { model };
    rows.push(Line::from(vec![Span::styled("  ▣ ", blue), Span::styled(name.to_string(), muted)]));
    rows.push(Line::raw(""));
}

/// Light Markdown for answers: headings, lists, quotes, rules, code blocks and inline
/// `code`, **bold** and [links](url). Markers are dropped; the text keeps its words.
fn markdown(rows: &mut Vec<Line<'static>>, text: &str, width: usize, blue: Style, muted: Style) {
    let code = Style::default().fg(ORANGE);
    let code = if muted == Style::default() { Style::default() } else { code };
    let mut in_code = false;
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            let lang = trimmed.trim_start_matches('`').trim();
            if in_code && !lang.is_empty() {
                rows.push(Line::styled(format!("  ╭ {lang}"), muted));
            }
            continue;
        }
        if in_code {
            for row in wrap(line, width.saturating_sub(2).max(1)) {
                rows.push(Line::from(vec![Span::styled("  │ ", muted), Span::styled(row, code)]));
            }
            continue;
        }
        let indent = line.len() - trimmed.len();
        // Headings: bold, in blue for the top two levels.
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let style = if hashes <= 2 { blue } else { Style::default() }.add_modifier(Modifier::BOLD);
            push_wrapped(rows, "  ", inline(trimmed[hashes..].trim(), style, code, muted), width);
            continue;
        }
        if !trimmed.is_empty() && trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | ' ')) && trimmed.chars().filter(|c| !c.is_whitespace()).count() >= 3 {
            rows.push(Line::styled(format!("  {}", "─".repeat(width.min(40))), muted));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("> ").or_else(|| (trimmed == ">").then_some("")) {
            push_wrapped(rows, "  │ ", inline(rest, muted, code, muted), width.saturating_sub(2));
            continue;
        }
        let pad = " ".repeat(indent.min(8));
        if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).or_else(|| trimmed.strip_prefix("+ ")) {
            let lead = format!("  {pad}• ");
            push_wrapped(rows, &lead, inline(rest, Style::default(), code, muted), width.saturating_sub(lead.chars().count() - 2));
            continue;
        }
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            let lead = format!("  {pad}{} ", &trimmed[..digits + 1]);
            push_wrapped(rows, &lead, inline(&trimmed[digits + 2..], Style::default(), code, muted), width.saturating_sub(lead.chars().count() - 2));
            continue;
        }
        push_wrapped(rows, "  ", inline(line, Style::default(), code, muted), width);
    }
}

/// Inline markers in one line: `code`, **bold**, [text](url).
fn inline(text: &str, base: Style, code: Style, muted: Style) -> Vec<(String, Style)> {
    let mut parts: Vec<(String, Style)> = Vec::new();
    let mut push = |text: &str, style: Style| {
        if text.is_empty() {
            return;
        }
        match parts.last_mut() {
            Some((last, last_style)) if *last_style == style => last.push_str(text),
            _ => parts.push((text.to_string(), style)),
        }
    };
    let mut bold = false;
    let mut rest = text;
    while !rest.is_empty() {
        let style = if bold { base.add_modifier(Modifier::BOLD) } else { base };
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                push(&after[..end], code);
                rest = &after[end + 1..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("**") {
            if bold || after.contains("**") {
                bold = !bold;
                rest = after;
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some((label, tail)) = after.split_once("](") {
                if let Some((url, tail)) = tail.split_once(')') {
                    if !label.contains('[') && !url.contains(' ') {
                        push(label, style.add_modifier(Modifier::UNDERLINED));
                        push(&format!(" ({url})"), muted);
                        rest = tail;
                        continue;
                    }
                }
            }
        }
        let next = rest.char_indices().skip(1).find(|(_, c)| matches!(c, '`' | '*' | '[')).map_or(rest.len(), |(i, _)| i);
        push(&rest[..next], style);
        rest = &rest[next..];
    }
    parts
}

/// Wrap styled text at display columns; every row starts with `lead`, later rows with as many spaces.
fn push_wrapped(rows: &mut Vec<Line<'static>>, lead: &str, parts: Vec<(String, Style)>, width: usize) {
    let width = width.max(1);
    let lead_width: usize = lead.chars().map(|c| c.width().unwrap_or(0)).sum();
    let hang = " ".repeat(lead_width);
    let mut spans = vec![Span::raw(lead.to_string())];
    let mut x = 0;
    for (text, style) in parts {
        let mut piece = String::new();
        for ch in text.chars() {
            let w = ch.width().unwrap_or(0);
            if x > 0 && x + w > width {
                if !piece.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut piece), style));
                }
                rows.push(Line::from(std::mem::replace(&mut spans, vec![Span::raw(hang.clone())])));
                x = 0;
            }
            piece.push(ch);
            x += w;
        }
        if !piece.is_empty() {
            spans.push(Span::styled(piece, style));
        }
    }
    rows.push(Line::from(spans));
}

/// Keep model and tool text from issuing terminal control sequences.
fn safe(text: &str) -> String {
    text.chars()
        .filter_map(|ch| {
            if matches!(ch, '\t' | '\n') || !ch.is_control() {
                Some(ch)
            } else {
                None
            }
        })
        .collect()
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    wrap_at(text, width, usize::MAX).0
}

/// Wrap at display columns, keeping combining marks with their preceding characters.
fn wrap_at(text: &str, width: usize, cursor: usize) -> (Vec<String>, usize, usize) {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    let (mut x, mut y) = (0, 0);
    let (mut cursor_x, mut cursor_y) = (0, 0);
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            if index == cursor {
                (cursor_x, cursor_y) = (x.min(width - 1), y);
            }
            lines.push(String::new());
            x = 0;
            y += 1;
            continue;
        }
        let columns = if ch == '\t' {
            4 - x % 4
        } else {
            ch.width().unwrap_or(0)
        };
        if x > 0 && x + columns > width {
            lines.push(String::new());
            x = 0;
            y += 1;
        }
        if index == cursor {
            (cursor_x, cursor_y) = (x, y);
        }
        let row = lines.last_mut().expect("initial wrap row");
        if ch == '\t' {
            let spaces = (4 - x % 4).min(width);
            row.push_str(&" ".repeat(spaces));
            x += spaces;
        } else {
            row.push(ch);
            x += columns;
        }
    }
    if text.len() == cursor {
        if x >= width {
            lines.push(String::new());
            (cursor_x, cursor_y) = (0, y + 1);
        } else {
            (cursor_x, cursor_y) = (x, y);
        }
    }
    (lines, cursor_x, cursor_y)
}

struct Screen;
impl Screen {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = Self;
        execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
        Ok(guard)
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = terminal::disable_raw_mode();
    }
}

pub async fn run(
    ui: UiState,
    commands: mpsc::Sender<Command>,
    updates: mpsc::Receiver<Update>,
) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "Mở trong terminal tương tác hoặc chạy open-harness run --stdin.",
        ));
    }
    tokio::task::spawn_blocking(move || {
        let _screen = Screen::enter()?;
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        loop_events(ui, commands, updates, terminal)
    })
    .await
    .map_err(io::Error::other)?
}

fn loop_events(
    mut ui: UiState,
    commands: mpsc::Sender<Command>,
    mut updates: mpsc::Receiver<Update>,
    mut terminal: Terminal<CrosstermBackend<Stdout>>,
) -> io::Result<()> {
    // Only the opt-in benchmark records timings. It never writes model or file text.
    let mut timing_log = std::env::var_os("OPEN_HARNESS_TIMING_FILE")
        .and_then(|path| File::options().create(true).append(true).open(path).ok());
    let mut dirty = false;
    let animate = std::env::var_os("OPEN_HARNESS_NO_ANIMATION").is_none();
    let mut next_pose = Instant::now() + MASCOT_INTERVAL;
    let mut next_spin = Instant::now() + SPINNER_INTERVAL;
    ui.tick(&mut terminal)?;
    let mut next_frame = Instant::now() + FRAME_INTERVAL;
    loop {
        ui.find_files(&commands);
        for _ in 0..256 {
            match updates.try_recv() {
                Ok(event) => {
                    ui.update(event);
                    dirty = true;
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        let now = Instant::now();
        if animate && ui.busy && ui.approval.is_none() {
            if now >= next_pose {
                let area = terminal.size()?;
                ui.mascot_phase = !ui.mascot_phase;
                dirty |= mascot::fits(area.width, area.height);
                next_pose = now + MASCOT_INTERVAL;
            }
        } else {
            ui.mascot_phase = false;
            next_pose = now + MASCOT_INTERVAL;
        }
        if animate && ui.busy && ui.approval.is_none() {
            if now >= next_spin {
                ui.spinner = ui.spinner.wrapping_add(1);
                dirty = true;
                next_spin = now + SPINNER_INTERVAL;
            }
        } else {
            next_spin = now + SPINNER_INTERVAL;
        }
        if dirty && now >= next_frame {
            ui.tick(&mut terminal)?;
            let first = ui.first_chunk_at.take_if(|_| {
                !ui.stream.is_empty()
                    || ui
                        .history
                        .last()
                        .is_some_and(|entry| entry.role == "assistant")
            });
            let cancel = ui.cancel_at.take();
            if let Some(file) = &mut timing_log {
                for (label, at) in [("first_chunk_ms", first), ("cancel_ms", cancel)] {
                    if let Some(at) = at {
                        let _ =
                            writeln!(file, "{label} {:.3}", at.elapsed().as_secs_f64() * 1000.0);
                    }
                }
            }
            next_frame = Instant::now() + FRAME_INTERVAL;
            dirty = false;
        }
        let wait = if dirty {
            next_frame.saturating_duration_since(Instant::now())
        } else {
            FRAME_INTERVAL
        };
        if event::poll(wait)? {
            match event::read()? {
                Event::Key(key) => {
                    if !ui.key(key, &commands) {
                        return Ok(());
                    }
                    dirty = true;
                }
                Event::Resize(_, _) => dirty = true,
                Event::Paste(text) if !ui.busy && ui.approval.is_none() => {
                    if let Some(secret) = ui.secret.as_mut() {
                        let room = 400usize.saturating_sub(secret.value.len());
                        secret.value.extend(text.trim().chars().filter(|c| !c.is_control()).take(room));
                    } else {
                        ui.insert(&text);
                        ui.edit_picker();
                    }
                    dirty = true;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn activity_is_separate_from_the_models_answer() {
        let mut ui = UiState::new("repo".into(), "fixture".into(), "test".into(), Vec::new());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ui.update(Update::Busy(true));
        ui.update(Update::Activity("Model đang suy luận".into()));
        ui.update(Update::Thinking("Nội dung thử nghiệm".into()));
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Model đang suy luận"));
        assert!(!render(&terminal).contains("Nội dung thử nghiệm"));
        let (commands, _) = mpsc::channel(1);
        ui.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE), &commands);
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Nội dung thử nghiệm"));
        ui.update(Update::Activity("Đọc main.rs".into()));
        ui.update(Update::Delta("Kết quả".into()));
        ui.update(Update::Done);
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Suy luận · Đọc main.rs"));
        assert_eq!(ui.history.last().unwrap().text, "Kết quả");
    }

    #[test]
    fn waiting_for_the_first_words_names_the_model() {
        let mut ui = UiState::new("repo".into(), "qwen-test".into(), "test".into(), Vec::new());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ui.update(Update::Busy(true));
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("qwen-test đang trả lời… 0 giây"));
        ui.update(Update::Delta("Xin chào".into()));
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("qwen-test"), "The answer is labelled with the model name");
        assert!(!render(&terminal).contains("đang trả lời…"), "The line goes once the answer streams");
        let mut unset = UiState::new("repo".into(), String::new(), "test".into(), Vec::new());
        unset.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Chưa chọn model"));
    }

    #[test]
    fn typing_in_a_picker_goes_to_the_prompt() {
        let mut ui = UiState::new("repo".into(), "m".into(), "one".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        ui.update(Update::Sessions(vec![("a".into(), "one".into()), ("b".into(), "two".into())]));
        ui.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE), &commands);
        assert!(ui.menu.is_none());
        assert_eq!(ui.prompt, "x");
        ui.update(Update::Sessions(vec![("a".into(), "one".into()), ("b".into(), "two".into())]));
        ui.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &commands);
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::SwitchSession(id)) if id == "b"));
    }

    #[test]
    fn opening_screen_centres_brand_and_prompt() {
        let mut ui = UiState::new("repo".into(), "qwen-test".into(), "test".into(), Vec::new());
        ui.set_branch("feat/x");
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("█▀▀█"), "block-letter brand");
        assert!(screen.contains("Plan chỉ đọc  ·  qwen-test"));
        assert!(screen.contains("repo:feat/x"));
        assert!(screen.contains("ctrl+p"));
    }

    #[test]
    fn connect_asks_for_a_key_without_showing_it() {
        let mut ui = UiState::new("repo".into(), "m".into(), "one".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert!(ui.slash(&commands, "/connect"));
        assert!(matches!(rx.try_recv(), Ok(Command::Providers)));
        ui.update(Update::Providers(vec![
            ("chatgpt".into(), "✓ ChatGPT".into(), true),
            ("opencode".into(), "  OpenCode Zen".into(), false),
        ]));
        ui.key(key(KeyCode::Down), &commands);
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::Connect(id)) if id == "opencode"));
        ui.update(Update::AskKey { provider: "opencode".into(), title: "OpenCode Zen".into() });
        for c in "sk-secret-9".chars() {
            ui.key(key(KeyCode::Char(c)), &commands);
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(!screen.contains("sk-secret"), "the key never reaches the screen");
        assert!(screen.contains("•••••••••••"));
        assert!(ui.prompt.is_empty(), "the key never reaches the prompt");
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::ConnectKey { provider, key }) if provider == "opencode" && key == "sk-secret-9"));
        assert!(ui.secret.is_none());

        // A connected provider opens its actions instead of connecting again.
        ui.update(Update::Providers(vec![("chatgpt".into(), "✓ ChatGPT".into(), true)]));
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(ui.menu.as_ref().map(|m| m.kind), Some(MenuKind::ProviderActions)));
        ui.key(key(KeyCode::Down), &commands);
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::ProviderTest(id)) if id == "chatgpt"));
    }

    #[test]
    fn long_model_lists_filter_as_you_type() {
        let mut ui = UiState::new("repo".into(), "m".into(), "one".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        ui.update(Update::Models(vec![
            ("qwen3.5:4b".into(), "Ollama · qwen3.5:4b".into()),
            ("opencode:big-pickle".into(), "OpenCode Zen · Big Pickle · miễn phí".into()),
            ("openrouter:x/coder".into(), "OpenRouter · X Coder".into()),
        ]));
        for c in "zen free".chars().filter(|c| *c != ' ').take(3) {
            ui.key(key(KeyCode::Char(c)), &commands);
        }
        assert_eq!(ui.menu.as_ref().unwrap().items.len(), 1);
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::SetModel(id)) if id == "opencode:big-pickle"));
    }

    #[test]
    fn palette_filters_and_runs_and_tab_switches_mode() {
        let mut ui = UiState::new("repo".into(), "m".into(), "one".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        ui.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL), &commands);
        assert!(matches!(ui.menu.as_ref().map(|m| m.kind), Some(MenuKind::Palette)));
        for c in "chọn model".chars() {
            ui.key(key(KeyCode::Char(c)), &commands);
        }
        assert_eq!(ui.menu.as_ref().unwrap().items.len(), 1);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Bảng lệnh"));
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::Models)));
        assert!(ui.prompt.is_empty(), "palette typing never reaches the prompt");
        ui.key(key(KeyCode::Tab), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::SetBuild(true))));
        assert!(ui.build);
    }

    #[test]
    #[ignore = "prints the screens for a look: cargo test preview -- --ignored --nocapture"]
    fn preview() {
        let mut ui = UiState::new(r"C:\work\Lim-Harness".into(), "hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into(), "hi".into(), Vec::new());
        ui.set_branch("feat/plugin-system");
        ui.color = false;
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        let show = |t: &Terminal<TestBackend>| {
            let b = t.backend().buffer();
            for y in 0..b.area.height {
                let line: String = (0..b.area.width).map(|x| b[(x, y)].symbol().to_string()).collect();
                println!("|{}|", line.trim_end());
            }
            println!("{}", "=".repeat(102));
        };
        ui.tick(&mut terminal).unwrap();
        show(&terminal);
        ui.history.push(Transcript { role: "user".into(), text: "giải thích registry.rs".into() });
        ui.history.push(Transcript { role: "activity".into(), text: "Đọc registry.rs".into() });
        ui.history.push(Transcript { role: "assistant".into(), text: "Tệp này cài và gỡ plugin.
Nó giải nén zip có kiểm tra đường dẫn.".into() });
        ui.busy = true;
        ui.history.push(Transcript { role: "user".into(), text: "còn remove_tree?".into() });
        ui.tick(&mut terminal).unwrap();
        show(&terminal);
        ui.busy = false;
        ui.palette();
        ui.tick(&mut terminal).unwrap();
        show(&terminal);
    }

    /// Cookbook menu with this machine's real data. Needs Ollama:
    /// cargo test cookbook_menu_preview -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "Reads the local machine and Ollama"]
    async fn cookbook_menu_preview() {
        let rows = crate::cookbook::menu_rows(&reqwest::Client::new()).await.unwrap();
        let mut ui = UiState::new("repo".into(), "hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into(), "t".into(), Vec::new());
        ui.history.push(Transcript { role: "user".into(), text: "xin chào".into() });
        ui.update(Update::Cookbook(rows));
        let mut terminal = Terminal::new(TestBackend::new(110, 22)).unwrap();
        ui.tick(&mut terminal).unwrap();
        println!("{}", render(&terminal));
    }

    /// Ctrl+P → Cookbook lists models; Enter asks to load one; progress replaces the
    /// "answering" line and Ctrl+C cancels it.
    #[test]
    fn cookbook_menu_loads_with_progress_and_cancel() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut ui = UiState::new("repo".into(), "qwen3:4b".into(), "t".into(), Vec::new());
        assert!(palette_items("cook").iter().any(|c| c.id == "/cookbook"));
        assert!(ui.slash(&tx, "/cookbook"));
        assert!(matches!(rx.try_recv(), Ok(Command::Cookbook)));
        ui.update(Update::Cookbook(vec![("qwen2.5-coder:7b".into(), "nên dùng qwen2.5-coder:7b 4,7 GB".into())]));
        assert!(matches!(ui.menu.as_ref().map(|m| m.kind), Some(MenuKind::Cookbook)));
        ui.submit(&tx);
        assert!(matches!(rx.try_recv(), Ok(Command::CookbookLoad(id)) if id == "qwen2.5-coder:7b"));
        ui.update(Update::Working("Tải qwen2.5-coder:7b · 45% (2,1/4,7 GB)".into()));
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("Tải qwen2.5-coder:7b · 45%") && !screen.contains("đang trả lời"), "{screen}");
        ui.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), &tx);
        assert!(matches!(rx.try_recv(), Ok(Command::Cancel)));
        ui.update(Update::Done);
        assert!(!ui.busy && ui.working.is_none());
    }

    #[test]
    fn online_models_say_their_text_is_filtered() {
        let mut ui = UiState::new("repo".into(), "gpt-oss:120b-cloud".into(), "t".into(), Vec::new());
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("online · lọc riêng tư"));
        ui.update(Update::Model("qwen3:8b".into()));
        ui.tick(&mut terminal).unwrap();
        assert!(!render(&terminal).contains("online"));
    }

    #[test]
    fn model_names_are_shortened_for_display() {
        assert_eq!(short_model("hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M"), "Qwen3-VL-8B-Instruct:Q4_K_M");
        assert_eq!(short_model("qwen3:4b"), "qwen3:4b");
        assert_eq!(short_model("bge-m3:latest"), "bge-m3");
        assert_eq!(short_model("user/model"), "model");
    }

    /// A finished answer records model, mode and time; Build is named as the agent mode.
    #[test]
    fn finished_answers_show_mode_and_time_and_build_says_agent() {
        let mut ui = UiState::new("repo".into(), "hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into(), "t".into(), Vec::new());
        ui.build = true;
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        ui.update(Update::Busy(true));
        ui.update(Update::Delta("Xong.".into()));
        ui.update(Update::Metrics { context_tokens: 900, tokens_per_sec: 41.27 });
        ui.update(Update::Done);
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("▣ Qwen3-VL-8B-Instruct:Q4_K_M · Build · 0,0 giây · 41,3 tok/s"), "{screen}");
        assert!(screen.contains("Build agent: sửa tệp"), "{screen}");
        assert!(screen.contains("context ≈ 900 token"));
        assert!(!screen.contains("hf.co/"), "long repository names stay out of the chat");
    }

    #[test]
    fn turns_name_their_author() {
        let mut rows = Vec::new();
        append_transcript(&mut rows, "user", "", "xin chào", 40, Style::default(), Style::default(), Style::default());
        append_transcript(&mut rows, "assistant", "qwen3:4b", "Chào bạn!", 40, Style::default(), Style::default(), Style::default());
        let plain: Vec<String> = rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(plain, ["┃ xin chào", "┃ Bạn", "", "  Chào bạn!", "  ▣ qwen3:4b", ""]);
    }

    #[test]
    fn answers_render_light_markdown() {
        let mut rows = Vec::new();
        let text = "### Direct Dependencies\n- `harness-core` (local path: `../crates/harness-core`)\n- **tauri** v2\n1. one\n> note\n---\nSee [docs](https://x.dev).\n```rust\nfn main() {}\n```";
        markdown(&mut rows, text, 60, Style::default(), Style::default());
        let plain: Vec<String> = rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(plain[0], "  Direct Dependencies");
        assert_eq!(plain[1], "  • harness-core (local path: ../crates/harness-core)");
        assert_eq!(plain[2], "  • tauri v2");
        assert_eq!(plain[3], "  1. one");
        assert_eq!(plain[4], "  │ note");
        assert!(plain[5].starts_with("  ───"));
        assert_eq!(plain[6], "  See docs (https://x.dev).");
        assert_eq!(plain[7], "  ╭ rust");
        assert_eq!(plain[8], "  │ fn main() {}");
        assert!(rows[2].spans.iter().any(|s| s.content == "tauri" && s.style.add_modifier.contains(Modifier::BOLD)));
        // A long bullet wraps under its text, not under the bullet.
        let mut rows = Vec::new();
        markdown(&mut rows, "- aaaa bbbb cccc", 10, Style::default(), Style::default());
        let plain: Vec<String> = rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(plain, ["  • aaaa bbb", "    b cccc"]);
    }

    fn render(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    }

    #[test]
    fn approval_and_vietnamese_survive_resize_and_no_color() {
        let mut ui = UiState::new(
            "repo".into(),
            "model".into(),
            "Phiên mới".into(),
            Vec::new(),
        );
        ui.color = false;
        ui.update(Update::Approval {
            title: "Sửa mã nguồn".into(),
            detail: format!("+{}\n-Dòng cũ", "nội dung ".repeat(30)),
        });
        for width in [80, 120] {
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            ui.show_approval = true;
            ui.tick(&mut terminal).unwrap();
            let content = render(&terminal);
            assert!(content.contains("Sửa mã nguồn"));
            assert!(content.contains("Dòng cũ"));
            assert!(content.contains("Y cho phép"));
        }
    }

    #[test]
    fn approval_requires_an_explicit_key_and_cancel_keeps_the_stream() {
        let mut ui = UiState::new(
            "repo".into(),
            "model".into(),
            "Phiên mới".into(),
            Vec::new(),
        );
        let (tx, mut rx) = mpsc::channel(5);
        ui.update(Update::Busy(true));
        ui.update(Update::Delta("Một phần".into()));
        ui.update(Update::Approval {
            title: "Sửa".into(),
            detail: "diff".into(),
        });
        ui.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE), &tx);
        assert!(rx.try_recv().is_err());
        ui.tick(&mut Terminal::new(TestBackend::new(80, 24)).unwrap())
            .unwrap();
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &tx);
        assert!(rx.try_recv().is_err());
        ui.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE), &tx);
        assert!(matches!(rx.try_recv(), Ok(Command::Approve(false))));
        ui.key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(Command::Cancel)));
        ui.update(Update::Done);
        assert!(ui.history.iter().any(|entry| entry.text == "Một phần"));
    }

    #[test]
    fn wrapping_preserves_unicode_and_removes_terminal_controls() {
        assert_eq!(wrap("界́c", 2), ["界́", "c"]);
        assert_eq!(safe("a\u{1b}\r\nb"), "a\nb");
    }

    #[test]
    fn exact_slash_command_wins_over_its_longer_prefix_match() {
        let mut ui = UiState::new(
            "repo".into(),
            "model".into(),
            "Phiên mới".into(),
            Vec::new(),
        );
        let (tx, mut rx) = mpsc::channel(5);
        ui.insert("/mode");
        ui.edit_picker();
        ui.submit(&tx);
        assert!(matches!(
            ui.menu.as_ref().map(|menu| menu.kind),
            Some(MenuKind::Modes)
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn approval_scroll_can_reach_the_last_changed_line() {
        let mut ui = UiState::new(
            "repo".into(),
            "model".into(),
            "Phiên mới".into(),
            Vec::new(),
        );
        let detail = (1..=80)
            .map(|line| format!("+ Dòng thay đổi {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        ui.update(Update::Approval {
            title: "Sửa mã".into(),
            detail,
        });
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Dòng thay đổi 1"));
        ui.move_scroll(isize::MAX);
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("Dòng thay đổi 80"));
    }
}
