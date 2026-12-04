use iced::widget::{
    button, column, container, horizontal_space, row, scrollable, text, text_editor,
};
use iced::{Alignment, Element, Fill, Task};

use crate::app::{self, Shared};
use crate::client::RpcResult;
use crate::data::{self, Binds, Instances, MonitorData, ProfileDetail};
use crate::style;
use crate::ui::{t_muted, t_warn};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::Request;

pub mod advanced_tab;
pub mod modes_tab;
pub mod monitors_tab;
pub mod profile_tab;
pub mod programs_tab;
pub mod system_tab;
pub mod tools_tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Profile,
    Modes,
    Programs,
    Monitors,
    Tools,
    Advanced,
    System,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 7] = [
        SettingsTab::Profile,
        SettingsTab::Modes,
        SettingsTab::Programs,
        SettingsTab::Monitors,
        SettingsTab::Tools,
        SettingsTab::Advanced,
        SettingsTab::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::Profile => "Profile",
            SettingsTab::Modes => "Modes",
            SettingsTab::Programs => "Programs",
            SettingsTab::Monitors => "Monitors",
            SettingsTab::Tools => "Tools & Repos",
            SettingsTab::Advanced => "Advanced",
            SettingsTab::System => "System",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Reload {
    None,
    Config,
    Binds,
    Jars,
    Monitors,
    Audio,
    Settings,
}

/// Which part of the profile a reload refreshes. `Binds`/`Monitors` update only
/// their server-owned subtree so unsaved edits in other tabs survive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileRefresh {
    None,
    Config,
    Binds,
    Monitors,
}

impl Reload {
    fn profile_refresh(self) -> ProfileRefresh {
        match self {
            Reload::Config => ProfileRefresh::Config,
            Reload::Binds => ProfileRefresh::Binds,
            Reload::Monitors => ProfileRefresh::Monitors,
            Reload::None | Reload::Jars | Reload::Audio | Reload::Settings => ProfileRefresh::None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    Profile,
    Mode(String),
    Repo(String),
    Worlds,
}

impl ConfirmAction {
    fn message(&self) -> Message {
        match self {
            ConfirmAction::Profile => {
                Message::ProfileTab(profile_tab::Message::ConfirmDeleteProfile)
            }
            ConfirmAction::Mode(name) => {
                Message::ModesTab(modes_tab::Message::ConfirmDeleteMode(name.clone()))
            }
            ConfirmAction::Repo(name) => {
                Message::ToolsTab(tools_tab::Message::ConfirmDeleteRepo(name.clone()))
            }
            ConfirmAction::Worlds => Message::SystemTab(system_tab::Message::ConfirmDeleteWorlds),
        }
    }
}

/// Settings state shared by several tabs (the profile config and its warnings).
pub struct Data {
    pub config: Option<Profile>,
    pub warnings: Vec<String>,
    pub advanced_json: text_editor::Content,
    pub confirm: Option<(String, ConfirmAction)>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            config: None,
            warnings: Vec::new(),
            advanced_json: text_editor::Content::new(),
            confirm: None,
        }
    }
}

impl Data {
    pub fn sync_advanced(&mut self) {
        if let Some(config) = &self.config {
            let value = serde_json::to_value(config).unwrap_or_default();
            self.advanced_json = text_editor::Content::with_text(&data::pretty(&value));
        }
    }

    /// True while the advanced editor still matches the loaded profile, so a
    /// subtree sync may refresh it without discarding unsaved edits.
    fn advanced_in_sync(&self) -> bool {
        let Some(config) = &self.config else {
            return true;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&self.advanced_json.text())
        else {
            return false;
        };
        value == serde_json::to_value(config).unwrap_or_default()
    }

    /// Copy the server's bind subtree into the loaded profile so later
    /// full-profile saves do not write the previously loaded binds back.
    fn apply_binds(&mut self, binds: &Binds) {
        let advanced_in_sync = self.advanced_in_sync();
        let Some(profile) = self.config.as_mut() else {
            return;
        };
        profile.binds.toggle_binds = binds.toggle_binds.clone();
        profile.binds.mode_switch = binds.mode_switch.clone();
        if let Ok(custom) = serde_json::from_value(binds.custom.clone()) {
            profile.binds.custom = custom;
        }
        if advanced_in_sync {
            self.sync_advanced();
        }
    }

