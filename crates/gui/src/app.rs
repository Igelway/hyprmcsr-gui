use std::time::{Duration, Instant};

use iced::{Size, Task, Theme, window};
use serde::de::DeserializeOwned;

use crate::client::{self, CallError, GuiSettings};
use crate::data::{self, JarsInfo, ProfileEntry, Status};
use crate::main_screen;
use crate::notice::{Level, Notices, Origin, Place};
use crate::settings::{self, SettingsTab};
use hyprmcsr_core::protocol::Request;
use hyprmcsr_core::version::VersionInfo;

pub const APP_ID: &str = "hyprmcsr";

/// State shared by every screen: the selected profile, the daemon connection
/// data and the transient notices.
#[derive(Default)]
pub struct Shared {
    pub gui: GuiSettings,
    pub settings_width: f32,
    pub profiles: Vec<ProfileEntry>,
    pub profile: String,
    pub status: Option<Status>,
    pub jars: Option<JarsInfo>,
    pub busy: bool,
    /// Optimistic window while an explicit Minecraft launch is still starting;
    /// cleared by the next status that reports the window (or by a timeout).
    pub minecraft_starting: Option<Instant>,
    pub notices: Notices,
    pub update_checking: bool,
    pub update_report: Option<hyprmcsr_core::update::CheckReport>,
    pub update_dismissed: bool,
    /// The GUI's own build, resolved once at startup.
    pub gui_version: Option<VersionInfo>,
    /// The build the selected profile's daemon reports.
    pub daemon_version: Option<VersionInfo>,
    pub version_dismissed: bool,
}

impl Shared {
    pub fn locked(&self) -> bool {
        self.status.as_ref().map(Status::running).unwrap_or(false)
    }

    pub fn persist_gui(&mut self) {
        self.gui.profile = self.profile.clone();
        self.gui.save();
    }

    pub fn notify(
        &mut self,
        level: Level,
        origin: Origin,
        place: Place,
        action: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        self.notices
            .push(level, origin, place, action, title, detail)
    }

    pub fn resolve(&mut self, origin: Origin, action: &str) {
        self.notices.resolve(origin, action);
    }

    pub fn dismiss(&mut self, id: u64) {
        self.notices.dismiss(id);
    }

    pub fn toggle_detail(&mut self, id: u64) {
        self.notices.toggle_detail(id);
    }

    pub fn fail(
        &mut self,
        origin: Origin,
        place: Place,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.fail_with(origin, place, action, title, None)
    }

    pub fn fail_with(
        &mut self,
        origin: Origin,
        place: Place,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.busy = false;
        self.notify(Level::Error, origin, place, action, title, detail);
        Task::none()
    }

    pub fn fail_settings(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.fail(Origin::Settings, Place::SettingsTab(tab), action, title)
    }

    pub fn fail_settings_with(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.fail_with(
            Origin::Settings,
            Place::SettingsTab(tab),
            action,
            title,
            detail,
        )
    }

    pub fn warn_settings(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.notify(
            Level::Warning,
            Origin::Settings,
            Place::SettingsTab(tab),
            action,
            title,
            None,
        );
        Task::none()
    }

    pub fn fail_main(
        &mut self,
        place: Place,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.fail_with(Origin::Main, place, action, title, detail)
    }

    /// Error text across all notices, for tests and diagnostics.
    #[cfg(test)]
    pub fn error_text(&self) -> String {
        self.notices
            .items()
            .iter()
            .filter(|notice| notice.level.is_error())
            .map(|notice| notice.title.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// Non-error notice text across all notices, for tests and diagnostics.
    #[cfg(test)]
    pub fn notice_text(&self) -> String {
        self.notices
            .items()
            .iter()
            .filter(|notice| !notice.level.is_error())
            .map(|notice| notice.title.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    WindowResized(window::Id, Size),
    OpenSettings,
    CloseSettings,
    Tick,
    Refresh,
    SwitchProfile(String),

    ProfilesLoaded(Result<data::Profiles, CallError>),
    StatusLoaded(Result<Status, CallError>),
    JarsLoaded(Result<JarsInfo, CallError>),
    VersionLoaded {
        profile: String,
        result: Result<VersionInfo, CallError>,
    },
    SetFloatWindow(bool),
    SetStopDaemonOnExit(bool),
    KeyEvent(iced::keyboard::Event),
    CopyToClipboard(String),

    Main(main_screen::Message),
    Settings(settings::Message),
}

#[derive(Default)]
pub struct App {
    pub main_id: Option<window::Id>,
    pub settings_id: Option<window::Id>,
    pub shared: Shared,
    pub main: main_screen::Main,
    pub settings: settings::Settings,
}

pub(crate) fn rpc_task<T, M>(
    profile: Option<String>,
    request: Request,
    map: impl Fn(Result<T, CallError>) -> M + Send + 'static,
) -> Task<M>
where
    T: DeserializeOwned + Send + 'static,
    M: Send + 'static,
{
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || client::call(profile.as_deref(), request))
                .await
                .unwrap_or_else(|err| Err(CallError::message(format!("worker failed: {err}"))))
        },
        map,
    )
}

pub(crate) fn profiles_task() -> Task<Message> {
    rpc_task(None, Request::ProfilesList {}, Message::ProfilesLoaded)
}

pub(crate) fn status_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::Status {},
        Message::StatusLoaded,
    )
}

