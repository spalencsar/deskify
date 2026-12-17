use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use super::{MUTED, highlight_style, panel, ui_color};
use crate::app::InstalledApp;
use crate::types::{Backend, BuildArgs, DeskifyAppConfig, ProfileScope};
use crate::validation::sanitize_app_id;

const WINDOWS_CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36";
const ANDROID_CHROME_UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Mobile Safari/537.36";
const IPHONE_SAFARI_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.7 Mobile/15E148 Safari/604.1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserAgentPreset {
    #[default]
    Default,
    WindowsChrome,
    AndroidChrome,
    IPhoneSafari,
    Custom,
}

impl UserAgentPreset {
    const ALL: [Self; 5] = [
        Self::Default,
        Self::WindowsChrome,
        Self::AndroidChrome,
        Self::IPhoneSafari,
        Self::Custom,
    ];

    fn cycle(self, forward: bool) -> Self {
        let index = Self::ALL
            .iter()
            .position(|preset| *preset == self)
            .unwrap_or(0);
        Self::ALL[(index + if forward { 1 } else { Self::ALL.len() - 1 }) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Standard (no override)",
            Self::WindowsChrome => "Windows Chrome 159",
            Self::AndroidChrome => "Android Chrome 159",
            Self::IPhoneSafari => "iPhone Safari 18.7",
            Self::Custom => "Custom",
        }
    }

    fn value(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::Custom => None,
            Self::WindowsChrome => Some(WINDOWS_CHROME_UA),
            Self::AndroidChrome => Some(ANDROID_CHROME_UA),
            Self::IPhoneSafari => Some(IPHONE_SAFARI_UA),
        }
    }

    fn from_value(value: &str) -> Self {
        if value.is_empty() {
            Self::Default
        } else {
            Self::ALL
                .iter()
                .copied()
                .find(|preset| preset.value() == Some(value))
                .unwrap_or(Self::Custom)
        }
    }
}

pub struct CreateForm {
    pub base: Option<BuildArgs>,
    pub name: String,
    pub url: String,
    pub backend: Backend,
    pub profile_scope: ProfileScope,
    pub browser_bin: String,
    pub icon: String,
    pub fullscreen: bool,
    pub dark_mode: bool,
    pub no_decorations: bool,
    pub width: String,
    pub height: String,
    pub user_agent_preset: UserAgentPreset,
    pub user_agent: String,
    pub focus: usize,
}

impl Default for CreateForm {
    fn default() -> Self {
        Self {
            base: None,
            name: String::new(),
            url: String::new(),
            backend: Backend::Chromium,
            profile_scope: ProfileScope::Isolated,
            browser_bin: String::new(),
            icon: String::new(),
            fullscreen: false,
            dark_mode: false,
            no_decorations: false,
            width: String::new(),
            height: String::new(),
            user_agent_preset: UserAgentPreset::Default,
            user_agent: String::new(),
            focus: 0,
        }
    }
}