    /// Copy the server's monitor config into the loaded profile for the same
    /// reason. A missing server config stays `None` so defaults are not
    /// persisted accidentally.
    fn apply_monitors(&mut self, value: Option<serde_json::Value>) {
        let advanced_in_sync = self.advanced_in_sync();
        let Some(profile) = self.config.as_mut() else {
            return;
        };
        match value {
            Some(value) if !value.is_null() => {
                if let Ok(monitors) = serde_json::from_value(value) {
                    profile.monitors = Some(monitors);
                }
            }
            _ => profile.monitors = None,
        }
        if advanced_in_sync {
            self.sync_advanced();
        }
    }
}

#[derive(Default)]
pub struct Settings {
    pub tab: SettingsTab,
    pub data: Data,
    pub profile_tab: profile_tab::Tab,
    pub modes_tab: modes_tab::Tab,
    pub programs_tab: programs_tab::Tab,
    pub monitors_tab: monitors_tab::Tab,
    pub tools_tab: tools_tab::Tab,
    pub advanced_tab: advanced_tab::Tab,
    pub system_tab: system_tab::Tab,
}

#[derive(Debug, Clone)]
pub enum Message {
    SwitchTab(SettingsTab),
    Refresh,
    Close,
    ConfigLoaded(Result<Box<ProfileDetail>, String>),
    InstancesLoaded(Result<Instances, String>),
    BindsLoaded(Result<Binds, String>),
    MonitorsLoaded(Result<MonitorData, String>),
    DepsLoaded(RpcResult),
    AudioLoaded(RpcResult),
    VersionLoaded(RpcResult),
    LogLoaded(RpcResult),
    Done {
        label: String,
        reload: Reload,
        result: RpcResult,
    },
    ConfirmCancel,

    ProfileTab(profile_tab::Message),
    ModesTab(modes_tab::Message),
    ProgramsTab(programs_tab::Message),
    MonitorsTab(monitors_tab::Message),
    ToolsTab(tools_tab::Message),
    AdvancedTab(advanced_tab::Message),
    SystemTab(system_tab::Message),
}

pub(crate) fn config_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(
        None,
        Request::ProfilesGet {
            name: profile.to_string(),
        },
        |result| app::Message::Settings(Message::ConfigLoaded(result)),
    )
}

pub(crate) fn instances_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(
        Some(profile.to_string()),
        Request::InstancesList {},
        |result| app::Message::Settings(Message::InstancesLoaded(result)),
    )
}

pub(crate) fn binds_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(Some(profile.to_string()), Request::BindsList {}, |result| {
        app::Message::Settings(Message::BindsLoaded(result))
    })
}

pub(crate) fn deps_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(Some(profile.to_string()), Request::DepsCheck {}, |result| {
        app::Message::Settings(Message::DepsLoaded(result))
    })
}

pub(crate) fn audio_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(
        Some(profile.to_string()),
        Request::AudioStatus {},
        |result| app::Message::Settings(Message::AudioLoaded(result)),
    )
}

pub(crate) fn version_task() -> Task<app::Message> {
    app::rpc_task(None, Request::Version {}, |result| {
        app::Message::Settings(Message::VersionLoaded(result))
    })
}

pub(crate) fn log_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(
        Some(profile.to_string()),
        Request::LogTail {
            file: "daemon.log".to_string(),
            lines: Some(80),
        },
        |result| app::Message::Settings(Message::LogLoaded(result)),
    )
}

pub fn tasks(profile: &str) -> Task<app::Message> {
    Task::batch([
        config_task(profile),
        instances_task(profile),
        binds_task(profile),
        monitors_tab::load_task(profile),
        app::jars_task(profile),
        deps_task(profile),
        audio_task(profile),
        version_task(),
        log_task(profile),
    ])
}

pub(crate) fn done_message(
    label: impl Into<String>,
    reload: Reload,
    result: RpcResult,
) -> app::Message {
    app::Message::Settings(Message::Done {
        label: label.into(),
        reload,
        result,
    })
}

