use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, pick_list, row, text, text_input,
    toggler,
};
use iced::{Alignment, Element, Fill, Length, Task};
use serde_json::json;

use crate::app::{self, Shared};
use crate::data::{self, InstanceEntry, Instances};
use crate::settings::{self, ConfirmAction, Data, Reload};
use crate::style;
use crate::ui::{badge, card, t_muted, t_ok, t_warn};
use hyprmcsr_core::protocol::Request;

#[derive(Default)]
pub struct Tab {
    pub instances: Vec<InstanceEntry>,
    pub instances_prefix: String,
    pub new_profile: String,
    pub duplicate_name: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectProfile(String),

    NewProfileName(String),
    CreateProfile,
    ProfileCreated {
        name: String,
        result: crate::client::RpcResult,
    },
    DuplicateName(String),
    DuplicateProfile,
    SetDefaultProfile,
    RequestDeleteProfile,
    ConfirmDeleteProfile,

    ConfigBool {
        path: String,
        value: bool,
    },
    ConfigText {
        path: String,
        value: String,
    },
    LauncherSelected(String),
    InstanceSelected(String),
    SaveProfile,
    SaveAndRefresh,
    ReloadConfig,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::SelectProfile(_)
                | Message::CreateProfile
                | Message::DuplicateProfile
                | Message::SetDefaultProfile
                | Message::RequestDeleteProfile
                | Message::ConfirmDeleteProfile
                | Message::ConfigBool { .. }
                | Message::ConfigText { .. }
                | Message::LauncherSelected(_)
                | Message::InstanceSelected(_)
                | Message::SaveProfile
                | Message::SaveAndRefresh
        )
    }
}

impl Tab {
    pub fn load(&mut self, instances: Instances) {
        self.instances = instances.instances;
        self.instances_prefix = instances.prefix;
    }

    pub fn launcher_backend(&self, data: &Data) -> String {
        data.config
            .as_ref()
            .map(|config| data::get_str(config, "minecraft.launcher"))
            .filter(|value| value.eq_ignore_ascii_case("mcsr"))
            .map(|_| "mcsr".to_string())
            .unwrap_or_else(|| "prism".to_string())
    }

