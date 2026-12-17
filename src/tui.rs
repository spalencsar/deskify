mod create;

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};
use ratatui::{DefaultTerminal, Frame};
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::app::{self, InstalledApp};
use crate::doctor::{self, CheckStatus, DoctorReport};
use crate::lifecycle;
use create::CreateForm;

const BG: Color = Color::Rgb(17, 22, 30);
const PANEL: Color = Color::Rgb(25, 32, 43);
const TEXT: Color = Color::Rgb(227, 233, 241);
const MUTED: Color = Color::Rgb(143, 158, 177);
const ACCENT: Color = Color::Rgb(87, 206, 214);
const GREEN: Color = Color::Rgb(130, 205, 154);
const AMBER: Color = Color::Rgb(239, 190, 100);
const RED: Color = Color::Rgb(239, 126, 133);

fn light_theme() -> bool {
    static LIGHT: OnceLock<bool> = OnceLock::new();
    *LIGHT.get_or_init(|| match std::env::var("DESKIFY_THEME").as_deref() {
        Ok("light") => true,
        Ok("dark") => false,
        _ => std::env::var("COLORFGBG")
            .ok()
            .and_then(|value| value.rsplit(';').next()?.parse::<u8>().ok())
            .is_some_and(|background| background == 7 || background == 15),
    })
}

fn no_color() -> bool {
    static NO_COLOR: OnceLock<bool> = OnceLock::new();
    *NO_COLOR.get_or_init(|| std::env::var_os("NO_COLOR").is_some())
}

fn ui_color(color: Color) -> Color {
    if no_color() {
        Color::Reset
    } else if light_theme() {
        if color == BG {
            Color::Rgb(245, 248, 251)
        } else if color == PANEL {
            Color::Rgb(255, 255, 255)
        } else if color == TEXT {
            Color::Rgb(25, 38, 53)
        } else if color == MUTED {
            Color::Rgb(77, 95, 114)
        } else if color == ACCENT {
            Color::Rgb(17, 107, 120)
        } else if color == GREEN {
            Color::Rgb(31, 112, 71)
        } else if color == AMBER {
            Color::Rgb(143, 92, 0)
        } else if color == RED {
            Color::Rgb(169, 45, 59)
        } else {
            color
        }
    } else {
        color
    }
}