pub(crate) fn jars_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::JarsList {},
        Message::JarsLoaded,
    )
}

/// Asks the selected profile's daemon which build it runs. The GUI compares it
/// with its own build so a replaced binary shows up as a banner.
pub(crate) fn version_task(profile: &str) -> Task<Message> {
    let requested = profile.to_string();
    rpc_task(
        Some(profile.to_string()),
        Request::Version {},
        move |result| Message::VersionLoaded {
            profile: requested.clone(),
            result,
        },
    )
}

pub(crate) fn core_tasks(profile: &str) -> Task<Message> {
    status_task(profile)
}

impl App {
    fn open_window_count(&self) -> usize {
        usize::from(self.main_id.is_some()) + usize::from(self.settings_id.is_some())
    }

    pub fn new() -> (Self, Task<Message>) {
        let gui = GuiSettings::load();
        let profile = gui.profile.clone();
        // Install (or clear) the rule before the first window maps.
        client::set_float_rule(gui.float_window);
        let (main_id, open) = window::open(main_window_settings());
        let app = Self {
            main_id: Some(main_id),
            shared: Shared {
                gui,
                profile,
                gui_version: Some(hyprmcsr_core::version::information()),
                ..Shared::default()
            },
            settings: settings::Settings::new(),
            ..Self::default()
        };

        let task = Task::batch([
            open.map(Message::WindowOpened),
            profiles_task(),
            status_task(&app.shared.profile),
            jars_task(&app.shared.profile),
            version_task(&app.shared.profile),
        ]);
        (app, task)
    }

    pub fn title(&self, window: window::Id) -> String {
        if Some(window) == self.settings_id {
            "hyprmcsr — Settings".to_string()
        } else {
            "hyprmcsr".to_string()
        }
    }

    pub fn theme(&self, _window: window::Id) -> Theme {
        Theme::Dark
    }

