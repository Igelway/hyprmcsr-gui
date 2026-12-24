use std::time::{Duration, Instant};

use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{
    Stack, button, column, container, mouse_area, opaque, row, scrollable, space, text,
};
use iced::{Alignment, Element, Fill, Font, Length, Padding, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::icons::{self, Icon};
use crate::notice::{self, HoverScope, Level, Origin, Place};
use crate::quick_launch::{self, QuickLaunchBar, QuickTool};
use crate::style;
use crate::ui::{icon_action_sized, status_dot, t_muted, tip, v_divider};
use hyprmcsr_core::protocol::{
    JarsRunReport, MinecraftLaunchReport, Request, SessionStartReport, SessionStopReport,
};

/// How long the launch action stays hidden while waiting for the Minecraft
/// window after a launch request (session auto-launch or explicit restart).
const LAUNCH_GRACE: Duration = Duration::from_secs(120);

/// Shared hint for controls that are visible but locked during a run.
pub const LOCKED_HINT: &str = "Stop the session to change settings";

#[derive(Debug, Clone, Default)]
pub struct Main;

/// What a start/stop RPC reported beyond the plain success. The daemon collects
/// cleanup problems (unbind, monitors, projector, onStart/onDestroy, world
/// cleanup) as warnings, so the GUI must not drop them.
#[derive(Debug, Clone, Default)]
pub struct SessionOutcome {
    pub autolaunch: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction {
    Start,
    Stop,
}

/// One state-reflecting primary action: Start while stopped, Stop while
/// running. Never both at once.
pub fn session_action(running: bool) -> SessionAction {
    if running {
        SessionAction::Stop
    } else {
        SessionAction::Start
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    OpenSettings,
    SelectProfile(String),
    StartSession,
    StopSession,
    StartMinecraft,
    SessionDone {
        start: bool,
        result: Result<SessionOutcome, CallError>,
    },
    MinecraftDone {
        result: Result<MinecraftLaunchReport, CallError>,
    },
    RunJar(String),
    RunJarDone {
        name: String,
        result: Result<JarsRunReport, CallError>,
    },
    NoticeDismiss(u64),
    NoticeToggle(u64),
    NoticeOpen(u64),
    NoticeHover(HoverScope, bool),
    Copy(String),
    CheckUpdates,
    UpdateChecked(Result<hyprmcsr_core::update::CheckReport, String>),
    SetQuickLaunchBar(QuickLaunchBar),
    SetCompactMainWindow(bool),
    QuickLaunchHover(bool),
}

impl Main {
    pub fn update(&mut self, message: Message, shared: &mut Shared) -> Task<app::Message> {
        match message {
            Message::OpenSettings => {
                if shared.locked() {
                    return shared.fail_main(Place::Toast, "session.locked", LOCKED_HINT, None);
                }
                Task::done(app::Message::OpenSettings)
            }
            Message::SelectProfile(name) => {
                if shared.locked() {
                    return shared.fail_main(
                        Place::Toast,
                        "session.locked",
                        "Stop the running session before editing the profile.",
                        None,
                    );
                }
                if name == shared.profile {
                    return Task::none();
                }
                Task::done(app::Message::SwitchProfile(name))
            }
            Message::SetQuickLaunchBar(state) => Task::done(app::Message::SetQuickLaunchBar(state)),
            Message::SetCompactMainWindow(value) => {
                Task::done(app::Message::SetCompactMainWindow(value))
            }
            Message::QuickLaunchHover(hovered) => {
                Task::done(app::Message::QuickLaunchHover(hovered))
            }
            Message::StartSession => {
                if shared.no_profile() {
                    shared.notify(
                        Level::Warning,
                        Origin::Main,
                        Place::Toast,
                        "profile.required",
                        "Create a profile in Settings before starting a session.",
                        None,
                    );
                    return Task::none();
                }
                if shared.locked() {
                    return shared.fail_main(
                        Place::Toast,
                        "session.locked",
                        "A session is already running.",
                        None,
                    );
                }
                shared.busy = true;
                app::rpc_task::<SessionStartReport, _>(
                    Some(shared.profile.clone()),
                    Request::SessionStart {
                        start_tools: Some(true),
                        close_prism: Some(false),
                    },
                    |result| {
                        app::Message::Main(Message::SessionDone {
                            start: true,
                            result: result.map(|report| SessionOutcome {
                                autolaunch: report.autolaunch,
                                warnings: report.warnings,
                            }),
                        })
                    },
                )
            }
            Message::StopSession => {
                shared.busy = true;
                app::rpc_task::<SessionStopReport, _>(
                    Some(shared.profile.clone()),
                    Request::SessionStop {},
                    |result| {
                        app::Message::Main(Message::SessionDone {
                            start: false,
                            result: result.map(|report| SessionOutcome {
                                autolaunch: None,
                                warnings: report.warnings,
                            }),
                        })
                    },
                )
            }
            Message::StartMinecraft => {
                if shared.no_profile()
                    || shared.busy
                    || shared.minecraft_starting.is_some()
                    || !shared.locked()
                {
                    return Task::none();
                }
                shared.busy = true;
                shared.minecraft_starting = Some(Instant::now() + LAUNCH_GRACE);
                app::rpc_task::<MinecraftLaunchReport, _>(
                    Some(shared.profile.clone()),
                    Request::MinecraftLaunch {},
                    |result| app::Message::Main(Message::MinecraftDone { result }),
                )
            }
            Message::MinecraftDone { result } => {
                shared.busy = false;
                let action = "minecraft.launch";
                match result {
                    Ok(report) => {
                        shared.resolve(Origin::Main, action);
                        shared.minecraft_starting = Some(Instant::now() + LAUNCH_GRACE);
                        let warnings = report.warnings;
                        if warnings.is_empty() {
                            shared.notify(
                                Level::Success,
                                Origin::Main,
                                Place::Toast,
                                action,
                                format!("Starting Minecraft ({}).", report.instance_id),
                                None,
                            );
                        } else {
                            shared.notify(
                                Level::Warning,
                                Origin::Main,
                                Place::Toast,
                                action,
                                format!(
                                    "Starting Minecraft ({}) with warnings: {}",
                                    report.instance_id,
                                    warnings.join(" ")
                                ),
                                None,
                            );
                        }
                        app::core_tasks(&shared.profile)
                    }
                    Err(err) => {
                        shared.minecraft_starting = None;
                        shared.fail_main(
                            Place::Toast,
                            action,
                            format!("Could not start Minecraft: {}", err.summary()),
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::SessionDone { start, result } => {
                shared.busy = false;
                let action = if start {
                    "session.start"
                } else {
                    "session.stop"
                };
                match result {
                    Ok(outcome) => {
                        shared.resolve(Origin::Main, action);
                        if start && outcome.autolaunch.is_some() {
                            shared.minecraft_starting = Some(Instant::now() + LAUNCH_GRACE);
                        } else if !start {
                            shared.minecraft_starting = None;
                        }
                        // Cleanup problems are warnings, not failures: the
                        // session is over, but the user must see what is left.
                        let (level, title) = if outcome.warnings.is_empty() {
                            (
                                Level::Success,
                                if start {
                                    "Session started."
                                } else {
                                    "Session stopped."
                                },
                            )
                        } else {
                            (
                                Level::Warning,
                                if start {
                                    "Session started with warnings."
                                } else {
                                    "Session stopped with warnings."
                                },
                            )
                        };
                        let detail =
                            (!outcome.warnings.is_empty()).then(|| outcome.warnings.join("\n"));
                        shared.notify(level, Origin::Main, Place::Toast, action, title, detail);
                        let tasks = app::core_tasks(&shared.profile);
                        if start {
                            Task::batch([
                                tasks,
                                Task::done(app::Message::RefreshInputAfterSession {
                                    profile: shared.profile.clone(),
                                }),
                            ])
                        } else {
                            tasks
                        }
                    }
                    Err(err) => shared.fail_main(
                        Place::Toast,
                        action,
                        format!(
                            "{}: {}",
                            if start {
                                "Could not start the session"
                            } else {
                                "Could not stop the session"
                            },
                            err.summary()
                        ),
                        Some(err.details()),
                    ),
                }
            }
            Message::RunJar(name) => {
                if shared.no_profile() {
                    return Task::none();
                }
                shared.busy = true;
                let launch_name = name.clone();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::JarsRun { name, args: None },
                    move |result| {
                        app::Message::Main(Message::RunJarDone {
                            name: launch_name.clone(),
                            result,
                        })
                    },
                )
            }
            Message::RunJarDone { name, result } => {
                shared.busy = false;
                let action = format!("jars.run:{name}");
                match result {
                    Ok(report) => {
                        shared.resolve(Origin::Main, &action);
                        shared.notify(
                            Level::Success,
                            Origin::Main,
                            Place::Toast,
                            action,
                            format!("Started {name} (pid {}).", report.pid),
                            None,
                        );
                        app::jars_task(&shared.profile)
                    }
                    Err(err) => shared.fail_main(
                        Place::Toast,
                        &action,
                        format!("Could not launch {name}: {}", err.summary()),
                        Some(err.details()),
                    ),
                }
            }
            Message::NoticeDismiss(id) => {
                shared.dismiss(id);
                Task::none()
            }
            Message::NoticeToggle(id) => {
                shared.toggle_detail(id);
                Task::none()
            }
            Message::NoticeOpen(id) => {
                shared.notices.expand_notice(id);
                Task::done(app::Message::SetCompactMainWindow(false))
            }
            Message::NoticeHover(scope, hovered) => {
                let now = Instant::now();
                if hovered {
                    shared.notices.pause(scope, now);
                } else {
                    shared.notices.resume(scope, now);
                }
                Task::none()
            }
            Message::Copy(text) => Task::done(app::Message::CopyToClipboard(text)),
            Message::CheckUpdates => {
                if shared.locked() {
                    return shared.fail_main(
                        Place::Toast,
                        "session.locked",
                        "Stop the running session before checking for updates.",
                        None,
                    );
                }
                if shared.update_checking {
                    return Task::none();
                }
                shared.update_checking = true;
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(|| {
                            let mut options = hyprmcsr_core::update::CheckOptions::from_env();
                            options.refresh = true;
                            hyprmcsr_core::update::check(&options).map_err(|err| err.to_string())
                        })
                        .await
                        .unwrap_or_else(|err| Err(format!("update check worker failed: {err}")))
                    },
                    |result| app::Message::Main(Message::UpdateChecked(result)),
                )
            }
            Message::UpdateChecked(result) => {
                shared.update_checking = false;
                match result {
                    Ok(report) => {
                        if report.available {
                            let mut lines = Vec::new();
                            if !report.recommendation.trim().is_empty() {
                                lines.push(report.recommendation.clone());
                            }
                            if let Some(note) = &report.note {
                                lines.push(note.clone());
                            }
                            if let Some(url) = &report.release_url {
                                lines.push(url.clone());
                            }
                            let detail = (!lines.is_empty()).then(|| lines.join("\n"));
                            shared.notify_sticky(
                                Level::Info,
                                Origin::Main,
                                Place::Toast,
                                "update.check",
                                format!(
                                    "Update available: hyprmcsr {} (current {}).",
                                    report.latest, report.current
                                ),
                                detail,
                            );
                        } else {
                            shared.notify(
                                Level::Success,
                                Origin::Main,
                                Place::Toast,
                                "update.check",
                                format!("hyprmcsr is up to date ({}).", report.latest),
                                None,
                            );
                        }
                    }
                    Err(error) => {
                        shared.notify(
                            Level::Warning,
                            Origin::Main,
                            Place::Toast,
                            "update.check",
                            "Could not check for updates.",
                            Some(error),
                        );
                    }
                }
                Task::none()
            }
        }
    }
}

fn session_retry(notice: &notice::Notice) -> Option<Message> {
    if notice.level != Level::Error {
        return None;
    }
    match notice.action.as_str() {
        "session.start" => Some(Message::StartSession),
        "session.stop" => Some(Message::StopSession),
        _ => None,
    }
}

fn notice_retry(notice: &notice::Notice, busy: bool) -> Option<notice::NoticeRetry<Message>> {
    session_retry(notice).map(|message| notice::NoticeRetry {
        message,
        enabled: !busy,
    })
}

fn profile_color(shared: &Shared) -> Option<style::ProfileColor> {
    shared
        .profiles
        .iter()
        .find(|entry| entry.name == shared.profile)
        .and_then(|entry| entry.color)
}

fn repositories(shared: &Shared) -> Vec<QuickTool> {
    shared
        .jars
        .as_ref()
        .map(|jars| quick_launch::tools(&jars.repositories))
        .unwrap_or_default()
}

fn font_medium() -> Font {
    Font {
        weight: Weight::Medium,
        ..Font::DEFAULT
    }
}

fn font_semibold() -> Font {
    Font {
        weight: Weight::Semibold,
        ..Font::DEFAULT
    }
}

fn stop_square<'a, M: 'a>() -> Element<'a, M> {
    container(text(""))
        .width(Length::Fixed(11.0))
        .height(Length::Fixed(11.0))
        .style(style::stop_square)
        .into()
}

fn header<'a>(shared: &'a Shared, running: bool) -> Element<'a, Message> {
    let mut picker = row![container(t_muted("Profile").size(13)).padding([6, 10]),]
        .spacing(6)
        .align_y(Alignment::Center);
    if shared.profiles.is_empty() {
        picker = picker.push(t_muted("No profile yet").size(13));
    } else {
        for entry in &shared.profiles {
            let active = entry.name == shared.profile;
            let mut content = row![].spacing(8).align_y(Alignment::Center);
            if active {
                let color = entry
                    .color
                    .map(style::profile_dot_color)
                    .unwrap_or_else(style::accent);
                content = content.push(
                    container(text(""))
                        .width(11)
                        .height(11)
                        .style(style::dot(color)),
                );
            }
            content = content.push(text(entry.name.clone()).size(14));
            let chip = button(content)
                .padding([6, 14])
                .style(style::profile_chip(active, running));
            let chip: Element<'a, Message> = if running {
                tip(chip, "Profile – stop the session to switch it")
            } else {
                chip.on_press(Message::SelectProfile(entry.name.clone()))
                    .into()
            };
            picker = picker.push(chip);
        }
    }

    let update_hint = if shared.update_checking {
        "Checking for updates…".to_string()
    } else if running {
        "Check for updates – stop the session to change it".to_string()
    } else {
        "Check for updates".to_string()
    };
    let update = icon_action_sized(
        Icon::Update,
        update_hint,
        (!running && !shared.update_checking).then_some(Message::CheckUpdates),
        style::icon_button,
        44.0,
        40.0,
        20.0,
    );
    let settings = icon_action_sized(
        Icon::Gear,
        if running {
            "Settings – stop the session to change them".to_string()
        } else {
            "Settings".to_string()
        },
        (!running).then_some(Message::OpenSettings),
        style::icon_button,
        44.0,
        40.0,
        20.0,
    );

    let mut actions = row![update, settings].spacing(8).align_y(Alignment::Center);
    if running && !shared.gui.compact_main_window {
        actions = actions.push(icon_action_sized(
            Icon::ChevronUp,
            "Collapse window",
            Some(Message::SetCompactMainWindow(true)),
            style::icon_button,
            44.0,
            40.0,
            20.0,
        ));
    }
    row![picker, space::horizontal(), actions]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

fn start_button(shared: &Shared, color: Option<style::ProfileColor>) -> Element<'_, Message> {
    let no_profile = shared.no_profile();
    let enabled = !shared.busy && !no_profile;
    let content = row![
        icons::image::<Message>(Icon::Play, 18.0, if enabled { 1.0 } else { 0.38 }),
        text("Start session").size(17).font(font_semibold()),
    ]
    .spacing(9)
    .align_y(Alignment::Center);
    let button = button(content).padding([12, 20]);
    let button = match color {
        Some(color) => button.style(style::session_start(color)),
        None => button.style(style::primary_button),
    };
    let button = if enabled {
        button.on_press(Message::StartSession)
    } else {
        button
    };
    tip(
        button,
        if no_profile {
            "Create a profile in Settings first."
        } else {
            "Apply binds, monitors and tools for the selected profile."
        },
    )
}

