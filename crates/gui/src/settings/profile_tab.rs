use iced::widget::{
    button, column, container, pick_list, row, rule, space, text, text_input, toggler,
};
use iced::{Alignment, Element, Fill, Length, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::data::{InstanceEntry, Instances};
use crate::notice::{Level, Origin, Place};
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{badge, card, t_muted, t_ok, t_warn, tip};
use hyprmcsr_core::config::{
    AutoReplaceWrapper, LauncherBackend, McsrLauncher, ObserveState, PrismLauncher, Profile,
    WorldCleanup,
};
use hyprmcsr_core::protocol::{ProfilePath, Request};

/// Raw text values for the MCSR inputs. The core accessors trim and drop empty
/// values for validation and launching; the editor must show exactly what the
/// user typed, including leading or trailing spaces, or typing spaces is lost.
fn mcsr_text_fields(mcsr: Option<&McsrLauncher>) -> (&str, &str) {
    let Some(mcsr) = mcsr else {
        return ("", "");
    };
    (
        mcsr.base_dir.as_deref().unwrap_or_default(),
        mcsr.launcher.as_deref().unwrap_or_default(),
    )
}

fn mcsr_mut(profile: &mut Profile) -> &mut McsrLauncher {
    profile
        .minecraft
        .mcsr_launcher
        .get_or_insert_with(McsrLauncher::default)
}

fn prism_mut(profile: &mut Profile) -> &mut PrismLauncher {
    profile
        .minecraft
        .prism_launcher
        .get_or_insert_with(PrismLauncher::default)
}

fn auto_wrapper_mut(profile: &mut Profile) -> &mut AutoReplaceWrapper {
    prism_mut(profile)
        .auto_replace_wrapper_command
        .get_or_insert_with(AutoReplaceWrapper::default)
}

#[derive(Default)]
pub struct Tab {
    pub instances: Vec<InstanceEntry>,
    pub instances_prefix: String,
    pub new_profile: String,
    pub duplicate_name: String,
    pub world_regex: String,
    pub world_keep: String,
    pub world_cleanup_enabled: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectProfile(String),

    NewProfileName(String),
    CreateProfile,
    ProfileCreated {
        name: String,
        result: Result<ProfilePath, CallError>,
    },
    DuplicateName(String),
    DuplicateProfile,
    SetDefaultProfile,
    RequestDeleteProfile,
    ConfirmDeleteProfile,

    ObserveEnabled(bool),
    McsrBaseDir(String),
    McsrLauncherPath(String),
    McsrAutoLaunch(bool),
    McsrManageWrapper(bool),
    PrismFlatpak(bool),
    PrismAutoLaunch(bool),
    PrismAutoWrapper(bool),
    LauncherSelected(String),
    InstanceSelected(String),
    WorldCleanupEnabled(bool),
    WorldRegex(String),
    WorldKeep(String),
    WorldCleanupSave,
    RequestDeleteWorlds,
    ConfirmDeleteWorlds,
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
                | Message::ObserveEnabled(_)
                | Message::McsrBaseDir(_)
                | Message::McsrLauncherPath(_)
                | Message::McsrAutoLaunch(_)
                | Message::McsrManageWrapper(_)
                | Message::PrismFlatpak(_)
                | Message::PrismAutoLaunch(_)
                | Message::PrismAutoWrapper(_)
                | Message::LauncherSelected(_)
                | Message::InstanceSelected(_)
                | Message::WorldCleanupEnabled(_)
                | Message::WorldRegex(_)
                | Message::WorldKeep(_)
                | Message::WorldCleanupSave
                | Message::RequestDeleteWorlds
                | Message::ConfirmDeleteWorlds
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

    pub fn sync_world_cleanup(&mut self, config: &Option<Profile>) {
        let Some(profile) = config else {
            return;
        };
        let Some(cleanup) = profile.effective_world_cleanup() else {
            self.world_cleanup_enabled = false;
            return;
        };
        self.world_cleanup_enabled = cleanup.enabled();
        self.world_regex = cleanup.regex().to_string();
        self.world_keep = cleanup.keep().to_string();
    }

    pub fn launcher_backend(&self, data: &Data) -> String {
        match data
            .config
            .as_ref()
            .map(|config| config.minecraft.launcher())
        {
            Some(LauncherBackend::Mcsr) => "mcsr".to_string(),
            _ => "prism".to_string(),
        }
    }

    pub fn current_instance(&self, data: &Data) -> String {
        let Some(profile) = data.config.as_ref() else {
            return "(none)".to_string();
        };
        let instance = if self.launcher_backend(data) == "mcsr" {
            profile
                .minecraft
                .mcsr_launcher
                .as_ref()
                .and_then(|launcher| launcher.instance_id())
        } else {
            profile
                .minecraft
                .prism_launcher
                .as_ref()
                .and_then(|launcher| launcher.instance_id.as_deref())
        };
        instance.unwrap_or("(none)").to_string()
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
                Task::done(app::Message::SwitchProfile(name))
            }
            Message::NewProfileName(value) => {
                self.new_profile = value;
                Task::none()
            }
            Message::CreateProfile => {
                let name = self.new_profile.trim().to_string();
                if !settings::valid_name(&name) {
                    return shared.fail_settings(
                        SettingsTab::Profile,
                        "profiles.create",
                        "Invalid profile name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                if shared.profiles.iter().any(|entry| entry.name == name) {
                    return shared.fail_settings(
                        SettingsTab::Profile,
                        "profiles.create",
                        format!("Profile “{name}” already exists."),
                    );
                }
                shared.busy = true;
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
                        shared.resolve(Origin::Settings, "profiles.create");
                        shared.notify(
                            Level::Success,
                            Origin::Settings,
                            Place::Toast,
                            "profiles.create",
                            format!("Profile “{name}” created."),
                            None,
                        );
                        Task::batch([
                            Task::done(app::Message::SwitchProfile(name)),
                            app::profiles_task(),
                        ])
                    }
                    Err(err) => shared.fail_settings_with(
                        SettingsTab::Profile,
                        "profiles.create",
                        "Create profile failed.",
                        Some(err.details()),
                    ),
                }
            }
            Message::DuplicateName(value) => {
                self.duplicate_name = value;
                Task::none()
            }
            Message::DuplicateProfile => {
                let target = self.duplicate_name.trim().to_string();
                if !settings::valid_name(&target) {
                    return shared.fail_settings(
                        SettingsTab::Profile,
                        "profiles.duplicate",
                        "Invalid target profile name.",
                    );
                }
                shared.busy = true;
                let label = format!("Profile copied to “{target}”.");
                app::rpc_task(
                    None,
                    Request::ProfilesDuplicate {
                        from: shared.profile.clone(),
                        to: target,
                    },
                    move |result| {
                        settings::done_message(
                            label.clone(),
                            "profiles.duplicate",
                            SettingsTab::Profile,
                            Reload::Settings,
                            result,
                        )
                    },
                )
            }
            Message::SetDefaultProfile => {
                shared.busy = true;
                app::rpc_task(
                    None,
                    Request::ProfilesDefault {
                        name: shared.profile.clone(),
                    },
                    |result| {
                        settings::done_message(
                            "Default profile updated.",
                            "profiles.default",
                            SettingsTab::Profile,
                            Reload::Settings,
                            result,
                        )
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
                app::rpc_task(
                    None,
                    Request::ProfilesDelete {
                        name: shared.profile.clone(),
                    },
                    |result| {
                        settings::done_message(
                            "Profile deleted.",
                            "profiles.delete",
                            SettingsTab::Profile,
                            Reload::Settings,
                            result,
                        )
                    },
                )
            }
            Message::ObserveEnabled(value) => {
                if let Some(profile) = data.config.as_mut() {
                    profile
                        .minecraft
                        .observe_state
                        .get_or_insert_with(ObserveState::default)
                        .enabled = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::McsrBaseDir(value) => {
                if let Some(profile) = data.config.as_mut() {
                    mcsr_mut(profile).base_dir = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::McsrLauncherPath(value) => {
                if let Some(profile) = data.config.as_mut() {
                    mcsr_mut(profile).launcher = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::McsrAutoLaunch(value) => {
                if let Some(profile) = data.config.as_mut() {
                    mcsr_mut(profile).auto_launch = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::McsrManageWrapper(value) => {
                if let Some(profile) = data.config.as_mut() {
                    mcsr_mut(profile).manage_wrapper = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::PrismFlatpak(value) => {
                if let Some(profile) = data.config.as_mut() {
                    prism_mut(profile).flatpak = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::PrismAutoLaunch(value) => {
                if let Some(profile) = data.config.as_mut() {
                    prism_mut(profile).auto_launch = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::PrismAutoWrapper(value) => {
                if let Some(profile) = data.config.as_mut() {
                    auto_wrapper_mut(profile).enabled = Some(value);
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::LauncherSelected(value) => {
                if let Some(profile) = data.config.as_mut() {
                    let backend = if value == "MCSR Launcher" {
                        "mcsr"
                    } else {
                        "prism"
                    };
                    profile.minecraft.launcher = Some(backend.to_string());
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::InstanceSelected(value) => {
                let backend = self.launcher_backend(data);
                if let Some(profile) = data.config.as_mut() {
                    let instance = if value == "(none)" { None } else { Some(value) };
                    if backend == "mcsr" {
                        mcsr_mut(profile).instance_id = instance;
                    } else {
                        prism_mut(profile).instance_id = instance;
                    }
                    data.sync_advanced();
                }
                Task::none()
            }
            Message::WorldCleanupEnabled(value) => {
                self.world_cleanup_enabled = value;
                Task::none()
            }
            Message::WorldRegex(value) => {
                self.world_regex = value;
                Task::none()
            }
            Message::WorldKeep(value) => {
                self.world_keep = value;
                Task::none()
            }
            Message::WorldCleanupSave => {
                if data.config.is_none() {
                    return Task::none();
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                profile.remove_legacy_world_cleanup();
                let regex = if self.world_regex.trim().is_empty() {
                    ".*".to_string()
                } else {
                    self.world_regex.trim().to_string()
                };
                let keep = self.world_keep.trim().parse::<u32>().unwrap_or(0);
                let extra = profile
                    .world_cleanup
                    .as_ref()
                    .map(|cleanup| cleanup.extra.clone())
                    .unwrap_or_default();
                profile.world_cleanup = Some(WorldCleanup {
                    enabled: Some(self.world_cleanup_enabled),
                    regex: Some(regex),
                    keep: Some(keep as i64),
                    extra,
                });
                data.sync_advanced();
                settings::save_config(
                    shared,
                    &data.config,
                    "World cleanup settings saved.",
                    "profile.world-cleanup",
                    SettingsTab::Profile,
                    Reload::Config,
                )
            }
            Message::RequestDeleteWorlds => {
                let regex = if self.world_regex.trim().is_empty() {
                    ".*".to_string()
                } else {
                    self.world_regex.trim().to_string()
                };
                data.confirm = Some((
                    format!("Delete old worlds matching “{regex}” now? This cannot be undone."),
                    ConfirmAction::Worlds,
                ));
                Task::none()
            }
            Message::ConfirmDeleteWorlds => {
                data.confirm = None;
                let keep = self.world_keep.trim().parse::<u64>().unwrap_or(0);
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::WorldsDelete {
                        regex: self.world_regex.trim().to_string(),
                        keep: keep as u32,
                        minecraft_root: None,
                    },
                    |result| {
                        settings::done_message(
                            "Old worlds deleted.",
                            "profile.worlds-delete",
                            SettingsTab::Profile,
                            Reload::None,
                            result,
                        )
                    },
                )
            }
            Message::SaveProfile => settings::save_config(
                shared,
                &data.config,
                "Profile saved.",
                "profiles.save",
                SettingsTab::Profile,
                Reload::Config,
            ),
            Message::SaveAndRefresh => settings::save_config(
                shared,
                &data.config,
                "Profile saved; instances reloaded.",
                "profiles.save",
                SettingsTab::Profile,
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
                row![labels, space::horizontal(), action]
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
                rule::horizontal(1),
                row![
                    text_input("New profile name", &self.new_profile)
                        .on_input(Message::NewProfileName)
                        .width(Length::Fixed(240.0)),
                    tip(
                        button(text("Create"))
                            .on_press(Message::CreateProfile)
                            .style(style::primary_button),
                        "Create a new profile with the entered name.",
                    ),
                ]
                .spacing(8),
                row![
                    text_input("Duplicate current as", &self.duplicate_name)
                        .on_input(Message::DuplicateName)
                        .width(Length::Fixed(240.0)),
                    tip(
                        button(text("Duplicate"))
                            .on_press(Message::DuplicateProfile)
                            .style(style::secondary_button),
                        "Copy the current profile under the entered name.",
                    ),
                    tip(
                        button(text("Set default"))
                            .on_press(Message::SetDefaultProfile)
                            .style(style::secondary_button),
                        "Use this profile when the GUI starts.",
                    ),
                    tip(
                        button(text("Delete current"))
                            .on_press(Message::RequestDeleteProfile)
                            .style(style::danger_button),
                        "Delete the current profile after confirmation.",
                    ),
                ]
                .spacing(8),
            ]
            .spacing(12),
        );

        let config_card = match &data.config {
            Some(profile) => {
                let backend = self.launcher_backend(data);
                let options = self.instance_options();
                let current = self.current_instance(data);
                let observe = profile.observe_state_enabled();
                let launcher_labels =
                    vec!["PrismLauncher".to_string(), "MCSR Launcher".to_string()];
                let launcher_label = if backend == "mcsr" {
                    "MCSR Launcher".to_string()
                } else {
                    "PrismLauncher".to_string()
                };

                let mut fields = column![
                    text("Minecraft launcher").size(17),
                    row![
                        t_muted("Launcher"),
                        pick_list(
                            launcher_labels,
                            Some(launcher_label),
                            Message::LauncherSelected
                        )
                        .width(Length::Fixed(220.0))
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    toggler(observe)
                        .label("Observe Hermes / Minecraft state")
                        .on_toggle(Message::ObserveEnabled),
                ]
                .spacing(10);

                if backend == "mcsr" {
                    let mcsr = profile.minecraft.mcsr_launcher.as_ref();
                    let (base, launcher_text) = mcsr_text_fields(mcsr);
                    let auto_launch = mcsr.map(|launcher| launcher.auto_launch()).unwrap_or(false);
                    let wrapper = mcsr
                        .map(|launcher| launcher.manage_wrapper())
                        .unwrap_or(false);
                    fields = fields
                        .push(
                            row![
                                t_muted("Base folder"),
                                text_input("Folder that contains launcher/", base)
                                    .on_input(Message::McsrBaseDir)
                                    .width(Length::Fixed(420.0)),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .push(
                            row![
                                t_muted("Launcher JAR / command"),
                                text_input("MCSRLauncher.jar or java -jar …", launcher_text)
                                    .on_input(Message::McsrLauncherPath)
                                    .width(Length::Fixed(420.0)),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .push(
                            row![
                                t_muted("MCSR instance"),
                                pick_list(options, Some(current), Message::InstanceSelected)
                                    .width(Length::Fixed(280.0))
                                    .style(style::dropdown)
                                    .menu_style(style::dropdown_menu),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .push(
                            toggler(auto_launch)
                                .label("Start the MCSR instance automatically with the session")
                                .on_toggle(Message::McsrAutoLaunch),
                        )
                        .push(
                            toggler(wrapper)
                                .label("Configure the MCSR Launcher wrapper automatically")
                                .on_toggle(Message::McsrManageWrapper),
                        )
                        .push(
                            row![
                                tip(
                                    button(text("Save & load instances"))
                                        .on_press(Message::SaveAndRefresh)
                                        .style(style::primary_button),
                                    "Save the profile, then reload the launcher's instance list.",
                                ),
                                tip(
                                    button(text("Reload"))
                                        .on_press(Message::ReloadConfig)
                                        .style(style::secondary_button),
                                    "Discard unsaved profile edits and reload from disk.",
                                ),
                            ]
                            .spacing(8),
                        );
                } else {
                    let prism = profile.minecraft.prism_launcher.as_ref();
                    let flatpak = prism.map(|launcher| launcher.flatpak()).unwrap_or(false);
                    let auto_launch = prism
                        .map(|launcher| launcher.auto_launch())
                        .unwrap_or(false);
                    let wrapper = prism
                        .and_then(|launcher| launcher.auto_replace_wrapper_command.as_ref())
                        .and_then(|wrapper| wrapper.enabled)
                        .unwrap_or(false);
                    fields = fields
                        .push(
                            row![
                                t_muted("PrismLauncher instance"),
                                pick_list(options, Some(current), Message::InstanceSelected)
                                    .width(Length::Fixed(280.0))
                                    .style(style::dropdown)
                                    .menu_style(style::dropdown_menu),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .push(
                            toggler(flatpak)
                                .label("PrismLauncher is installed as a Flatpak")
                                .on_toggle(Message::PrismFlatpak),
                        )
                        .push(
                            toggler(auto_launch)
                                .label("Start Minecraft automatically with the session")
                                .on_toggle(Message::PrismAutoLaunch),
                        )
                        .push(
                            toggler(wrapper)
                                .label("Configure the PrismLauncher wrapper automatically")
                                .on_toggle(Message::PrismAutoWrapper),
                        )
                        .push(
                            row![
                                tip(
                                    button(text("Save profile"))
                                        .on_press(Message::SaveProfile)
                                        .style(style::primary_button),
                                    "Write the launcher settings to the profile.",
                                ),
                                tip(
                                    button(text("Reload"))
                                        .on_press(Message::ReloadConfig)
                                        .style(style::secondary_button),
                                    "Discard unsaved profile edits and reload from disk.",
                                ),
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

        let cleanup = data
            .config
            .as_ref()
            .and_then(|profile| profile.effective_world_cleanup())
            .filter(|cleanup| cleanup.enabled());
        let cleanup_status = match &cleanup {
            Some(cleanup) => format!(
                "Current: {} · keep {} newest worlds",
                cleanup.regex(),
                cleanup.keep()
            ),
            None => "Automatic cleanup is off.".to_string(),
        };
        let cleanup_card = card(
            column![
                text("World cleanup").size(17),
                toggler(self.world_cleanup_enabled)
                    .label("Delete old worlds when the session ends")
                    .on_toggle(Message::WorldCleanupEnabled),
                t_muted(cleanup_status).size(11),
                row![
                    column![
                        t_muted("World name regex"),
                        text_input("^Random Speedrun ", &self.world_regex)
                            .on_input(Message::WorldRegex)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Keep newest matching worlds"),
                        text_input("50", &self.world_keep).on_input(Message::WorldKeep)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                row![
                    tip(
                        button(text("Save cleanup settings"))
                            .on_press(Message::WorldCleanupSave)
                            .style(style::primary_button),
                        "Save automatic cleanup and remove the legacy onDestroy entry.",
                    ),
                    tip(
                        button(text("Delete old worlds now"))
                            .on_press(Message::RequestDeleteWorlds)
                            .style(style::danger_button),
                        "Delete matching worlds immediately after confirmation.",
                    ),
                ]
                .spacing(8),
            ]
            .spacing(10),
        );

        let mut stack = column![profiles_card, config_card, cleanup_card].spacing(14);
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

#[cfg(test)]
mod tests {
    use super::{Message, Tab, mcsr_text_fields};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::{McsrLauncher, Profile};

    fn mcsr_with_raw_fields() -> McsrLauncher {
        McsrLauncher {
            base_dir: Some("  ~/mc sr  ".to_string()),
            launcher: Some("java -jar foo.jar ".to_string()),
            ..McsrLauncher::default()
        }
    }

    #[test]
    fn display_fields_keep_raw_whitespace() {
        let mcsr = mcsr_with_raw_fields();
        let (base, launcher) = mcsr_text_fields(Some(&mcsr));
        assert_eq!(base, "  ~/mc sr  ");
        assert_eq!(launcher, "java -jar foo.jar ");
    }

    #[test]
    fn missing_launcher_displays_empty_fields() {
        assert_eq!(mcsr_text_fields(None), ("", ""));
    }

    #[test]
    fn core_accessors_still_trim() {
        let mcsr = mcsr_with_raw_fields();
        assert_eq!(mcsr.base_dir(), Some("~/mc sr"));
        assert_eq!(mcsr.launcher(), Some("java -jar foo.jar"));
    }

    #[test]
    fn editing_fields_stores_raw_input() {
        let mut tab = Tab::default();
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::McsrBaseDir("  ~/mc sr  ".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::McsrLauncherPath("java -jar foo.jar ".to_string()),
            &mut data,
            &mut shared,
        );

        let mcsr = data
            .config
            .as_ref()
            .and_then(|profile| profile.minecraft.mcsr_launcher.as_ref())
            .expect("profile has an MCSR launcher after editing");
        assert_eq!(mcsr.base_dir.as_deref(), Some("  ~/mc sr  "));
        assert_eq!(mcsr.launcher.as_deref(), Some("java -jar foo.jar "));
    }
}