pub(crate) fn config_payload(config: &Option<Profile>) -> Option<serde_json::Value> {
    // The wire format stays JSON, so this is the only place the typed profile
    // is converted back into a `Value` for `config.replace`.
    config
        .as_ref()
        .map(|profile| serde_json::to_value(profile).unwrap_or_default())
}

pub(crate) fn save_config(
    shared: &mut Shared,
    config: &Option<Profile>,
    label: &str,
    reload: Reload,
) -> Task<app::Message> {
    if shared.locked() {
        shared.error = "Stop the running session before editing the profile.".to_string();
        return Task::none();
    }
    let Some(value) = config_payload(config) else {
        return Task::none();
    };
    shared.busy = true;
    shared.error.clear();
    let label = label.to_string();
    app::rpc_task(
        Some(shared.profile.clone()),
        Request::ConfigReplace { value, name: None },
        move |result| done_message(label.clone(), reload, result),
    )
}

pub(crate) fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub(crate) fn valid_size(value: &str) -> bool {
    regex::Regex::new(r"^[1-9]\d*x[1-9]\d*$")
        .map(|re| re.is_match(value))
        .unwrap_or(false)
}

fn requires_unlocked(message: &Message) -> bool {
    match message {
        Message::ProfileTab(message) => message.requires_unlocked(),
        Message::ModesTab(message) => message.requires_unlocked(),
        Message::ProgramsTab(message) => message.requires_unlocked(),
        Message::MonitorsTab(message) => message.requires_unlocked(),
        Message::ToolsTab(message) => message.requires_unlocked(),
        Message::AdvancedTab(message) => message.requires_unlocked(),
        Message::SystemTab(message) => message.requires_unlocked(),
        _ => false,
    }
}

impl Settings {
    pub fn new() -> Self {
        let mut settings = Self::default();
        settings.system_tab.world_keep = "50".to_string();
        settings.system_tab.world_regex = "^Random Speedrun ".to_string();
        settings.programs_tab.program_form.remember_pid = true;
        settings
    }

    pub fn reset_for_profile(&mut self) {
        self.data.config = None;
        self.data.warnings.clear();
        self.data.advanced_json = text_editor::Content::new();
        self.data.confirm = None;
        self.modes_tab.binds = None;
        self.modes_tab.mode_form = modes_tab::ModeForm::default();
        self.monitors_tab.reset();
    }

    fn reload_for(&self, reload: Reload, shared: &Shared) -> Task<app::Message> {
        let profile = shared.profile.as_str();
        let profile_task = match reload.profile_refresh() {
            ProfileRefresh::Config => config_task(profile),
            ProfileRefresh::Binds => binds_task(profile),
            ProfileRefresh::Monitors => monitors_tab::load_task(profile),
            ProfileRefresh::None => Task::none(),
        };
        let extra = match reload {
            Reload::None => Task::none(),
            Reload::Config => Task::batch([binds_task(profile), app::status_task(profile)]),
            Reload::Binds => app::status_task(profile),
            Reload::Jars => app::jars_task(profile),
            Reload::Monitors => Task::none(),
            Reload::Audio => audio_task(profile),
            Reload::Settings => Task::batch([
                app::core_tasks(profile),
                tasks(profile),
                app::profiles_task(),
            ]),
        };
        Task::batch([profile_task, extra])
    }