fn highlight_style() -> Style {
    if no_color() {
        Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::default()
            .bg(ui_color(ACCENT))
            .fg(ui_color(BG))
            .add_modifier(Modifier::BOLD)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Apps,
    Create,
    Doctor,
    Activity,
}

enum WorkerMessage {
    Progress(String),
    Finished(std::result::Result<(), String>),
}

struct State {
    screen: Screen,
    apps: Vec<InstalledApp>,
    report: DoctorReport,
    form: CreateForm,
    query: String,
    searching: bool,
    selected: usize,
    doctor_selected: usize,
    doctor_paths: bool,
    details_scroll: u16,
    show_details: bool,
    help: bool,
    about: bool,
    confirm_remove: bool,
    review_create: bool,
    activity: Vec<String>,
    activity_scroll: usize,
    activity_query: String,
    activity_searching: bool,
    activity_done: bool,
    activity_success: bool,
    activity_editing: bool,
    activity_app_id: Option<String>,
    activity_app_name: Option<String>,
    activity_started: Option<Instant>,
    activity_elapsed: Option<Duration>,
    worker: Option<Receiver<WorkerMessage>>,
    launch_result: Option<Receiver<std::result::Result<(), String>>>,
    cancel: Arc<AtomicBool>,
    exit_requested: bool,
    message: Option<String>,
    quit: bool,
}

impl State {
    fn load() -> Result<Self> {
        Ok(Self {
            screen: Screen::Apps,
            apps: app::installed_apps()?,
            report: doctor::collect_doctor_report()?,
            form: CreateForm::default(),
            query: String::new(),
            searching: false,
            selected: 0,
            doctor_selected: 0,
            doctor_paths: false,
            details_scroll: 0,
            show_details: false,
            help: false,
            about: false,
            confirm_remove: false,
            review_create: false,
            activity: Vec::new(),
            activity_scroll: 0,
            activity_query: String::new(),
            activity_searching: false,
            activity_done: false,
            activity_success: false,
            activity_editing: false,
            activity_app_id: None,
            activity_app_name: None,
            activity_started: None,
            activity_elapsed: None,
            worker: None,
            launch_result: None,
            cancel: Arc::new(AtomicBool::new(false)),
            exit_requested: false,
            message: None,
            quit: false,
        })
    }

    fn filtered(&self) -> Vec<&InstalledApp> {
        let query = self.query.to_lowercase();
        self.apps
            .iter()
            .filter(|app| {
                app.name.to_lowercase().contains(&query)
                    || app.id.to_lowercase().contains(&query)
                    || app
                        .url
                        .as_ref()
                        .is_some_and(|url| url.to_lowercase().contains(&query))
            })
            .collect()
    }

    fn refresh(&mut self) {
        match (app::installed_apps(), doctor::collect_doctor_report()) {
            (Ok(apps), Ok(report)) => {
                self.apps = apps;
                self.report = report;
                self.selected = self.selected.min(self.filtered().len().saturating_sub(1));
                self.doctor_selected = self
                    .doctor_selected
                    .min(self.report.checks.len().saturating_sub(1));
                self.message = Some("Information refreshed".to_string());
            }
            (Err(err), _) | (_, Err(err)) => {
                self.message = Some(format!("Refresh failed: {err:#}"))
            }
        }
    }

    fn start_create(&mut self) {
        let args = match self.form.build_args() {
            Ok(args) => args,
            Err(err) => {
                self.message = Some(err.to_string());
                return;
            }
        };
        let editing = self.form.base.is_some();
        let app_id = args.internal_id.clone();
        let app_name = args.name.clone();
        if !editing && self.apps.iter().any(|app| app.id == args.internal_id) {
            self.message = Some(format!("App ID '{}' already exists", args.internal_id));
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.cancel.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.cancel);
        std::thread::spawn(move || {
            let progress_sender = sender.clone();
            let progress = |line: &str| {
                let _ = progress_sender.send(WorkerMessage::Progress(line.to_string()));
            };
            let result = if editing {
                lifecycle::update_with_progress(&args, progress, &cancel)
            } else {
                lifecycle::create_with_progress(&args, progress, &cancel)
            };
            let _ = sender.send(WorkerMessage::Finished(
                result.map_err(|err| format!("{err:#}")),
            ));
        });
        self.worker = Some(receiver);
        self.activity.clear();
        self.activity_scroll = 0;
        self.activity_query.clear();
        self.activity_searching = false;
        self.activity_done = false;
        self.activity_success = false;
        self.activity_editing = editing;
        self.activity_app_id = Some(app_id);
        self.activity_app_name = Some(app_name);
        self.activity_started = Some(Instant::now());
        self.activity_elapsed = None;
        self.review_create = false;
        self.screen = Screen::Activity;
    }

    fn open_edit(&mut self) {
        let Some(app) = self.filtered().get(self.selected).copied() else {
            return;
        };
        match app::read_app_config_quiet(&app.id) {
            Ok(cfg) => {
                self.form = CreateForm::from_installed(app, cfg);
                self.message = None;
                self.screen = Screen::Create;
            }
            Err(err) => self.message = Some(format!("Cannot open app: {err:#}")),
        }
    }

    fn launch_selected(&mut self) {
        let Some(selected) = self.filtered().get(self.selected).copied() else {
            return;
        };
        let name = selected.name.clone();
        let desktop_file = match crate::xdg::desktop_paths(&selected.id) {
            Ok(paths) => paths.desktop_file,
            Err(err) => {
                self.message = Some(format!("Cannot launch {name}: {err:#}"));
                return;
            }
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = Command::new("gio")
                .arg("launch")
                .arg(desktop_file)
                .output()
                .map_err(|err| format!("Could not run gio launch: {err}"))
                .and_then(|output| {
                    if output.status.success() {
                        Ok(())
                    } else {
                        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
                    }
                });
            let _ = sender.send(result);
        });
        self.message = Some(format!("Launching {name}…"));
        self.launch_result = Some(receiver);
    }

    fn tick(&mut self) {
        if let Some(receiver) = &self.launch_result {
            match receiver.try_recv() {
                Ok(Ok(())) => {
                    self.message = Some("App launched".to_string());
                    self.launch_result = None;
                }
                Ok(Err(err)) => {
                    self.message = Some(format!("Launch failed: {err}"));
                    self.launch_result = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.message = Some("Launch stopped unexpectedly".to_string());
                    self.launch_result = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(receiver) = &self.worker else { return };
        loop {
            let message = match receiver.try_recv() {
                Ok(message) => message,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.activity_done {
                        self.activity_done = true;
                        self.activity_elapsed = self.activity_started.map(|start| start.elapsed());
                        self.activity
                            .push("Operation stopped unexpectedly".to_string());
                    }
                    break;
                }
            };
            match message {
                WorkerMessage::Progress(line) => {
                    self.activity.push(line);
                    if self.activity.len() > 1000 {
                        self.activity.remove(0);
                    }
                }
                WorkerMessage::Finished(result) => {
                    self.activity_done = true;
                    self.activity_elapsed = self.activity_started.map(|start| start.elapsed());
                    self.activity_success = result.is_ok();
                    match result {
                        Ok(()) => match app::installed_apps() {
                            Ok(apps) => self.apps = apps,
                            Err(err) => self
                                .activity
                                .push(format!("Could not refresh app list: {err:#}")),
                        },
                        Err(err) => self.activity.push(format!("Error: {err}")),
                    }
                }
            }
        }
        if self.activity_done {
            self.worker = None;
        }
    }

    fn activity_lines(&self) -> Vec<&str> {
        let query = self.activity_query.to_lowercase();
        self.activity
            .iter()
            .filter(|line| query.is_empty() || line.to_lowercase().contains(&query))
            .map(String::as_str)
            .collect()
    }

    fn copy_activity(&mut self) {
        if self.activity.is_empty() {
            self.message = Some("No activity to copy".to_string());
            return;
        }
        match copy_to_clipboard(&self.activity.join("\n")) {
            Ok(()) => self.message = Some("Activity log copied to clipboard".to_string()),
            Err(err) => self.message = Some(format!("Copy failed: {err:#}")),
        }
    }

    fn show_installed_app(&mut self) -> bool {
        self.query.clear();
        let found = self
            .activity_app_id
            .as_ref()
            .and_then(|id| self.apps.iter().position(|app| &app.id == id));
        if let Some(index) = found {
            self.selected = index;
        }
        self.screen = Screen::Apps;
        self.show_details = true;
        self.details_scroll = 0;
        self.message = found
            .is_none()
            .then(|| "Installed app is missing from the list; press r to refresh".to_string());
        found.is_some()
    }

    fn handle(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL) {
            self.request_exit();
            return;
        }
        if self.help {
            self.help = false;
            return;
        }
        if self.about {
            match code {
                KeyCode::Char('c') => {
                    self.message = Some(match copy_to_clipboard(env!("CARGO_PKG_REPOSITORY")) {
                        Ok(()) => "GitHub link copied to clipboard".to_string(),
                        Err(err) => format!("Copy failed: {err:#}"),
                    });
                    self.about = false;
                }
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('i') => self.about = false,
                _ => {}
            }
            return;
        }
        if self.review_create {
            match code {
                KeyCode::Enter | KeyCode::Char('y') => self.start_create(),
                KeyCode::Esc | KeyCode::Char('n') => self.review_create = false,
                _ => {}
            }
            return;
        }
        if self.screen == Screen::Activity {
            if self.activity_searching {
                match code {
                    KeyCode::Enter => self.activity_searching = false,
                    KeyCode::Esc => {
                        self.activity_searching = false;
                        self.activity_query.clear();
                    }
                    KeyCode::Backspace => {
                        self.activity_query.pop();
                        self.activity_scroll = 0;
                    }
                    KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                        self.activity_query.push(c);
                        self.activity_scroll = 0;
                    }
                    _ => {}
                }
                return;
            }
            match code {
                KeyCode::Char('/') => self.activity_searching = true,
                KeyCode::Char('c') => self.copy_activity(),
                KeyCode::Char('q') if self.activity_done => self.quit = true,
                KeyCode::Char('l') if self.activity_done && self.activity_success => {
                    if self.show_installed_app() {
                        self.launch_selected();
                    }
                }
                KeyCode::Esc if !self.activity_query.is_empty() => {
                    self.activity_query.clear();
                    self.activity_scroll = 0;
                }
                KeyCode::Up | KeyCode::PageUp => {
                    self.activity_scroll = self
                        .activity_scroll
                        .saturating_add(if code == KeyCode::PageUp { 10 } else { 1 });
                }
                KeyCode::Down | KeyCode::PageDown => {
                    self.activity_scroll = self
                        .activity_scroll
                        .saturating_sub(if code == KeyCode::PageDown { 10 } else { 1 });
                }
                KeyCode::End => self.activity_scroll = 0,
                KeyCode::Enter | KeyCode::Esc if self.activity_done => {
                    if self.activity_success {
                        self.show_installed_app();
                    } else {
                        self.screen = Screen::Create;
                    }
                }
                _ => {}
            }
            return;
        }
        if self.confirm_remove {
            if matches!(code, KeyCode::Char('y') | KeyCode::Char('Y'))
                && let Some(selected) = self.filtered().get(self.selected)
            {
                let name = selected.name.clone();
                let id = selected.id.clone();
                let result = crate::transaction::lock_and_recover(true)
                    .and_then(|_lock| app::remove_app(&id, true));
                match result {
                    Ok(_) => {
                        self.refresh();
                        self.message = Some(format!("Removed {name}"));
                        self.show_details = false;
                    }
                    Err(err) => self.message = Some(format!("Remove failed: {err:#}")),
                }
            }
            self.confirm_remove = false;
            return;
        }
        if self.searching {
            match code {
                KeyCode::Esc | KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.query.pop();
                    self.selected = 0;
                }
                KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                    self.query.push(c);
                    self.selected = 0;
                }
                _ => {}
            }
            return;
        }
        if self.screen == Screen::Create {
            if code == KeyCode::Esc {
                self.screen = Screen::Apps;
                return;
            }
            if self.form.input(code, modifiers) {
                match self.form.build_args() {
                    Ok(_) => {
                        self.message = None;
                        self.review_create = true;
                    }
                    Err(err) => self.message = Some(err.to_string()),
                }
            }
            return;
        }
        match code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('i') => self.about = true,
            KeyCode::Char('a') => self.screen = Screen::Apps,
            KeyCode::Char('n') => {
                self.form = CreateForm::default();
                self.screen = Screen::Create;
            }
            KeyCode::Char('e') if self.screen == Screen::Apps => self.open_edit(),
            KeyCode::Char('l') if self.screen == Screen::Apps => self.launch_selected(),
            KeyCode::Char('d') => self.screen = Screen::Doctor,
            KeyCode::Char('p') if self.screen == Screen::Doctor => {
                self.doctor_paths = !self.doctor_paths;
            }
            KeyCode::Down | KeyCode::Char('j') if self.screen == Screen::Doctor => {
                self.doctor_selected =
                    (self.doctor_selected + 1).min(self.report.checks.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') if self.screen == Screen::Doctor => {
                self.doctor_selected = self.doctor_selected.saturating_sub(1);
            }
            KeyCode::PageDown if self.screen == Screen::Apps && self.show_details => {
                if let Some(app) = self.filtered().get(self.selected) {
                    let last = app_detail_text(app).lines().count().saturating_sub(1) as u16;
                    self.details_scroll = self.details_scroll.saturating_add(5).min(last);
                }
            }
            KeyCode::PageUp if self.screen == Screen::Apps && self.show_details => {
                self.details_scroll = self.details_scroll.saturating_sub(5);
            }
            KeyCode::Tab => {
                self.screen = if self.screen == Screen::Apps {
                    Screen::Doctor
                } else {
                    Screen::Apps
                };
            }
            KeyCode::Char('r') => self.refresh(),
            KeyCode::Char('/') if self.screen == Screen::Apps => {
                self.searching = true;
                self.show_details = false;
            }
            KeyCode::Esc if self.show_details => self.show_details = false,
            KeyCode::Esc if !self.query.is_empty() => {
                self.query.clear();
                self.selected = 0;
            }
            KeyCode::Down | KeyCode::Char('j') if self.screen == Screen::Apps => {
                self.selected = (self.selected + 1).min(self.filtered().len().saturating_sub(1));
                self.details_scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') if self.screen == Screen::Apps => {
                self.selected = self.selected.saturating_sub(1);
                self.details_scroll = 0;
            }
            KeyCode::Enter if self.screen == Screen::Apps => {
                self.show_details = true;
                self.details_scroll = 0;
            }
            KeyCode::Char('x') | KeyCode::Delete
                if self.screen == Screen::Apps && !self.filtered().is_empty() =>
            {
                self.confirm_remove = true;
            }
            _ => {}
        }
    }

    fn request_exit(&mut self) {
        self.exit_requested = true;
        self.cancel.store(true, Ordering::Relaxed);
        if self.worker.is_none() {
            self.quit = true;
        } else {
            self.message = Some("Cancelling operation and restoring terminal…".to_string());
        }
    }
}