fn stop_button<'a>(shared: &'a Shared, label: &'static str, compact: bool) -> Element<'a, Message> {
    let enabled = !shared.busy;
    let content = row![
        stop_square::<Message>(),
        text(label)
            .size(if compact { 14.5 } else { 16.0 })
            .font(font_medium()),
    ]
    .spacing(if compact { 7.0 } else { 9.0 })
    .align_y(Alignment::Center);
    let button = if compact {
        let centered = container(content).height(Fill).center_y(Fill);
        button(centered)
            .padding([0, 13])
            .height(Length::Fixed(42.0))
            .style(style::compact_stop)
    } else {
        button(content)
            .padding([12, 18])
            .style(style::stop_button_large)
    };
    let button = if enabled {
        button.on_press(Message::StopSession)
    } else {
        button
    };
    tip(
        button,
        "End the session and restore binds, monitors and input settings.",
    )
}

fn minecraft_status(shared: &Shared) -> (bool, &'static str) {
    let running = shared.locked();
    let minecraft_running = shared
        .status
        .as_ref()
        .and_then(|status| status.window.exists)
        .unwrap_or(false);
    let launchable = shared
        .status
        .as_ref()
        .map(|status| status.minecraft_launchable)
        .unwrap_or(false);
    if !running {
        (false, "Start a session to launch Minecraft.")
    } else if minecraft_running {
        (false, "Minecraft is already running.")
    } else if !launchable {
        (false, "Configure a Minecraft launcher in Settings.")
    } else if shared.busy || shared.minecraft_starting.is_some() {
        (false, "Minecraft is launching…")
    } else {
        (true, "Start Minecraft · restart after a crash")
    }
}