    pub fn current_instance(&self, data: &Data) -> String {
        let path = if self.launcher_backend(data) == "mcsr" {
            "minecraft.mcsrLauncher.instanceId"
        } else {
            "minecraft.prismLauncher.instanceId"
        };
        data.config
            .as_ref()
            .map(|config| data::get_str(config, path))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "(none)".to_string())
    }

    pub fn instance_options(&self) -> Vec<String> {
        let mut options = vec!["(none)".to_string()];
        options.extend(self.instances.iter().map(|entry| entry.id.clone()));
        options
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::SelectProfile(name) => {
                if name == shared.profile {
                    return Task::none();
                }
                shared.error.clear();
                shared.notice.clear();
                Task::done(app::Message::SwitchProfile(name))
            }
            Message::NewProfileName(value) => {
                self.new_profile = value;
                Task::none()
            }
            Message::CreateProfile => {
                let name = self.new_profile.trim().to_string();
                if !settings::valid_name(&name) {
                    return shared.fail(
                        "Invalid profile name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                if shared.profiles.iter().any(|entry| entry.name == name) {
                    return shared.fail(format!("Profile “{name}” already exists."));
                }
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    None,
                    Request::ProfilesCreate {
                        name: name.clone(),
                        base: None,
                    },
                    move |result| {
                        app::Message::Settings(super::Message::ProfileTab(
                            Message::ProfileCreated {
                                name: name.clone(),
                                result,
                            },
                        ))
                    },
                )
            }
            Message::ProfileCreated { name, result } => {
                shared.busy = false;
                match result {
                    Ok(_) => {
                        self.new_profile.clear();
                        shared.notice = format!("Profile “{name}” created.");
                        Task::batch([
                            Task::done(app::Message::SwitchProfile(name)),
                            app::profiles_task(),
                        ])
                    }
                    Err(err) => shared.fail(format!("Create profile failed: {err}")),
                }
            }
            Message::DuplicateName(value) => {
                self.duplicate_name = value;
                Task::none()
            }
            Message::DuplicateProfile => {
                let target = self.duplicate_name.trim().to_string();
                if !settings::valid_name(&target) {
                    return shared.fail("Invalid target profile name.");
                }
                shared.busy = true;
                shared.error.clear();
                let label = format!("Profile copied to “{target}”.");
                app::rpc_task(
                    None,
                    Request::ProfilesDuplicate {
                        from: shared.profile.clone(),
                        to: target,
                    },
                    move |result| settings::done_message(label.clone(), Reload::Settings, result),
                )
            }
            Message::SetDefaultProfile => {
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    None,
                    Request::ProfilesDefault {
                        name: shared.profile.clone(),
                    },
                    |result| {
                        settings::done_message("Default profile updated.", Reload::Settings, result)
                    },
                )
            }
            Message::RequestDeleteProfile => {
                data.confirm = Some((
                    format!(
                        "Delete profile “{}”? This cannot be undone.",
                        shared.profile
                    ),
                    ConfirmAction::Profile,
                ));
                Task::none()
            }
            Message::ConfirmDeleteProfile => {
                data.confirm = None;
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    None,
                    Request::ProfilesDelete {
                        name: shared.profile.clone(),
                    },
                    |result| settings::done_message("Profile deleted.", Reload::Settings, result),
                )
            }
            Message::ConfigBool { path, value } => {
                if let Some(config) = data.config.as_mut() {
                    data::set_path(config, &path, json!(value));
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::ConfigText { path, value } => {
                if let Some(config) = data.config.as_mut() {
                    data::set_path(config, &path, json!(value));
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::LauncherSelected(value) => {
                if let Some(config) = data.config.as_mut() {
                    let backend = if value == "MCSR Launcher" {
                        "mcsr"
                    } else {
                        "prism"
                    };
                    data::set_path(config, "minecraft.launcher", json!(backend));
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::InstanceSelected(value) => {
                let path = if self.launcher_backend(data) == "mcsr" {
                    "minecraft.mcsrLauncher.instanceId"
                } else {
                    "minecraft.prismLauncher.instanceId"
                };
                if let Some(config) = data.config.as_mut() {
                    if value == "(none)" {
                        data::remove_path(config, path);
                    } else {
                        data::set_path(config, path, json!(value));
                    }
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::SaveProfile => {
                settings::save_config(shared, &data.config, "Profile saved.", Reload::Config)
            }
            Message::SaveAndRefresh => settings::save_config(
                shared,
                &data.config,
                "Profile saved; instances reloaded.",
                Reload::Settings,
            ),
            Message::ReloadConfig => settings::config_task(&shared.profile),
        }
    }

    pub fn view(&self, data: &Data, shared: &Shared) -> Element<'_, Message> {
        let mut list = column![].spacing(8);
        for entry in &shared.profiles {
            let mut labels = row![text(entry.name.clone()).size(15)]
                .spacing(8)
                .align_y(Alignment::Center);
            if entry.is_default {
                labels = labels.push(badge("default", true));
            }
            if !entry.valid {
                labels = labels.push(badge("invalid", false));
            }
            let action: Element<Message> = if entry.name == shared.profile {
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
        if shared.profiles.is_empty() {
            list = list.push(t_muted("No profiles yet. Create your first profile below."));
        }

        let profiles_card = card(
            column![
                text("Profiles").size(17),
                t_muted("The running profile is locked. Stop the session to switch or edit.")
                    .size(12),
                list,
                horizontal_rule(1),
                row![
                    text_input("New profile name", &self.new_profile)
                        .on_input(Message::NewProfileName)
                        .width(Length::Fixed(240.0)),
                    button(text("Create"))
                        .on_press(Message::CreateProfile)
                        .style(style::primary_button),
                ]
                .spacing(8),
                row![
                    text_input("Duplicate current as", &self.duplicate_name)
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

        let config_card = match &data.config {
            Some(config) => {
                let backend = self.launcher_backend(data);
                let options = self.instance_options();
                let current = self.current_instance(data);
                let observe = data::get_bool(config, "minecraft.observeState.enabled", true);
                let launcher_labels =
                    vec!["PrismLauncher".to_string(), "MCSR Launcher".to_string()];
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
                    let wrapper =
                        data::get_bool(config, "minecraft.mcsrLauncher.manageWrapper", false);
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
                                    path:
                                        "minecraft.prismLauncher.autoReplaceWrapperCommand.enabled"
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
        if !data.warnings.is_empty() {
            let mut warnings = column![text("Warnings").size(15)].spacing(4);
            for warning in &data.warnings {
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
}