    pub fn update(&mut self, message: Message, shared: &mut Shared) -> Task<app::Message> {
        if shared.locked() && requires_unlocked(&message) {
            shared.error = "Stop the running session before editing the profile.".to_string();
            return Task::none();
        }

        match message {
            Message::SwitchTab(tab) => {
                self.tab = tab;
                match tab {
                    SettingsTab::Monitors => monitors_tab::load_task(&shared.profile),
                    _ => Task::none(),
                }
            }
            Message::Refresh => {
                Task::batch([app::core_tasks(&shared.profile), tasks(&shared.profile)])
            }
            Message::Close => Task::done(app::Message::CloseSettings),
            Message::ConfigLoaded(result) => match result {
                Ok(detail) => {
                    let detail = *detail;
                    self.data.config = Some(detail.config);
                    self.data.warnings = detail.warnings;
                    self.data.sync_advanced();
                    self.system_tab.sync_world_cleanup(&self.data.config);
                    shared.busy = false;
                    Task::none()
                }
                Err(err) => shared.fail(format!("profile: {err}")),
            },
            Message::InstancesLoaded(result) => match result {
                Ok(instances) => {
                    self.profile_tab.load(instances);
                    Task::none()
                }
                Err(err) => shared.fail(format!("instances: {err}")),
            },
            Message::BindsLoaded(result) => match result {
                Ok(binds) => {
                    self.data.apply_binds(&binds);
                    self.modes_tab.load_binds(binds);
                    Task::none()
                }
                Err(err) => shared.fail(format!("binds: {err}")),
            },
            Message::MonitorsLoaded(result) => match result {
                Ok(data) => {
                    self.modes_tab
                        .load_monitors(data.monitors.iter().map(|m| m.name.clone()).collect());
                    self.data.apply_monitors(data.config.clone());
                    self.monitors_tab.load(data);
                    Task::none()
                }
                Err(err) => shared.fail(format!("monitors: {err}")),
            },
            Message::DepsLoaded(result) => {
                if let Ok(value) = result {
                    self.system_tab.deps = Some(value);
                }
                Task::none()
            }
            Message::AudioLoaded(result) => {
                if let Ok(value) = result {
                    self.system_tab.load_audio(value);
                }
                Task::none()
            }
            Message::VersionLoaded(result) => {
                if let Ok(value) = result {
                    self.system_tab.version = Some(value);
                }
                Task::none()
            }
            Message::LogLoaded(result) => {
                if let Ok(value) = result {
                    self.system_tab.load_log(&value);
                }
                Task::none()
            }
            Message::Done {
                label,
                reload,
                result,
            } => {
                shared.busy = false;
                match result {
                    Ok(_) => {
                        shared.notice = label;
                        shared.error.clear();
                        self.reload_for(reload, shared)
                    }
                    Err(err) => shared.fail(format!("{label} failed: {err}")),
                }
            }
            Message::ConfirmCancel => {
                self.data.confirm = None;
                Task::none()
            }
            Message::ProfileTab(message) => {
                self.profile_tab.update(message, &mut self.data, shared)
            }
            Message::ModesTab(message) => self.modes_tab.update(message, &mut self.data, shared),
            Message::ProgramsTab(message) => {
                self.programs_tab.update(message, &mut self.data, shared)
            }
            Message::MonitorsTab(message) => {
                self.monitors_tab.update(message, &mut self.data, shared)
            }
            Message::ToolsTab(message) => self.tools_tab.update(message, &mut self.data, shared),
            Message::AdvancedTab(message) => {
                self.advanced_tab.update(message, &mut self.data, shared)
            }
            Message::SystemTab(message) => self.system_tab.update(message, &mut self.data, shared),
        }
    }