fn centered_tile_content<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content.into())
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .center_y(Fill)
        .into()
}

fn minecraft_tile(shared: &Shared, compact: bool) -> Element<'_, Message> {
    let (enabled, hint) = minecraft_status(shared);
    let icon_size = if compact { 24.0 } else { 28.0 };
    let icon_opacity = if enabled && !shared.busy { 1.0 } else { 0.38 };
    let content: Element<'_, Message> = if compact {
        centered_tile_content(icons::image::<Message>(
            Icon::Minecraft,
            icon_size,
            icon_opacity,
        ))
    } else {
        centered_tile_content(
            column![
                icons::image::<Message>(Icon::Minecraft, icon_size, icon_opacity),
                t_muted("Minecraft").size(11.5),
            ]
            .spacing(5)
            .align_x(Alignment::Center),
        )
    };
    let (width, height, style_fn) = if compact {
        (
            42.0,
            42.0,
            style::compact_tile as fn(&iced::Theme, button::Status) -> button::Style,
        )
    } else {
        (
            86.0,
            84.0,
            style::tile as fn(&iced::Theme, button::Status) -> button::Style,
        )
    };
    let button = button(content)
        .padding(0)
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(style_fn);
    let button = if enabled {
        button.on_press(Message::StartMinecraft)
    } else {
        button
    };
    tip(button, format!("Minecraft\n{hint}"))
}

