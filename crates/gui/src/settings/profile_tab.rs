use iced::widget::{button, column, container, pick_list, row, rule, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Length, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::data::{InstanceEntry, Instances};
use crate::notice::{Level, Origin, Place};
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{badge, card, delete_button, t_muted, t_warn, tip};
use hyprmcsr_core::config::{
    AutoReplaceWrapper, LauncherBackend, McsrLauncher, ObserveState, PrismLauncher, Profile,
};
use hyprmcsr_core::mcsrlauncher;
use hyprmcsr_core::paths::Env;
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
    ProfileColor(Option<style::ProfileColor>),
    RequestDeleteProfile,
    ConfirmDeleteProfile,

    ObserveEnabled(bool),
    McsrBaseDir(String),
    McsrLauncherPath(String),
    McsrAutoLaunch(bool),
    McsrManageWrapper(bool),
    McsrDetect,
    PrismFlatpak(bool),
    PrismAutoLaunch(bool),
    PrismAutoWrapper(bool),
    LauncherSelected(String),
    InstanceSelected(String),
    SaveProfile,
    SaveAndRefresh,
    ReloadConfig,
    ConfirmReloadConfig,
}

const LAUNCHER_RELOAD_PROMPT: &str = "Discard unsaved launcher changes and reload?";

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
                | Message::McsrDetect
                | Message::PrismFlatpak(_)
                | Message::PrismAutoLaunch(_)
                | Message::PrismAutoWrapper(_)
                | Message::LauncherSelected(_)
                | Message::InstanceSelected(_)
                | Message::SaveProfile
                | Message::SaveAndRefresh
        )
    }
}

fn lock_hint_visible(shared: &Shared) -> bool {
    shared.locked()
}