/// Runs the interactive terminal interface in a real TTY.
pub fn run() -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        anyhow::bail!("The TUI requires an interactive terminal");
    }
    let mut state = State::load()?;
    signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&state.cancel))?;
    signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&state.cancel))?;
    let mut terminal = ratatui::try_init().context("Failed to initialize terminal UI")?;
    let result = event_loop(&mut terminal, &mut state);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, state: &mut State) -> Result<()> {
    while !state.quit {
        if state.cancel.load(Ordering::Relaxed) && !state.exit_requested {
            state.request_exit();
        }
        state.tick();
        if state.exit_requested && state.worker.is_none() {
            state.quit = true;
        }
        if state.quit {
            break;
        }
        terminal.draw(|frame| draw(frame, state))?;
        if event::poll(Duration::from_millis(150))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            state.handle(key.code, key.modifiers);
        }
    }
    Ok(())
}

fn copy_to_clipboard(content: &str) -> Result<()> {
    let candidates: &[(&str, &[&str])] = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])]
    } else {
        &[("xclip", &["-selection", "clipboard"]), ("wl-copy", &[])]
    };
    for (program, args) in candidates {
        let Ok(mut child) = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let written = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(content.as_bytes()).is_ok());
        let status = child.wait()?;
        if written && status.success() {
            return Ok(());
        }
    }
    anyhow::bail!("Install wl-clipboard (Wayland) or xclip (X11) to copy logs")
}