fn tool_tile<'a>(tool: &QuickTool, shared: &Shared, compact: bool) -> Element<'a, Message> {
    let enabled = !shared.busy && !shared.no_profile();
    let hint = match &tool.slug {
        Some(slug) => format!("{}\n{}", tool.name, slug),
        None => tool.name.clone(),
    };
    let code_size = if compact { 14.0 } else { 19.0 };
    let code: Element<'a, Message> = if enabled {
        text(tool.code.clone())
            .size(code_size)
            .font(font_semibold())
            .into()
    } else {
        t_muted(tool.code.clone())
            .size(code_size)
            .font(font_semibold())
            .into()
    };
    let content: Element<'a, Message> = if compact {
        centered_tile_content(code)
    } else {
        let label = quick_launch::short_label(&tool.name, 10);
        centered_tile_content(
            column![code, t_muted(label).size(11.5)]
                .spacing(5)
                .align_x(Alignment::Center),
        )
    };
    let (width, height, style_fn) = if compact {
        (
            42.0,
            42.0,
            style::compact_tile as fn(&iced::Theme, button::Status) -> button::Style,
        )
    } else {
        (
            86.0,
            84.0,
            style::tile as fn(&iced::Theme, button::Status) -> button::Style,
        )
    };
    let button = button(content)
        .padding(0)
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(style_fn);
    let button = if enabled {
        button.on_press(Message::RunJar(tool.name.clone()))
    } else {
        button
    };
    tip(button, hint)
}

fn compact_divider<'a, M: 'a>() -> Element<'a, M> {
    container(v_divider(28.0))
        .padding(Padding {
            left: 3.0,
            right: 3.0,
            ..Padding::ZERO
        })
        .into()
}

fn compact_action<'a>(icon: Icon, hint: &'static str, on_press: Message) -> Element<'a, Message> {
    icon_action_sized(
        icon,
        hint,
        Some(on_press),
        style::compact_button,
        36.0,
        42.0,
        20.0,
    )
}

fn compact_counter<'a>(tools: &[QuickTool]) -> Element<'a, Message> {
    let content = row![
        text(format!("+{}", tools.len()))
            .size(14.5)
            .font(font_medium()),
        icons::image::<Message>(Icon::ChevronRight, 14.0, 1.0),
    ]
    .spacing(3)
    .align_y(Alignment::Center);
    let centered = container(content).height(Fill).center_y(Fill);
    let button = button(centered)
        .padding([0, 10])
        .height(Length::Fixed(42.0))
        .style(style::compact_button)
        .on_press(Message::SetQuickLaunchBar(QuickLaunchBar::Expanded));
    tip(button, format!("Show quick launch\n{} tools", tools.len()))
}

const COMPACT_BINDS_ICON_OPACITY: f32 = 0.7;
const COMPACT_BINDS_OFF_OPACITY: f32 = 1.0;
const COMPACT_BINDS_HOVER_HEIGHT: f32 = 42.0;
const COMPACT_KANATA_MARKER_WIDTH: f32 = 10.0;
const COMPACT_KANATA_MARKER_HEIGHT: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompactInputStatus {
    pub binds_enabled: bool,
    pub kanata_active: bool,
}

impl CompactInputStatus {
    pub fn from_shared(shared: &Shared) -> Option<Self> {
        let status = shared.status.as_ref()?;
        Some(Self {
            binds_enabled: status.binds_enabled,
            kanata_active: status.kanata.active(),
        })
    }

    pub fn icon(&self) -> Icon {
        if self.binds_enabled {
            Icon::Keyboard
        } else {
            Icon::KeyboardOff
        }
    }

    pub fn icon_opacity(&self) -> f32 {
        if self.binds_enabled {
            COMPACT_BINDS_ICON_OPACITY
        } else {
            COMPACT_BINDS_OFF_OPACITY
        }
    }

    pub fn shows_kanata_marker(&self) -> bool {
        self.kanata_active
    }

    pub fn tooltip(&self) -> String {
        let binds = if self.binds_enabled {
            "Binds on"
        } else {
            "Binds off"
        };
        if self.kanata_active {
            format!("{binds}\nKanata on")
        } else {
            binds.to_string()
        }
    }
}

fn compact_binds_indicator<'a>(status: CompactInputStatus) -> Element<'a, Message> {
    let icon = icons::image::<Message>(
        status.icon(),
        app::COMPACT_BINDS_ICON_WIDTH,
        status.icon_opacity(),
    );
    let content: Element<'a, Message> = if status.shows_kanata_marker() {
        column![
            icon,
            container(text(""))
                .width(Length::Fixed(COMPACT_KANATA_MARKER_WIDTH))
                .height(Length::Fixed(COMPACT_KANATA_MARKER_HEIGHT))
                .style(style::stripe(style::accent())),
        ]
        .spacing(2)
        .align_x(Alignment::Center)
        .into()
    } else {
        icon
    };
    let hover_area = container(content)
        .center_x(Length::Fixed(app::COMPACT_BINDS_ICON_WIDTH))
        .center_y(Length::Fixed(COMPACT_BINDS_HOVER_HEIGHT));
    tip(hover_area, status.tooltip())
}

const COMPACT_OUTER_PADDING: f32 = 9.0 + 13.0;
const COMPACT_STRIPE_AND_GAP: f32 = 4.0 + 13.0;
const COMPACT_ROW_GAP: f32 = 8.0;
const COMPACT_PROFILE_DOT_AND_GAP: f32 = 10.0 + 8.0;
const COMPACT_PROFILE_CHAR_WIDTH: f32 = 9.0;
const COMPACT_DIVIDER_WIDTH: f32 = 1.0 + 3.0 + 3.0;
const COMPACT_STOP_WIDTH: f32 = 80.0;
const COMPACT_ACTION_WIDTH: f32 = 36.0;
const COMPACT_TILE_WIDTH: f32 = 42.0;
const COMPACT_TILE_GAP: f32 = 8.0;