impl Tab {
    pub fn load(&mut self, instances: Instances) {
        self.instances = instances.instances;
        self.instances_prefix = instances.prefix;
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
            Message::ProfileColor(color) => {
                let Some(config) = data.config.as_mut() else {
                    return shared.warn_settings(
                        SettingsTab::Profile,
                        "profiles.color",
                        "Profile is not loaded yet.",
                    );
                };
                config.color = color;
                // Reflect the change on the main window without a full reload.
                if let Some(entry) = shared
                    .profiles
                    .iter_mut()
                    .find(|entry| entry.name == shared.profile)
                {
                    entry.color = color;
                }
                settings::save_config(
                    shared,
                    &data.config,
                    "Profile colour saved.",
                    "profiles.color",
                    SettingsTab::Profile,
                    Reload::Config,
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
            Message::McsrDetect => {
                let env = Env::from_process();
                let base = mcsrlauncher::detect_base_dir(&env);
                let launcher = base.as_deref().and_then(mcsrlauncher::detect_launcher);
                match base {
                    Some(base) => {
                        if let Some(profile) = data.config.as_mut() {
                            let mcsr = mcsr_mut(profile);
                            mcsr.base_dir = Some(base.display().to_string());
                            if let Some(launcher) = launcher {
                                mcsr.launcher = Some(launcher);
                            }
                            data.sync_advanced();
                        }
                        shared.notify(
                            Level::Success,
                            Origin::Settings,
                            Place::Toast,
                            "mcsr.detect",
                            format!("Detected MCSR Launcher at {}.", base.display()),
                            None,
                        );
                    }
                    None => {
                        shared.notify(
                            Level::Info,
                            Origin::Settings,
                            Place::Toast,
                            "mcsr.detect",
                            "No MCSR Launcher base folder found in the usual places.",
                            None,
                        );
                    }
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
                "Profile saved.",
                "profiles.save",
                SettingsTab::Profile,
                Reload::Settings,
            ),
            Message::ReloadConfig => {
                if data.launcher_dirty() {
                    data.confirm = Some((
                        LAUNCHER_RELOAD_PROMPT.to_string(),
                        ConfirmAction::ProfileReload,
                    ));
                    return Task::none();
                }
                settings::config_task(&shared.profile)
            }
            Message::ConfirmReloadConfig => {
                data.confirm = None;
                data.restore_launcher_config();
                settings::config_task(&shared.profile)
            }
        }
    }

    pub fn view(&self, data: &Data, shared: &Shared) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        for entry in &shared.profiles {
            let active = entry.name == shared.profile;
            let mut labels = row![].spacing(8).align_y(Alignment::Center);
            if let Some(color) = entry.color {
                labels = labels.push(
                    container(text(""))
                        .width(10)
                        .height(10)
                        .style(style::dot(style::profile_swatch(color))),
                );
            }
            labels = labels.push(text(entry.name.clone()).size(15));
            if entry.is_default {
                labels = labels.push(badge("default", true));
            }
            if !entry.valid {
                labels = labels.push(badge("invalid", false));
            }
            // The whole row selects the profile; the active row keeps its
            // full-row accent outline instead of a separate Select button.
            list = list.push(
                button(labels)
                    .on_press(Message::SelectProfile(entry.name.clone()))
                    .padding([6, 10])
                    .width(Fill)
                    .style(style::profile_row(active)),
            );
        }
        if shared.profiles.is_empty() {
            list = list.push(t_muted("No profiles yet. Create your first profile below."));
        }

        let current_color = data.config.as_ref().and_then(|profile| profile.color);
        let mut swatches = row![].spacing(8).align_y(Alignment::Center);
        for color in style::ProfileColor::ALL {
            let selected = current_color == Some(color);
            swatches = swatches.push(tip(
                button(
                    container(text(if selected { "✓" } else { "" }).size(14))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .on_press(Message::ProfileColor(Some(color)))
                .width(Length::Fixed(30.0))
                .height(Length::Fixed(30.0))
                .padding(0)
                .style(style::swatch(style::profile_swatch(color), selected)),
                color.label(),
            ));
        }
        let color_row = row![
            t_muted("Start button colour"),
            swatches,
            tip(
                button(text("Default"))
                    .on_press(Message::ProfileColor(None))
                    .style(style::secondary_button),
                "Clear the profile colour and use the default blue button.",
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let mut profiles_header = column![text("Profiles").size(17)];
        if lock_hint_visible(shared) {
            profiles_header = profiles_header.push(
                t_muted("The running profile is locked. Stop the session to switch or edit.")
                    .size(12),
            );
        }

        let create_row = row![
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
        .spacing(8)
        .align_y(Alignment::Center);
        let mut profiles_content = column![profiles_header, list].spacing(12);
        if shared.profiles.is_empty() {
            profiles_content = profiles_content.push(rule::horizontal(1)).push(create_row);
        } else {
            profiles_content = profiles_content
                .push(color_row)
                .push(rule::horizontal(1))
                .push(create_row)
                .push(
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
                        delete_button(
                            "Delete the current profile after confirmation.",
                            Message::RequestDeleteProfile,
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
        }
        let profiles_card = card(profiles_content);

        let config_card = match &data.config {
            _ if shared.no_profile() => card(column![
                text("Minecraft launcher").size(17),
                t_muted("Create a profile to configure the Minecraft launcher.").size(12),
            ]),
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
                                t_muted("Launcher .jar / script / command"),
                                text_input(
                                    "MCSRLauncher.jar, start-mcsrlauncher.sh or java -jar …",
                                    launcher_text
                                )
                                .on_input(Message::McsrLauncherPath)
                                .width(Length::Fixed(420.0)),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .push(
                            row![
                                tip(
                                    button(text("Detect"))
                                        .on_press(Message::McsrDetect)
                                        .style(style::secondary_button),
                                    "Find the folder that contains launcher/ and its jar or start script.",
                                ),
                                t_muted(
                                    "MCSR Launcher is beta (0.9.0-beta). On Linux start it with the JavaFX start script or a java command.",
                                )
                                .size(12),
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
                            .spacing(8)
                            .align_y(Alignment::Center),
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
                            .spacing(8)
                            .align_y(Alignment::Center),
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
                    .padding(12)
                    .width(Fill)
                    .style(style::banner_lock),
            );
        }
        stack.into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Tab, lock_hint_visible, mcsr_text_fields};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::{McsrLauncher, Profile};
    use hyprmcsr_core::protocol::{SessionInfo, SessionStatus, Status};

    fn mcsr_with_raw_fields() -> McsrLauncher {
        McsrLauncher {
            base_dir: Some("  ~/mc sr  ".to_string()),
            launcher: Some("java -jar foo.jar ".to_string()),
            ..McsrLauncher::default()
        }
    }

    fn shared_with_session(status: SessionStatus) -> Shared {
        Shared {
            status: Some(Status {
                session: SessionInfo {
                    status,
                    started_ms: Some(1),
                },
                ..Status::default()
            }),
            ..Shared::default()
        }
    }

    #[test]
    fn lock_hint_is_hidden_while_stopped_and_shown_while_running() {
        assert!(!lock_hint_visible(&Shared::default()));
        assert!(!lock_hint_visible(&shared_with_session(
            SessionStatus::Stopped
        )));
        assert!(lock_hint_visible(&shared_with_session(
            SessionStatus::Running
        )));
    }

    #[test]
    fn profile_row_selection_requires_an_unlocked_session() {
        assert!(Message::SelectProfile("alpha".to_string()).requires_unlocked());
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
