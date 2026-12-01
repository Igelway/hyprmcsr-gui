use iced::widget::text::Text;
use iced::widget::{
    button, canvas, column, container, horizontal_rule, horizontal_space, pick_list, row,
    scrollable, text, text_editor, text_input, toggler,
};
use iced::{Alignment, Background, Border, Element, Fill, Length};
use serde_json::Value;

use crate::app::{App, ConfirmAction, LayoutKind, Message, SettingsTab};
use crate::data;
use crate::monitor_editor::LayoutEditor;
use crate::style;

fn t_muted<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::muted_text)
}

fn t_accent<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::accent_text)
}

fn t_warn<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::warn_text)
}

fn t_ok<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::ok_text)
}

fn t_danger<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::danger_text)
}

fn card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(16)
        .width(Fill)
        .style(style::card)
        .into()
}

fn status_dot(color: iced::Color) -> Element<'static, Message> {
    container(text(""))
        .width(Length::Fixed(10.0))
        .height(Length::Fixed(10.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 5.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

fn badge<'a>(label: &str, accent: bool) -> Text<'a> {
    let value = format!(" {label} ");
    if accent {
        t_accent(value)
    } else {
        t_muted(value)
    }
}

pub fn main(app: &App) -> Element<'_, Message> {
    let running = app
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
            text(app.profile.clone()).size(16),
            t_warn("· locked while a session is running"),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    } else if app.profiles.is_empty() {
        row![
            t_muted("No profile yet"),
            button(text("Open settings"))
                .on_press(Message::OpenSettings)
                .style(style::secondary_button),
        ]
        .spacing(8)
        .into()
    } else {
        let names: Vec<String> = app
            .profiles
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        row![
            t_muted("Profile"),
            pick_list(names, Some(app.profile.clone()), Message::SelectProfile)
                .width(Length::Fixed(230.0)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    };

    let (status_label, dot_color) = match app.status.as_ref() {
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

    let start = if running || app.busy {
        button(text("Start session"))
    } else {
        button(text("Start session")).on_press(Message::StartSession)
    };
    let start = if running {
        start.style(style::secondary_button)
    } else {
        start.style(style::primary_button)
    };

    let stop = if !running || app.busy {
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
                t_muted(format!("Profile {}", app.profile)).size(12),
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

    let repositories = app
        .jars
        .as_ref()
        .map(|jars| jars.repositories.clone())
        .unwrap_or_default();
    let mut quick = column![].spacing(6);
    if repositories.is_empty() {
        quick = quick.push(
            t_muted(if app.jars.is_none() {
                "Loading tools…"
            } else {
                "No run-jar programs. Add repositories in Tools & Repos."
            })
            .size(12),
        );
    }
    for (name, slug) in &repositories {
        let launch = button(text("Launch")).style(style::secondary_button);
        let launch = if app.busy {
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

    if !app.error.is_empty() {
        stack = stack.push(
            container(text(app.error.clone()).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_error),
        );
    }
    if !app.notice.is_empty() {
        stack = stack.push(
            container(text(app.notice.clone()).size(12))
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

pub fn settings(app: &App) -> Element<'_, Message> {
    let header = row![
        column![
            text("Settings").size(24),
            t_muted(format!("Profile: {}", app.profile)).size(12)
        ]
        .spacing(2),
        horizontal_space(),
        button(text("Refresh"))
            .on_press(Message::Refresh)
            .style(style::secondary_button),
        button(text("Close"))
            .on_press(Message::CloseSettings)
            .style(style::secondary_button),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut tabs = row![].spacing(6);
    for tab in SettingsTab::ALL {
        let style_fn = if app.tab == tab {
            style::tab_active
        } else {
            style::tab_button
        };
        tabs = tabs.push(
            button(text(tab.label()))
                .padding(8)
                .on_press(Message::SwitchTab(tab))
                .style(style_fn),
        );
    }

    let body: Element<'_, Message> = if app.locked() && app.tab != SettingsTab::System {
        lock_panel()
    } else {
        match app.tab {
            SettingsTab::Profile => profile_tab(app),
            SettingsTab::Modes => modes_tab(app),
            SettingsTab::Programs => programs_tab(app),
            SettingsTab::Monitors => monitors_tab(app),
            SettingsTab::Tools => tools_tab(app),
            SettingsTab::Advanced => advanced_tab(app),
            SettingsTab::System => system_tab(app),
        }
    };

    let mut stack = column![header, tabs].spacing(12);
    if let Some((prompt, action)) = &app.confirm {
        stack = stack.push(confirm_bar(prompt, action));
    }
    if !app.error.is_empty() {
        stack = stack.push(
            container(text(app.error.clone()).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_error),
        );
    }
    if !app.notice.is_empty() {
        stack = stack.push(
            container(text(app.notice.clone()).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_notice),
        );
    }
    stack = stack.push(scrollable(body).height(Fill).width(Fill));

    container(stack)
        .padding(18)
        .width(Fill)
        .height(Fill)
        .style(style::window)
        .into()
}

fn lock_panel() -> Element<'static, Message> {
    container(
        column![
            t_warn("Profile editing is locked").size(18),
            t_muted(
                "A session is running. Stop the session before changing profiles, modes, \
                 programs, repositories, monitors or the advanced JSON.",
            )
            .size(13),
            button(text("Open System tab"))
                .on_press(Message::SwitchTab(SettingsTab::System))
                .style(style::secondary_button),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(Fill)
    .style(style::banner_lock)
    .into()
}

fn confirm_bar(prompt: &str, action: &ConfirmAction) -> Element<'static, Message> {
    container(
        row![
            text(prompt.to_string()),
            horizontal_space(),
            button(text("Confirm"))
                .on_press(action.message())
                .style(style::danger_button),
            button(text("Cancel"))
                .on_press(Message::ConfirmCancel)
                .style(style::secondary_button),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(12)
    .width(Fill)
    .style(style::banner_lock)
    .into()
}

fn profile_tab(app: &App) -> Element<'_, Message> {
    let mut list = column![].spacing(8);
    for entry in &app.profiles {
        let mut labels = row![text(entry.name.clone()).size(15)]
            .spacing(8)
            .align_y(Alignment::Center);
        if entry.is_default {
            labels = labels.push(badge("default", true));
        }
        if !entry.valid {
            labels = labels.push(badge("invalid", false));
        }
        let action: Element<Message> = if entry.name == app.profile {
            t_ok("Current").size(12).into()
        } else {
            button(text("Select"))
                .on_press(Message::SelectProfile(entry.name.clone()))
                .style(style::secondary_button)
                .into()
        };
        list = list.push(
            row![labels, horizontal_space(), action]
                .spacing(8)
                .align_y(Alignment::Center),
        );
    }
    if app.profiles.is_empty() {
        list = list.push(t_muted("No profiles yet. Create your first profile below."));
    }

    let profiles_card = card(
        column![
            text("Profiles").size(17),
            t_muted("The running profile is locked. Stop the session to switch or edit.").size(12),
            list,
            horizontal_rule(1),
            row![
                text_input("New profile name", &app.new_profile)
                    .on_input(Message::NewProfileName)
                    .width(Length::Fixed(240.0)),
                button(text("Create"))
                    .on_press(Message::CreateProfile)
                    .style(style::primary_button),
            ]
            .spacing(8),
            row![
                text_input("Duplicate current as", &app.duplicate_name)
                    .on_input(Message::DuplicateName)
                    .width(Length::Fixed(240.0)),
                button(text("Duplicate"))
                    .on_press(Message::DuplicateProfile)
                    .style(style::secondary_button),
                button(text("Set default"))
                    .on_press(Message::SetDefaultProfile)
                    .style(style::secondary_button),
                button(text("Delete current"))
                    .on_press(Message::RequestDeleteProfile)
                    .style(style::danger_button),
            ]
            .spacing(8),
        ]
        .spacing(12),
    );

    let config_card = match &app.config {
        Some(config) => {
            let backend = app.launcher_backend();
            let options = app.instance_options();
            let current = app.current_instance();
            let observe = data::get_bool(config, "minecraft.observeState.enabled", true);
            let launcher_labels = vec!["PrismLauncher".to_string(), "MCSR Launcher".to_string()];
            let launcher_label = if backend == "mcsr" {
                "MCSR Launcher".to_string()
            } else {
                "PrismLauncher".to_string()
            };

            let mut fields = column![
                text("Minecraft launcher").size(17),
                t_muted("Essential settings for starting a session.").size(12),
                row![
                    t_muted("Launcher"),
                    pick_list(
                        launcher_labels,
                        Some(launcher_label),
                        Message::LauncherSelected
                    )
                    .width(Length::Fixed(220.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                toggler(observe)
                    .label("Observe Hermes / Minecraft state")
                    .on_toggle(|value| Message::ConfigBool {
                        path: "minecraft.observeState.enabled".to_string(),
                        value,
                    }),
            ]
            .spacing(10);

            if backend == "mcsr" {
                let base = data::get_str(config, "minecraft.mcsrLauncher.baseDir");
                let launcher = data::get_str(config, "minecraft.mcsrLauncher.launcher");
                let auto_launch =
                    data::get_bool(config, "minecraft.mcsrLauncher.autoLaunch", false);
                let wrapper = data::get_bool(config, "minecraft.mcsrLauncher.manageWrapper", false);
                fields = fields
                    .push(
                        row![
                            t_muted("Base folder"),
                            text_input("Folder that contains launcher/", &base)
                                .on_input(|value| Message::ConfigText {
                                    path: "minecraft.mcsrLauncher.baseDir".to_string(),
                                    value,
                                })
                                .width(Length::Fixed(420.0)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        row![
                            t_muted("Launcher JAR / command"),
                            text_input("MCSRLauncher.jar or java -jar …", &launcher)
                                .on_input(|value| Message::ConfigText {
                                    path: "minecraft.mcsrLauncher.launcher".to_string(),
                                    value,
                                })
                                .width(Length::Fixed(420.0)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        row![
                            t_muted("MCSR instance"),
                            pick_list(options, Some(current), Message::InstanceSelected)
                                .width(Length::Fixed(280.0)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        toggler(auto_launch)
                            .label("Start the MCSR instance automatically with the session")
                            .on_toggle(|value| Message::ConfigBool {
                                path: "minecraft.mcsrLauncher.autoLaunch".to_string(),
                                value,
                            }),
                    )
                    .push(
                        toggler(wrapper)
                            .label("Configure the MCSR Launcher wrapper automatically")
                            .on_toggle(|value| Message::ConfigBool {
                                path: "minecraft.mcsrLauncher.manageWrapper".to_string(),
                                value,
                            }),
                    )
                    .push(
                        row![
                            button(text("Save & load instances"))
                                .on_press(Message::SaveAndRefresh)
                                .style(style::primary_button),
                            button(text("Reload"))
                                .on_press(Message::ReloadConfig)
                                .style(style::secondary_button),
                        ]
                        .spacing(8),
                    );
            } else {
                let flatpak = data::get_bool(config, "minecraft.prismLauncher.flatpak", false);
                let auto_launch =
                    data::get_bool(config, "minecraft.prismLauncher.autoLaunch", true);
                let wrapper = data::get_bool(
                    config,
                    "minecraft.prismLauncher.autoReplaceWrapperCommand.enabled",
                    false,
                );
                fields = fields
                    .push(
                        row![
                            t_muted("PrismLauncher instance"),
                            pick_list(options, Some(current), Message::InstanceSelected)
                                .width(Length::Fixed(280.0)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        toggler(flatpak)
                            .label("PrismLauncher is installed as a Flatpak")
                            .on_toggle(|value| Message::ConfigBool {
                                path: "minecraft.prismLauncher.flatpak".to_string(),
                                value,
                            }),
                    )
                    .push(
                        toggler(auto_launch)
                            .label("Start Minecraft automatically with the session")
                            .on_toggle(|value| Message::ConfigBool {
                                path: "minecraft.prismLauncher.autoLaunch".to_string(),
                                value,
                            }),
                    )
                    .push(
                        toggler(wrapper)
                            .label("Configure the PrismLauncher wrapper automatically")
                            .on_toggle(|value| Message::ConfigBool {
                                path: "minecraft.prismLauncher.autoReplaceWrapperCommand.enabled"
                                    .to_string(),
                                value,
                            }),
                    )
                    .push(
                        row![
                            button(text("Save profile"))
                                .on_press(Message::SaveProfile)
                                .style(style::primary_button),
                            button(text("Reload"))
                                .on_press(Message::ReloadConfig)
                                .style(style::secondary_button),
                        ]
                        .spacing(8),
                    );
            }

            card(fields)
        }
        None => card(column![
            text("Minecraft launcher").size(17),
            t_muted("Loading profile…").size(12),
        ]),
    };

    let mut stack = column![profiles_card, config_card].spacing(14);
    if !app.warnings.is_empty() {
        let mut warnings = column![text("Warnings").size(15)].spacing(4);
        for warning in &app.warnings {
            warnings = warnings.push(t_warn(warning.clone()).size(12));
        }
        stack = stack.push(
            container(warnings)
                .padding(14)
                .width(Fill)
                .style(style::banner_lock),
        );
    }
    stack.into()
}

fn modes_tab(app: &App) -> Element<'_, Message> {
    let mut list = column![].spacing(6);
    let rows = app.mode_rows();
    if rows.is_empty() {
        list = list.push(t_muted("No modes configured yet."));
    }
    for mode in rows {
        let details = if mode.hotkey.is_empty() {
            format!(
                "{} · no hotkey",
                if mode.size.is_empty() {
                    "default size"
                } else {
                    &mode.size
                }
            )
        } else {
            format!(
                "{} · {}",
                if mode.size.is_empty() {
                    "default size"
                } else {
                    &mode.size
                },
                mode.hotkey
            )
        };
        let mut meta =
            column![text(mode.name.clone()).size(15), t_muted(details).size(12)].spacing(1);
        if !mode.sensitivity.is_empty() {
            meta = meta.push(t_muted(format!("sensitivity {}", mode.sensitivity)).size(11));
        }
        list = list.push(
            row![
                meta,
                horizontal_space(),
                button(text("Edit"))
                    .on_press(Message::ModeEdit(mode.name.clone()))
                    .style(style::secondary_button),
                button(text("Delete"))
                    .on_press(Message::RequestDeleteMode(mode.name.clone()))
                    .style(style::danger_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let modes_card = card(
        column![
            text("Modes").size(17),
            t_muted(
                "Hotkeys are installed as Hyprland binds. Mode switching happens only via those hotkeys.",
            )
            .size(12),
            list,
        ]
        .spacing(12),
    );

    let form_title = match &app.mode_form.original {
        Some(name) => format!("Edit mode “{name}”"),
        None => "Add mode".to_string(),
    };
    let form = card(
        column![
            text(form_title).size(17),
            row![
                column![
                    t_muted("Name"),
                    text_input("e.g. tall", &app.mode_form.name).on_input(Message::ModeName)
                ]
                .spacing(4),
                column![
                    t_muted("Size"),
                    text_input("350x750 or fullscreen", &app.mode_form.size)
                        .on_input(Message::ModeSize)
                ]
                .spacing(4),
                column![
                    t_muted("Sensitivity"),
                    text_input("optional, e.g. -0.9", &app.mode_form.sensitivity)
                        .on_input(Message::ModeSensitivity)
                ]
                .spacing(4),
                column![
                    t_muted("Hotkey"),
                    text_input("e.g. ,H", &app.mode_form.hotkey).on_input(Message::ModeHotkey)
                ]
                .spacing(4),
            ]
            .spacing(10),
            t_muted(
                "Enter hotkeys in Hyprland syntax; there is no key capture in the native window."
            )
            .size(11),
            row![
                button(text(if app.mode_form.original.is_some() {
                    "Save mode"
                } else {
                    "Add mode"
                }))
                .on_press(Message::ModeSave)
                .style(style::primary_button),
                button(text("Reset form"))
                    .on_press(Message::ModeReset)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        ]
        .spacing(10),
    );

    let toggle = card(
        column![
            text("Binds toggle hotkey").size(17),
            t_muted("One hotkey mutes all hyprmcsr binds during a session.").size(12),
            row![
                text_input("e.g. ,F9", &app.toggle_key)
                    .on_input(Message::ToggleKey)
                    .width(Length::Fixed(220.0)),
                button(text("Save"))
                    .on_press(Message::ToggleBindSave)
                    .style(style::primary_button),
                button(text("Remove"))
                    .on_press(Message::ToggleBindRemove)
                    .style(style::danger_button),
            ]
            .spacing(8),
        ]
        .spacing(10),
    );

    column![modes_card, form, toggle].spacing(14).into()
}

fn programs_tab(app: &App) -> Element<'_, Message> {
    let mut runjars = column![].spacing(6);
    let programs = app.run_jar_programs();
    if programs.is_empty() {
        runjars = runjars.push(t_muted(
            "No run-jar programs. Add repositories in Tools & Repos.",
        ));
    }
    for program in programs {
        let meta = program
            .repository
            .clone()
            .unwrap_or_else(|| "configured run-jar command".to_string());
        let state = if program.enabled {
            "Enabled"
        } else {
            "Disabled"
        };
        let label: Element<Message> = if program.enabled {
            t_ok(state).size(12).into()
        } else {
            t_muted(state).size(12).into()
        };
        runjars = runjars.push(
            row![
                column![text(program.name.clone()).size(15), t_muted(meta).size(11)].spacing(1),
                horizontal_space(),
                label,
                button(text(if program.enabled { "Disable" } else { "Enable" }))
                    .on_press(Message::RunJarToggle {
                        name: program.name.clone(),
                        enabled: !program.enabled,
                    })
                    .style(style::secondary_button),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }

    let runjar_card = card(
        column![
            text("run-jar programs").size(17),
            t_muted(
                "Programs from repositories.json started with $HYPRMCSR run-jar. Toggling writes to onStart.",
            )
            .size(12),
            runjars,
        ]
        .spacing(12),
    );

    let mut entries = column![].spacing(4);
    let on_start = app.start_on_start_entries();
    if on_start.is_empty() {
        entries = entries.push(t_muted("No plain onStart commands."));
    }
    for (index, command) in on_start {
        entries = entries.push(
            row![
                t_muted(command).size(12),
                horizontal_space(),
                button(text("Remove"))
                    .on_press(Message::ProgramRemove(index))
                    .style(style::danger_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let entries_card = card(
        column![
            text("onStart entries").size(17),
            t_muted("Conditional commands and raw JSON entries are edited in the Advanced tab.")
                .size(12),
            entries,
        ]
        .spacing(10),
    );

    let preview_slug = {
        let name = app.program_form.name.trim();
        if name.is_empty() {
            app.program_form
                .command
                .split_whitespace()
                .next()
                .unwrap_or("program")
                .to_string()
        } else {
            name.replace(
                |c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)),
                "-",
            )
        }
    };
    let add_card = card(
        column![
            text("Add raw program").size(17),
            row![
                column![
                    t_muted("PID file name"),
                    text_input("e.g. kanata", &app.program_form.name)
                        .on_input(Message::ProgramName)
                ]
                .spacing(4),
                column![
                    t_muted("Command"),
                    text_input(
                        "e.g. kanata --cfg ~/.config/kanata/kanata.kbd",
                        &app.program_form.command
                    )
                    .on_input(Message::ProgramCommand)
                ]
                .spacing(4),
            ]
            .spacing(10),
            toggler(app.program_form.remember_pid)
                .label("Remember PID and kill on exit")
                .on_toggle(Message::ProgramRememberPid),
            t_muted(format!("PID file: $STATE_DIR/{preview_slug}.pid")).size(11),
            button(text("Add program"))
                .on_press(Message::ProgramAdd)
                .style(style::primary_button),
        ]
        .spacing(10),
    );

    column![runjar_card, entries_card, add_card]
        .spacing(14)
        .into()
}

fn monitors_tab(app: &App) -> Element<'_, Message> {
    let data_ref = app.monitor_data.as_ref();
    let enabled = app
        .monitor_config
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let error = data_ref
        .and_then(|data| data.error.clone())
        .filter(|error| !error.is_empty());
    let monitors = data_ref
        .map(|data| data.monitors.clone())
        .unwrap_or_default();
    let connected_count = monitors.iter().filter(|monitor| !monitor.disabled).count();
    let single = connected_count == 1;
    let active_name = monitors
        .iter()
        .find(|monitor| !monitor.disabled && monitor.focused)
        .or_else(|| monitors.iter().find(|monitor| !monitor.disabled))
        .map(|monitor| monitor.name.clone())
        .unwrap_or_default();

    let header = card(
        row![
            column![
                text("Monitors").size(18),
                t_muted(
                    "Optional session monitor setup: Minecraft opens on the focused monitor, \
                     so the session applies its MCSR mode there and restores it on exit."
                )
                .size(12),
            ]
            .spacing(3),
            horizontal_space(),
            toggler(enabled)
                .label("Apply for sessions")
                .on_toggle(Message::MonitorEnabled),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    );

    let mut detected = column![].spacing(6);
    if monitors.is_empty() {
        detected = detected
            .push(t_muted("No monitors detected. Start Hyprland, then press Refresh.").size(12));
    }
    for monitor in &monitors {
        let connected = !monitor.disabled;
        let mut line = row![
            status_dot(if connected {
                style::ok()
            } else {
                style::muted()
            }),
            text(monitor.name.clone()).size(13),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if monitor.focused {
            line = line.push(t_accent("active").size(11));
        }
        if !connected {
            line = line.push(t_muted("disconnected").size(11));
        }
        line = line.push(t_muted(monitor.mode.clone()).size(12));
        line = line.push(horizontal_space());
        line = line.push(
            t_muted(format!(
                "{}×{} · scale {} · {} Hz",
                monitor.width.round() as i64,
                monitor.height.round() as i64,
                monitor.scale,
                monitor.refresh_rate
            ))
            .size(11),
        );
        detected = detected.push(line);
    }
    let detected_card = card(column![text("Detected monitors").size(16), detected].spacing(10));

    let names: Vec<String> = monitors
        .iter()
        .map(|monitor| monitor.name.clone())
        .collect();
    let primary = data::get_str(&app.monitor_config, "primary");
    let secondary = data::get_str(&app.monitor_config, "secondary");
    let primary_options = add_current(names.clone(), &primary);
    let secondary_options = add_current(names.clone(), &secondary);
    let primary_start_mode = data::get_str(&app.monitor_config, "primaryStartMode");
    let primary_restore_mode = data::get_str(&app.monitor_config, "primaryRestoreMode");

    let detected_modes: Vec<String> = monitors
        .iter()
        .find(|monitor| monitor.name == primary)
        .map(|monitor| monitor.available_modes.clone())
        .filter(|modes| !modes.is_empty())
        .unwrap_or_else(|| {
            monitors
                .iter()
                .flat_map(|monitor| monitor.available_modes.clone())
                .collect()
        });

    let session_hint = if single {
        format!(
            "Only one monitor detected ({}). The session uses this monitor automatically; \
             no secondary layout is needed.",
            if active_name.is_empty() {
                primary.clone()
            } else {
                active_name.clone()
            }
        )
    } else {
        "Minecraft opens on the focused monitor. The session monitor receives the start/restore modes."
            .to_string()
    };

    let mut session_fields = column![].spacing(10);
    if single {
        let name = if active_name.is_empty() {
            primary.clone()
        } else {
            active_name.clone()
        };
        session_fields = session_fields.push(
            row![
                t_muted("Session monitor"),
                text(name).size(14),
                t_ok("only monitor").size(11),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    } else {
        session_fields = session_fields.push(
            row![
                monitor_field(
                    "Session monitor (primary)",
                    pick_list(
                        primary_options,
                        (!primary.is_empty()).then(|| primary.clone()),
                        |value| Message::MonitorSetText {
                            field: "primary".to_string(),
                            value,
                        },
                    ),
                ),
                monitor_field(
                    "Second monitor (optional)",
                    pick_list(
                        secondary_options,
                        (!secondary.is_empty()).then(|| secondary.clone()),
                        |value| Message::MonitorSetText {
                            field: "secondary".to_string(),
                            value,
                        },
                    ),
                ),
            ]
            .spacing(12)
            .width(Fill),
        );
    }
    session_fields = session_fields.push(
        row![
            monitor_field(
                "Start mode",
                text_input("1920x1080@144", &primary_start_mode).on_input(|value| {
                    Message::MonitorSetText {
                        field: "primaryStartMode".to_string(),
                        value,
                    }
                }),
            ),
            monitor_field(
                "Detected modes",
                pick_list(detected_modes, Option::<String>::None, |value| {
                    Message::MonitorSetText {
                        field: "primaryStartMode".to_string(),
                        value,
                    }
                },)
                .placeholder("Choose a detected mode"),
            ),
        ]
        .spacing(12)
        .width(Fill),
    );
    session_fields = session_fields.push(monitor_field(
        "Restore mode",
        text_input("2560x1440@144", &primary_restore_mode).on_input(|value| {
            Message::MonitorSetText {
                field: "primaryRestoreMode".to_string(),
                value,
            }
        }),
    ));

    let layout_card = card(
        column![
            text("Session monitor").size(16),
            t_muted(session_hint).size(12),
            session_fields,
        ]
        .spacing(10),
    );

    let align_secondary = data::get_bool(&app.monitor_config, "alignSecondary", true);
    let restore_secondary = data::get_bool(&app.monitor_config, "restoreSecondary", true);
    let primary_position = data::get_str(&app.monitor_config, "primaryPosition");
    let form_scale = app.monitor_editor.form_scale.clone();
    let advanced_toggle = button(text(if app.monitor_editor.advanced {
        "Hide advanced options"
    } else {
        "Advanced options"
    }))
    .on_press(Message::MonitorAdvancedToggle)
    .style(style::tab_button);
    let mut advanced_card = column![row![
        advanced_toggle,
        horizontal_space(),
        t_muted("Position, scale, alignment and raw JSON").size(11),
    ]
    .align_y(Alignment::Center),]
    .spacing(10);
    if app.monitor_editor.advanced {
        let mut advanced_fields = column![row![
            monitor_field(
                "Position",
                text_input("2560x0", &primary_position).on_input(|value| {
                    Message::MonitorSetText {
                        field: "primaryPosition".to_string(),
                        value,
                    }
                }),
            ),
            monitor_field(
                "Scale",
                text_input("1.0", &form_scale).on_input(Message::MonitorScaleText),
            ),
        ]
        .spacing(12)
        .width(Fill),]
        .spacing(10);
        if !single {
            advanced_fields = advanced_fields
                .push(
                    toggler(align_secondary)
                        .label("Align the second monitor with the session monitor")
                        .on_toggle(|value| Message::MonitorSetBool {
                            field: "alignSecondary".to_string(),
                            value,
                        }),
                )
                .push(
                    toggler(restore_secondary)
                        .label("Restore the second monitor position on exit")
                        .on_toggle(|value| Message::MonitorSetBool {
                            field: "restoreSecondary".to_string(),
                            value,
                        }),
                );
        }
        advanced_fields = advanced_fields
            .push(horizontal_rule(1))
            .push(t_muted("Raw configuration (JSON)").size(12))
            .push(
                text_editor(&app.monitor_json)
                    .on_action(Message::MonitorJsonAction)
                    .height(Length::Fixed(180.0))
                    .padding(8),
            )
            .push(
                row![button(text("Apply JSON"))
                    .on_press(Message::MonitorJsonApply)
                    .style(style::secondary_button)]
                .spacing(8),
            );
        advanced_card = advanced_card.push(advanced_fields);
    }
    let advanced_card = card(advanced_card);

    let mut segmented = row![].spacing(4);
    for kind in [LayoutKind::Start, LayoutKind::Restore] {
        let active = app.monitor_editor.kind == kind;
        segmented = segmented.push(
            button(text(kind.label()))
                .padding(8)
                .on_press(Message::MonitorEditorKind(kind))
                .style(if active {
                    style::tab_active
                } else {
                    style::tab_button
                }),
        );
    }

    let editor = LayoutEditor {
        boxes: app.monitor_boxes(),
        selected: app.monitor_editor.selected.clone(),
        snap: app.monitor_editor.snap,
    };

    let editor_card = card(
        column![
            row![
                column![
                    text("Layout editor").size(16),
                    t_muted(
                        "Drag monitors to arrange the layout. Changes stay in the editor until you save."
                    )
                    .size(12),
                ]
                .spacing(3),
                horizontal_space(),
                segmented,
            ]
            .align_y(Alignment::Center),
            canvas(editor).width(Fill).height(Length::Fixed(300.0)),
            row![
                toggler(app.monitor_editor.snap)
                    .label("Snap to grid and monitor edges")
                    .on_toggle(Message::MonitorSnap),
                horizontal_space(),
                button(text("Use current positions"))
                    .on_press(Message::MonitorUseCurrent)
                    .style(style::secondary_button),
                button(text("Reset to automatic"))
                    .on_press(Message::MonitorResetLayout)
                    .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    );

    let selected_panel: Element<'_, Message> = match app.selected_monitor_box() {
        Some(monitor) => {
            let mode = app.monitor_editor.input_mode.clone();
            let modes = monitor.modes.clone();
            let x = app.monitor_editor.input_x.clone();
            let y = app.monitor_editor.input_y.clone();
            let scale = app.monitor_editor.input_scale.clone();
            let status: Element<Message> = if monitor.connected {
                t_ok("connected").size(11).into()
            } else {
                t_warn("not connected").size(11).into()
            };
            let source: Element<Message> = if monitor.in_layout {
                t_accent("in this layout").size(11).into()
            } else {
                t_muted("uses current position").size(11).into()
            };
            card(
                column![
                    row![
                        text(format!("Selected: {}", monitor.name)).size(14),
                        status,
                        source,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    row![
                        monitor_field(
                            "Mode",
                            text_input("1920x1080@144", &mode).on_input(Message::MonitorModeInput),
                        ),
                        monitor_field(
                            "Detected",
                            pick_list(modes, Some(mode.clone()), Message::MonitorModePick)
                                .placeholder("Choose a mode"),
                        ),
                    ]
                    .spacing(12)
                    .width(Fill),
                    row![
                        monitor_field(
                            "Position X",
                            text_input("0", &x).on_input(Message::MonitorXInput),
                        ),
                        monitor_field(
                            "Position Y",
                            text_input("0", &y).on_input(Message::MonitorYInput),
                        ),
                        monitor_field(
                            "Scale",
                            text_input("1.0", &scale).on_input(Message::MonitorScaleInput),
                        ),
                    ]
                    .spacing(12)
                    .width(Fill),
                ]
                .spacing(10),
            )
        }
        None => card(
            t_muted("Click a monitor in the canvas to edit its mode, position and scale.").size(12),
        ),
    };

    let status_line: Element<'_, Message> = if app.monitor_editor.message.is_empty() {
        t_muted("Save writes the configuration; Apply tests it on the current session.")
            .size(11)
            .into()
    } else {
        t_accent(app.monitor_editor.message.clone()).size(12).into()
    };
    let actions = card(
        column![
            row![
                button(text("Save"))
                    .on_press(Message::MonitorsSave)
                    .style(style::primary_button),
                button(text("Apply layout now"))
                    .on_press(Message::MonitorsApply)
                    .style(style::secondary_button),
                button(text("Restore layout"))
                    .on_press(Message::MonitorsRestore)
                    .style(style::secondary_button),
                button(text("Reload"))
                    .on_press(Message::Refresh)
                    .style(style::secondary_button),
            ]
            .spacing(8),
            status_line,
        ]
        .spacing(8),
    );

    let mut stack = column![header].spacing(14);
    if let Some(error) = error {
        stack = stack.push(
            container(text(error).size(12))
                .padding(10)
                .width(Fill)
                .style(style::banner_error),
        );
    }
    stack = stack.push(detected_card);
    stack = stack.push(layout_card);
    stack = stack.push(advanced_card);
    if !single {
        stack = stack.push(editor_card);
        stack = stack.push(selected_panel);
    }
    stack = stack.push(actions);
    stack.into()
}

fn monitor_field<'a>(
    label: &str,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    column![t_muted(label.to_string()).size(11), control.into()]
        .spacing(4)
        .width(Fill)
        .into()
}

fn add_current(mut options: Vec<String>, current: &str) -> Vec<String> {
    if !current.is_empty() && !options.iter().any(|option| option == current) {
        options.push(current.to_string());
    }
    options
}

fn tools_tab(app: &App) -> Element<'_, Message> {
    let mut repos = column![].spacing(6);
    let repositories = app
        .jars
        .as_ref()
        .map(|jars| jars.repositories.clone())
        .unwrap_or_default();
    if repositories.is_empty() {
        repos = repos.push(t_muted("No repositories configured yet."));
    }
    for (name, slug) in repositories {
        repos = repos.push(
            row![
                column![text(name.clone()).size(14), t_muted(slug.clone()).size(11)].spacing(1),
                horizontal_space(),
                button(text("Open"))
                    .on_press(Message::OpenRepo(slug.clone()))
                    .style(style::secondary_button),
                button(text("Edit"))
                    .on_press(Message::RepoEdit(name.clone()))
                    .style(style::secondary_button),
                button(text("Delete"))
                    .on_press(Message::RequestDeleteRepo(name.clone()))
                    .style(style::danger_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let form_title = match &app.repo_form.original {
        Some(name) => format!("Edit repository “{name}”"),
        None => "Add repository".to_string(),
    };
    let repos_card = card(
        column![
            text("Repositories").size(17),
            t_muted("Names from repositories.json; used by run-jar programs.").size(12),
            repos,
            horizontal_rule(1),
            text(form_title).size(15),
            row![
                column![
                    t_muted("Name"),
                    text_input("e.g. Ninjabrain-Bot", &app.repo_form.name)
                        .on_input(Message::RepoName)
                ]
                .spacing(4),
                column![
                    t_muted("GitHub repository"),
                    text_input("owner/repo", &app.repo_form.slug).on_input(Message::RepoSlug)
                ]
                .spacing(4),
            ]
            .spacing(10),
            row![
                button(text(if app.repo_form.original.is_some() {
                    "Save changes"
                } else {
                    "Add repository"
                }))
                .on_press(Message::RepoSave)
                .style(style::primary_button),
                button(text("Reset"))
                    .on_press(Message::RepoReset)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        ]
        .spacing(12),
    );

    let mut jars = column![].spacing(4);
    let installed = app
        .jars
        .as_ref()
        .map(|jars| jars.installed.clone())
        .unwrap_or_default();
    if installed.is_empty() {
        jars = jars.push(t_muted(
            "No JARs found. They appear after a tool has run once.",
        ));
    }
    for jar in installed {
        jars = jars.push(t_muted(jar).size(12));
    }
    let jars_card = card(column![text("Installed JARs").size(17), jars].spacing(10));

    column![repos_card, jars_card].spacing(14).into()
}

fn advanced_tab(app: &App) -> Element<'_, Message> {
    let mut content = column![
        text("Full profile JSON").size(17),
        t_muted(
            "All fields including unknown keys. Validated before writing and replaced atomically.",
        )
        .size(12),
    ]
    .spacing(10);

    if !app.warnings.is_empty() {
        let mut warnings = column![t_warn("Warnings").size(13)].spacing(3);
        for warning in &app.warnings {
            warnings = warnings.push(t_warn(warning.clone()).size(11));
        }
        content = content.push(
            container(warnings)
                .padding(10)
                .width(Fill)
                .style(style::banner_lock),
        );
    }

    content = content.push(
        text_editor(&app.advanced_json)
            .on_action(Message::AdvancedAction)
            .height(Length::Fixed(360.0))
            .padding(8),
    );
    content = content.push(
        row![
            button(text("Validate"))
                .on_press(Message::AdvancedValidate)
                .style(style::secondary_button),
            button(text("Save JSON"))
                .on_press(Message::AdvancedSave)
                .style(style::primary_button),
            button(text("Reload"))
                .on_press(Message::AdvancedReload)
                .style(style::secondary_button),
        ]
        .spacing(8),
    );
    card(content)
}

fn system_tab(app: &App) -> Element<'_, Message> {
    let float_card = card(
        column![
            text("Hyprland window behavior").size(17),
            t_muted(
                "When enabled, a runtime window rule keeps hyprmcsr windows floating instead of tiling. \
                 The rule is also installed on the next launch.",
            )
            .size(12),
            toggler(app.gui.float_window)
                .label("Open hyprmcsr windows floating (not tiled)")
                .on_toggle(Message::SetFloatWindow),
        ]
        .spacing(10),
    );

    let audio = app.audio.as_ref();
    let audio_enabled = audio
        .and_then(|value| value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let audio_target = audio
        .and_then(|value| value.get("target"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let sinks = audio
        .and_then(|value| value.get("sinks"))
        .and_then(Value::as_array)
        .map(|sinks| {
            sinks
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let audio_card = card(
        column![
            text("Audio splitter").size(17),
            row![
                t_muted("Status:"),
                if audio_enabled {
                    t_ok("Enabled").size(13)
                } else {
                    t_muted("Disabled").size(13)
                },
            ]
            .spacing(6),
            t_muted(if audio_target.is_empty() {
                "Default sink".to_string()
            } else {
                format!("Target: {audio_target}")
            })
            .size(11),
            row![
                text_input("Sink (empty = default)", &app.audio_target)
                    .on_input(Message::AudioTarget),
                button(text("Enable"))
                    .on_press(Message::AudioEnable)
                    .style(style::secondary_button),
                button(text("Disable"))
                    .on_press(Message::AudioDisable)
                    .style(style::danger_button),
            ]
            .spacing(8),
            if sinks.is_empty() {
                t_muted("No sinks detected.").size(11)
            } else {
                t_muted(format!("Sinks: {sinks}")).size(11)
            },
        ]
        .spacing(10),
    );

    let cleanup = app.find_world_cleanup();
    let cleanup_status = match &cleanup {
        Some((regex, keep)) => format!("Current: {regex} · keep {keep} newest worlds"),
        None => "Automatic cleanup is off.".to_string(),
    };
    let cleanup_card = card(
        column![
            text("World cleanup").size(17),
            toggler(app.world_cleanup_enabled)
                .label("Delete old worlds when the session ends")
                .on_toggle(Message::WorldCleanupEnabled),
            t_muted(cleanup_status).size(11),
            row![
                column![
                    t_muted("World name regex"),
                    text_input("^Random Speedrun ", &app.world_regex).on_input(Message::WorldRegex)
                ]
                .spacing(4),
                column![
                    t_muted("Keep newest matching worlds"),
                    text_input("50", &app.world_keep).on_input(Message::WorldKeep)
                ]
                .spacing(4),
            ]
            .spacing(10),
            row![
                button(text("Save cleanup settings"))
                    .on_press(Message::WorldCleanupSave)
                    .style(style::primary_button),
                button(text("Delete old worlds now"))
                    .on_press(Message::RequestDeleteWorlds)
                    .style(style::danger_button),
            ]
            .spacing(8),
        ]
        .spacing(10),
    );

    let deps_ok = app
        .deps
        .as_ref()
        .and_then(|deps| deps.get("ok"))
        .and_then(Value::as_bool);
    let mut deps_list = column![].spacing(10);
    if let Some(deps) = &app.deps {
        for (group, label) in [("required", "Required"), ("optional", "Optional")] {
            let Some(items) = deps.get(group).and_then(Value::as_array) else {
                continue;
            };
            if items.is_empty() {
                continue;
            }
            let required = group == "required";
            let mut rows = column![t_muted(label.to_string()).size(11)].spacing(4);
            for item in items {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("?");
                let purpose = item.get("purpose").and_then(Value::as_str).unwrap_or("");
                let found = item.get("found").and_then(Value::as_bool).unwrap_or(false);
                let hint = item
                    .get("install_hint")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mark: Element<Message> = if found {
                    t_ok("ok").into()
                } else if required {
                    t_danger("missing").into()
                } else {
                    t_muted("optional").into()
                };
                let mut line = row![
                    mark,
                    text(name.to_string()).size(13),
                    t_muted(format!("— {purpose}")).size(11),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if !found {
                    line = line.push(t_muted(format!("install: {hint}")).size(11));
                }
                rows = rows.push(line);
            }
            deps_list = deps_list.push(rows);
        }
    } else {
        deps_list = deps_list.push(t_muted("Loading dependencies…"));
    }
    let deps_summary: Element<Message> = match deps_ok {
        Some(true) => t_ok("All required dependencies are available.")
            .size(11)
            .into(),
        Some(false) => t_warn("Required dependencies are missing.").size(11).into(),
        None => t_muted("Dependency status unavailable.").size(11).into(),
    };
    let deps_card =
        card(column![text("Dependencies").size(17), deps_summary, deps_list].spacing(10));

    let version = app
        .version
        .as_ref()
        .and_then(|value| value.get("version"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let commit = app
        .version
        .as_ref()
        .and_then(|value| value.get("commit"))
        .and_then(Value::as_str)
        .unwrap_or("no Git commit");
    let log_text = if app.log.is_empty() {
        "No log available.".to_string()
    } else {
        app.log.clone()
    };
    let log_card = card(
        column![
            text("Version & log").size(17),
            text(format!("hyprmcsr {version}")).size(14),
            t_muted(commit.to_string()).size(11),
            container(text(log_text).size(10))
                .padding(10)
                .width(Fill)
                .style(style::inset),
        ]
        .spacing(8),
    );

    column![float_card, audio_card, cleanup_card, deps_card, log_card]
        .spacing(14)
        .into()
}