/// Width left for tool tiles in the expanded compact bar after reserving the
/// profile, Stop, collapse and expand controls inside the fitted window. The
/// view wraps the tiles in a bounded horizontal scrollable using this budget
/// so many tools never clip the controls out of the fitted compact window.
pub fn compact_expanded_tool_viewport(profile_chars: usize) -> f32 {
    let window = crate::app::compact_main_size(QuickLaunchBar::Expanded, profile_chars).width;
    let crow_width = window - COMPACT_OUTER_PADDING - COMPACT_STRIPE_AND_GAP;
    let profile_width =
        COMPACT_PROFILE_DOT_AND_GAP + profile_chars as f32 * COMPACT_PROFILE_CHAR_WIDTH;
    // crow has six children: profile, divider, quick area, divider, Stop and
    // the expand chevron.
    let chrome = profile_width
        + app::COMPACT_BINDS_ICON_RESERVED_WIDTH
        + 2.0 * COMPACT_DIVIDER_WIDTH
        + COMPACT_STOP_WIDTH
        + COMPACT_ACTION_WIDTH
        + 5.0 * COMPACT_ROW_GAP;
    let quick_width = (crow_width - chrome).max(0.0);
    // The quick area holds Minecraft, the tool viewport, the collapse chevron
    // and two gaps.
    (quick_width - COMPACT_TILE_WIDTH - COMPACT_ACTION_WIDTH - 2.0 * COMPACT_TILE_GAP).max(0.0)
}

fn compact_view<'a>(shared: &'a Shared) -> Element<'a, Message> {
    let color = profile_color(shared)
        .map(style::profile_stripe_color)
        .unwrap_or_else(style::border_strong);
    let tools = repositories(shared);
    let mut profile = row![
        status_dot(style::ok()),
        text(shared.profile.clone()).size(15).font(font_medium())
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(status) = CompactInputStatus::from_shared(shared) {
        profile = profile.push(compact_binds_indicator(status));
    }

    let notice = shared.notices.latest_in_window(Origin::Main);
    let mut quick: Vec<Element<'a, Message>> = Vec::new();
    if let Some(notice) = notice {
        quick.push(
            mouse_area(compact_notice(notice, shared))
                .on_enter(Message::NoticeHover(HoverScope::Main, true))
                .on_exit(Message::NoticeHover(HoverScope::Main, false))
                .into(),
        );
    } else {
        match shared.gui.quick_launch_bar {
            QuickLaunchBar::Expanded => {
                let mut tool_row = row![].spacing(COMPACT_TILE_GAP).align_y(Alignment::Center);
                for tool in &tools {
                    tool_row = tool_row.push(tool_tile(tool, shared, true));
                }
                let viewport = compact_expanded_tool_viewport(shared.profile.chars().count());
                let tools_scroll = scrollable(tool_row)
                    .horizontal()
                    .height(Length::Fixed(42.0));
                let tools_view: Element<'a, Message> = container(tools_scroll)
                    .width(Fill)
                    .max_width(viewport)
                    .clip(true)
                    .into();
                quick.push(
                    row![
                        minecraft_tile(shared, true),
                        tools_view,
                        compact_action(
                            Icon::ChevronLeft,
                            "Collapse quick launch",
                            Message::SetQuickLaunchBar(QuickLaunchBar::Collapsed),
                        ),
                    ]
                    .spacing(COMPACT_TILE_GAP)
                    .align_y(Alignment::Center)
                    .width(Fill)
                    .into(),
                );
            }
            QuickLaunchBar::Collapsed => {
                quick.push(minecraft_tile(shared, true));
                quick.push(compact_counter(&tools));
            }
            QuickLaunchBar::Hidden => {
                quick.push(minecraft_tile(shared, true));
            }
        }
    }
    let notice_shown = notice.is_some();
    let expanded_without_notice =
        !notice_shown && shared.gui.quick_launch_bar == QuickLaunchBar::Expanded;
    let mut quick_row = row![].spacing(8).align_y(Alignment::Center);
    if notice_shown || expanded_without_notice {
        quick_row = quick_row.width(Fill);
    }
    for child in quick {
        quick_row = quick_row.push(child);
    }
    // Notice hover must not drive quick-launch auto-collapse, so the
    // QuickLaunchHover wrapper only exists when the quick-launch row is shown.
    let quick_area: Element<'a, Message> = if notice_shown {
        quick_row.into()
    } else {
        mouse_area(quick_row)
            .on_enter(Message::QuickLaunchHover(true))
            .on_exit(Message::QuickLaunchHover(false))
            .into()
    };
    let mut children: Vec<Element<'a, Message>> =
        vec![profile.into(), compact_divider::<Message>(), quick_area];
    children.push(compact_divider::<Message>());
    children.push(stop_button(shared, "Stop", true));
    children.push(compact_action(
        Icon::ChevronDown,
        "Expand full window",
        Message::SetCompactMainWindow(false),
    ));

    let mut crow = row![].spacing(8).align_y(Alignment::Center).width(Fill);
    for child in children {
        crow = crow.push(child);
    }
    let stripe = container(text(""))
        .width(4)
        .height(32)
        .style(style::stripe(color));
    let content = row![stripe, crow].spacing(13).align_y(Alignment::Center);
    container(content)
        .padding(Padding {
            top: 11.0,
            right: 13.0,
            bottom: 11.0,
            left: 9.0,
        })
        .width(Fill)
        .height(Fill)
        .style(style::window)
        .into()
}

fn compact_notice_title(notice: &notice::Notice) -> String {
    if notice.level == Level::Error {
        let first = notice.title.lines().next().unwrap_or("").trim();
        let headline = first.split(": ").next().unwrap_or(first).trim();
        let headline = if headline.is_empty() { first } else { headline };
        return truncate_compact_title(headline, 40);
    }
    if notice.level != Level::Warning {
        return notice.title.clone();
    }
    let Some(detail) = notice.detail.as_deref() else {
        return notice.title.clone();
    };
    let mut lines = detail
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return notice.title.clone();
    };
    let more = lines.count();
    if more > 0 {
        format!("{first} (+{more} more)")
    } else {
        first.to_string()
    }
}