    pub fn view(&self, shared: &Shared) -> Element<'_, Message> {
        let header = row![
            column![
                text("Settings").size(24),
                t_muted(format!("Profile: {}", shared.profile)).size(12)
            ]
            .spacing(2),
            horizontal_space(),
            button(text("Refresh"))
                .on_press(Message::Refresh)
                .style(style::secondary_button),
            button(text("Close"))
                .on_press(Message::Close)
                .style(style::secondary_button),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let mut tabs = row![].spacing(6);
        for tab in SettingsTab::ALL {
            let style_fn = if self.tab == tab {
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

        let body: Element<'_, Message> = if shared.locked() && self.tab != SettingsTab::System {
            lock_panel()
        } else {
            match self.tab {
                SettingsTab::Profile => self
                    .profile_tab
                    .view(&self.data, shared)
                    .map(Message::ProfileTab),
                SettingsTab::Modes => self
                    .modes_tab
                    .view(&self.data, shared)
                    .map(Message::ModesTab),
                SettingsTab::Programs => self
                    .programs_tab
                    .view(&self.data, shared)
                    .map(Message::ProgramsTab),
                SettingsTab::Monitors => self
                    .monitors_tab
                    .view(&self.data, shared)
                    .map(Message::MonitorsTab),
                SettingsTab::Tools => self
                    .tools_tab
                    .view(&self.data, shared)
                    .map(Message::ToolsTab),
                SettingsTab::Advanced => self
                    .advanced_tab
                    .view(&self.data, shared)
                    .map(Message::AdvancedTab),
                SettingsTab::System => self
                    .system_tab
                    .view(&self.data, shared)
                    .map(Message::SystemTab),
            }
        };

        let mut stack = column![header, tabs].spacing(12);
        if let Some((prompt, action)) = &self.data.confirm {
            stack = stack.push(confirm_bar(prompt, action));
        }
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
        stack = stack.push(scrollable(body).height(Fill).width(Fill));

        container(stack)
            .padding(18)
            .width(Fill)
            .height(Fill)
            .style(style::window)
            .into()
    }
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

#[cfg(test)]
mod tests {
    use super::{config_payload, Message, ProfileRefresh, Reload, Settings};
    use crate::app::Shared;
    use crate::data::{Binds, MonitorData};
    use hyprmcsr_core::config::Profile;
    use iced::widget::text_editor;
    use serde_json::json;

    #[test]
    fn bind_and_monitor_reloads_refresh_the_profile() {
        assert_eq!(Reload::Config.profile_refresh(), ProfileRefresh::Config);
        assert_eq!(Reload::Binds.profile_refresh(), ProfileRefresh::Binds);
        assert_eq!(Reload::Monitors.profile_refresh(), ProfileRefresh::Monitors);
        for reload in [Reload::None, Reload::Jars, Reload::Audio, Reload::Settings] {
            assert_eq!(reload.profile_refresh(), ProfileRefresh::None);
        }
    }

    #[test]
    fn bind_reload_reaches_a_later_full_profile_save() {
        let mut settings = Settings::default();
        settings.data.config = Some(Profile::default());
        let mut shared = Shared::default();

        let binds = Binds {
            toggle_binds: Some(",F9".to_string()),
            ..Binds::default()
        };
        let _ = settings.update(Message::BindsLoaded(Ok(binds)), &mut shared);

        let payload = config_payload(&settings.data.config).expect("profile payload");
        assert_eq!(payload["binds"]["toggleBinds"], json!(",F9"));
    }

    #[test]
    fn monitor_reload_reaches_a_later_full_profile_save() {
        let mut settings = Settings::default();
        settings.data.config = Some(Profile::default());
        let mut shared = Shared::default();

        let data = MonitorData {
            config: Some(json!({ "enabled": true, "primary": "DP-2" })),
            ..MonitorData::default()
        };
        let _ = settings.update(Message::MonitorsLoaded(Ok(data)), &mut shared);

        let payload = config_payload(&settings.data.config).expect("profile payload");
        assert_eq!(payload["monitors"]["primary"], json!("DP-2"));
        assert_eq!(payload["monitors"]["enabled"], json!(true));
    }

    #[test]
    fn bind_reload_keeps_unsaved_advanced_edits() {
        let mut settings = Settings::default();
        settings.data.config = Some(Profile::default());
        settings.data.sync_advanced();
        settings.data.advanced_json =
            text_editor::Content::with_text("{\n  \"marker\": \"unsaved\"\n}");
        let unsaved = settings.data.advanced_json.text();
        let mut shared = Shared::default();

        let binds = Binds {
            toggle_binds: Some(",F9".to_string()),
            ..Binds::default()
        };
        let _ = settings.update(Message::BindsLoaded(Ok(binds)), &mut shared);

        assert_eq!(settings.data.advanced_json.text(), unsaved);
        let payload = config_payload(&settings.data.config).expect("profile payload");
        assert_eq!(payload["binds"]["toggleBinds"], json!(",F9"));
    }

    #[test]
    fn bind_reload_refreshes_advanced_json_when_unedited() {
        let mut settings = Settings::default();
        settings.data.config = Some(Profile::default());
        settings.data.sync_advanced();
        let mut shared = Shared::default();

        let binds = Binds {
            toggle_binds: Some(",F9".to_string()),
            ..Binds::default()
        };
        let _ = settings.update(Message::BindsLoaded(Ok(binds)), &mut shared);

        assert!(settings.data.advanced_json.text().contains(",F9"));
    }
}
