use std::time::{Duration, Instant};

use iced::widget::{Column, Stack, button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Fill, Length, Padding, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::notice::{self, Level, Origin, Place};
use crate::style;
use crate::ui::{icon_button, status_dot, t_muted, t_warn, tip};
use hyprmcsr_core::protocol::{
    JarsRunReport, MinecraftLaunchReport, Request, SessionStartReport, SessionStopReport,
};

/// How long the launch action stays hidden while waiting for the Minecraft
/// window after a launch request (session auto-launch or explicit restart).
const LAUNCH_GRACE: Duration = Duration::from_secs(120);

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
    Copy(String),
    CheckUpdates,
    UpdateChecked(Result<hyprmcsr_core::update::CheckReport, String>),
    DismissUpdate,
    DismissVersion,
}

impl Main {
    pub fn update(&mut self, message: Message, shared: &mut Shared) -> Task<app::Message> {
        match message {
            Message::OpenSettings => Task::done(app::Message::OpenSettings),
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
            Message::StartSession => {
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
                if shared.busy || shared.minecraft_starting.is_some() {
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
                        app::core_tasks(&shared.profile)
                    }
                    Err(err) => shared.fail_main(
                        Place::MainSession,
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
            Message::Copy(text) => Task::done(app::Message::CopyToClipboard(text)),
            Message::CheckUpdates => {
                if shared.update_checking {
                    return Task::none();
                }
                shared.update_checking = true;
                shared.update_dismissed = false;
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
                        let available = report.available;
                        let latest = report.latest.clone();
                        shared.update_report = Some(report);
                        if available {
                            shared.notify(
                                Level::Info,
                                Origin::Main,
                                Place::Toast,
                                "update.check",
                                format!("hyprmcsr {latest} is available."),
                                None,
                            );
                        } else {
                            shared.notify(
                                Level::Success,
                                Origin::Main,
                                Place::Toast,
                                "update.check",
                                format!("hyprmcsr is up to date ({latest})."),
                                None,
                            );
                        }
                    }
                    Err(error) => {
                        shared.update_report = None;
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
            Message::DismissUpdate => {
                shared.update_dismissed = true;
                Task::none()
            }
            Message::DismissVersion => {
                shared.version_dismissed = true;
                Task::none()
            }
        }
    }
}

pub fn view(shared: &Shared) -> Element<'_, Message> {
    let running = shared
        .status
        .as_ref()
        .map(|status| status.running())
        .unwrap_or(false);
    let profile_color = shared
        .profiles
        .iter()
        .find(|entry| entry.name == shared.profile)
        .and_then(|entry| entry.color);

    let brand = column![
        text("hyprmcsr").size(26),
        t_muted("Minecraft speedrunning for Hyprland").size(12),
    ]
    .spacing(2);

    let check_updates = if shared.update_checking {
        button(text("Checking…"))
    } else {
        button(text("Check for updates")).on_press(Message::CheckUpdates)
    };
    let header = row![
        brand,
        space::horizontal(),
        check_updates.style(style::secondary_button),
        button(text("Settings"))
            .on_press(Message::OpenSettings)
            .style(style::secondary_button),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let profile_row: Element<'_, Message> = if running {
        let mut content = row![t_muted("Profile")]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(color) = profile_color {
            content = content.push(
                container(text(""))
                    .width(10)
                    .height(10)
                    .style(style::dot(style::profile_swatch(color))),
            );
        }
        content
            .push(text(shared.profile.clone()).size(16))
            .push(t_warn("· locked while a session is running"))
            .into()
    } else if shared.profiles.is_empty() {
        row![
            t_muted("No profile yet"),
            button(text("Open settings"))
                .on_press(Message::OpenSettings)
                .style(style::secondary_button),
        ]
        .spacing(8)
        .into()
    } else {
        // Every profile is a chip with its colour dot, so a profile is one
        // click away and its identity colour is visible before selecting it.
        let mut chips = row![].spacing(6).align_y(Alignment::Center);
        for entry in &shared.profiles {
            let active = entry.name == shared.profile;
            let mut content = row![].spacing(6).align_y(Alignment::Center);
            if let Some(color) = entry.color {
                content = content.push(
                    container(text(""))
                        .width(10)
                        .height(10)
                        .style(style::dot(style::profile_swatch(color))),
                );
            }
            content = content.push(text(entry.name.clone()).size(14));
            chips = chips.push(
                button(content)
                    .on_press(Message::SelectProfile(entry.name.clone()))
                    .padding([5, 9])
                    .style(style::profile_row(active)),
            );
        }
        column![
            t_muted("Profile"),
            scrollable(chips).horizontal().height(Length::Fixed(40.0)),
        ]
        .spacing(6)
        .into()
    };

    let (status_label, dot_color) = match shared.status.as_ref() {
        Some(status) => (
            status.session_label().to_string(),
            if status.running() {
                style::ok()
            } else {
                style::muted()
            },
        ),
        None => ("Connecting…".to_string(), style::muted()),
    };

    let start = if running || shared.busy {
        button(text("Start session"))
    } else {
        button(text("Start session")).on_press(Message::StartSession)
    };
    let start = if running {
        start.style(style::secondary_button)
    } else if let Some(color) = profile_color {
        start.style(style::session_start(color))
    } else {
        start.style(style::primary_button)
    };
    let start = tip(
        start,
        "Apply binds, monitors and tools for the selected profile.",
    );

    // Stop stays available even when the status looks idle: a crashed daemon or
    // an invalid profile can leave binds, monitors and the projector applied,
    // and the daemon treats a stop without work as a no-op.
    let stop = if shared.busy {
        button(text("Stop session"))
    } else {
        button(text("Stop session")).on_press(Message::StopSession)
    };
    let stop = if running {
        stop.style(style::primary_button)
    } else {
        stop.style(style::secondary_button)
    };
    let stop = tip(
        stop,
        "End the session and restore binds, monitors and input settings.",
    );

    let minecraft_running = shared
        .status
        .as_ref()
        .and_then(|status| status.window.exists)
        .unwrap_or(false);
    let minecraft_launchable = shared
        .status
        .as_ref()
        .map(|status| status.minecraft_launchable)
        .unwrap_or(false);
    let launch_blocked = !running
        || minecraft_running
        || !minecraft_launchable
        || shared.busy
        || shared.minecraft_starting.is_some();
    let start_minecraft = if launch_blocked {
        button(text("Start Minecraft"))
    } else {
        button(text("Start Minecraft")).on_press(Message::StartMinecraft)
    };
    let start_minecraft = start_minecraft.style(style::secondary_button);
    let start_minecraft = tip(
        start_minecraft,
        "Relaunch Minecraft during the running session without restarting it.",
    );

    let mut hero_content = column![
        row![
            status_dot(dot_color),
            text(status_label).size(24),
            space::horizontal(),
            t_muted(format!("Profile {}", shared.profile)).size(12),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        t_muted(if running {
            "Session active. Profile editing is locked until the session stops."
        } else {
            "Start a session to apply binds, monitors and tools."
        })
        .size(12),
        row![start, stop].spacing(10),
    ]
    .spacing(12);

    for notice in shared.notices.at(Place::MainSession) {
        let retry = match notice.action.as_str() {
            "session.start" => Some(Message::StartSession),
            "session.stop" => Some(Message::StopSession),
            _ => None,
        };
        let mut block = column![notice::view(
            notice,
            Message::NoticeDismiss,
            Message::NoticeToggle,
            Message::Copy
        )]
        .spacing(6);
        if let Some(message) = retry {
            let retry_button = button(text("Retry")).style(style::secondary_button);
            let retry_button = if shared.busy {
                retry_button
            } else {
                retry_button.on_press(message)
            };
            block = block.push(tip(retry_button, "Retry the last failed action."));
        }
        hero_content = hero_content.push(block);
    }

    let hero = container(hero_content)
        .padding(16)
        .width(Fill)
        .style(style::hero);

    let repositories = shared
        .jars
        .as_ref()
        .map(|jars| jars.repositories.clone())
        .unwrap_or_default();
    let mut quick: Column<'_, Message> = column![].spacing(6);
    if shared.jars.is_none() {
        quick = quick.push(t_muted("Loading tools…").size(12));
    } else if repositories.is_empty() {
        quick =
            quick.push(t_muted("No run-jar programs. Add repositories in Tools & Repos.").size(12));
    }
    for (name, slug) in &repositories {
        let launch = button(text("Launch")).style(style::secondary_button);
        let launch = if shared.busy {
            launch
        } else {
            launch.on_press(Message::RunJar(name.clone()))
        };
        let launch = tip(launch, "Run this JAR in the background.");
        quick = quick.push(
            row![
                column![text(name.clone()).size(14), t_muted(slug.clone()).size(11)].spacing(1),
                space::horizontal(),
                launch,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    let quick_list = container(quick).padding(Padding {
        right: 16.0,
        ..Padding::ZERO
    });
    let quick_card = container(
        column![
            row![
                text("Quick launch").size(16),
                space::horizontal(),
                t_muted("run-jar tools").size(11),
            ]
            .align_y(Alignment::Center),
            t_muted("Runs directly from repositories.json.").size(12),
            scrollable(quick_list).height(Fill).width(Fill),
        ]
        .spacing(10)
        .height(Fill),
    )
    .padding(16)
    .width(Fill)
    .height(Fill)
    .style(style::card);

    let mut stack = column![header, profile_row].spacing(14);

    if shared.gui_outdated && !shared.version_dismissed {
        stack = stack.push(
            container(
                column![
                    row![
                        text("hyprmcsr was updated on disk").size(16),
                        space::horizontal(),
                        icon_button(
                            "×",
                            "Dismiss this build notice",
                            Message::DismissVersion,
                            style::secondary_button,
                        ),
                    ]
                    .align_y(Alignment::Center),
                    text(
                        "Restart this window to use the new build; the daemon restarts itself when no session is running."
                    )
                    .size(13),
                ]
                .spacing(6),
            )
            .padding(12)
            .width(Fill)
            .style(style::banner_notice),
        );
    }

    if !shared.update_dismissed {
        if let Some(report) = &shared.update_report {
            if report.available {
                stack = stack.push(
                    container(
                        column![
                            row![
                                text("Update available").size(16),
                                space::horizontal(),
                                icon_button(
                                    "×",
                                    "Dismiss this update notice",
                                    Message::DismissUpdate,
                                    style::secondary_button,
                                ),
                            ]
                            .align_y(Alignment::Center),
                            text(format!(
                                "hyprmcsr {} is available (current {}).",
                                report.latest, report.current
                            ))
                            .size(13),
                            t_muted(report.recommendation.clone()).size(12),
                        ]
                        .spacing(6),
                    )
                    .padding(12)
                    .width(Fill)
                    .style(style::banner_notice),
                );
            }
        }
    }

    stack = stack.push(hero).push(quick_card).push(start_minecraft);

    stack = stack
        .push(
            t_muted("Modes switch with Hyprland hotkeys; configure everything in Settings.")
                .size(11),
        )
        .height(Fill);

    let base: Element<'_, Message> = container(stack)
        .padding(20)
        .width(Fill)
        .height(Fill)
        .style(style::window)
        .into();

    let toasts = shared
        .notices
        .in_window(Origin::Main)
        .filter(|notice| notice.place == Place::Toast);
    match notice::overlay(
        toasts,
        Message::NoticeDismiss,
        Message::NoticeToggle,
        Message::Copy,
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
        assert_eq!(notice.title, "Session stopped with warnings.");
        assert_eq!(
            notice.detail.as_deref(),
            Some("could not restore the monitor layout")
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
}