fn truncate_compact_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_string();
    }
    let mut shortened: String = title.chars().take(max_chars.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

fn compact_notice<'a>(notice: &'a notice::Notice, shared: &'a Shared) -> Element<'a, Message> {
    let mut line = row![
        container(text(""))
            .width(3)
            .height(24)
            .style(style::stripe(notice.level.color())),
        mouse_area(
            text(compact_notice_title(notice))
                .size(12.0)
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph)
        )
        .on_press(Message::NoticeOpen(notice.id))
        .interaction(iced::mouse::Interaction::Pointer),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let retry = notice_retry(notice, shared.busy);
    let has_copy = notice.detail.is_some() || notice.level == Level::Error;
    let show_copy = has_copy && shared.gui.quick_launch_bar == QuickLaunchBar::Expanded;
    if show_copy {
        let copy = button(text("Copy").size(10.5))
            .padding([3, 6])
            .style(style::secondary_button)
            .on_press(Message::Copy(notice::copy_payload(notice)));
        line = line.push(copy);
    }
    if let Some(retry) = retry {
        let retry_button = button(text("Retry").size(10.5))
            .padding([3, 6])
            .style(style::secondary_button);
        let retry_button = if retry.enabled {
            retry_button.on_press(retry.message)
        } else {
            retry_button
        };
        line = line.push(tip(retry_button, "Retry the last failed action."));
    }
    let dismiss = icon_action_sized(
        Icon::Close,
        "Dismiss notice",
        Some(Message::NoticeDismiss(notice.id)),
        style::secondary_button,
        30.0,
        30.0,
        13.0,
    );
    line = line.push(dismiss);

    opaque(
        container(line)
            .padding([0, 8])
            .height(Length::Fixed(42.0))
            .width(Fill)
            .clip(true)
            .align_y(Alignment::Center)
            .style(style::notice_card),
    )
}

fn quick_card<'a>(shared: &'a Shared, running: bool) -> Element<'a, Message> {
    if shared.no_profile() {
        return container(
            column![
                text("Quick launch").size(19).font(font_medium()),
                t_muted("Create a profile in Settings to use Quick launch.").size(12),
            ]
            .spacing(14),
        )
        .padding(Padding {
            top: 16.0,
            right: 20.0,
            bottom: 20.0,
            left: 20.0,
        })
        .width(Fill)
        .style(style::card)
        .into();
    }
    let tools = repositories(shared);
    let mut tiles = row![minecraft_tile(shared, false)]
        .spacing(10)
        .align_y(Alignment::Center);
    for tool in &tools {
        tiles = tiles.push(tool_tile(tool, shared, false));
    }
    let tiles_row: Element<'a, Message> = if tools.len() + 1 > 7 {
        scrollable(tiles)
            .horizontal()
            .height(Length::Fixed(84.0))
            .into()
    } else {
        tiles.into()
    };
    let mut head = row![text("Quick launch").size(19).font(font_medium())]
        .spacing(12)
        .align_y(Alignment::Center);
    if !running {
        head = head
            .push(space::horizontal())
            .push(t_muted("Click to launch · hover for the name").size(12.5));
    }
    let mut card_content = column![head].spacing(14);
    if shared.jars.is_none() {
        card_content = card_content.push(t_muted("Loading tools…").size(12));
    } else if shared
        .jars
        .as_ref()
        .is_some_and(|jars| jars.repositories.is_empty())
    {
        card_content = card_content
            .push(t_muted("No run-jar programs. Add repositories in Tools & Repos.").size(12));
    }
    card_content = card_content.push(tiles_row);
    container(card_content)
        .padding(Padding {
            top: 16.0,
            right: 20.0,
            bottom: 20.0,
            left: 20.0,
        })
        .width(Fill)
        .style(style::card)
        .into()
}

pub(crate) fn status_heading(shared: &Shared) -> &'static str {
    if shared.no_profile() {
        return "Stopped";
    }
    shared
        .status
        .as_ref()
        .map(|status| status.session_label())
        .unwrap_or("Connecting…")
}

