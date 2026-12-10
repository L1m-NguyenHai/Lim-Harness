use std::{
    fs::File,
    io::{self, IsTerminal, Stdout, Write},
    path::Path,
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
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph},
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

const SLASH: [(&str, &str); 4] = [
    ("/new", "Tạo phiên"),
    ("/sessions", "Mở lại phiên"),
    ("/models", "Chọn model Ollama"),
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
    Models(Vec<String>),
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
}

impl Menu {
    fn new(kind: MenuKind, query: String, items: Vec<Choice>) -> Self {
        Self {
            kind,
            query,
            items,
            selected: 0,
        }
    }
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
        }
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
                let items = models
                    .into_iter()
                    .map(|id| Choice {
                        label: safe(&id),
                        id,
                    })
                    .collect();
                self.menu = Some(Menu::new(MenuKind::Models, String::new(), items));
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
            "/models" => self.dispatch(commands, Command::Models),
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
                MenuKind::Modes => {
                    self.set_mode(commands, id == "build");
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
                    MenuKind::Sessions | MenuKind::Models | MenuKind::Modes
                ) =>
                {
                    self.menu = None;
                }
                _ => {}
            }
        }
        match key.code {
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
        let width = frame.area().width;
        let height = frame.area().height;
        let show_mascot = mascot::fits(width, height);
        let header_height = if show_mascot {
            5
        } else if height >= 12 {
            3
        } else {
            1
        };
        let show_menu = self.menu.is_some() && height >= 12;
        let prompt_rows = if self.approval.is_some() {
            1
        } else {
            self.prompt.lines().count().saturating_add(2).clamp(3, 6) as u16
        } + u16::from(!self.files.is_empty());
        let areas = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(header_height),
                Constraint::Min(1),
                Constraint::Length(if show_menu {
                    (self
                        .menu
                        .as_ref()
                        .map_or(0, |m| m.items.len())
                        .clamp(1, MENU_SIZE)
                        + 2) as u16
                } else {
                    0
                }),
                Constraint::Length(prompt_rows),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(frame.area());
        let blue = self.style(BLUE);
        let orange = self.style(ORANGE);
        let muted = self.style(MUTED);
        let mode = if self.build {
            Span::styled("BUILD", orange)
        } else {
            Span::styled("PLAN", blue)
        };

        let project = Path::new(&self.workspace)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(&self.workspace);
        let title = Line::from(vec![
            Span::styled(" OPEN HARNESS ", blue.add_modifier(Modifier::BOLD)),
            Span::raw(" / "),
            Span::raw(project),
            Span::styled("  ·  ", muted),
            Span::raw(&self.title),
        ]);
        let header = if header_height >= 3 {
            Paragraph::new(vec![
                title,
                Line::styled(format!(" {}", self.workspace), muted),
            ])
        } else {
            Paragraph::new(title)
        };
        if show_mascot {
            let rule = Block::default().borders(Borders::BOTTOM).border_style(blue);
            let inner = rule.inner(areas[0]);
            frame.render_widget(rule, areas[0]);
            let parts = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(13), Constraint::Min(1)])
                .split(inner);
            frame.render_widget(
                Paragraph::new(mascot::draw(
                    self.busy,
                    self.approval.is_some(),
                    self.mascot_phase,
                    self.color,
                )),
                parts[0],
            );
            frame.render_widget(header, parts[1]);
        } else if header_height == 3 {
            frame.render_widget(
                header.block(Block::default().borders(Borders::BOTTOM).border_style(blue)),
                areas[0],
            );
        } else {
            frame.render_widget(header, areas[0]);
        }

        let wrap_width = usize::from(width.saturating_sub(2)).max(1);
        if self.wrap_width != wrap_width {
            self.wrapped.clear();
            self.wrapped_count = 0;
            self.wrap_width = wrap_width;
        }
        for entry in &self.history[self.wrapped_count..] {
            append_transcript(
                &mut self.wrapped,
                &entry.role,
                &self.model,
                &entry.text,
                wrap_width,
                blue,
                muted,
            );
        }
        self.wrapped_count = self.history.len();
        let mut live = Vec::new();
        if self.history.is_empty() && self.stream.is_empty() {
            live.extend(
                wrap("Mở đầu bằng một câu hỏi về repo.", wrap_width)
                    .into_iter()
                    .map(|text| Line::styled(text, muted)),
            );
            live.extend(
                wrap("Gõ @ để chọn tệp hoặc / để xem lệnh.", wrap_width)
                    .into_iter()
                    .map(|text| Line::styled(text, muted)),
            );
        }
        if let Some(latest) = self.activity.last() {
            let older = self.activity.len().saturating_sub(1);
            let label = if older == 0 {
                latest.clone()
            } else {
                format!("{latest}  ·  +{older} bước")
            };
            append_transcript(&mut live, "activity", "", &label, wrap_width, blue, muted);
        }
        if self.show_thinking && !self.thinking.is_empty() && self.approval.is_none() {
            live.push(Line::styled("Suy luận của model · bản xem trước", muted));
            live.extend(
                wrap(&self.thinking, wrap_width)
                    .into_iter()
                    .take(6)
                    .map(|line| Line::styled(line, muted)),
            );
        }
        // Until the first words arrive, show who is answering so a slow model does not look stuck.
        if self.busy && self.approval.is_none() && self.stream.is_empty() {
            let doing = if self.thinking.is_empty() { "đang trả lời…" } else { "đang suy nghĩ…" };
            let model = if self.model.is_empty() { "model" } else { self.model.as_str() };
            live.push(Line::styled(format!("{} {model}: {doing}", self.spinner_frame()), blue));
        }
        if !self.stream.is_empty() {
            append_transcript(
                &mut live,
                "assistant",
                &self.model,
                &self.stream,
                wrap_width,
                blue,
                muted,
            );
        }
        let approval_top = self.wrapped.len() + live.len();
        if let Some(approval) = &self.approval {
            live.push(Line::styled(
                "Chờ duyệt",
                orange.add_modifier(Modifier::BOLD),
            ));
            live.extend(
                wrap(&approval.title, wrap_width)
                    .into_iter()
                    .map(|line| Line::styled(line, orange)),
            );
            for line in approval.detail.split('\n') {
                let style = if line.starts_with('+') {
                    blue
                } else if line.starts_with('-') {
                    orange
                } else {
                    Style::default()
                };
                live.extend(
                    wrap(line, wrap_width)
                        .into_iter()
                        .map(|text| Line::styled(text, style)),
                );
            }
            live.push(Line::styled("Y  Cho phép     N  Từ chối", orange));
        }
        self.page = usize::from(areas[1].height).max(1);
        self.max_top = (self.wrapped.len() + live.len()).saturating_sub(self.page);
        if self.show_approval {
            self.scroll = Some(approval_top.min(self.max_top));
            self.show_approval = false;
        }
        self.last_top = self.scroll.unwrap_or(self.max_top).min(self.max_top);
        let visible: Vec<_> = self
            .wrapped
            .iter()
            .chain(&live)
            .skip(self.last_top)
            .take(self.page)
            .cloned()
            .collect();
        frame.render_widget(Paragraph::new(Text::from(visible)), areas[1]);

        if let Some(menu) = self.menu.as_ref().filter(|_| show_menu) {
            let start = menu.selected.saturating_sub(MENU_SIZE - 1);
            let items: Vec<_> = menu
                .items
                .iter()
                .skip(start)
                .take(MENU_SIZE)
                .enumerate()
                .map(|(row, item)| {
                    let selected = row + start == menu.selected;
                    Line::from(vec![
                        Span::styled(if selected { "> " } else { "  " }, blue),
                        Span::styled(
                            item.label.as_str(),
                            if selected {
                                blue.add_modifier(Modifier::BOLD)
                            } else {
                                Style::default()
                            },
                        ),
                    ])
                })
                .collect();
            let help = match menu.kind {
                MenuKind::Slash => "Lệnh",
                MenuKind::Files => "Tệp trong workspace",
                MenuKind::Sessions => "Phiên · ↑↓ chọn · Enter mở · Esc đóng",
                MenuKind::Models => "Model Ollama · ↑↓ chọn · Enter dùng · Esc đóng",
                MenuKind::Modes => "Chế độ · ↑↓ chọn · Enter đổi · Esc đóng",
            };
            let lines = if items.is_empty() {
                vec![Line::styled("Chưa có mục phù hợp", muted)]
            } else {
                items
            };
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::default()
                        .title(help)
                        .borders(Borders::ALL)
                        .border_style(blue),
                ),
                areas[2],
            );
        }
        if self.approval.is_some() {
            frame.render_widget(
                Paragraph::new(Line::styled(
                    " Y cho phép   N từ chối   PgUp/PgDn xem diff",
                    orange,
                )),
                areas[3],
            );
            self.approval_visible = areas[3].height > 0;
        } else {
            self.draw_prompt(frame, areas[3]);
        }

        let model = if self.model.is_empty() {
            "Chưa chọn model · /models"
        } else {
            self.model.as_str()
        };
        let context = format!("  ·  ctx ≈ {} token", self.context_tokens);
        let speed = if self.tokens_per_sec.is_finite() && self.tokens_per_sec > 0.0 {
            format!("  ·  {:.1} tok/s", self.tokens_per_sec)
        } else {
            String::new()
        };
        let status = if self.busy {
            format!("{} Đang trả lời · Ctrl+C dừng", self.spinner_frame())
        } else {
            "Enter gửi · PgUp cuộn".to_string()
        };
        let caption = if self.notice.is_empty() {
            status.as_str()
        } else {
            &self.notice
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(" "),
                mode,
                Span::raw("  "),
                Span::raw(model),
                Span::styled(context, muted),
                Span::styled(speed, muted),
            ])),
            areas[4],
        );
        let thinking_hint = if self.thinking.is_empty() || self.approval.is_some() {
            ""
        } else {
            " · F2 suy luận"
        };
        frame.render_widget(
            Paragraph::new(Line::styled(format!(" {caption}{thinking_hint}"), muted)),
            areas[5],
        );
    }

    fn draw_prompt(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        if area.height < 3 || area.width < 4 {
            return;
        }
        let blue = self.style(BLUE);
        let muted = self.style(MUTED);
        let block = Block::default()
            .borders(Borders::ALL)
            .title("Yêu cầu")
            .border_style(blue);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let rows = inner.height as usize;
        if rows == 0 {
            return;
        }
        let attach = !self.files.is_empty() && rows > 1;
        let used = if attach { 1 } else { 0 };
        let width = inner.width as usize;
        let (wrapped, x, y) = wrap_at(&self.prompt, width, self.cursor);
        let top = y.saturating_sub(rows.saturating_sub(used + 1));
        let mut lines = Vec::new();
        if attach {
            lines.push(Line::styled(
                format!(
                    "@ {}",
                    self.files
                        .iter()
                        .map(|path| safe(path))
                        .collect::<Vec<_>>()
                        .join(" · ")
                ),
                muted,
            ));
        }
        if self.prompt.is_empty() {
            lines.push(Line::styled("Hỏi về mã hoặc gõ /", muted));
        } else {
            lines.extend(
                wrapped
                    .into_iter()
                    .skip(top)
                    .take(rows - used)
                    .map(Line::raw),
            );
        }
        frame.render_widget(Paragraph::new(lines), inner);
        if !self.busy && x < width && used + y - top < rows {
            frame.set_cursor_position((inner.x + x as u16, inner.y + (used + y - top) as u16));
        }
    }
}

fn append_transcript(
    rows: &mut Vec<Line<'static>>,
    role: &str,
    model: &str,
    text: &str,
    width: usize,
    blue: Style,
    muted: Style,
) {
    if role == "activity" {
        rows.extend(
            wrap(&format!("› {text}"), width)
                .into_iter()
                .map(|row| Line::styled(row, muted)),
        );
        return;
    }
    let label = match role {
        "user" => "Bạn",
        // Lines are wrapped once, so an answer keeps the name of the model that wrote it.
        "assistant" if !model.is_empty() => model,
        "assistant" => "Model",
        _ => "Tác vụ",
    };
    rows.push(Line::styled(label.to_string(), blue.add_modifier(Modifier::BOLD)));
    let mut in_code = false;
    for line in text.split('\n') {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        rows.extend(
            wrap(line, width)
                .into_iter()
                .map(|row| Line::styled(row, if in_code { muted } else { Style::default() })),
        );
    }
    rows.push(Line::raw(""));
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
                    ui.insert(&text);
                    ui.edit_picker();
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
        assert!(render(&terminal).contains("qwen-test: đang trả lời…"));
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