fn draw(frame: &mut Frame, state: &State) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(ui_color(BG))),
        area,
    );
    if area.width < 60 || area.height < 18 {
        frame.render_widget(
            Paragraph::new(
                "Deskify needs at least 60 columns and 18 rows.\nResize the terminal to continue.",
            )
            .alignment(Alignment::Center)
            .style(Style::default().fg(ui_color(TEXT))),
            area,
        );
        return;
    }
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(2),
        ])
        .split(area);
    draw_header(frame, state, sections[0]);
    match state.screen {
        Screen::Apps => draw_apps(frame, state, sections[1]),
        Screen::Create => state.form.draw(frame, sections[1]),
        Screen::Doctor => draw_doctor(frame, state, sections[1]),
        Screen::Activity => draw_activity(frame, state, sections[1]),
    }
    draw_footer(frame, state, sections[2]);
    if state.help {
        draw_help(frame, area);
    }
    if state.about {
        draw_about(frame, area);
    }
    if state.confirm_remove {
        draw_remove_confirmation(frame, state, area);
    }
    if state.review_create {
        draw_create_review(frame, state, area);
    }
}

fn draw_header(frame: &mut Frame, state: &State, area: Rect) {
    let active = match state.screen {
        Screen::Apps => "Apps",
        Screen::Create => {
            if state.form.base.is_some() {
                "Edit"
            } else {
                "Create"
            }
        }
        Screen::Doctor => "Doctor",
        Screen::Activity => "Activity",
    };
    let title = format!("  deskify  /  {active}");
    let nav = match state.screen {
        Screen::Apps if area.width < 80 => "a Apps  n New  i Info  ?",
        Screen::Apps => "[a] Apps  [n] Create  [d] Doctor  [i] Info  [?] Help",
        Screen::Create if area.width < 80 => "Tab Fields  Enter Review  Esc",
        Screen::Create => "[Tab] Fields  [Enter] Review  [Esc] Apps",
        Screen::Doctor if area.width < 80 => "a Apps  i Info  ? Help",
        Screen::Doctor => "[a] Apps  [r] Refresh  [i] Info  [?] Help",
        Screen::Activity if !state.activity_done => "Ctrl+C Cancel  ? Help",
        Screen::Activity if state.activity_success => "Enter Apps  l Launch  ? Help",
        Screen::Activity => "Enter Retry  c Copy  ? Help",
    };
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(18),
            Constraint::Length(nav.len() as u16 + 2),
        ])
        .split(area);
    frame.render_widget(
        Paragraph::new(title)
            .style(
                Style::default()
                    .fg(ui_color(ACCENT))
                    .add_modifier(Modifier::BOLD),
            )
            .block(
                Block::default()
                    .borders(Borders::BOTTOM)
                    .border_style(Style::default().fg(ui_color(MUTED))),
            ),
        cols[0],
    );
    frame.render_widget(
        Paragraph::new(nav)
            .alignment(Alignment::Right)
            .style(Style::default().fg(ui_color(TEXT)))
            .block(
                Block::default()
                    .borders(Borders::BOTTOM)
                    .border_style(Style::default().fg(ui_color(MUTED))),
            ),
        cols[1],
    );
}