impl CreateForm {
    pub fn from_installed(app: &InstalledApp, cfg: Option<DeskifyAppConfig>) -> Self {
        let mut form = Self {
            name: app.name.clone(),
            url: app.url.clone().unwrap_or_default(),
            backend: if app.backend == "tauri" {
                Backend::Tauri
            } else {
                Backend::Chromium
            },
            profile_scope: app.profile_scope.unwrap_or(ProfileScope::Isolated),
            ..Default::default()
        };
        if let Some(cfg) = cfg {
            form.browser_bin = cfg.browser_bin.clone().unwrap_or_default();
            form.fullscreen = cfg.fullscreen;
            form.dark_mode = cfg.dark_mode;
            form.no_decorations = cfg.no_decorations;
            form.width = cfg.width.map(|value| value.to_string()).unwrap_or_default();
            form.height = cfg
                .height
                .map(|value| value.to_string())
                .unwrap_or_default();
            form.user_agent = cfg.user_agent.clone().unwrap_or_default();
            form.user_agent_preset = UserAgentPreset::from_value(&form.user_agent);
            form.base = Some(BuildArgs {
                url: cfg.url,
                name: cfg.name,
                internal_id: app.id.clone(),
                icon: None,
                fullscreen: cfg.fullscreen,
                no_decorations: cfg.no_decorations,
                user_agent: cfg.user_agent,
                width: cfg.width,
                height: cfg.height,
                dark_mode: cfg.dark_mode,
                backend: cfg.backend,
                browser_bin: cfg.browser_bin,
                profile_scope: cfg.profile_scope,
            });
        } else {
            form.base = Some(BuildArgs {
                url: form.url.clone(),
                name: form.name.clone(),
                internal_id: app.id.clone(),
                icon: None,
                fullscreen: false,
                no_decorations: false,
                user_agent: None,
                width: None,
                height: None,
                dark_mode: false,
                backend: form.backend,
                browser_bin: None,
                profile_scope: form.profile_scope,
            });
        }
        if let Ok(paths) = crate::xdg::desktop_paths(&app.id)
            && paths.icon.is_file()
        {
            form.icon = paths.icon.to_string_lossy().into_owned();
        }
        form
    }