pub fn view(shared: &Shared) -> Element<'_, Message> {
    let running = shared.locked();
    if running && shared.gui.compact_main_window {
        return compact_view(shared);
    }

    let color = profile_color(shared);
    let (status_label, dot_color) = match shared.status.as_ref() {
        Some(status) => (
            status_heading(shared).to_string(),
            if status.running() {
                style::ok()
            } else {
                style::muted()
            },
        ),
        None => (status_heading(shared).to_string(), style::muted()),
    };

    let big = text(status_label).size(25).font(font_medium());
    let title: Element<'_, Message> = row![status_dot(dot_color), big]
        .spacing(12)
        .align_y(Alignment::Center)
        .into();

    let mut hero_main = column![title].spacing(4);
    if !running && shared.no_profile() {
        hero_main = hero_main.push(
            container(t_muted("No profile yet. Open Settings to create one.").size(13)).padding(
                Padding {
                    left: 23.0,
                    ..Padding::ZERO
                },
            ),
        );
    } else if !running {
        hero_main = hero_main.push(
            container(
                row![
                    t_muted("Applies binds, monitors and tools for profile ").size(13),
                    text(shared.profile.clone()).size(13).font(font_semibold()),
                    t_muted(".").size(13),
                ]
                .spacing(0),
            )
            .padding(Padding {
                left: 23.0,
                ..Padding::ZERO
            }),
        );
    }

    let action: Element<'_, Message> = match session_action(running) {
        SessionAction::Start => start_button(shared, color),
        SessionAction::Stop => stop_button(shared, "Stop session", false),
    };
    let hero_column = column![
        row![hero_main, space::horizontal(), action]
            .spacing(16)
            .align_y(Alignment::Center)
    ]
    .spacing(10);

    let hero: Element<'_, Message> = container(hero_column)
        .padding(Padding {
            top: 16.0,
            right: 20.0,
            bottom: 16.0,
            left: 20.0,
        })
        .width(Fill)
        .style(style::hero)
        .into();

    let mut stack: iced::widget::Column<'_, Message> = column![header(shared, running)].spacing(14);

    stack = stack.push(hero).push(quick_card(shared, running));
    if !running {
        stack = stack.push(row![t_muted("hyprmcsr").size(12)].align_y(Alignment::Center));
    }
    stack = stack.height(Fill);

    let base: Element<'_, Message> = container(stack)
        .padding(20)
        .width(Fill)
        .height(Fill)
        .style(style::window)
        .into();

    let busy = shared.busy;
    match notice::overlay_with_retry(
        shared.notices.toasts(Origin::Main),
        move |notice| notice_retry(notice, busy),
        Message::NoticeDismiss,
        Message::NoticeToggle,
        Message::Copy,
        move |hovered| Message::NoticeHover(HoverScope::Main, hovered),
    ) {
        Some(layer) => Stack::with_children([base, layer])
            .width(Fill)
            .height(Fill)
            .into(),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shared;
    use crate::data::Status;
    use hyprmcsr_core::protocol::{SessionInfo, SessionStatus};

    fn session_done(start: bool, warnings: Vec<String>) -> Message {
        Message::SessionDone {
            start,
            result: Ok(SessionOutcome {
                autolaunch: None,
                warnings,
            }),
        }
    }

    fn stop_notice(shared: &Shared) -> &notice::Notice {
        shared
            .notices
            .items()
            .iter()
            .find(|notice| notice.action == "session.stop")
            .expect("a stop notice")
    }

    fn running_with(binds_enabled: bool, kanata: hyprmcsr_core::kanata::KanataState) -> Shared {
        Shared {
            status: Some(Status {
                session: SessionInfo {
                    status: SessionStatus::Running,
                    started_ms: Some(1),
                },
                binds_enabled,
                kanata,
                ..Status::default()
            }),
            ..Shared::default()
        }
    }

    fn kanata_state(
        configured: bool,
        enabled: bool,
        applied: bool,
    ) -> hyprmcsr_core::kanata::KanataState {
        hyprmcsr_core::kanata::KanataState {
            configured,
            enabled,
            applied,
        }
    }

    #[test]
    fn compact_binds_icon_shows_on_and_off_with_exact_tooltips() {
        let on =
            CompactInputStatus::from_shared(&running_with(true, kanata_state(false, false, false)))
                .expect("running status");
        assert_eq!(on.icon(), Icon::Keyboard);
        assert_eq!(on.icon_opacity(), 0.7);
        assert_eq!(on.tooltip(), "Binds on");
        assert!(!on.tooltip().contains("Back on"));

        let off = CompactInputStatus::from_shared(&running_with(
            false,
            kanata_state(false, false, false),
        ))
        .expect("running status");
        assert_eq!(off.icon(), Icon::KeyboardOff);
        assert_eq!(off.icon_opacity(), 1.0);
        assert_eq!(off.tooltip(), "Binds off");
        assert!(!off.tooltip().contains("muted"));
        assert!(!off.tooltip().contains("wall"));
    }

    #[test]
    fn compact_kanata_marker_and_tooltip_only_show_when_active() {
        let cases = [
            (kanata_state(false, false, false), false),
            (kanata_state(true, false, false), false),
            (kanata_state(true, true, false), false),
            (kanata_state(true, true, true), true),
        ];
        for (kanata, active) in cases {
            let status =
                CompactInputStatus::from_shared(&running_with(true, kanata.clone())).unwrap();
            assert_eq!(status.kanata_active, active, "{kanata:?}");
            assert_eq!(status.shows_kanata_marker(), active, "{kanata:?}");
            assert_eq!(
                status.tooltip(),
                if active {
                    "Binds on\nKanata on"
                } else {
                    "Binds on"
                },
                "{kanata:?}"
            );
        }

        let off_active =
            CompactInputStatus::from_shared(&running_with(false, kanata_state(true, true, true)))
                .unwrap();
        assert_eq!(off_active.tooltip(), "Binds off\nKanata on");

        assert_eq!(
            (COMPACT_KANATA_MARKER_WIDTH, COMPACT_KANATA_MARKER_HEIGHT),
            (10.0, 2.0)
        );
    }

    #[test]
    fn compact_binds_icon_and_kanata_marker_stay_distinct_from_the_green_run_dot() {
        assert_ne!(style::warn(), style::ok());
        assert_ne!(style::accent(), style::ok());
        let on =
            CompactInputStatus::from_shared(&running_with(true, kanata_state(true, true, true)))
                .unwrap();
        let off = CompactInputStatus::from_shared(&running_with(
            false,
            kanata_state(false, false, false),
        ))
        .unwrap();
        assert_ne!(on.icon(), Icon::KeyboardOff);
        assert_ne!(off.icon(), Icon::Keyboard);
        assert!(on.icon_opacity() < 1.0);
        assert_eq!(off.icon_opacity(), 1.0);
        assert_eq!(
            (
                app::COMPACT_BINDS_ICON_PROFILE_GAP,
                app::COMPACT_BINDS_ICON_WIDTH
            ),
            (8.0, 18.0)
        );
        assert_eq!(app::COMPACT_BINDS_ICON_RESERVED_WIDTH, 26.0);
        assert!(!on.tooltip().to_lowercase().contains("run"));
        assert!(!on.tooltip().to_lowercase().contains("active"));
    }

    fn running_shared() -> Shared {
        Shared {
            status: Some(Status {
                session: SessionInfo {
                    status: SessionStatus::Running,
                    started_ms: Some(1),
                },
                ..Status::default()
            }),
            ..Shared::default()
        }
    }

    #[test]
    fn stop_warnings_are_reported_and_keep_their_detail() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(
            session_done(false, vec!["could not restore the monitor layout".into()]),
            &mut shared,
        );

        let notice = stop_notice(&shared);
        assert_eq!(notice.level, Level::Warning);
        assert!(notice.is_sticky());
        assert_eq!(notice.title, "Session stopped with warnings.");
        assert_eq!(
            notice.detail.as_deref(),
            Some("could not restore the monitor layout")
        );
    }

    #[test]
    fn successful_session_warning_shows_detail_without_a_retry() {
        let mut shared = Shared::default();
        let mut main = Main;
        let warnings = vec![
            "virtual output: record with obs-vkcapture".to_string(),
            "could not restore the monitor layout".to_string(),
        ];
        let _ = main.update(session_done(true, warnings), &mut shared);

        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.start")
            .expect("start warning toast");
        assert_eq!(notice.level, Level::Warning);
        assert!(notice.is_sticky());
        assert!(session_retry(notice).is_none());
        assert_eq!(
            compact_notice_title(notice),
            "virtual output: record with obs-vkcapture (+1 more)"
        );
    }

    #[test]
    fn stop_without_warnings_stays_a_plain_success() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(session_done(false, Vec::new()), &mut shared);

        let notice = stop_notice(&shared);
        assert_eq!(notice.level, Level::Success);
        assert_eq!(notice.title, "Session stopped.");
        assert_eq!(notice.detail, None);
    }

    #[test]
    fn start_and_stop_are_one_state_reflecting_action() {
        assert_eq!(session_action(false), SessionAction::Start);
        assert_eq!(session_action(true), SessionAction::Stop);
    }

    #[test]
    fn settings_updates_and_profile_switching_are_rejected_while_running() {
        let mut shared = running_shared();
        let mut main = Main;

        let _ = main.update(Message::OpenSettings, &mut shared);
        assert_eq!(shared.error_text(), LOCKED_HINT);

        shared.notices = Default::default();
        let _ = main.update(Message::CheckUpdates, &mut shared);
        assert!(!shared.update_checking);
        assert_eq!(
            shared.error_text(),
            "Stop the running session before checking for updates."
        );

        shared.notices = Default::default();
        let _ = main.update(Message::SelectProfile("other".to_string()), &mut shared);
        assert_eq!(shared.profile, String::default());
        assert!(shared.error_text().contains("Stop the running session"));
    }

    #[test]
    fn starting_twice_is_rejected_while_running() {
        let mut shared = running_shared();
        let mut main = Main;
        let _ = main.update(Message::StartSession, &mut shared);
        assert!(!shared.busy);
        assert_eq!(shared.error_text(), "A session is already running.");
    }

    #[test]
    fn session_failures_are_toasts_with_a_retry_action() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(
            Message::SessionDone {
                start: true,
                result: Err(CallError::message("daemon refused")),
            },
            &mut shared,
        );

        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.start")
            .expect("start failure toast");
        assert_eq!(notice.level, Level::Error);
        assert_eq!(notice.place, Place::Toast);
        assert!(notice.title.contains("Could not start the session"));
        assert!(matches!(session_retry(notice), Some(Message::StartSession)));
        assert!(!shared.busy);

        let mut shared = Shared::default();
        let _ = main.update(
            Message::SessionDone {
                start: false,
                result: Err(CallError::message("plain stop failed")),
            },
            &mut shared,
        );
        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.stop")
            .expect("stop failure toast");
        assert!(matches!(session_retry(notice), Some(Message::StopSession)));
    }

    fn update_report(available: bool) -> hyprmcsr_core::update::CheckReport {
        hyprmcsr_core::update::CheckReport {
            current: "0.4.0".to_string(),
            latest: "0.5.0".to_string(),
            available,
            prerelease: false,
            install_kind: hyprmcsr_core::update::InstallKindReport {
                kind: "git".to_string(),
                path: "/tmp/hyprmcsr".to_string(),
                package: None,
            },
            asset: None,
            checksum_asset: false,
            release_url: Some("https://example.test/release".to_string()),
            note: None,
            recommendation: "Run `hyprmcsr update`.".to_string(),
        }
    }

    #[test]
    fn available_update_is_a_sticky_toast_with_details() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(Message::UpdateChecked(Ok(update_report(true))), &mut shared);

        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "update.check")
            .expect("update toast");
        assert_eq!(notice.level, Level::Info);
        assert!(notice.title.contains("Update available"));
        assert!(
            notice
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("hyprmcsr update"))
        );

        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));
        assert!(
            shared
                .notices
                .toasts(Origin::Main)
                .any(|notice| notice.action == "update.check")
        );
    }

    #[test]
    fn up_to_date_check_stays_a_normal_expiring_toast() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(
            Message::UpdateChecked(Ok(update_report(false))),
            &mut shared,
        );

        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "update.check")
            .expect("up-to-date toast");
        assert_eq!(notice.level, Level::Success);
        assert_eq!(notice.detail, None);

        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));
        assert!(
            !shared
                .notices
                .toasts(Origin::Main)
                .any(|notice| notice.action == "update.check")
        );
    }

    #[test]
    fn hovering_a_toast_pauses_its_countdown_until_the_pointer_leaves() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(session_done(false, Vec::new()), &mut shared);
        assert!(!shared.notices.items().is_empty());

        let _ = main.update(Message::NoticeHover(HoverScope::Main, true), &mut shared);
        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));
        assert!(!shared.notices.items().is_empty());

        let _ = main.update(Message::NoticeHover(HoverScope::Main, false), &mut shared);
        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));
        assert!(shared.notices.items().is_empty());
    }

    #[test]
    fn retry_resolve_then_push_while_hovered_keeps_the_new_toast_paused() {
        let mut shared = Shared::default();
        let mut main = Main;
        let _ = main.update(
            Message::SessionDone {
                start: true,
                result: Err(CallError::message("daemon refused")),
            },
            &mut shared,
        );
        let _ = main.update(Message::NoticeHover(HoverScope::Main, true), &mut shared);

        let _ = main.update(session_done(true, Vec::new()), &mut shared);
        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));
        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.start")
            .expect("success toast");
        assert_eq!(notice.level, Level::Success);

        let _ = main.update(Message::NoticeHover(HoverScope::Main, false), &mut shared);
        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(6));
        assert!(
            !shared
                .notices
                .toasts(Origin::Main)
                .any(|notice| notice.action == "session.start")
        );
    }

    #[test]
    fn long_session_error_is_short_in_compact_and_opens_expanded_details() {
        let mut shared = Shared::default();
        let mut main = Main;
        let long = "daemon failed while preparing the session: ".repeat(12);
        let _ = main.update(
            Message::SessionDone {
                start: true,
                result: Err(CallError::message(long.clone())),
            },
            &mut shared,
        );
        let notice = shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.start")
            .expect("start failure toast");
        assert_eq!(compact_notice_title(notice), "Could not start the session");
        assert!(notice.title.ends_with(&long));

        let id = notice.id;
        let _ = main.update(Message::NoticeOpen(id), &mut shared);
        let opened = shared
            .notices
            .items()
            .iter()
            .find(|notice| notice.id == id)
            .expect("notice still present");
        assert!(opened.expanded);
        assert!(
            opened
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains(&long))
        );
    }

    #[test]
    fn long_error_title_without_separator_is_truncated_for_compact() {
        let mut shared = Shared::default();
        shared.notify(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "custom",
            "x".repeat(80),
            None,
        );
        let notice = shared.notices.toasts(Origin::Main).next().unwrap();
        let title = compact_notice_title(notice);
        assert_eq!(title.chars().count(), 40);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn expanded_compact_bar_reserves_controls_and_scrolls_many_tools() {
        for profile_chars in [1, 4, 5, 12, 24] {
            let window = crate::app::compact_main_size(QuickLaunchBar::Expanded, profile_chars);
            let viewport = compact_expanded_tool_viewport(profile_chars);
            assert!(
                viewport >= COMPACT_TILE_WIDTH,
                "profile {profile_chars} leaves no tile viewport: {viewport}"
            );
            assert!(viewport < window.width);
            assert!(
                window.width - viewport > COMPACT_STOP_WIDTH + COMPACT_ACTION_WIDTH,
                "profile {profile_chars} clips Stop/expand controls: {viewport}"
            );
        }

        let viewport = compact_expanded_tool_viewport(5);
        let two_tiles = 2.0 * COMPACT_TILE_WIDTH + COMPACT_TILE_GAP;
        let twenty_tiles = 20.0 * COMPACT_TILE_WIDTH + 19.0 * COMPACT_TILE_GAP;
        assert!(viewport > two_tiles);
        assert!(twenty_tiles > viewport);
        assert!(viewport < two_tiles + 6.0 * (COMPACT_TILE_WIDTH + COMPACT_TILE_GAP));
    }
}