    pub fn view(&self, window: window::Id) -> iced::Element<'_, Message> {
        if Some(window) == self.settings_id {
            self.settings.view(&self.shared).map(Message::Settings)
        } else {
            main_screen::view(&self.shared).map(Message::Main)
        }
    }

    pub fn subscription(&self) -> iced::Subscription<Message> {
        iced::Subscription::batch([
            window::close_events().map(Message::WindowClosed),
            window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            iced::event::listen_with(|event, status, _window| {
                let iced::Event::Keyboard(keyboard_event) = event else {
                    return None;
                };
                let escape = matches!(
                    &keyboard_event,
                    iced::keyboard::Event::KeyPressed {
                        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                        ..
                    }
                );
                if escape || status == iced::event::Status::Ignored {
                    Some(Message::KeyEvent(keyboard_event))
                } else {
                    None
                }
            }),
        ])
    }

    fn switch_profile(&mut self, name: String) -> Task<Message> {
        self.shared.profile = name;
        self.shared.persist_gui();
        self.shared.daemon_version = None;
        self.shared.version_dismissed = false;
        self.settings.reset_for_profile();
        if self.settings_id.is_some() {
            Task::batch([
                core_tasks(&self.shared.profile),
                version_task(&self.shared.profile),
                settings::tasks(&self.shared.profile),
            ])
        } else {
            Task::batch([
                core_tasks(&self.shared.profile),
                version_task(&self.shared.profile),
            ])
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) => {
                let ours = Some(id) == self.main_id || Some(id) == self.settings_id;
                if ours && self.shared.gui.float_window {
                    let expected = self.open_window_count();
                    std::thread::spawn(move || client::float_current(true, expected));
                }
                Task::none()
            }
            Message::WindowClosed(id) => {
                if Some(id) == self.main_id {
                    if self.shared.gui.stop_daemon_on_exit {
                        client::stop_started_daemons();
                    }
                    // Runtime rules would otherwise survive this process.
                    client::set_float_rule(false);
                    return iced::exit();
                }
                if Some(id) == self.settings_id {
                    self.settings_id = None;
                }
                Task::none()
            }
            Message::WindowResized(id, size) => {
                if Some(id) == self.settings_id {
                    self.shared.settings_width = size.width;
                }
                Task::none()
            }
            Message::OpenSettings => {
                if self.settings_id.is_some() {
                    return Task::none();
                }
                let settings = settings_window_settings();
                self.shared.settings_width = settings.size.width;
                if self.shared.gui.float_window {
                    // Ensure the rule exists even if startup IPC failed.
                    client::set_float_rule(true);
                }
                let (id, open) = window::open(settings);
                self.settings_id = Some(id);
                let open = open.map(Message::WindowOpened);
                Task::batch([open, settings::tasks(&self.shared.profile)])
            }
            Message::CloseSettings => match self.settings_id {
                Some(id) => window::close(id),
                None => Task::none(),
            },
            Message::Tick => {
                let now = Instant::now();
                self.shared.notices.expire(now);
                if self
                    .shared
                    .minecraft_starting
                    .is_some_and(|deadline| now >= deadline)
                {
                    self.shared.minecraft_starting = None;
                }
                if self.shared.busy {
                    return Task::none();
                }
                core_tasks(&self.shared.profile)
            }
            Message::Refresh => Task::batch([
                core_tasks(&self.shared.profile),
                settings::tasks(&self.shared.profile),
            ]),
            Message::SwitchProfile(name) => self.switch_profile(name),
            Message::ProfilesLoaded(result) => match result {
                Ok(response) => {
                    self.shared.resolve(Origin::Main, "profiles");
                    self.shared.profiles = response.profiles;
                    if !self
                        .shared
                        .profiles
                        .iter()
                        .any(|entry| entry.name == self.shared.profile)
                    {
                        let next = self
                            .shared
                            .profiles
                            .iter()
                            .find(|entry| entry.is_default)
                            .or_else(|| self.shared.profiles.first())
                            .map(|entry| entry.name.clone());
                        if let Some(next) = next {
                            return self.switch_profile(next);
                        }
                    }
                    Task::none()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "profiles",
                    "Could not load profiles.",
                    Some(err.details()),
                ),
            },
            Message::StatusLoaded(result) => match result {
                Ok(status) => {
                    self.shared.resolve(Origin::Main, "status");
                    if status.window.exists == Some(true) || !status.running() {
                        self.shared.minecraft_starting = None;
                    }
                    self.shared.status = Some(status);
                    Task::none()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "status",
                    "Daemon unreachable.",
                    Some(err.details()),
                ),
            },
            Message::JarsLoaded(result) => match result {
                Ok(jars) => {
                    self.shared.resolve(Origin::Main, "jars");
                    self.shared.jars = Some(jars);
                    Task::none()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "jars",
                    "Could not load tools.",
                    Some(err.details()),
                ),
            },
            Message::VersionLoaded { profile, result } => {
                // A late answer for the previous profile must not replace the
                // build of the current one.
                if profile == self.shared.profile {
                    self.shared.daemon_version = result.ok();
                }
                Task::none()
            }
            Message::SetFloatWindow(value) => {
                self.shared.gui.float_window = value;
                self.shared.gui.save();
                client::set_float_rule(value);
                let expected = self.open_window_count();
                std::thread::spawn(move || client::float_current(value, expected));
                self.shared.notify(
                    Level::Info,
                    Origin::Settings,
                    Place::Toast,
                    "gui.float",
                    if value {
                        "Hyprland: hyprmcsr windows are switched to floating."
                    } else {
                        "Hyprland: hyprmcsr windows are switched to tiling."
                    },
                    None,
                );
                Task::none()
            }
            Message::SetStopDaemonOnExit(value) => {
                self.shared.gui.stop_daemon_on_exit = value;
                self.shared.gui.save();
                self.shared.notify(
                    Level::Info,
                    Origin::Settings,
                    Place::Toast,
                    "gui.stop-daemon",
                    if value {
                        "The daemon will stop when this window is closed."
                    } else {
                        "The daemon keeps running after this window is closed."
                    },
                    None,
                );
                Task::none()
            }
            Message::KeyEvent(event) => {
                if self.settings_id.is_none() || self.settings.tab != SettingsTab::Input {
                    return Task::none();
                }
                self.settings.update(
                    settings::Message::InputTab(settings::input_tab::Message::KeyEvent(event)),
                    &mut self.shared,
                )
            }
            Message::CopyToClipboard(text) => iced::clipboard::write(text),
            Message::Main(message) => self.main.update(message, &mut self.shared),
            Message::Settings(message) => self.settings.update(message, &mut self.shared),
        }
    }
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(560.0, 680.0),
        min_size: Some(iced::Size::new(540.0, 660.0)),
        resizable: true,
        decorations: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

fn settings_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(980.0, 760.0),
        min_size: Some(iced::Size::new(760.0, 620.0)),
        resizable: true,
        decorations: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::main_window_settings;

    #[test]
    fn main_window_minimum_keeps_the_primary_actions_comfortable() {
        let settings = main_window_settings();
        let min = settings.min_size.expect("main window has a minimum size");
        assert!(min.width >= 540.0, "minimum width is too narrow: {min:?}");
        assert!(settings.size.width >= min.width);
        assert!(settings.size.height >= min.height);
    }
}
