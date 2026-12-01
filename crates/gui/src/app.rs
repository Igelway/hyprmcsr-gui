use std::time::Duration;

use iced::{window, Task, Theme};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::client::{self, GuiSettings, RpcResult};
use crate::data::{self, JarsInfo, ProfileEntry, Status};
use crate::main_screen;
use crate::settings;
use hyprmcsr_core::protocol::Request;

pub const APP_ID: &str = "hyprmcsr";

/// State shared by every screen: the selected profile, the daemon connection
/// data and the transient status banners.
#[derive(Default)]
pub struct Shared {
    pub gui: GuiSettings,
    pub profiles: Vec<ProfileEntry>,
    pub profile: String,
    pub status: Option<Status>,
    pub jars: Option<JarsInfo>,
    pub busy: bool,
    pub error: String,
    pub notice: String,
}

impl Shared {
    pub fn locked(&self) -> bool {
        self.status.as_ref().map(Status::running).unwrap_or(false)
    }

    pub fn persist_gui(&mut self) {
        self.gui.profile = self.profile.clone();
        self.gui.save();
    }

    pub fn fail(&mut self, message: impl Into<String>) -> Task<Message> {
        self.busy = false;
        self.error = message.into();
        Task::none()
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    OpenSettings,
    CloseSettings,
    Tick,
    Refresh,
    SwitchProfile(String),

    ProfilesLoaded(Result<data::Profiles, String>),
    StatusLoaded(Result<Status, String>),
    StateLoaded(RpcResult),
    JarsLoaded(Result<JarsInfo, String>),
    SetFloatWindow(bool),
    SetStopDaemonOnExit(bool),

    Main(main_screen::Message),
    Settings(settings::Message),
}

#[derive(Default)]
pub struct App {
    pub main_id: Option<window::Id>,
    pub settings_id: Option<window::Id>,
    pub shared: Shared,
    pub state: Option<Value>,
    pub main: main_screen::Main,
    pub settings: settings::Settings,
}

pub(crate) fn rpc_task<T, M>(
    profile: Option<String>,
    request: Request,
    map: impl Fn(Result<T, String>) -> M + Send + 'static,
) -> Task<M>
where
    T: DeserializeOwned + Send + 'static,
    M: Send + 'static,
{
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || client::call(profile.as_deref(), request))
                .await
                .unwrap_or_else(|err| Err(format!("worker failed: {err}")))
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

pub(crate) fn state_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::StateGet {},
        Message::StateLoaded,
    )
}

pub(crate) fn jars_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::JarsList {},
        Message::JarsLoaded,
    )
}

pub(crate) fn core_tasks(profile: &str) -> Task<Message> {
    Task::batch([status_task(profile), state_task(profile)])
}

impl App {
    fn open_window_count(&self) -> usize {
        usize::from(self.main_id.is_some()) + usize::from(self.settings_id.is_some())
    }

    pub fn new() -> (Self, Task<Message>) {
        let gui = GuiSettings::load();
        let profile = gui.profile.clone();
        let (main_id, open) = window::open(main_window_settings());
        let app = Self {
            main_id: Some(main_id),
            shared: Shared {
                gui,
                profile,
                ..Shared::default()
            },
            settings: settings::Settings::new(),
            ..Self::default()
        };

        let task = Task::batch([
            open.map(Message::WindowOpened),
            profiles_task(),
            status_task(&app.shared.profile),
            state_task(&app.shared.profile),
            jars_task(&app.shared.profile),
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
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick),
        ])
    }

    fn switch_profile(&mut self, name: String) -> Task<Message> {
        self.shared.profile = name;
        self.shared.persist_gui();
        self.settings.reset_for_profile();
        if self.settings_id.is_some() {
            Task::batch([
                core_tasks(&self.shared.profile),
                settings::tasks(&self.shared.profile),
            ])
        } else {
            core_tasks(&self.shared.profile)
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
                        client::stop_daemon(Some(&self.shared.profile));
                    }
                    return iced::exit();
                }
                if Some(id) == self.settings_id {
                    self.settings_id = None;
                }
                Task::none()
            }
            Message::OpenSettings => {
                if self.settings_id.is_some() {
                    return Task::none();
                }
                let (id, open) = window::open(settings_window_settings());
                self.settings_id = Some(id);
                let open = open.map(Message::WindowOpened);
                Task::batch([open, settings::tasks(&self.shared.profile)])
            }
            Message::CloseSettings => match self.settings_id {
                Some(id) => window::close(id),
                None => Task::none(),
            },
            Message::Tick => {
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
                Err(err) => self.shared.fail(format!("profiles: {err}")),
            },
            Message::StatusLoaded(result) => match result {
                Ok(status) => {
                    self.shared.status = Some(status);
                    Task::none()
                }
                Err(err) => self.shared.fail(format!("status: {err}")),
            },
            Message::StateLoaded(result) => {
                if let Ok(value) = result {
                    self.state = Some(value);
                }
                Task::none()
            }
            Message::JarsLoaded(result) => match result {
                Ok(jars) => {
                    self.shared.jars = Some(jars);
                    Task::none()
                }
                Err(err) => self.shared.fail(format!("jars: {err}")),
            },
            Message::SetFloatWindow(value) => {
                self.shared.gui.float_window = value;
                self.shared.gui.save();
                let expected = self.open_window_count();
                std::thread::spawn(move || client::float_current(value, expected));
                self.shared.notice = if value {
                    "Hyprland: hyprmcsr windows are switched to floating.".to_string()
                } else {
                    "Hyprland: hyprmcsr windows are switched to tiling.".to_string()
                };
                Task::none()
            }
            Message::SetStopDaemonOnExit(value) => {
                self.shared.gui.stop_daemon_on_exit = value;
                self.shared.gui.save();
                self.shared.notice = if value {
                    "The daemon will stop when this window is closed.".to_string()
                } else {
                    "The daemon keeps running after this window is closed.".to_string()
                };
                Task::none()
            }
            Message::Main(message) => self.main.update(message, &mut self.shared),
            Message::Settings(message) => self.settings.update(message, &mut self.shared),
        }
    }
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(520.0, 660.0),
        min_size: Some(iced::Size::new(480.0, 620.0)),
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