fn panel(title: &str) -> Block<'_> {
    Block::default()
        .title(format!(" {title} "))
        .borders(Borders::ALL)
        .padding(Padding::horizontal(1))
        .border_style(Style::default().fg(ui_color(MUTED)))
        .style(Style::default().bg(ui_color(PANEL)).fg(ui_color(TEXT)))
}

fn draw_apps(frame: &mut Frame, state: &State, area: Rect) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(area);
    let cursor = if state.searching { "▌" } else { "" };
    let search = format!(" /  Search: {}{}", state.query, cursor);
    frame.render_widget(
        Paragraph::new(search)
            .style(Style::default().fg(ui_color(if state.searching { ACCENT } else { TEXT })))
            .block(panel("Find an app")),
        sections[0],
    );
    let filtered = state.filtered();
    let wide = area.width >= 96;
    let columns = if wide {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
            .split(sections[1])
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(100)])
            .split(sections[1])
    };
    if filtered.is_empty() {
        let msg = if state.apps.is_empty() {
            "No apps installed yet\nPress n to create your first app"
        } else {
            "No matching apps\nPress Esc to clear the search"
        };
        let block = panel("Apps");
        let inner = block.inner(columns[0]);
        frame.render_widget(block, columns[0]);
        let centered = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Fill(1),
                Constraint::Length(2),
                Constraint::Fill(1),
            ])
            .split(inner);
        frame.render_widget(
            Paragraph::new(msg)
                .alignment(Alignment::Center)
                .style(Style::default().fg(ui_color(MUTED)))
                .wrap(Wrap { trim: true }),
            centered[1],
        );
    } else if !state.show_details || wide {
        let items: Vec<ListItem> = filtered
            .iter()
            .map(|app| ListItem::new(format!("  {:<26} {}", app.name, app.backend)))
            .collect();
        let mut selection = ListState::default().with_selected(Some(state.selected));
        frame.render_stateful_widget(
            List::new(items)
                .block(panel(&format!("Apps  ·  {} installed", filtered.len())))
                .highlight_style(highlight_style())
                .highlight_symbol("›"),
            columns[0],
            &mut selection,
        );
    }
    if let Some(app) = filtered.get(state.selected)
        && (wide || state.show_details)
    {
        let detail_area = if wide { columns[1] } else { columns[0] };
        frame.render_widget(
            Paragraph::new(app_detail_text(app))
                .wrap(Wrap { trim: true })
                .scroll((state.details_scroll, 0))
                .block(panel("Details · PgUp/PgDn scroll")),
            detail_area,
        );
    }
}

fn app_detail_text(app: &InstalledApp) -> String {
    let mut lines = vec![
        format!("Name      {}", app.name),
        format!("URL       {}", app.url.as_deref().unwrap_or("Unknown")),
        format!("Backend   {}", app.backend),
        format!(
            "Profile   {}",
            app.profile_scope
                .map(|scope| format!("{scope:?}"))
                .unwrap_or_else(|| "Unknown".to_string())
        ),
        format!("App ID    {}", app.id),
    ];
    if let Ok(paths) = crate::xdg::desktop_paths(&app.id) {
        lines.push(String::new());
        lines.push("Installed files".to_string());
        lines.push(format!("Desktop  {}", display_path(&paths.desktop_file)));
        lines.push(format!("Icon     {}", display_path(&paths.icon)));
        if app.backend == "tauri" {
            lines.push(format!("Binary   {}", display_path(&paths.binary)));
        }
    }
    if let Ok(path) = app::app_config_path(&app.id) {
        lines.push(format!("Config   {}", display_path(&path)));
    }
    if app.backend == "chromium"
        && app.profile_scope == Some(crate::types::ProfileScope::Isolated)
        && let Ok(path) = crate::xdg::chromium_profile_dir(&app.id)
    {
        lines.push(format!("Profile  {}", display_path(&path)));
    }
    lines.join("\n")
}

fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(relative) = path.strip_prefix(Path::new(&home))
    {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

fn draw_doctor(frame: &mut Frame, state: &State, area: Rect) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if area.height < 22 {
            [Constraint::Percentage(55), Constraint::Percentage(45)]
        } else {
            [Constraint::Percentage(60), Constraint::Percentage(40)]
        })
        .split(area);
    let checks: Vec<ListItem> = state
        .report
        .checks
        .iter()
        .map(|check| {
            let (symbol, color) = match check.status {
                CheckStatus::Ok => ("✓", GREEN),
                CheckStatus::Warning => ("!", AMBER),
                CheckStatus::Failure => ("×", RED),
            };
            ListItem::new(format!("  {symbol}  {:<21} {}", check.name, check.detail))
                .style(Style::default().fg(ui_color(color)))
        })
        .collect();
    let mut selection = ListState::default().with_selected(Some(state.doctor_selected));
    frame.render_stateful_widget(
        List::new(checks)
            .block(panel("System readiness"))
            .highlight_style(highlight_style())
            .highlight_symbol("›"),
        sections[0],
        &mut selection,
    );
    let guidance = state
        .report
        .checks
        .get(state.doctor_selected)
        .map(|check| {
            format!(
                "{}\n\nNext: {}",
                check.detail,
                check.remedy.as_deref().unwrap_or("No action needed")
            )
        })
        .unwrap_or_else(|| "No checks available".to_string());
    let paths = state
        .report
        .paths
        .iter()
        .map(|(name, path)| format!("{name}: {path}"))
        .collect::<Vec<_>>()
        .join("\n");
    frame.render_widget(
        Paragraph::new(if state.doctor_paths { paths } else { guidance })
            .wrap(Wrap { trim: true })
            .block(panel(if state.doctor_paths {
                "Locations"
            } else {
                "Selected check"
            })),
        sections[1],
    );
}

fn draw_activity(frame: &mut Frame, state: &State, area: Rect) {
    let body_area = if state.activity_done {
        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(5), Constraint::Min(0)])
            .split(area);
        let name = state.activity_app_name.as_deref().unwrap_or("App");
        let short_name = if name.chars().count() > 32 {
            format!("{}…", name.chars().take(32).collect::<String>())
        } else {
            name.to_string()
        };
        let (title, content, color) = if state.activity_success {
            (
                if state.activity_editing {
                    "Update complete"
                } else {
                    "Installation complete"
                },
                format!("{short_name} is ready.\n\n[Enter] View app   [l] Launch   [q] Quit"),
                GREEN,
            )
        } else {
            (
                "Operation failed",
                "Review the build log below.\n\n[Enter] Retry   [c] Copy log   [q] Quit"
                    .to_string(),
                RED,
            )
        };
        frame.render_widget(
            Paragraph::new(content)
                .style(Style::default().fg(ui_color(color)))
                .block(panel(title)),
            sections[0],
        );
        sections[1]
    } else {
        area
    };
    let searching = state.activity_searching || !state.activity_query.is_empty();
    let log_area = if searching {
        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Min(0)])
            .split(body_area);
        let cursor = if state.activity_searching { "▌" } else { "" };
        let matches = state.activity_lines().len();
        frame.render_widget(
            Paragraph::new(format!(
                " /  {}{}  ·  {} matches",
                state.activity_query, cursor, matches
            ))
            .style(Style::default().fg(ui_color(ACCENT)))
            .block(panel("Search activity")),
            sections[0],
        );
        sections[1]
    } else {
        body_area
    };
    let status = if state.activity_done {
        if state.activity_success {
            "Completed"
        } else {
            "Failed"
        }
    } else {
        "Working"
    };
    let elapsed = state
        .activity_elapsed
        .or_else(|| state.activity_started.map(|start| start.elapsed()))
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let title = format!("{status} · {}:{:02}", elapsed / 60, elapsed % 60);
    let filtered = state.activity_lines();
    let visible_lines = log_area.height.saturating_sub(2) as usize;
    let max_scroll = filtered.len().saturating_sub(visible_lines);
    let start = max_scroll.saturating_sub(state.activity_scroll.min(max_scroll));
    let end = (start + visible_lines).min(filtered.len());
    let lines = if filtered.is_empty() && searching {
        "No matching log lines".to_string()
    } else {
        filtered[start..end].join("\n")
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(ui_color(TEXT)))
            .wrap(Wrap { trim: false })
            .block(panel(&title)),
        log_area,
    );
}

