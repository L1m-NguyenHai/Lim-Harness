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

use crate::store::Entry;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

mod mascot;

const FRAME_INTERVAL: Duration = Duration::from_millis(34);
const MASCOT_INTERVAL: Duration = Duration::from_millis(240);
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_INTERVAL: Duration = Duration::from_millis(100);
// Mid-tone colours: readable on dark and on light terminals alike. Body text keeps the
// terminal's own foreground; colour marks structure only.
const BLUE: Color = Color::Rgb(58, 130, 246);
const ORANGE: Color = Color::Rgb(222, 116, 38);
const MUTED: Color = Color::Rgb(128, 134, 145);
const GREEN: Color = Color::Rgb(38, 158, 64);
const RED: Color = Color::Rgb(214, 56, 52);
const TEAL: Color = Color::Rgb(18, 146, 150);

/// Background of the screen: the terminal's own, or one the CLI paints (`/theme`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Auto,
    Dark,
    Light,
}

impl Theme {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "auto" | "terminal" => Some(Self::Auto),
            "dark" | "tối" | "toi" => Some(Self::Dark),
            "light" | "sáng" | "sang" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// (background, text) the CLI paints; None leaves the terminal's.
    fn paint(self) -> Option<(Color, Color)> {
        match self {
            Self::Auto => None,
            Self::Dark => Some((Color::Rgb(12, 12, 12), Color::Rgb(212, 212, 212))),
            Self::Light => Some((Color::Rgb(255, 255, 255), Color::Rgb(31, 31, 31))),
        }
    }
}
const MENU_SIZE: usize = 7;

/// How a piece of a panel row is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Bold,
    Muted,
    Green,
    Orange,
    Red,
}

/// One row of a panel (`/memory`, `/privacy`) printed in the chat.
pub type Row = Vec<(Tone, String)>;

const SLASH: [(&str, &str); 13] = [
    ("/new", "Tạo phiên"),
    ("/sessions", "Mở lại phiên"),
    ("/connect", "Kết nối ChatGPT, OpenCode Zen, OpenRouter…"),
    ("/models", "Chọn model (Ollama và nhà cung cấp đã kết nối)"),
    ("/cookbook", "Gợi ý model vừa máy, tải và dùng"),
    ("/memory", "Xem hoặc thu hồi ghi nhớ"),
    ("/privacy", "Xem những gì đã rời máy, bật chỉ chạy trên máy"),
    ("/rules", "Xem AGENTS.md của dự án, cho dùng hoặc bỏ"),
    ("/project", "Xem agent và skill của dự án, cho dùng hoặc bỏ"),
    ("/agent", "Chọn agent của dự án"),
    ("/mode", "Đổi chế độ Plan / Build"),
    ("/plugins", "Thêm, bật/tắt hoặc gỡ plugin"),
    ("/theme", "Nền tối, sáng hoặc theo terminal"),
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
    /// `/<plugin>bot`, e.g. `/discordbot`: start or stop a plugin's background part.
    Listener(String),
    /// `/plugins`: list installed and installable plugins.
    Plugins,
    /// "enable", "disable", "remove" or "install" (a bundled plugin) for a plugin id.
    PluginAction { id: String, action: String },
    /// `/plugins install PATH`: a .zip or folder.
    PluginInstall(String),
    /// `/memory`, or one memory with `/memory show ID`.
    Memory(Option<String>),
    /// `/memory forget ID`: ask first, then `MemoryForget`.
    MemoryAsk(String),
    MemoryForget(String),
    /// `/privacy`, after switching local-only when a value is given.
    Privacy(Option<bool>),
    /// `/rules`: print the project's AGENTS.md, after allowing or refusing it when a value is given.
    Rules(Option<bool>),
    /// `/project`: the same for the project's agents and skills.
    Project(Option<bool>),
    /// `/agent`: list the project's agents, or pick one ("off": none).
    Agent(Option<String>),
    /// `/theme`: keep the chosen background ("auto", "dark", "light").
    SetTheme(String),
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
        history: Vec<Entry>,
    },
    /// The app added to the open session: the whole conversation again.
    History(Vec<Entry>),
    /// A command's result, printed in the chat.
    Panel { command: String, rows: Vec<Row> },
    /// Confirm retracting one memory.
    AskForget { id: String, title: String },
    Sessions(Vec<(String, String)>),
    /// Model picker rows: (model id, label).
    Models(Vec<(String, String)>),
    /// `/connect` rows: (provider id, label, connected).
    Providers(Vec<(String, String, bool)>),
    /// Ask for a provider's API key in the hidden prompt.
    AskKey { provider: String, title: String, server: bool },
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
    /// The running plugin listener for the status line, e.g. "Discord đang chạy · bot"; None when off.
    Bot(Option<String>),
    /// Enabled plugins with a background part: (plugin id, name). Each gives `/<id>bot`.
    Listeners(Vec<(String, String)>),
    /// `/plugins` rows: (plugin id, label, state: "on", "off" or "available").
    Plugins(Vec<(String, String, String)>),
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuKind {
    Slash,
    Files,
    Sessions,
    Models,
    Modes,
    /// `/theme`: dark, light or the terminal's.
    Themes,
    /// `/plugins`: installed and installable plugins.
    Plugins,
    /// What to do with one plugin.
    PluginActions,
    Cookbook,
    /// `/connect`: providers.
    Providers,
    /// What to do with a connected provider.
    ProviderActions,
    /// `/memory forget ID`: keep or retract.
    Forget,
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
    /// What is typed is an address, then the key if the server wants one.
    server: bool,
}

struct Approval {
    title: String,
    detail: String,
}

#[derive(Default)]
struct Transcript {
    role: String,
    text: String,
    /// A turn answered by an online model: its question gets a dashed bar.
    online: bool,
    /// Rows of a "panel" entry; `text` is the command.
    rows: Vec<Row>,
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
    /// The Discord bot running in the background, e.g. "đang chạy · NguyenHai-Dev".
    bot: Option<String>,
    theme: Theme,
    /// Plugins whose background part can be started here: (id, name).
    listeners: Vec<(String, String)>,
    /// Plugin states from the last `/plugins` list, by id.
    plugin_states: std::collections::HashMap<String, String>,
}

impl UiState {
    pub fn new(
        workspace: String,
        model: String,
        title: String,
        history: Vec<Entry>,
    ) -> Self {
        let mut ui = Self {
            workspace: safe(&workspace),
            branch: String::new(),
            model: safe(&model),
            title: safe(&title),
            history: Vec::new(),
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
            bot: None,
            theme: Theme::Auto,
            listeners: Vec::new(),
            plugin_states: Default::default(),
            spinner: 0,
            first_chunk_at: None,
            cancel_at: None,
            turn_started: None,
            working: None,
            secret: None,
            connected: Default::default(),
            answer_meta: std::collections::HashMap::new(),
        };
        ui.load(history);
        ui
    }

    /// Shows a stored conversation: questions, the steps of each answer, answers and who gave them.
    pub fn load(&mut self, entries: Vec<Entry>) {
        self.history.clear();
        self.answer_meta.clear();
        self.wrapped.clear();
        self.wrapped_count = 0;
        self.scroll = None;
        for entry in entries {
            let text = safe(&entry.text);
            if entry.role == "user" {
                self.history.push(Transcript { role: entry.role, text: question(&text), ..Default::default() });
                continue;
            }
            if !entry.model.is_empty() && crate::privacy::online(&entry.model) {
                if let Some(asked) = self.history.last_mut().filter(|last| last.role == "user") {
                    asked.online = true;
                }
            }
            if !entry.steps.is_empty() {
                let steps: Vec<_> = entry.steps.iter().map(|step| safe(step).replace(['\n', '\t'], " ")).collect();
                self.history.push(Transcript { role: "activity".into(), text: steps.join("\n"), ..Default::default() });
            }
            let mut meta = Vec::new();
            if !entry.model.is_empty() {
                meta.push(short_model(&safe(&entry.model)));
                meta.extend((!entry.mode.is_empty()).then(|| safe(&entry.mode)));
                meta.extend(entry.seconds.filter(|s| *s > 0.0).map(|s| format!("{} giây", decimal(s))));
                meta.extend(entry.tokens_per_sec.filter(|s| *s > 0.0).map(|s| format!("{} tok/s", decimal(s))));
            }
            self.answer_meta.insert(self.history.len(), meta.join(" · "));
            self.history.push(Transcript { role: entry.role, text, ..Default::default() });
        }
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Paints the theme's background and text colour over `area` (nothing for the terminal's).
    fn paint(&self, frame: &mut Frame, area: Rect) {
        if let (true, Some((bg, fg))) = (self.color, self.theme.paint()) {
            frame.buffer_mut().set_style(area, Style::default().bg(bg).fg(fg));
        }
    }

