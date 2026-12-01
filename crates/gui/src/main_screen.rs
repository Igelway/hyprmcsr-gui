use iced::widget::{button, column, container, horizontal_space, pick_list, row, text, Column};
use iced::{Alignment, Element, Fill, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::RpcResult;
use crate::style;
use crate::ui::{card, status_dot, t_muted, t_warn};
use hyprmcsr_core::protocol::Request;

#[derive(Debug, Clone, Default)]
pub struct Main;

#[derive(Debug, Clone)]
pub enum Message {
    OpenSettings,
    SelectProfile(String),
    StartSession,
    StopSession,
    SessionDone { start: bool, result: RpcResult },
    RunJar(String),
    RunJarDone { name: String, result: RpcResult },
}

impl Main {
    pub fn update(&mut self, message: Message, shared: &mut Shared) -> Task<app::Message> {
        match message {
            Message::OpenSettings => Task::done(app::Message::OpenSettings),
            Message::SelectProfile(name) => {
                if shared.locked() {
                    shared.error =
                        "Stop the running session before editing the profile.".to_string();
                    return Task::none();
                }
                if name == shared.profile {
                    return Task::none();
                }
                shared.error.clear();
                shared.notice.clear();
                Task::done(app::Message::SwitchProfile(name))
            }
            Message::StartSession => {
                shared.busy = true;
                shared.error.clear();
                shared.notice.clear();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::SessionStart {
                        start_tools: Some(true),
                        close_prism: Some(false),
                    },
                    |result| {
                        app::Message::Main(Message::SessionDone {
                            start: true,
                            result,
                        })
                    },
                )
            }
            Message::StopSession => {
                shared.busy = true;
                shared.error.clear();
                shared.notice.clear();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::SessionStop {},
                    |result| {
                        app::Message::Main(Message::SessionDone {
                            start: false,
                            result,
                        })
                    },
                )
            }
            Message::SessionDone { start, result } => {
                shared.busy = false;
                match result {
                    Ok(_) => {
                        shared.notice = if start {
                            "Session started.".to_string()
                        } else {
                            "Session stopped.".to_string()
                        };
                        shared.error.clear();
                        app::core_tasks(&shared.profile)
                    }
                    Err(err) => shared.fail(format!(
                        "{} failed: {err}",
                        if start {
                            "Start session"
                        } else {
                            "Stop session"
                        }
                    )),
                }
            }
            Message::RunJar(name) => {
                shared.busy = true;
                shared.error.clear();
                shared.notice.clear();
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
                match result {
                    Ok(value) => {
                        let pid = value.get("pid").and_then(Value::as_u64);
                        shared.notice = match pid {
                            Some(pid) => format!("Started {name} (pid {pid})."),
                            None => format!("Started {name}."),
                        };
                        shared.error.clear();
                        app::jars_task(&shared.profile)
                    }
                    Err(err) => shared.fail(format!("Launch {name} failed: {err}")),
                }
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

    let brand = column![
        text("hyprmcsr").size(26),
        t_muted("Minecraft speedrunning for Hyprland").size(12),
    ]
    .spacing(2);

    let header = row![
        brand,
        horizontal_space(),
        button(text("Settings"))
            .on_press(Message::OpenSettings)
            .style(style::secondary_button),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let profile_row: Element<'_, Message> = if running {
        row![
            t_muted("Profile"),
            text(shared.profile.clone()).size(16),
            t_warn("· locked while a session is running"),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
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
        let names: Vec<String> = shared
            .profiles
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        row![
            t_muted("Profile"),
            pick_list(names, Some(shared.profile.clone()), Message::SelectProfile)
                .width(Length::Fixed(230.0)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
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
    } else {
        start.style(style::primary_button)
    };

    let stop = if !running || shared.busy {
        button(text("Stop session"))
    } else {
        button(text("Stop session")).on_press(Message::StopSession)
    };
    let stop = if running {
        stop.style(style::primary_button)
    } else {
        stop.style(style::secondary_button)
    };

    let hero = container(
        column![
            row![
                status_dot(dot_color),
                text(status_label).size(24),
                horizontal_space(),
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
        .spacing(12),
    )
    .padding(16)
    .width(Fill)
    .style(style::hero);

    let repositories = shared
        .jars
        .as_ref()
        .map(|jars| jars.repositories.clone())
        .unwrap_or_default();
    let mut quick: Column<'_, Message> = column![].spacing(6);
    if repositories.is_empty() {
        quick = quick.push(
            t_muted(if shared.jars.is_none() {
                "Loading tools…"
            } else {
                "No run-jar programs. Add repositories in Tools & Repos."
            })
            .size(12),
        );
    }
    for (name, slug) in &repositories {
        let launch = button(text("Launch")).style(style::secondary_button);
        let launch = if shared.busy {
            launch
        } else {
            launch.on_press(Message::RunJar(name.clone()))
        };
        quick = quick.push(
            row![
                column![text(name.clone()).size(14), t_muted(slug.clone()).size(11)].spacing(1),
                horizontal_space(),
                launch,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    let quick_card = card(
        column![
            row![
                text("Quick launch").size(16),
                horizontal_space(),
                t_muted("run-jar tools").size(11),
            ]
            .align_y(Alignment::Center),
            t_muted("Start a tool from repositories.json without starting a full session.")
                .size(12),
            quick,
        ]
        .spacing(10),
    );

    let mut stack = column![header, profile_row, hero, quick_card].spacing(14);

    if !shared.error.is_empty() {
        stack = stack.push(
            container(text(shared.error.clone()).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_error),
        );
    }
    if !shared.notice.is_empty() {
        stack = stack.push(
            container(text(shared.notice.clone()).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_notice),
        );
    }

    stack = stack.push(
        t_muted(
            "Modes are switched with Hyprland hotkeys. This window starts and stops the \
             session and launches tools; configuration lives in the separate Settings window.",
        )
        .size(11),
    );

    container(stack)
        .padding(20)
        .width(Fill)
        .height(Fill)
        .style(style::window)
        .into()
}