fn draw_create_review(frame: &mut Frame, state: &State, area: Rect) {
    let Ok(args) = state.form.build_args() else {
        return;
    };
    let width = area.width.min(66);
    let height = area.height.min(17);
    let popup = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    let user_agent = args.user_agent.as_deref().unwrap_or("Browser default");
    let text = format!(
        " Name      {}\n URL       {}\n App ID    {}\n Backend   {:?}\n Profile   {:?}\n\n User agent: {}\n\n Desktop entry, icon and metadata will be written.\n\n [Enter] Confirm    [Esc] Back",
        args.name, args.url, args.internal_id, args.backend, args.profile_scope, user_agent,
    );
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::default().fg(ui_color(TEXT)))
            .wrap(Wrap { trim: true })
            .block(panel(if state.form.base.is_some() {
                "Review changes"
            } else {
                "Review new app"
            })),
        popup,
    );
}

fn draw_footer(frame: &mut Frame, state: &State, area: Rect) {
    let shortcuts = if state.screen == Screen::Activity {
        if state.activity_searching {
            "  Type to filter logs   Enter Done   Esc Clear"
        } else if state.activity_done {
            if state.activity_success && area.width < 72 {
                "  Enter Apps  l Launch  c Copy  q Quit"
            } else if state.activity_success {
                "  Enter View app  l Launch  / Search  c Copy log  q Quit"
            } else if area.width < 72 {
                "  Enter Retry  c Copy  q Quit"
            } else {
                "  Enter Retry  / Search  c Copy log  q Quit"
            }
        } else {
            "  Working · Ctrl+C Cancel  / Search  ↑↓ Scroll"
        }
    } else if state.screen == Screen::Doctor {
        "  ↑↓ Select check  p Locations  r Refresh  ? Help  q Quit"
    } else if state.screen == Screen::Create {
        if area.width < 90 {
            "  Tab Next  Space Toggle  Enter Review  Esc Apps"
        } else {
            "  Tab Next field  Shift-Tab Previous  Space Toggle  Enter Review  Esc Apps"
        }
    } else if state.searching {
        "  Type to filter     Enter Done     Esc Cancel"
    } else if state.show_details && state.screen == Screen::Apps && area.width < 96 {
        if area.width < 72 {
            "  Esc Back  l Launch  x Remove  ? Help  q Quit"
        } else {
            "  Esc Back  l Launch  x Remove  / Search  ? Help  q Quit"
        }
    } else if area.width < 72 {
        "  ↑↓ Select  n New  l Launch  i Info  ? Help  q Quit"
    } else if area.width < 96 {
        "  ↑↓ Select  l Launch  n New  e Edit  i Info  ? Help  q Quit"
    } else {
        "  ↑↓ Select   l Launch   n Create   e Edit   x Remove   i Info   ? Help   q Quit"
    };
    let content = state.message.as_deref().unwrap_or(shortcuts);
    frame.render_widget(
        Paragraph::new(content)
            .style(Style::default().fg(ui_color(MUTED)))
            .block(
                Block::default()
                    .borders(Borders::TOP)
                    .border_style(Style::default().fg(ui_color(MUTED))),
            ),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let width = area.width.min(66);
    let height = area.height.min(18);
    let popup = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new("  a / d / Tab   Apps / Doctor       n   Create app\n  ↑ ↓ or j k    Select app           e   Edit app\n  Enter         Details              l   Launch app\n  x             Remove app           r   Refresh\n  /             Search               q   Quit\n  i             About / version\n  Esc           Back / clear\n\n  Doctor: ↑↓ checks, p locations.\n  Activity: / search, c copy log, ↑↓ scroll.\n  Form: Tab field, Space toggle, Enter review.\n  Ctrl+C exits or cancels an active operation.\n\n  Press any key to close this help")
            .style(Style::default().fg(ui_color(TEXT)))
            .block(panel("Keyboard help")),
        popup,
    );
}

fn draw_about(frame: &mut Frame, area: Rect) {
    let width = area.width.min(62);
    let height = area.height.min(13);
    let popup = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    let build = if cfg!(debug_assertions) {
        "Debug"
    } else {
        "Release"
    };
    let text = format!(
        "\n  {}\n  Turn websites into Linux desktop apps\n\n  Version    {}\n  Build      {}\n  Author     {}\n  GitHub     {}\n  License    {}\n\n  [c] Copy GitHub link       [Esc / Enter] Close",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        build,
        env!("CARGO_PKG_AUTHORS"),
        env!("CARGO_PKG_REPOSITORY"),
        env!("CARGO_PKG_LICENSE"),
    );
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::default().fg(ui_color(TEXT)))
            .wrap(Wrap { trim: true })
            .block(panel("About deskify")),
        popup,
    );
}