    fn choose_theme(&mut self, commands: &mpsc::Sender<Command>, theme: Theme) -> bool {
        self.theme = theme;
        self.notice = match theme {
            Theme::Auto => "Nền theo terminal.",
            Theme::Dark => "Đã chuyển sang nền tối.",
            Theme::Light => "Đã chuyển sang nền sáng.",
        }
        .into();
        self.dispatch(commands, Command::SetTheme(theme.id().into()))
    }

    pub fn set_branch(&mut self, branch: &str) {
        self.branch = safe(branch.trim());
    }

    fn palette(&mut self) {
        let mut menu = Menu::new(MenuKind::Palette, String::new(), Vec::new());
        menu.items = palette_items("", &self.listeners);
        self.menu = Some(menu);
    }

    /// The fixed commands, then `/<id>bot` for each plugin with a background part.
    fn slash_commands(&self) -> Vec<(String, String)> {
        let mut list: Vec<(String, String)> = SLASH.iter().map(|(id, title)| (id.to_string(), title.to_string())).collect();
        list.extend(self.listeners.iter().map(|(id, name)| (format!("/{id}bot"), format!("Bật/tắt bot {name} chạy nền"))));
        list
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
                    if self.activity.len() == 40 {
                        self.activity.remove(0);
                    }
                    self.activity.push(label);
                }
            }
            Update::Notice(value) => self.notice = safe(&value),
            Update::Bot(state) => self.bot = state.map(|s| safe(&s)),
            Update::Listeners(list) => self.listeners = list.into_iter().map(|(id, name)| (id, safe(&name))).collect(),
            Update::Plugins(rows) => {
                self.plugin_states = rows.iter().map(|(id, _, state)| (id.clone(), state.clone())).collect();
                let items = rows.into_iter().map(|(id, label, _)| Choice { label: safe(&label), id }).collect();
                self.notice.clear();
                self.menu = Some(Menu::filtered(MenuKind::Plugins, items));
            }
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
                self.load(history);
                self.stream.clear();
                self.activity.clear();
                self.thinking.clear();
                self.files.clear();
                self.menu = None;
                self.approval = None;
            }
            // A question already on its way is on screen but not stored yet; its turn catches up.
            Update::History(entries) => {
                if !self.busy {
                    self.load(entries);
                }
            }
            Update::Panel { command, rows } => {
                self.notice.clear();
                let rows = rows.into_iter().map(|row| row.into_iter().map(|(tone, text)| (tone, safe(&text))).collect()).collect();
                self.history.push(Transcript { role: "panel".into(), text: safe(&command), rows, ..Default::default() });
                self.scroll = None;
            }
            Update::AskForget { id, title } => {
                let title = fit(&safe(&title), 60);
                self.menu = Some(Menu::new(
                    MenuKind::Forget,
                    String::new(),
                    vec![Choice { id: String::new(), label: "Giữ lại".into() }, Choice { id, label: format!("Thu hồi · {title}") }],
                ));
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
            Update::AskKey { provider, title, server } => {
                self.menu = None;
                self.notice = if server {
                    "Gõ địa chỉ, ví dụ http://127.0.0.1:8000/v1 · thêm dấu cách và API key nếu máy chủ cần · Enter · Esc huỷ".into()
                } else {
                    "Dán hoặc gõ API key rồi Enter · Esc huỷ · key không hiện trên màn hình".into()
                };
                self.secret = Some(Secret { provider, title: safe(&title), value: String::new(), server });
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
            Update::Model(model) => {
                self.model = safe(&model);
                // The first question picked the model: mark where its answer comes from.
                if self.busy && self.stream.is_empty() {
                    let online = crate::privacy::online(&self.model);
                    if let Some(asked) = self.history.last_mut().filter(|last| last.role == "user") {
                        asked.online = online;
                    }
                    self.wrapped.clear();
                    self.wrapped_count = 0;
                }
            }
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
                            if label == crate::engine::THINKING {
                                "Suy luận".into()
                            } else {
                                label
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.history.push(Transcript { role: "activity".into(), text, ..Default::default() });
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
                        ..Default::default()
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
            let items = self
                .slash_commands()
                .into_iter()
                .filter(|(id, _)| id.starts_with(&self.prompt))
                .map(|(id, title)| Choice { label: format!("{id:<11} {title}"), id })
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
            "/memory" => self.dispatch(commands, Command::Memory(None)),
            other if other.starts_with("/memory ") => {
                let mut words = other.split_whitespace().skip(1);
                match (words.next(), words.next(), words.next()) {
                    (Some("list"), None, _) => self.dispatch(commands, Command::Memory(None)),
                    (Some("show"), Some(id), None) => self.dispatch(commands, Command::Memory(Some(id.into()))),
                    (Some("forget"), Some(id), None) => self.dispatch(commands, Command::MemoryAsk(id.into())),
                    _ => {
                        self.notice = "Dùng /memory, /memory show ID hoặc /memory forget ID.".into();
                        false
                    }
                }
            }
            "/rules" => self.dispatch(commands, Command::Rules(None)),
            "/rules on" => self.dispatch(commands, Command::Rules(Some(true))),
            "/rules off" => self.dispatch(commands, Command::Rules(Some(false))),
            other if other.starts_with("/rules ") => {
                self.notice = "Dùng /rules, /rules on hoặc /rules off.".into();
                false
            }
            "/project" => self.dispatch(commands, Command::Project(None)),
            "/project on" => self.dispatch(commands, Command::Project(Some(true))),
            "/project off" => self.dispatch(commands, Command::Project(Some(false))),
            other if other.starts_with("/project ") => {
                self.notice = "Dùng /project, /project on hoặc /project off.".into();
                false
            }
            "/agent" => self.dispatch(commands, Command::Agent(None)),
            other if other.starts_with("/agent ") => self.dispatch(commands, Command::Agent(Some(other["/agent ".len()..].trim().into()))),
            "/privacy" => self.dispatch(commands, Command::Privacy(None)),
            "/privacy local-only on" => self.dispatch(commands, Command::Privacy(Some(true))),
            "/privacy local-only off" => self.dispatch(commands, Command::Privacy(Some(false))),
            other if other.starts_with("/privacy ") => {
                self.notice = "Dùng /privacy hoặc /privacy local-only on|off.".into();
                false
            }
            "/plugins" => {
                self.notice = "Đang đọc danh sách plugin…".into();
                self.dispatch(commands, Command::Plugins)
            }
            other if other.starts_with("/plugins install ") => {
                let path = other["/plugins install ".len()..].trim().trim_matches('"').to_string();
                self.notice = "Đang cài plugin…".into();
                self.dispatch(commands, Command::PluginInstall(path))
            }
            other if other.len() > 4 && other.ends_with("bot") && self.listeners.iter().any(|(id, _)| other == format!("/{id}bot")) => {
                let id = other[1..other.len() - 3].to_string();
                self.dispatch(commands, Command::Listener(id))
            }
            "/discordbot" => {
                self.notice = "Chưa có plugin Discord. Thêm bằng /plugins rồi gõ lại /discordbot.".into();
                false
            }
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
            "/theme" => {
                let current = self.theme;
                let mut menu = Menu::new(
                    MenuKind::Themes,
                    String::new(),
                    [(Theme::Dark, "Tối   · nền đen, chữ sáng"), (Theme::Light, "Sáng  · nền trắng, chữ tối"), (Theme::Auto, "Theo terminal · không tô nền")]
                        .into_iter()
                        .map(|(theme, label)| Choice { id: theme.id().into(), label: if theme == current { format!("{label}  ✓") } else { label.into() } })
                        .collect(),
                );
                menu.selected = [Theme::Dark, Theme::Light, Theme::Auto].iter().position(|t| *t == current).unwrap_or(0);
                self.menu = Some(menu);
                true
            }
            other if other.starts_with("/theme ") => match Theme::parse(&other["/theme ".len()..]) {
                Some(theme) => self.choose_theme(commands, theme),
                None => {
                    self.notice = "Dùng /theme dark, /theme light hoặc /theme auto.".into();
                    false
                }
            },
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
                MenuKind::Forget => {
                    if !id.is_empty() {
                        self.dispatch(commands, Command::MemoryForget(id));
                    }
                }
                MenuKind::Plugins => {
                    let name = self.menu_label_of(&id);
                    let name = name.trim_start_matches(['✓', '○', '+', ' ']).split(" · ").next().unwrap_or(&id).trim().to_string();
                    let actions: &[(&str, &str)] = match self.plugin_states.get(&id).map(String::as_str) {
                        Some("on") => &[("disable", "Tắt"), ("remove", "Gỡ (xoá cả cài đặt và token đã lưu)")],
                        Some("off") => &[("enable", "Bật"), ("remove", "Gỡ (xoá cả cài đặt và token đã lưu)")],
                        _ => &[("install", "Cài")],
                    };
                    let items = actions.iter().map(|(action, label)| Choice { id: format!("{action}:{id}"), label: format!("{label} · {name}") }).collect();
                    self.menu = Some(Menu::new(MenuKind::PluginActions, String::new(), items));
                }
                MenuKind::PluginActions => {
                    let (action, plugin) = id.split_once(':').unwrap_or(("", ""));
                    self.notice = "Đang cập nhật plugin…".into();
                    self.dispatch(commands, Command::PluginAction { id: plugin.to_string(), action: action.to_string() });
                }
                MenuKind::Themes => {
                    if let Some(theme) = Theme::parse(&id) {
                        self.choose_theme(commands, theme);
                    }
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
                online: crate::privacy::online(&self.model),
                ..Default::default()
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
                                ..Default::default()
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
                    self.notice = "Đã huỷ kết nối.".into();
                }
                KeyCode::Enter => {
                    if let Some(secret) = self.secret.take() {
                        self.notice = "Đang kiểm tra kết nối…".into();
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
                menu.items = palette_items(&menu.query, &self.listeners);
                menu.selected = 0;
                return true;
            }
        }
        if let Some(menu) = self.menu.as_mut().filter(|m| matches!(m.kind, MenuKind::Models | MenuKind::Providers | MenuKind::Plugins)) {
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
                    MenuKind::Sessions | MenuKind::Modes | MenuKind::ProviderActions | MenuKind::Forget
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
        self.paint(frame, full);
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
        // A rounded box (text + 2 borders) and the status row under it.
        let prompt_rows = if self.approval.is_some() {
            1
        } else {
            (text_rows + 3 + usize::from(!self.files.is_empty())) as u16
        };
        let menu_rows = if self.menu.as_ref().is_some_and(|m| m.kind != MenuKind::Palette) && full.height >= 12 {
            (self.menu.as_ref().map_or(0, |m| m.items.len()).clamp(1, MENU_SIZE) + 2) as u16
        } else {
            0
        };

        if home {
            self.draw_home(frame, prompt_rows, menu_rows, prompt_width);
        } else {
            // Header and its rule, the chat, an open menu, one row of notices and key hints, then
            // the prompt box with its status row. The mascot sits on the box's right edge.
            let areas = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(menu_rows),
                    Constraint::Length(1),
                    Constraint::Length(prompt_rows),
                ])
                .split(full);
            self.draw_header(frame, areas[0]);
            frame.render_widget(Paragraph::new(Line::styled("─".repeat(usize::from(full.width)), muted)), areas[1]);
            let pet = mascot::fits(full.width, full.height);
            let side = if pet { mascot::WIDTH + 2 } else { 0 };
            let chat = Rect { x: areas[2].x + 1, width: areas[2].width.saturating_sub(2 + side), ..areas[2] };
            self.draw_transcript(frame, chat);
            if menu_rows > 0 {
                self.draw_menu(frame, Rect { width: areas[3].width.saturating_sub(side), ..areas[3] });
            }
            self.draw_hints(frame, Rect { width: areas[4].width.saturating_sub(side), ..areas[4] });
            if pet {
                let lines = mascot::draw(self.busy, self.approval.is_some(), self.mascot_phase, self.color);
                let height = lines.len() as u16;
                let area = Rect { x: full.width - side, y: areas[5].y.saturating_sub(height), width: mascot::WIDTH, height };
                frame.render_widget(Paragraph::new(lines), area);
            }
            if self.approval.is_some() {
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" ▌ ", orange),
                        Span::styled("Y", orange.add_modifier(Modifier::BOLD)),
                        Span::raw(" duyệt   "),
                        Span::styled("N", orange.add_modifier(Modifier::BOLD)),
                        Span::raw(" từ chối   "),
                        Span::styled("PgUp/PgDn xem hết thay đổi", muted),
                    ])),
                    areas[5],
                );
                self.approval_visible = areas[5].height > 0;
            } else {
                self.draw_prompt(frame, areas[5], true);
            }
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
        const TRY: [(&str, &str); 3] = [
            ("/sessions", "mở lại phiên, cả phiên từ app"),
            ("/cookbook", "xem model vừa máy"),
            ("/privacy", "xem những gì đã rời máy"),
        ];
        let below = if menu_rows > 0 { menu_rows } else if full.height >= 22 { 1 + TRY.len() as u16 } else { 0 };
        let block = brand_rows + 2 + prompt_rows + 2 + below;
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
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .split(column);
        frame.render_widget(Paragraph::new(brand).alignment(Alignment::Center), parts[0]);
        self.draw_prompt(frame, parts[2], false);
        if menu_rows > 0 {
            let menu_area = Rect { height: menu_rows.min(parts[5].height), ..parts[5] };
            self.draw_menu(frame, menu_area);
        } else {
            let key = |k: &'static str| Span::styled(k, blue.add_modifier(Modifier::BOLD));
            let say = |t: &'static str| Span::styled(t, muted);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    key("@"), say(" đính kèm tệp    "), key("/"), say(" lệnh    "),
                    key("tab"), say(" Plan/Build    "), key("ctrl+p"), say(" bảng lệnh"),
                ]))
                .alignment(Alignment::Center),
                parts[4],
            );
            if below > 0 && parts[5].height >= below {
                let rows: Vec<Line> = TRY
                    .iter()
                    .map(|(command, what)| Line::from(vec![Span::styled(format!("{command:<12}"), blue), Span::styled(*what, muted)]))
                    .collect();
                let area = Rect { y: parts[5].y + 1, height: TRY.len() as u16, ..parts[5] };
                frame.render_widget(Paragraph::new(rows), centered(area, 42));
            }
        }
        self.page = 1;
        self.max_top = 0;
        self.last_top = 0;
        self.draw_hints(frame, rows[3]);
        self.draw_footer(frame, rows[4]);
    }

    /// "◆ Open Harness  title" on the left; where and on which branch on the right.
    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let mut right = Vec::new();
        if self.context_tokens > 0 {
            right.push(Span::styled(format!("≈ {} token  ·  ", thousands(self.context_tokens)), muted));
        }
        let place = short_path(&self.workspace);
        let place = place.rsplit(['\\', '/']).next().unwrap_or(&place).to_string();
        right.push(Span::styled(place, muted));
        if !self.branch.is_empty() {
            right.push(Span::styled(format!("  ⎇ {}", self.branch), muted));
        }
        right.push(Span::raw(" "));
        let right = Line::from(right);
        let room = usize::from(area.width).saturating_sub(right.width() + 18);
        split_line(
            frame,
            area,
            Line::from(vec![
                Span::styled(" ◆ ", blue),
                Span::styled("Open Harness", Style::default().add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {}", fit(&self.title, room)), muted),
            ]),
            right,
        );
    }

    fn draw_transcript(&mut self, frame: &mut Frame, area: Rect) {
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let panel = self.panel();
        let wrap_width = usize::from(area.width.saturating_sub(3)).max(1);
        if self.wrap_width != wrap_width {
            self.wrapped.clear();
            self.wrapped_count = 0;
            self.wrap_width = wrap_width;
        }
        for (index, entry) in self.history.iter().enumerate().skip(self.wrapped_count) {
            let footer = self.answer_meta.get(&index).cloned().unwrap_or_else(|| short_model(&self.model));
            match entry.role.as_str() {
                "panel" => {
                    self.wrapped.push(Line::from(vec![Span::styled("› ", blue), Span::styled(entry.text.clone(), Style::default().add_modifier(Modifier::BOLD))]));
                    self.wrapped.push(Line::raw(""));
                    for row in &entry.rows {
                        let parts = row.iter().map(|(tone, text)| (text.clone(), tone_style(*tone, self.color))).collect();
                        push_wrapped(&mut self.wrapped, "  ", parts, wrap_width);
                    }
                    self.wrapped.push(Line::raw(""));
                }
                role => {
                    let role = if role == "user" && entry.online { "user-online" } else { role };
                    append_transcript(&mut self.wrapped, role, &footer, &entry.text, wrap_width, blue, muted, panel);
                }
            }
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
                Span::styled(format!("  {} ", self.spinner_frame()), blue),
                Span::raw(working.clone()),
                Span::styled(format!(" · {seconds} giây"), muted),
            ]));
        } else if self.busy && self.approval.is_none() && self.stream.is_empty() {
            let doing = if self.thinking.is_empty() { "đang trả lời…" } else { "đang suy nghĩ…" };
            let seconds = self.turn_started.map_or(0, |started| started.elapsed().as_secs());
            live.push(Line::from(vec![
                Span::styled(format!("  {} ", self.spinner_frame()), blue),
                Span::styled(short_model(&self.model), Style::default().add_modifier(Modifier::BOLD)),
                Span::styled(format!(" {doing} {seconds} giây"), muted),
            ]));
        }
        if !self.stream.is_empty() {
            append_transcript(&mut live, "assistant", &format!("{} · đang viết…", short_model(&self.model)), &self.stream, wrap_width, blue, muted, panel);
        }
        let approval_top = self.wrapped.len() + live.len();
        if let Some(approval) = &self.approval {
            let (green, red) = (self.style(GREEN), self.style(RED));
            for line in wrap(&approval.title, wrap_width.saturating_sub(2)) {
                live.push(Line::from(vec![Span::styled("▌ ", orange), Span::styled(line, Style::default().add_modifier(Modifier::BOLD))]));
            }
            for line in approval.detail.split('\n') {
                let style = if line.starts_with('+') {
                    green
                } else if line.starts_with('-') {
                    red
                } else if line.starts_with("@@") {
                    muted
                } else {
                    Style::default()
                };
                live.extend(wrap(line, wrap_width.saturating_sub(2)).into_iter().map(|text| Line::from(vec![Span::styled("▌ ", orange), Span::styled(text, style)])));
            }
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
            MenuKind::Themes => "Nền · ↑↓ chọn · Enter dùng · Esc đóng",
            MenuKind::Plugins => "Plugin · gõ để lọc · Enter chọn · /plugins install ĐƯỜNG_DẪN để cài từ .zip",
            MenuKind::PluginActions => "Plugin · Enter làm · Esc đóng",
            MenuKind::Forget => "Thu hồi ghi nhớ? · Enter chọn · Esc giữ lại",
            MenuKind::Palette => "Bảng lệnh",
        };
        let title = if menu.query.is_empty() || !matches!(menu.kind, MenuKind::Models | MenuKind::Providers | MenuKind::Plugins) {
            help.to_string()
        } else {
            format!("{help} · lọc: {} ({})", menu.query, menu.items.len())
        };
        let (name, rest) = title.split_once(" · ").unwrap_or((title.as_str(), ""));
        let mut block = Block::default()
            .title(Line::styled(format!(" {name} "), blue.add_modifier(Modifier::BOLD)))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(muted);
        if !rest.is_empty() {
            block = block.title_bottom(Line::styled(format!(" {rest} "), muted));
        }
        frame.render_widget(Paragraph::new(menu_lines(menu, MENU_SIZE, blue, muted)).block(block), area);
    }

    /// Ctrl+P: a box in the middle of the screen; typing filters the commands.
    fn draw_palette(&self, frame: &mut Frame) {
        let Some(menu) = &self.menu else { return };
        let full = frame.area();
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let width = full.width.saturating_sub(4).min(64);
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
        self.paint(frame, Rect { x: full.x, y: area.y.saturating_sub(1).max(full.y), width: full.width, height: (area.height + 2).min(full.height.saturating_sub(area.y.saturating_sub(1) - full.y)) });
        let area = Rect { x: area.x, width: area.width, ..area };
        let block = Block::default()
            .title(Line::styled(" Bảng lệnh ", blue.add_modifier(Modifier::BOLD)))
            .title_bottom(Line::styled(" ↑↓ chọn · Enter chạy · Esc đóng ", muted))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(muted)
            .padding(Padding::horizontal(1));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let query = if menu.query.is_empty() {
            Line::from(vec![Span::styled("› ", blue), Span::styled("Gõ để lọc…", muted)])
        } else {
            Line::from(vec![Span::styled("› ", blue), Span::raw(menu.query.clone())])
        };
        let mut lines = vec![query, Line::styled("─".repeat(usize::from(inner.width)), muted)];
        lines.extend(menu_lines(menu, MENU_SIZE, blue, muted));
        frame.render_widget(Paragraph::new(lines), inner);
        let x = 2 + menu.query.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>() as u16;
        if x < inner.width {
            frame.set_cursor_position((inner.x + x, inner.y));
        }
    }

    /// The notice (or "ctrl+c" while busy) on the left, key hints on the right. A long notice
    /// is cut with "…" and keeps a gap before the hints; when both do not fit, the hints go.
    fn draw_hints(&self, frame: &mut Frame, area: Rect) {
        let muted = self.style(MUTED);
        let mut keys = String::new();
        if !self.thinking.is_empty() && self.approval.is_none() {
            keys.push_str("f2 suy luận · ");
        }
        // The opening screen lists its keys under the prompt, and an approval has its own.
        if self.approval.is_none() && !(self.history.is_empty() && !self.busy) {
            keys.push_str("tab chế độ · ctrl+p lệnh ");
        }
        let width = usize::from(area.width);
        let (tag, text, style) = if !self.notice.is_empty() {
            // Plugin log lines ("Bot Discord: …") get a marker of their own.
            let tagged = self.notice.strip_prefix("Bot ").and_then(|rest| rest.split_once(": ")).filter(|(name, _)| name.chars().count() <= 24);
            let (tag, text) = match tagged {
                Some((name, rest)) => (format!("◆ {name}  "), rest),
                None => (String::new(), self.notice.as_str()),
            };
            let lower = text.to_lowercase();
            let problem = ["lỗi", "không ", "thất bại", "chưa nối", "hết thời gian"].iter().any(|w| lower.contains(w));
            (tag, text.to_string(), if problem { self.style(ORANGE) } else { muted })
        } else if self.busy {
            (String::new(), "ctrl+c dừng lượt".to_string(), muted)
        } else {
            (String::new(), String::new(), muted)
        };
        let lead = 1 + tag.width();
        let wanted = lead + text.width();
        let show_keys = text.is_empty() || wanted + 3 + keys.width() <= width;
        let room = if show_keys { width.saturating_sub(keys.width() + 3) } else { width };
        let mut left = vec![Span::raw(" ")];
        if !tag.is_empty() {
            left.push(Span::styled(tag.clone(), self.style(BLUE)));
        }
        left.push(Span::styled(fit(&text, room.saturating_sub(lead)), style));
        let right = if show_keys { Line::styled(keys, muted) } else { Line::raw("") };
        split_line(frame, area, Line::from(left), right);
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let muted = self.style(MUTED);
        let place = if self.branch.is_empty() {
            short_path(&self.workspace)
        } else {
            format!("{}:{}", short_path(&self.workspace), self.branch)
        };
        let version = format!("open-harness {} ", env!("CARGO_PKG_VERSION"));
        let room = usize::from(area.width).saturating_sub(version.width() + 3);
        split_line(frame, area, Line::styled(format!(" {}", fit_start(&place, room.saturating_sub(1))), muted), Line::styled(version, muted));
    }

    /// The prompt in a rounded box in the mode's colour, and a status row under it:
    /// mode badge, model, where it runs, and the Discord bot when it runs.
    fn draw_prompt(&self, frame: &mut Frame, area: Rect, version: bool) {
        if area.height < 3 || area.width < 10 {
            return;
        }
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let accent = if self.build { orange } else { blue };
        let boxed = Rect { height: area.height - 1, ..area };
        let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(accent).padding(Padding::horizontal(1));
        let inner = block.inner(boxed);
        frame.render_widget(block, boxed);
        let attach = !self.files.is_empty();
        let mut lines = Vec::new();
        if attach {
            lines.push(Line::from(vec![
                Span::styled("@ ", accent),
                Span::styled(self.files.iter().map(|path| safe(path)).collect::<Vec<_>>().join(" · "), muted),
            ]));
        }
        let rows = usize::from(inner.height).saturating_sub(usize::from(attach)).max(1);
        let width = usize::from(inner.width).max(1);
        let (wrapped, x, y) = wrap_at(&self.prompt, width, self.cursor);
        let top = y.saturating_sub(rows - 1);
        if let Some(secret) = &self.secret {
            // A server's address is shown; what follows it is the key.
            let (shown, hidden) = if secret.server { secret.value.split_at(secret.value.find(char::is_whitespace).unwrap_or(secret.value.len())) } else { ("", secret.value.as_str()) };
            let dots = "•".repeat(hidden.trim_start().chars().count().min(48));
            let label = if secret.server { format!("Địa chỉ · {}: ", secret.title) } else { format!("API key {}: ", secret.title) };
            let gap = if hidden.starts_with(char::is_whitespace) { " " } else { "" };
            lines.push(Line::from(vec![Span::styled(label, muted), Span::raw(format!("{}{gap}{dots}", safe(shown)))]));
        } else if self.prompt.is_empty() {
            lines.push(Line::styled("Hỏi về mã, gõ @ để đính kèm tệp hoặc / để xem lệnh", muted));
        } else {
            lines.extend(wrapped.into_iter().skip(top).take(rows).map(Line::raw));
        }
        frame.render_widget(Paragraph::new(lines), inner);
        // Status row. Build is the agent mode that may change files, so it says so.
        let (mode, scope) = if self.build { ("Build", "agent: sửa tệp, chạy kiểm tra · hỏi Y/N trước") } else { ("Plan", "chỉ đọc") };
        let model = if self.model.is_empty() { "Chưa chọn model · /models".to_string() } else { short_model(&self.model) };
        let mut left = vec![
            Span::raw(" "),
            Span::styled(format!(" {mode} "), accent.add_modifier(Modifier::REVERSED | Modifier::BOLD)),
            Span::styled(format!(" {scope}"), muted),
            Span::styled("  ·  ", muted),
            Span::styled(model, Style::default().add_modifier(Modifier::BOLD)),
        ];
        if harness_privacy::network::local_only() {
            left.push(Span::styled("  ● chỉ trên máy", self.style(GREEN)));
        } else if crate::privacy::online(&self.model) {
            left.push(Span::styled("  ● online · lọc riêng tư", orange));
        } else if !self.model.is_empty() {
            left.push(Span::styled("  Ollama", muted));
        }
        let right = match &self.bot {
            Some(state) => {
                let dot = if state.contains(" lỗi") {
                    self.style(RED)
                } else if state.contains(" đang chạy") {
                    self.style(GREEN)
                } else {
                    orange
                };
                let (name, rest) = state.split_once(' ').unwrap_or((state.as_str(), ""));
                // Where the model runs matters more: on a narrow screen the bot keeps only its name.
                let used: usize = left.iter().map(Span::width).sum();
                let whole = used + name.width() + rest.width() + 6 <= usize::from(area.width);
                Line::from(vec![Span::styled("● ", dot), Span::raw(format!("{name} ")), Span::styled(if whole { format!("{rest} ") } else { String::new() }, muted)])
            }
            None if version => Line::styled(format!("open-harness {} ", env!("CARGO_PKG_VERSION")), muted),
            None => Line::raw(""),
        };
        split_line(frame, Rect { y: area.y + area.height - 1, height: 1, ..area }, Line::from(left), right);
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

fn palette_items(query: &str, listeners: &[(String, String)]) -> Vec<Choice> {
    const ITEMS: [(&str, &str); 15] = [
        ("/new", "Phiên mới"),
        ("/sessions", "Mở lại phiên"),
        ("/connect", "Kết nối ChatGPT, OpenCode Zen…"),
        ("/models", "Chọn model"),
        ("/cookbook", "Cookbook · model vừa máy"),
        ("/memory", "Bộ nhớ · xem ghi nhớ"),
        ("/privacy", "Riêng tư · những gì đã rời máy"),
        ("/rules", "Quy tắc dự án · AGENTS.md"),
        ("/project", "Agent và skill của dự án"),
        ("/agent", "Chọn agent của dự án"),
        ("/mode plan", "Chuyển sang Plan · chỉ đọc"),
        ("/mode build", "Chuyển sang Build · sửa, chạy kiểm tra"),
        ("/plugins", "Plugin · thêm, bật/tắt, gỡ"),
        ("/theme", "Nền tối / sáng / theo terminal"),
        ("/quit", "Thoát"),
    ];
    let query = query.to_lowercase();
    let mut items: Vec<(String, String)> = ITEMS.iter().map(|(id, label)| (id.to_string(), label.to_string())).collect();
    // Plugin commands sit before "/quit".
    let quit = items.pop();
    items.extend(listeners.iter().map(|(id, name)| (format!("/{id}bot"), format!("Bot {name} · bật/tắt chạy nền"))));
    items.extend(quit);
    items
        .into_iter()
        .filter(|(id, label)| query.is_empty() || label.to_lowercase().contains(&query) || id.contains(&query))
        .map(|(id, label)| Choice { label: format!("{label:<44}{id}"), id })
        .collect()
}

/// Logo for the opening screen: mascot and block letters when there is room, plain text otherwise.
fn brand(width: u16, busy: bool, phase: bool, color: bool, blue: Style, _muted: Style) -> Vec<Line<'static>> {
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
            Span::styled("OPEN ", Style::default().add_modifier(Modifier::BOLD)),
            Span::styled("HARNESS", blue.add_modifier(Modifier::BOLD)),
        ])];
    }
    let mut lines: Vec<Line<'static>> = (0..3)
        .map(|row| Line::from(vec![Span::raw(word("OPEN", row)), Span::raw("  "), Span::styled(word("HARNESS", row), blue)]))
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
        return vec![Line::styled(" Chưa có mục phù hợp", muted)];
    }
    let start = menu.selected.saturating_sub(size - 1);
    menu.items
        .iter()
        .skip(start)
        .take(size)
        .enumerate()
        .map(|(row, item)| {
            if row + start == menu.selected {
                Line::from(vec![Span::styled(" ▸ ", blue), Span::styled(item.label.clone(), blue.add_modifier(Modifier::BOLD))])
            } else {
                Line::from(vec![Span::raw("   "), Span::raw(item.label.clone())])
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

/// `text` cut to `max` columns with a trailing "…".
fn fit(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        out.push(c);
        used += w;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// `text` cut to `max` columns from the start ("…\proj:branch"), for paths.
fn fit_start(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        kept.push(c);
        used += w;
    }
    kept.reverse();
    let tail: String = kept.into_iter().collect();
    if max > 0 { format!("…{tail}") } else { tail }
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

fn tone_style(tone: Tone, color: bool) -> Style {
    let ink = |c: Color| if color { Style::default().fg(c) } else { Style::default() };
    match tone {
        Tone::Plain => Style::default(),
        Tone::Bold => Style::default().add_modifier(Modifier::BOLD),
        Tone::Muted => ink(MUTED),
        Tone::Green => ink(GREEN),
        Tone::Orange => ink(ORANGE),
        Tone::Red => ink(RED),
    }
}

/// `text` cut or filled to exactly `width` columns.
pub fn pad(text: &str, width: usize) -> String {
    let text = fit(&text.replace(['\n', '\t'], " "), width);
    let room = width.saturating_sub(text.width());
    text + &" ".repeat(room)
}

/// A stored question as typed: the app keeps attached files inside the message after
/// "Tệp: name", so only their names are shown.
fn question(text: &str) -> String {
    let mut parts = text.split("\n\nTệp: ");
    let first = parts.next().unwrap_or_default();
    let (mut shown, mut files) = match first.strip_prefix("Tệp: ") {
        Some(file) => (String::new(), vec![file]),
        None => (first.to_string(), Vec::new()),
    };
    files.extend(parts);
    if !files.is_empty() {
        let names: Vec<_> = files.iter().filter_map(|file| file.lines().next()).collect();
        if !shown.is_empty() {
            shown.push('\n');
        }
        shown.push_str(&format!("Đính kèm: {}", names.join(", ")));
    }
    shown
}

fn decimal(value: f64) -> String {
    format!("{value:.1}").replace('.', ",")
}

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
    let _ = panel;
    match role {
        "activity" => {
            for step in text.split('\n') {
                for (i, row) in wrap(step, width.saturating_sub(4)).into_iter().enumerate() {
                    let lead = if i == 0 { "  ↳ " } else { "    " };
                    rows.push(Line::styled(format!("{lead}{row}"), muted));
                }
            }
            return;
        }
        "user" | "user-online" => {
            // The person's turn, in bold. The bar is solid when the answer stayed on this machine
            // and dashed when it went online: a shape, so it reads without colour too.
            let bar = if role == "user" { "▌ " } else { "┋ " };
            for line in text.split('\n') {
                for row in wrap(line, width.saturating_sub(2)) {
                    rows.push(Line::from(vec![Span::styled(bar, blue), Span::styled(row, Style::default().add_modifier(Modifier::BOLD))]));
                }
            }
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
    // `model` is the signature: "model · mode · time"; empty when the model was not recorded.
    if !model.is_empty() {
        rows.push(Line::from(vec![Span::styled("  ◆ ", blue), Span::styled(model.to_string(), muted)]));
    }
    rows.push(Line::raw(""));
}

/// Light Markdown for answers: headings, lists, quotes, rules, code blocks and inline
/// `code`, **bold** and [links](url). Markers are dropped; the text keeps its words.
fn markdown(rows: &mut Vec<Line<'static>>, text: &str, width: usize, blue: Style, muted: Style) {
    let code = Style::default().fg(TEAL);
    let code = if muted == Style::default() { Style::default() } else { code };
    let mut in_code = false;
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            let lang = trimmed.trim_start_matches('`').trim();
            if in_code {
                let label = if lang.is_empty() { String::new() } else { format!(" {lang} ") };
                rows.push(Line::styled(format!("  ╭─{label}{}", "─".repeat(width.saturating_sub(5 + label.chars().count()).min(30))), muted));
            } else {
                rows.push(Line::styled("  ╰─".to_string(), muted));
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

/// Wrap styled text at display columns, breaking between words when it can; every row
/// starts with `lead`, later rows with as many spaces.
fn push_wrapped(rows: &mut Vec<Line<'static>>, lead: &str, parts: Vec<(String, Style)>, width: usize) {
    let width = width.max(1);
    let lead_width: usize = lead.chars().map(|c| c.width().unwrap_or(0)).sum();
    let hang = " ".repeat(lead_width);
    let cells: Vec<(char, Style)> = parts.iter().flat_map(|(text, style)| text.chars().map(move |c| (c, *style))).collect();
    let mut first = true;
    for line in break_words(&cells, width, |(c, _)| *c) {
        let mut spans = vec![Span::raw(if first { lead.to_string() } else { hang.clone() })];
        first = false;
        for (c, style) in line {
            let joins = spans.len() > 1 && spans.last().is_some_and(|last| last.style == style);
            if joins {
                if let Some(last) = spans.last_mut() {
                    last.content.to_mut().push(c);
                }
            } else {
                spans.push(Span::styled(c.to_string(), style));
            }
        }
        rows.push(Line::from(spans));
    }
}

/// Greedy word wrap at display columns. A space where a row breaks is dropped; a word
/// longer than a row is cut. Combining marks stay with their letter.
fn break_words<T: Clone>(items: &[T], width: usize, ch: impl Fn(&T) -> char) -> Vec<Vec<T>> {
    let width = width.max(1);
    let mut lines: Vec<Vec<T>> = vec![Vec::new()];
    let mut x = 0;
    // Index in the current row just after its last space: where it may break.
    let mut breakable: Option<usize> = None;
    for item in items {
        let c = ch(item);
        let w = if c == '\t' { 4 } else { c.width().unwrap_or(0) };
        if x > 0 && x + w > width && !c.is_whitespace() {
            let row = lines.last_mut().expect("a row");
            let carried = match breakable {
                Some(at) if at < row.len() => row.split_off(at),
                _ => Vec::new(),
            };
            while row.last().is_some_and(|last| ch(last).is_whitespace()) {
                row.pop();
            }
            x = carried.iter().map(|i| ch(i).width().unwrap_or(0)).sum();
            lines.push(carried);
            breakable = None;
        }
        let row = lines.last_mut().expect("a row");
        if c.is_whitespace() && x == 0 && !row.is_empty() {
            continue;
        }
        if c.is_whitespace() && x + w > width {
            // A space at the end of a full row: the next word starts the next row.
            breakable = Some(row.len());
            continue;
        }
        row.push(item.clone());
        x += w;
        if c.is_whitespace() {
            breakable = Some(row.len());
        }
    }
    lines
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

/// Plain text wrapped between words (the prompt keeps `wrap_at`, which tracks the cursor).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.replace('\t', "    ").chars().collect();
    break_words(&chars, width, |c| *c).into_iter().map(|row| row.into_iter().collect()).collect()
}

/// 3200 → "3.200".
fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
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
        assert!(render(&terminal).contains("↳ Suy luận") && render(&terminal).contains("↳ Đọc main.rs"));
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
    fn a_chat_from_the_app_reads_like_one_from_here() {
        let entry = |role: &str, text: &str, model: &str| Entry { role: role.into(), text: text.into(), model: model.into(), ..Default::default() };
        let mut ui = UiState::new("repo".into(), "qwen3:4b".into(), "t".into(), vec![
            entry("user", "tóm tắt\n\nTệp: luong.txt\nbí mật dài", ""),
            Entry { steps: vec!["Đã che trước khi gửi: 1 PERSON".into(), "Đọc a.rs".into()], mode: "Build".into(), seconds: Some(2.0), ..entry("assistant", "xong", "openrouter:x/flint") },
            entry("user", "còn gì", ""),
            entry("assistant", "hết", "qwen3:8b"),
            entry("user", "cũ", ""),
            entry("assistant", "phiên cũ", ""),
        ]);
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("┋ tóm tắt") && screen.contains("┋ Đính kèm: luong.txt"), "{screen}");
        assert!(!screen.contains("bí mật dài"));
        assert!(screen.contains("↳ Đã che trước khi gửi: 1 PERSON") && screen.contains("↳ Đọc a.rs"));
        assert!(screen.contains("◆ flint · Build · 2,0 giây") || screen.contains("flint · Build · 2,0 giây"), "{screen}");
        assert!(screen.contains("▌ còn gì") && screen.contains("◆ qwen3:8b"));
        assert_eq!(screen.matches("◆ ").count(), 3, "header and two signatures; an unknown model is not guessed");

        // What the app adds is shown, except over a question that is already on its way.
        ui.update(Update::History(vec![entry("user", "từ app", "")]));
        assert_eq!(ui.history.len(), 1);
        ui.busy = true;
        ui.update(Update::History(Vec::new()));
        assert_eq!(ui.history.len(), 1);
    }

    #[test]
    fn memory_and_privacy_print_in_the_chat() {
        let mut ui = UiState::new("repo".into(), "m".into(), "one".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        assert!(ui.slash(&commands, "/memory"));
        assert!(matches!(rx.try_recv(), Ok(Command::Memory(None))));
        assert!(ui.slash(&commands, "/privacy local-only on"));
        assert!(matches!(rx.try_recv(), Ok(Command::Privacy(Some(true)))));
        assert!(!ui.slash(&commands, "/privacy xoá") && !ui.slash(&commands, "/memory forget"));
        ui.update(Update::Panel { command: "/memory".into(), rows: vec![vec![(Tone::Muted, "1a2b3c4d  ".into()), (Tone::Bold, "Thích trả lời ngắn".into())]] });
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("› /memory") && screen.contains("1a2b3c4d  Thích trả lời ngắn"), "{screen}");

        // Retracting asks first, with keeping preselected.
        assert!(ui.slash(&commands, "/memory forget 1a2b"));
        assert!(matches!(rx.try_recv(), Ok(Command::MemoryAsk(id)) if id == "1a2b"));
        let ask = || Update::AskForget { id: "1a2b3c4d".into(), title: "Thích trả lời ngắn".into() };
        ui.update(ask());
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert!(rx.try_recv().is_err());
        ui.update(ask());
        ui.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &commands);
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::MemoryForget(id)) if id == "1a2b3c4d"));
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
        assert!(screen.contains(" Plan  chỉ đọc  ·  qwen-test"), "{screen}");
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
        ui.update(Update::AskKey { provider: "opencode".into(), title: "OpenCode Zen".into(), server: false });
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

        // A server's address is visible, the key after it is not.
        ui.update(Update::AskKey { provider: "local-server".into(), title: "Máy chủ".into(), server: true });
        for c in "127.0.0.1:8000 sk-hid".chars() {
            ui.key(key(KeyCode::Char(c)), &commands);
        }
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        assert!(screen.contains("127.0.0.1:8000 ••••••") && !screen.contains("sk-hid"));
        ui.key(key(KeyCode::Enter), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::ConnectKey { key, .. }) if key == "127.0.0.1:8000 sk-hid"));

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
        ui.history.push(Transcript { role: "user".into(), text: "giải thích registry.rs".into(), ..Default::default() });
        ui.history.push(Transcript { role: "activity".into(), text: "Đọc registry.rs".into(), ..Default::default() });
        ui.history.push(Transcript { role: "assistant".into(), text: "Tệp này cài và gỡ plugin.
Nó giải nén zip có kiểm tra đường dẫn.".into(), ..Default::default() });
        ui.busy = true;
        ui.history.push(Transcript { role: "user".into(), text: "còn remove_tree?".into(), ..Default::default() });
        ui.tick(&mut terminal).unwrap();
        show(&terminal);
        ui.busy = false;
        ui.palette();
        ui.tick(&mut terminal).unwrap();
        show(&terminal);
    }

    /// Writes the main screens as coloured HTML, on a dark and a light terminal, to the file
    /// in OH_TUI_PREVIEW: cargo test design_preview -- --ignored
    #[test]
    #[ignore = "Writes a design preview file"]
    fn design_preview() {
        use ratatui::style::Color as C;
        let Some(path) = std::env::var_os("OH_TUI_PREVIEW") else { return };
        fn rgb(color: C, dark: bool, fallback: &str) -> String {
            match color {
                C::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
                C::Reset => fallback.to_string(),
                C::Black => "#0c0c0c".into(),
                C::Red => "#c50f1f".into(),
                C::Green => "#13a10e".into(),
                C::Yellow => "#c19c00".into(),
                C::Blue => "#0037da".into(),
                C::Magenta => "#881798".into(),
                C::Cyan => "#3a96dd".into(),
                C::Gray => "#cccccc".into(),
                C::DarkGray => "#767676".into(),
                C::LightBlue => "#3b78ff".into(),
                C::White => if dark { "#f2f2f2".into() } else { "#0c0c0c".into() },
                other => format!("{other:?}"),
            }
        }
        fn html(t: &Terminal<TestBackend>, dark: bool) -> String {
            let (bg, fg) = if dark { ("#0c0c0c", "#d4d4d4") } else { ("#ffffff", "#1f1f1f") };
            let b = t.backend().buffer();
            let mut out = format!("<pre style=\"background:{bg};color:{fg};padding:10px;margin:0;font:13px/1.25 'Cascadia Mono',Consolas,monospace\">");
            for y in 0..b.area.height {
                let mut run = String::new();
                let mut style = String::new();
                for x in 0..b.area.width {
                    let cell = &b[(x, y)];
                    let mut cf = rgb(cell.fg, dark, fg);
                    let mut cb = rgb(cell.bg, dark, bg);
                    if cell.modifier.contains(Modifier::REVERSED) {
                        std::mem::swap(&mut cf, &mut cb);
                    }
                    let bold = if cell.modifier.contains(Modifier::BOLD) { "font-weight:700;" } else { "" };
                    let italic = if cell.modifier.contains(Modifier::ITALIC) { "font-style:italic;" } else { "" };
                    let under = if cell.modifier.contains(Modifier::UNDERLINED) { "text-decoration:underline;" } else { "" };
                    let next = format!("color:{cf};background:{cb};{bold}{italic}{under}");
                    if next != style && !run.is_empty() {
                        out.push_str(&format!("<span style=\"display:inline-block;height:1.25em;vertical-align:top;{style}\">{run}</span>"));
                        run.clear();
                    }
                    style = next;
                    run.push_str(&cell.symbol().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"));
                }
                out.push_str(&format!("<span style=\"display:inline-block;height:1.25em;vertical-align:top;{style}\">{run}</span>\n"));
            }
            out.push_str("</pre>");
            out
        }
        let mut page = String::from("<!doctype html><meta charset=utf-8><body style=\"margin:0;background:#888;font-family:sans-serif\">");
        let mut shot = |title: &str, ui: &mut UiState, w: u16, h: u16| {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            ui.tick(&mut terminal).unwrap();
            page.push_str(&format!("<h3 style=\"margin:16px 10px 6px;color:#fff\">{title}</h3><div style=\"display:flex;flex-direction:column;gap:12px;padding:0 10px\">{}{}</div>", html(&terminal, true), html(&terminal, false)));
        };
        let home = || {
            let mut ui = UiState::new(r"C:\Users\me\Documents\Lim-Harness".into(), "qwen3:8b".into(), "Phiên mới".into(), Vec::new());
            ui.set_branch("feat/discord-bot");
            ui
        };
        let mut ui = home();
        shot("Màn mở đầu", &mut ui, 100, 26);
        let mut ui = home();
        ui.title = "Giải thích registry".into();
        ui.history.push(Transcript { role: "user".into(), text: "giải thích registry.rs làm gì, ngắn gọn thôi".into(), ..Default::default() });
        ui.history.push(Transcript { role: "activity".into(), text: "Đọc crates/harness-plugins/src/registry.rs".into(), ..Default::default() });
        ui.history.push(Transcript { role: "assistant".into(), text: "## registry.rs\nTệp này **cài và gỡ plugin**: giải nén gói `.zip`, kiểm tra đường dẫn để không ghi ra ngoài thư mục plugin, rồi chép vào `%APPDATA%\\OpenHarness\\plugins`.\n- `read_zip` đọc gói, giới hạn 200 tệp và 5 MB\n- `remove_tree` xoá thư mục mà không theo symlink\n```rust\npub fn remove_tree(path: &Path) -> io::Result<()> {\n    std::fs::remove_dir_all(path)\n}\n```\n> Plugin dựng sẵn được cài lại khi phiên bản trong app đổi.".into(), ..Default::default() });
        ui.answer_meta.insert(2, "qwen3:8b · Plan · 6,4 giây · 38,2 tok/s".into());
        ui.history.push(Transcript { role: "user".into(), text: "còn validate thì sao?".into(), ..Default::default() });
        ui.busy = true;
        ui.turn_started = Some(Instant::now());
        ui.context_tokens = 3200;
        ui.bot = Some("Discord đang chạy · NguyenHai-Dev".into());
        ui.notice = "Bot Discord: → trả lời kênh 1582751984329687081 (225 ký tự, 1 tin, qwen3:8b)".into();
        shot("Đang chat (Plan, model đang trả lời, bot Discord chạy)", &mut ui, 100, 32);
        ui.busy = false;
        ui.notice.clear();
        ui.update(Update::Models(vec![("qwen3:8b".into(), "Ollama · qwen3:8b".into()), ("mistral:7b".into(), "Ollama · mistral:7b".into()), ("opencode:big-pickle".into(), "OpenCode Zen · Big Pickle · miễn phí".into())]));
        shot("Menu chọn model", &mut ui, 100, 32);
        ui.menu = None;
        ui.model = "openrouter:flint-latest".into();
        ui.history.push(Transcript { role: "user".into(), text: "viết tin nhắn hẹn chị Lan, 0912 345 678".into(), online: true, ..Default::default() });
        ui.history.push(Transcript { role: "activity".into(), text: "Dùng 1 ghi nhớ liên quan\nĐã che trước khi gửi: 1 PERSON, 1 PHONE".into(), ..Default::default() });
        ui.answer_meta.insert(ui.history.len(), "flint-latest · Plan · 2,1 giây".into());
        ui.history.push(Transcript { role: "assistant".into(), text: "Chào chị Lan, chiều mai 3 giờ mình gặp nhau nhé.".into(), ..Default::default() });
        ui.update(Update::Panel { command: "/memory".into(), rows: vec![
            vec![(Tone::Muted, "1a2b3c4d  ".into()), (Tone::Bold, "Trả lời ngắn".into()), (Tone::Muted, " · preference".into())],
            vec![(Tone::Plain, "          Thích câu trả lời ngắn gọn, có ví dụ.".into())],
        ] });
        shot("Lượt online và /memory", &mut ui, 100, 32);
        ui.history.truncate(4);
        ui.wrapped.clear();
        ui.wrapped_count = 0;
        ui.model = "qwen3:8b".into();
        ui.menu = None;
        ui.palette();
        shot("Bảng lệnh (Ctrl+P)", &mut ui, 100, 26);
        ui.menu = None;
        ui.build = true;
        ui.update(Update::Approval { title: "Sửa crates/harness-plugins/src/registry.rs".into(), detail: "@@ -10,3 +10,3 @@\n-    let limit = 200;\n+    let limit = 256;\n     check(limit)?;".into() });
        shot("Thẻ duyệt (Build)", &mut ui, 100, 26);
        let mut ui = home();
        ui.set_theme(Theme::Dark);
        ui.history.push(Transcript { role: "user".into(), text: "xin chào".into(), ..Default::default() });
        ui.history.push(Transcript { role: "assistant".into(), text: "Chào cậu! Tớ giúp gì được?".into(), ..Default::default() });
        ui.palette();
        shot("/theme dark: CLI tự tô nền tối (trên cả terminal nền trắng)", &mut ui, 100, 22);
        ui.menu = None;
        ui.set_theme(Theme::Light);
        shot("/theme light: CLI tự tô nền sáng (trên cả terminal nền đen)", &mut ui, 100, 22);
        std::fs::write(path, page + "</body>").unwrap();
    }

    /// Cookbook menu with this machine's real data. Needs Ollama:
    /// cargo test cookbook_menu_preview -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "Reads the local machine and Ollama"]
    async fn cookbook_menu_preview() {
        let rows = crate::cookbook::menu_rows(&reqwest::Client::new()).await.unwrap();
        let mut ui = UiState::new("repo".into(), "hf.co/Qwen/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into(), "t".into(), Vec::new());
        ui.history.push(Transcript { role: "user".into(), text: "xin chào".into(), ..Default::default() });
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
        assert!(palette_items("cook", &[]).iter().any(|c| c.id == "/cookbook"));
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
        harness_privacy::network::isolate_for_tests();
        let mut ui = UiState::new("repo".into(), "gpt-oss:120b-cloud".into(), "t".into(), Vec::new());
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("online · lọc riêng tư"));
        ui.update(Update::Model("qwen3:8b".into()));
        ui.tick(&mut terminal).unwrap();
        assert!(!render(&terminal).contains("online"));
    }

    #[test]
    fn discordbot_exists_only_with_the_discord_plugin() {
        let mut ui = UiState::new("repo".into(), "qwen3:8b".into(), "t".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        // Without the plugin: no command in the list, and typing it says how to add it.
        ui.prompt = "/disc".into();
        ui.edit_picker();
        assert!(ui.menu.as_ref().unwrap().items.is_empty());
        assert!(!ui.slash(&commands, "/discordbot"));
        assert!(ui.notice.contains("/plugins"));
        assert!(rx.try_recv().is_err());
        assert!(!palette_items("discord", &ui.listeners).iter().any(|c| c.id == "/discordbot"));
        // With it: listed, runs, and in the palette.
        ui.update(Update::Listeners(vec![("discord".into(), "Discord".into())]));
        ui.edit_picker();
        assert_eq!(ui.menu.as_ref().unwrap().items[0].id, "/discordbot");
        assert!(ui.slash(&commands, "/discordbot"));
        assert!(matches!(rx.try_recv(), Ok(Command::Listener(id)) if id == "discord"));
        assert!(palette_items("discord", &ui.listeners).iter().any(|c| c.id == "/discordbot"));
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
        ui.update(Update::Bot(Some("Discord đang chạy · NguyenHai-Dev".into())));
        ui.tick(&mut terminal).unwrap();
        assert!(render(&terminal).contains("● Discord đang chạy · NguyenHai-Dev"));
        ui.update(Update::Bot(None));
        ui.tick(&mut terminal).unwrap();
        assert!(!render(&terminal).contains("Discord đang"));
    }

    #[test]
    fn plugins_menu_offers_what_fits_each_plugin() {
        let mut ui = UiState::new("repo".into(), "qwen3:8b".into(), "t".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        assert!(ui.slash(&commands, "/plugins"));
        assert!(matches!(rx.try_recv(), Ok(Command::Plugins)));
        ui.update(Update::Plugins(vec![
            ("discord".into(), "✓ Discord 2.0.0 · bật · /discordbot".into(), "on".into()),
            ("jira".into(), "+ Jira 1.0.0 · chưa cài".into(), "available".into()),
        ]));
        assert!(matches!(ui.menu.as_ref().map(|m| m.kind), Some(MenuKind::Plugins)));
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        let actions: Vec<String> = ui.menu.as_ref().unwrap().items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(actions, ["disable:discord", "remove:discord"]);
        ui.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &commands);
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::PluginAction { id, action }) if id == "discord" && action == "remove"));
        // A bundled plugin that is not installed offers to install it.
        ui.update(Update::Plugins(vec![("jira".into(), "+ Jira 1.0.0 · chưa cài".into(), "available".into())]));
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert_eq!(ui.menu.as_ref().unwrap().items[0].id, "install:jira");
        assert!(ui.slash(&commands, "/plugins install C:\\x\\weather.zip"));
        assert!(matches!(rx.try_recv(), Ok(Command::PluginInstall(path)) if path == "C:\\x\\weather.zip"));
    }

    #[test]
    fn long_notices_are_cut_and_never_run_into_the_hints() {
        let mut ui = UiState::new("repo".into(), "qwen3:8b".into(), "t".into(), vec![Entry { role: "user".into(), text: "chào".into(), ..Default::default() }]);
        ui.update(Update::Notice("Bot Discord: → lỗi khi trả lời kênh 828843058929860618: Không kết nối được Ollama. Kiểm tra Ollama đang mở và model đã tải.".into()));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let screen = render(&terminal);
        let line = screen.lines().find(|l| l.contains("◆ Discord")).expect("bot notice shown");
        assert!(line.contains('…'), "{line}");
        assert!(!line.contains("Ollama.tab") && !line.contains("Ollama. tab"), "{line}");
        assert!(fit("abcdef", 4) == "abc…" && fit("ab", 4) == "ab");
        assert_eq!(fit_start("~\\Documents\\proj:main", 10), "…proj:main");
    }

    #[test]
    fn theme_menu_paints_the_background_and_is_kept() {
        let mut ui = UiState::new("repo".into(), "qwen3:8b".into(), "t".into(), Vec::new());
        let (commands, mut rx) = mpsc::channel(8);
        assert!(ui.slash(&commands, "/theme"));
        assert!(matches!(ui.menu.as_ref().map(|m| m.kind), Some(MenuKind::Themes)));
        assert_eq!(ui.menu.as_ref().unwrap().selected, 2, "the current choice is preselected");
        ui.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), &commands);
        ui.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), &commands);
        ui.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &commands);
        assert!(matches!(rx.try_recv(), Ok(Command::SetTheme(id)) if id == "dark"));
        assert_eq!(ui.theme, Theme::Dark);
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        ui.tick(&mut terminal).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].bg, Color::Rgb(12, 12, 12));
        assert_eq!(buffer[(79, 19)].bg, Color::Rgb(12, 12, 12));
        assert!(ui.slash(&commands, "/theme light"));
        assert!(matches!(rx.try_recv(), Ok(Command::SetTheme(id)) if id == "light"));
        assert!(!ui.slash(&commands, "/theme tím"));
        assert!(ui.slash(&commands, "/theme auto"));
        ui.tick(&mut terminal).unwrap();
        assert_eq!(terminal.backend().buffer()[(0, 0)].bg, Color::Reset);
        assert_eq!(Theme::parse("tối"), Some(Theme::Dark));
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
        assert!(screen.contains("◆ Qwen3-VL-8B-Instruct:Q4_K_M · Build · 0,0 giây · 41,3 tok/s"), "{screen}");
        assert!(screen.contains(" Build  agent: sửa tệp"), "{screen}");
        assert!(screen.contains("≈ 900 token"));
        assert!(!screen.contains("hf.co/"), "long repository names stay out of the chat");
    }

    #[test]
    fn turns_are_marked_and_answers_signed_with_the_model() {
        let mut rows = Vec::new();
        append_transcript(&mut rows, "user", "", "xin chào", 40, Style::default(), Style::default(), Style::default());
        append_transcript(&mut rows, "assistant", "qwen3:4b", "Chào bạn!", 40, Style::default(), Style::default(), Style::default());
        let plain: Vec<String> = rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(plain, ["▌ xin chào", "", "  Chào bạn!", "  ◆ qwen3:4b", ""]);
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
        assert!(plain[7].starts_with("  ╭─ rust ─"), "{}", plain[7]);
        assert_eq!(plain[8], "  │ fn main() {}");
        assert_eq!(plain[9], "  ╰─");
        assert!(rows[2].spans.iter().any(|s| s.content == "tauri" && s.style.add_modifier.contains(Modifier::BOLD)));
        // A long bullet wraps between words, under its text, not under the bullet.
        let mut rows = Vec::new();
        markdown(&mut rows, "- aaaa bbbb cccc", 10, Style::default(), Style::default());
        let plain: Vec<String> = rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(plain, ["  • aaaa", "    bbbb", "    cccc"]);
        // Vietnamese words stay whole; a word longer than the row is cut.
        assert_eq!(wrap("có thể giúp bạn", 8), ["có thể", "giúp bạn"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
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
            assert!(content.contains("Y duyệt"));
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