    pub fn input(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        match code {
            KeyCode::Tab => self.focus = (self.focus + 1) % 13,
            KeyCode::BackTab => self.focus = (self.focus + 12) % 13,
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                if matches!(self.focus, 2 | 3 | 6 | 7 | 8) =>
            {
                match self.focus {
                    2 => {
                        self.backend = if self.backend == Backend::Chromium {
                            Backend::Tauri
                        } else {
                            Backend::Chromium
                        }
                    }
                    3 => {
                        self.profile_scope = if self.profile_scope == ProfileScope::Isolated {
                            ProfileScope::Shared
                        } else {
                            ProfileScope::Isolated
                        }
                    }
                    6 => self.fullscreen = !self.fullscreen,
                    7 => self.dark_mode = !self.dark_mode,
                    8 => self.no_decorations = !self.no_decorations,
                    _ => {}
                }
            }
            KeyCode::Left | KeyCode::Right if self.focus == 11 => {
                self.user_agent_preset = self.user_agent_preset.cycle(code == KeyCode::Right);
            }
            KeyCode::Char(' ')
                if self.focus == 11 && self.user_agent_preset != UserAgentPreset::Custom =>
            {
                self.user_agent_preset = self.user_agent_preset.cycle(true);
            }
            KeyCode::Enter if self.focus == 12 => return true,
            KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                if self.focus == 11 && self.user_agent_preset != UserAgentPreset::Custom {
                    self.user_agent_preset = UserAgentPreset::Custom;
                    self.user_agent.clear();
                }
                if let Some(field) = self.active_text() {
                    field.push(c);
                }
            }
            KeyCode::Backspace => {
                if let Some(field) = self.active_text() {
                    field.pop();
                }
            }
            _ => {}
        }
        false
    }

    fn active_text(&mut self) -> Option<&mut String> {
        match self.focus {
            0 => Some(&mut self.name),
            1 => Some(&mut self.url),
            4 => Some(&mut self.browser_bin),
            5 => Some(&mut self.icon),
            9 => Some(&mut self.width),
            10 => Some(&mut self.height),
            11 if self.user_agent_preset == UserAgentPreset::Custom => Some(&mut self.user_agent),
            _ => None,
        }
    }

    pub fn build_args(&self) -> Result<BuildArgs> {
        let name = self.name.trim();
        if name.is_empty() {
            anyhow::bail!("Enter an app name");
        }
        let url = url::Url::parse(self.url.trim()).context("Enter a valid website URL")?;
        if !matches!(url.scheme(), "http" | "https") {
            anyhow::bail!("Use an http or https URL");
        }
        if !self.icon.is_empty() && !std::path::Path::new(&self.icon).is_file() {
            anyhow::bail!("The selected icon file does not exist");
        }
        let parse_dimension = |label: &str, value: &str| -> Result<Option<f64>> {
            if value.trim().is_empty() {
                return Ok(None);
            }
            let number: f64 = value
                .trim()
                .parse()
                .with_context(|| format!("{label} must be a number"))?;
            if !number.is_finite() || number <= 0.0 {
                anyhow::bail!("{label} must be positive");
            }
            Ok(Some(number))
        };
        let mut args = self.base.clone().unwrap_or(BuildArgs {
            url: String::new(),
            name: String::new(),
            internal_id: sanitize_app_id(name),
            icon: None,
            fullscreen: false,
            no_decorations: false,
            user_agent: None,
            width: None,
            height: None,
            dark_mode: false,
            backend: Backend::Chromium,
            browser_bin: None,
            profile_scope: ProfileScope::Isolated,
        });
        args.url = url.to_string();
        args.name = name.to_string();
        args.icon = (!self.icon.is_empty()).then(|| self.icon.clone());
        args.fullscreen = self.fullscreen;
        args.dark_mode = self.dark_mode;
        args.no_decorations = self.no_decorations;
        args.width = parse_dimension("Width", &self.width)?;
        args.height = parse_dimension("Height", &self.height)?;
        if self.backend == Backend::Chromium && args.width.is_some() != args.height.is_some() {
            anyhow::bail!("Chromium window size needs both width and height");
        }
        args.user_agent = match self.user_agent_preset {
            UserAgentPreset::Default => None,
            UserAgentPreset::Custom => {
                let value = self.user_agent.trim();
                if value.is_empty() {
                    anyhow::bail!("Enter a custom User-Agent or select another preset");
                }
                Some(value.to_string())
            }
            preset => preset.value().map(str::to_string),
        };
        args.backend = self.backend;
        args.browser_bin = (!self.browser_bin.is_empty()).then(|| self.browser_bin.clone());
        args.profile_scope = self.profile_scope;
        Ok(args)
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect) {
        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(4)])
            .split(area);
        let fields = [
            format!("Name             {}", self.name),
            format!("URL              {}", self.url),
            format!("Backend          {:?}  ← →", self.backend),
            format!("Profile          {:?}  ← →", self.profile_scope),
            format!(
                "Browser binary   {}",
                if self.browser_bin.is_empty() {
                    "Auto-detect"
                } else {
                    &self.browser_bin
                }
            ),
            format!(
                "Icon path        {}",
                if self.icon.is_empty() {
                    "Auto-fetch"
                } else {
                    &self.icon
                }
            ),
            format!(
                "Fullscreen       {}  Space to change",
                if self.fullscreen { "On" } else { "Off" }
            ),
            format!(
                "Dark mode        {}  Space to change",
                if self.dark_mode { "On" } else { "Off" }
            ),
            format!(
                "No decorations   {}  Space to change",
                if self.no_decorations { "On" } else { "Off" }
            ),
            format!("Width            {}", self.width),
            format!("Height           {}", self.height),
            if self.user_agent_preset == UserAgentPreset::Custom {
                format!("User agent       Custom: {}  ← →", self.user_agent)
            } else {
                format!("User agent       {}  ← →", self.user_agent_preset.label())
            },
            if self.base.is_some() {
                "Review changes  →"
            } else {
                "Review and create  →"
            }
            .to_string(),
        ];
        let items: Vec<ListItem> = fields.into_iter().map(ListItem::new).collect();
        let mut selection = ListState::default().with_selected(Some(self.focus));
        frame.render_stateful_widget(
            List::new(items)
                .block(panel(if self.base.is_some() {
                    "Edit app"
                } else {
                    "Create an app"
                }))
                .highlight_style(highlight_style())
                .highlight_symbol("› "),
            sections[0],
            &mut selection,
        );
        let hint = if self.focus == 11 {
            "Choose a preset with ← →, or type a custom User-Agent. This changes the reported identity, not the browser engine."
        } else if self.backend == Backend::Tauri {
            "Tauri uses the system WebView and compiles a wrapper. The first build may take several minutes."
        } else {
            "Chromium uses an installed browser in app mode. No local wrapper build is needed."
        };
        frame.render_widget(
            Paragraph::new(hint)
                .style(Style::default().fg(ui_color(MUTED)))
                .wrap(Wrap { trim: true })
                .block(panel(if self.focus == 11 {
                    "User-Agent guidance"
                } else {
                    "Backend guidance"
                })),
            sections[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_web_url() {
        let form = CreateForm {
            name: "Example".into(),
            url: "file:///tmp/x".into(),
            ..Default::default()
        };
        assert!(form.build_args().is_err());
    }

    #[test]
    fn editing_preserves_id_and_advanced_options() {
        let app = InstalledApp {
            id: "stable-id".into(),
            name: "Old name".into(),
            backend: "tauri".into(),
            url: Some("https://example.com".into()),
            profile_scope: Some(ProfileScope::Isolated),
        };
        let cfg = DeskifyAppConfig {
            schema_version: 1,
            id: app.id.clone(),
            name: app.name.clone(),
            url: app.url.clone().unwrap(),
            backend: Backend::Tauri,
            browser_bin: None,
            profile_scope: ProfileScope::Isolated,
            fullscreen: false,
            no_decorations: true,
            user_agent: Some("Custom UA".into()),
            width: Some(900.0),
            height: Some(700.0),
            dark_mode: false,
        };
        let mut form = CreateForm::from_installed(&app, Some(cfg));
        form.name = "New name".into();
        let args = form.build_args().unwrap();
        assert_eq!(args.internal_id, "stable-id");
        assert_eq!(args.name, "New name");
        assert!(args.no_decorations);
        assert_eq!(args.user_agent.as_deref(), Some("Custom UA"));
        assert_eq!(args.width, Some(900.0));
    }

    #[test]
    fn user_agent_presets_and_custom_input() {
        let mut form = CreateForm {
            name: "Example".into(),
            url: "https://example.com".into(),
            focus: 11,
            ..Default::default()
        };
        assert_eq!(form.build_args().unwrap().user_agent, None);

        form.input(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(form.user_agent_preset, UserAgentPreset::WindowsChrome);
        assert_eq!(
            form.build_args().unwrap().user_agent.as_deref(),
            Some(WINDOWS_CHROME_UA)
        );

        form.input(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(
            form.build_args().unwrap().user_agent.as_deref(),
            Some(ANDROID_CHROME_UA)
        );
        form.input(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(
            form.build_args().unwrap().user_agent.as_deref(),
            Some(IPHONE_SAFARI_UA)
        );

        form.input(KeyCode::Right, KeyModifiers::NONE);
        assert!(form.build_args().is_err());
        for character in "Custom UA".chars() {
            form.input(KeyCode::Char(character), KeyModifiers::NONE);
        }
        assert_eq!(
            form.build_args().unwrap().user_agent.as_deref(),
            Some("Custom UA")
        );
        form.input(KeyCode::Left, KeyModifiers::NONE);
        form.input(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(
            form.build_args().unwrap().user_agent.as_deref(),
            Some("Custom UA")
        );
    }

    #[test]
    fn typing_on_preset_selects_custom() {
        let mut form = CreateForm {
            name: "Example".into(),
            url: "https://example.com".into(),
            user_agent_preset: UserAgentPreset::WindowsChrome,
            focus: 11,
            ..Default::default()
        };
        form.input(KeyCode::Char('X'), KeyModifiers::NONE);
        assert_eq!(form.user_agent_preset, UserAgentPreset::Custom);
        assert_eq!(form.build_args().unwrap().user_agent.as_deref(), Some("X"));
    }
}