fn draw_remove_confirmation(frame: &mut Frame, state: &State, area: Rect) {
    let Some(app) = state.filtered().get(state.selected).copied() else {
        return;
    };
    let width = area.width.min(62);
    let height = 10;
    let popup = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    let text = format!(
        "\n  Remove {} ({})?\n\n  Its desktop entry, icon, metadata and isolated\n  Chromium profile will be deleted.\n\n  [y] Remove                    [n / Esc] Keep app",
        app.name, app.id
    );
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::default().fg(ui_color(TEXT)))
            .block(panel("Confirm removal")),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::DoctorCheck;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn search_filters_by_name_and_url() {
        let mut state = State {
            screen: Screen::Apps,
            apps: vec![InstalledApp {
                id: "chat".into(),
                name: "Chat".into(),
                backend: "chromium".into(),
                url: Some("https://example.com".into()),
                profile_scope: None,
            }],
            report: DoctorReport {
                checks: vec![],
                paths: vec![],
            },
            form: CreateForm::default(),
            query: "example".into(),
            searching: false,
            selected: 0,
            doctor_selected: 0,
            doctor_paths: false,
            details_scroll: 0,
            show_details: false,
            help: false,
            about: false,
            confirm_remove: false,
            review_create: false,
            activity: vec![],
            activity_scroll: 0,
            activity_query: String::new(),
            activity_searching: false,
            activity_done: false,
            activity_success: false,
            activity_editing: false,
            activity_app_id: None,
            activity_app_name: None,
            activity_started: None,
            activity_elapsed: None,
            worker: None,
            launch_result: None,
            cancel: Arc::new(AtomicBool::new(false)),
            exit_requested: false,
            message: None,
            quit: false,
        };
        assert_eq!(state.filtered().len(), 1);
        state.query = "missing".into();
        assert!(state.filtered().is_empty());
        let detail = app_detail_text(&state.apps[0]);
        assert!(detail.contains("Installed files"));
        assert!(detail.contains("Desktop"));
        assert!(detail.contains("Config"));

        state.screen = Screen::Activity;
        state.activity = vec!["Compiling wrapper".into(), "Error: build failed".into()];
        state.handle(KeyCode::Char('/'), KeyModifiers::NONE);
        assert!(state.activity_searching);
        for character in "error".chars() {
            state.handle(KeyCode::Char(character), KeyModifiers::NONE);
        }
        assert_eq!(state.activity_lines(), vec!["Error: build failed"]);
        state.handle(KeyCode::Esc, KeyModifiers::NONE);
        assert!(state.activity_query.is_empty());

        state.activity_done = true;
        state.activity_success = true;
        state.activity_app_id = Some("chat".into());
        state.handle(KeyCode::Enter, KeyModifiers::NONE);
        assert!(state.screen == Screen::Apps);
        assert!(state.query.is_empty());
        assert!(state.show_details);
    }

    #[test]
    fn renders_at_minimum_supported_size() {
        let mut terminal = Terminal::new(TestBackend::new(60, 18)).unwrap();
        let mut state = State {
            screen: Screen::Create,
            apps: vec![],
            report: DoctorReport {
                checks: vec![],
                paths: vec![],
            },
            form: CreateForm::default(),
            query: String::new(),
            searching: false,
            selected: 0,
            doctor_selected: 0,
            doctor_paths: false,
            details_scroll: 0,
            show_details: false,
            help: false,
            about: false,
            confirm_remove: false,
            review_create: false,
            activity: vec![],
            activity_scroll: 0,
            activity_query: String::new(),
            activity_searching: false,
            activity_done: false,
            activity_success: false,
            activity_editing: false,
            activity_app_id: None,
            activity_app_name: None,
            activity_started: None,
            activity_elapsed: None,
            worker: None,
            launch_result: None,
            cancel: Arc::new(AtomicBool::new(false)),
            exit_requested: false,
            message: None,
            quit: false,
        };
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let rendered = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(rendered.contains("Create an app"));
        assert!(rendered.contains("Backend"));

        state.form.name = "Example".into();
        state.form.url = "https://example.com".into();
        state.form.user_agent_preset = create::UserAgentPreset::WindowsChrome;
        state.review_create = true;
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let review = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(review.contains("Review new app"));
        assert!(review.contains("Chrome/159.0.0.0"));
        assert!(review.contains("Confirm"));
        state.review_create = false;

        state.screen = Screen::Apps;
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let footer = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(footer.contains("q Quit"));

        state.help = true;
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let help = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(help.contains("Press any key to close this help"));

        state.help = false;
        state.handle(KeyCode::Char('i'), KeyModifiers::NONE);
        assert!(state.about);
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let about = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(about.contains("About deskify"));
        assert!(about.contains(env!("CARGO_PKG_VERSION")));
        assert!(about.contains(env!("CARGO_PKG_AUTHORS")));
        assert!(about.contains(env!("CARGO_PKG_REPOSITORY")));
        state.handle(KeyCode::Esc, KeyModifiers::NONE);
        assert!(!state.about);

        state.screen = Screen::Doctor;
        state.report.checks.push(DoctorCheck {
            name: "Tauri CLI".into(),
            detail: "Missing".into(),
            status: CheckStatus::Warning,
            remedy: Some("Install Tauri CLI".into()),
        });
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let doctor = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(doctor.contains("Install Tauri CLI"));

        state.screen = Screen::Activity;
        state.activity_done = true;
        state.activity_success = true;
        state.activity_app_name = Some("Google".into());
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let completed = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(completed.contains("Google is ready"));
        assert!(completed.contains("[l] Launch"));
    }
}
