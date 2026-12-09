use iced::widget::{Stack, button, column, container, row, scrollable, space, text, text_editor};
use iced::{Alignment, Element, Fill, Length, Size, Task};

use crate::app::{self, Shared};
use crate::client::{self, CallError, Ignored};
use crate::data::{self, Binds, Instances, MonitorData, ProfileDetail};
use crate::notice::{self, Level, Origin, Place};
use crate::style;
use crate::ui::{icon_button, t_muted, t_warn, tip};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::{AudioStatusReport, LogTailReport, Request, VersionReport};

pub mod advanced_tab;
pub mod docs;
pub mod input_tab;
pub mod json_editor;
pub mod modes_tab;
pub mod monitors_tab;
pub mod profile_tab;
pub mod programs_tab;
pub mod projector_tab;
pub mod system_tab;
pub mod tools_tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Profile,
    Modes,
    Projector,
    Input,
    Programs,
    Monitors,
    Tools,
    Advanced,
    System,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 9] = [
        SettingsTab::Profile,
        SettingsTab::Modes,
        SettingsTab::Projector,
        SettingsTab::Input,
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
            SettingsTab::Projector => "Projector",
            SettingsTab::Input => "Input",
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
    CustomBind(String),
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
            ConfirmAction::CustomBind(key) => {
                Message::ModesTab(modes_tab::Message::ConfirmDeleteCustomBind(key.clone()))
            }
            ConfirmAction::Repo(name) => {
                Message::ToolsTab(tools_tab::Message::ConfirmDeleteRepo(name.clone()))
            }
            ConfirmAction::Worlds => Message::SystemTab(system_tab::Message::ConfirmDeleteWorlds),
        }
    }
}

/// The loaded profile at the moment a tab starts building a save. A rejected
/// `config.replace` restores this so the rejected edit is not left on screen.
struct SaveSnapshot {
    config: Option<Profile>,
}

/// Settings state shared by several tabs (the profile config and its warnings).
pub struct Data {
    pub config: Option<Profile>,
    pub warnings: Vec<String>,
    pub advanced_json: text_editor::Content,
    pub confirm: Option<(String, ConfirmAction)>,
    pending_save: Option<SaveSnapshot>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            config: None,
            warnings: Vec::new(),
            advanced_json: text_editor::Content::new(),
            confirm: None,
            pending_save: None,
        }
    }
}

impl Data {
    /// Remember the current profile before a tab mutates it for a save. Called
    /// immediately before the mutation so a failed RPC can roll back exactly
    /// the edit that was attempted.
    pub fn begin_save(&mut self) {
        self.pending_save = Some(SaveSnapshot {
            config: self.config.clone(),
        });
    }

    /// The save succeeded: the edited config is now the server state.
    pub fn clear_save(&mut self) {
        self.pending_save = None;
    }

    /// The save was rejected: restore the profile from before the attempt and
    /// resync the advanced editor so the old state stays visible.
    pub fn restore_save(&mut self) {
        let Some(snapshot) = self.pending_save.take() else {
            return;
        };
        self.config = snapshot.config;
        self.sync_advanced();
    }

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
    pub projector_tab: projector_tab::Tab,
    pub input_tab: input_tab::Tab,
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
    ConfigLoaded {
        profile: String,
        result: Result<Box<ProfileDetail>, CallError>,
    },
    InstancesLoaded(Result<Instances, CallError>),
    BindsLoaded(Result<Binds, CallError>),
    MonitorsLoaded(Result<MonitorData, CallError>),
    AudioLoaded(Result<AudioStatusReport, CallError>),
    VersionLoaded(Result<VersionReport, CallError>),
    LogLoaded(Result<LogTailReport, CallError>),
    Done {
        label: String,
        action: String,
        tab: SettingsTab,
        reload: Reload,
        result: Result<(), CallError>,
    },
    NoticeDismiss(u64),
    NoticeToggle(u64),
    Copy(String),
    ConfirmCancel,
    OpenDoc(docs::DocTopic),

    ProfileTab(profile_tab::Message),
    ModesTab(modes_tab::Message),
    ProjectorTab(projector_tab::Message),
    InputTab(input_tab::Message),
    ProgramsTab(programs_tab::Message),
    MonitorsTab(monitors_tab::Message),
    ToolsTab(tools_tab::Message),
    AdvancedTab(advanced_tab::Message),
    SystemTab(system_tab::Message),
}

pub(crate) fn config_task(profile: &str) -> Task<app::Message> {
    let requested = profile.to_string();
    app::rpc_task(
        None,
        Request::ProfilesGet {
            name: requested.clone(),
        },
        move |result| {
            app::Message::Settings(Message::ConfigLoaded {
                profile: requested.clone(),
                result,
            })
        },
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
        input_tab::load_task(profile),
        monitors_tab::load_task(profile),
        app::jars_task(profile),
        audio_task(profile),
        version_task(),
        log_task(profile),
    ])
}

pub(crate) fn done_message(
    label: impl Into<String>,
    action: &str,
    tab: SettingsTab,
    reload: Reload,
    result: Result<Ignored, CallError>,
) -> app::Message {
    app::Message::Settings(Message::Done {
        label: label.into(),
        action: action.to_string(),
        tab,
        reload,
        result: result.map(|_| ()),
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
    action: &str,
    tab: SettingsTab,
    reload: Reload,
) -> Task<app::Message> {
    let Some(value) = config_payload(config) else {
        return Task::none();
    };
    save_config_value(shared, value, label, action, tab, reload)
}

/// Sends an already serialized profile payload. Used by the advanced editor so
/// typed fields the GUI does not model (`null`, empty arrays) are preserved.
pub(crate) fn save_config_value(
    shared: &mut Shared,
    value: serde_json::Value,
    label: &str,
    action: &str,
    tab: SettingsTab,
    reload: Reload,
) -> Task<app::Message> {
    if shared.locked() {
        return shared.warn_settings(
            tab,
            "settings.locked",
            "Stop the running session before editing the profile.",
        );
    }
    shared.busy = true;
    let label = label.to_string();
    let action = action.to_string();
    app::rpc_task(
        Some(shared.profile.clone()),
        Request::ConfigReplace { value, name: None },
        move |result| done_message(label.clone(), &action, tab, reload, result),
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
        Message::ProjectorTab(message) => message.requires_unlocked(),
        Message::InputTab(message) => message.requires_unlocked(),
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
        self.data.clear_save();
        self.modes_tab.binds = None;
        self.modes_tab.mode_form = modes_tab::ModeForm::default();
        self.projector_tab.reset();
        self.modes_tab.custom_form = modes_tab::CustomBindForm::default();
        self.input_tab.profile_switch();
        self.monitors_tab.reset();
        self.advanced_tab.reset();
    }

    /// The projector editor is its own top-level window. This renders its
    /// content (including the in-app background picker) inside that window.
    pub fn projector_editor_view(&self, window: Size) -> Element<'_, Message> {
        let monitors = self
            .monitors_tab
            .data
            .as_ref()
            .map(|data| data.monitors.as_slice())
            .unwrap_or(&[]);
        self.projector_tab
            .editor_window(&self.data, monitors, window)
            .map(Message::ProjectorTab)
    }

    /// A window-manager close or a closed Settings window keeps the pending
    /// edits and drops the editor snapshot (Done semantics).
    pub fn close_projector_editor(&mut self) {
        self.projector_tab.close_editor();
    }

    #[cfg(test)]
    pub fn projector_editor_open(&self) -> bool {
        self.projector_tab.is_editor_open()
    }

    /// The region picker is its own top-level window; this renders its content.
    pub fn projector_region_view(&self, window: Size) -> Element<'_, Message> {
        let monitors = self
            .monitors_tab
            .data
            .as_ref()
            .map(|data| data.monitors.as_slice())
            .unwrap_or(&[]);
        self.projector_tab
            .region_window(&self.data, monitors, window)
            .map(Message::ProjectorTab)
    }

    /// Done semantics for a window-manager close or a closed Settings window.
    pub fn close_region_picker(&mut self) {
        self.projector_tab.close_region_picker();
    }

    pub fn region_picker_open(&self) -> bool {
        self.projector_tab.is_region_picker_open()
    }

    fn editor_expanded(&self) -> bool {
        match self.tab {
            // The Projector tab manages its own scroll area so it can pin the
            // save action as a footer below it.
            SettingsTab::Projector => true,
            SettingsTab::Advanced => self.advanced_tab.expanded,
            SettingsTab::Monitors => {
                self.monitors_tab.editor.advanced && self.monitors_tab.editor.expanded
            }
            _ => false,
        }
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
            return shared.warn_settings(
                self.tab,
                "settings.locked",
                "Stop the running session before editing the profile.",
            );
        }

        match message {
            Message::SwitchTab(tab) => {
                self.tab = tab;
                match tab {
                    SettingsTab::Monitors => monitors_tab::load_task(&shared.profile),
                    SettingsTab::Input => input_tab::load_task(&shared.profile),
                    SettingsTab::Projector => {
                        self.projector_tab.load_client_options(&shared.profile);
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::Refresh => {
                Task::batch([app::core_tasks(&shared.profile), tasks(&shared.profile)])
            }
            Message::Close => Task::done(app::Message::CloseSettings),
            Message::ConfigLoaded { profile, result } => {
                // A slow `profiles.get` for a profile that is no longer selected
                // must not touch the editor or clear the busy state.
                if profile != shared.profile {
                    return Task::none();
                }
                match result {
                    Ok(detail) => {
                        shared.resolve(Origin::Settings, "settings.config");
                        let detail = *detail;
                        self.data.config = Some(detail.config);
                        self.data.warnings = detail.warnings;
                        self.data.sync_advanced();
                        self.projector_tab.sync(&self.data.config);
                        self.projector_tab.load_client_options(&shared.profile);
                        self.system_tab.sync_world_cleanup(&self.data.config);
                        shared.busy = false;
                        Task::none()
                    }
                    Err(err) => shared.fail_with(
                        Origin::Settings,
                        Place::Toast,
                        "settings.config",
                        "Could not load the profile.",
                        Some(err.details()),
                    ),
                }
            }
            Message::InstancesLoaded(result) => match result {
                Ok(instances) => {
                    shared.resolve(Origin::Settings, "settings.instances");
                    self.profile_tab.load(instances);
                    Task::none()
                }
                Err(err) => shared.fail_with(
                    Origin::Settings,
                    Place::Toast,
                    "settings.instances",
                    "Could not load Minecraft instances.",
                    Some(err.details()),
                ),
            },
            Message::BindsLoaded(result) => match result {
                Ok(binds) => {
                    shared.resolve(Origin::Settings, "settings.binds");
                    self.data.apply_binds(&binds);
                    self.modes_tab.load_binds(binds);
                    Task::none()
                }
                Err(err) => shared.fail_with(
                    Origin::Settings,
                    Place::Toast,
                    "settings.binds",
                    "Could not load binds.",
                    Some(err.details()),
                ),
            },
            Message::MonitorsLoaded(result) => match result {
                Ok(data) => {
                    shared.resolve(Origin::Settings, "settings.monitors");
                    self.data.apply_monitors(data.config.clone());
                    self.monitors_tab.load(data);
                    Task::none()
                }
                Err(err) => shared.fail_with(
                    Origin::Settings,
                    Place::Toast,
                    "settings.monitors",
                    "Could not load monitors.",
                    Some(err.details()),
                ),
            },
            Message::AudioLoaded(result) => {
                match result {
                    Ok(value) => {
                        shared.resolve(Origin::Settings, "settings.audio");
                        self.system_tab.load_audio(value);
                    }
                    Err(err) => {
                        shared.notify(
                            Level::Error,
                            Origin::Settings,
                            Place::Toast,
                            "settings.audio",
                            "Could not read audio status.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::VersionLoaded(result) => {
                match result {
                    Ok(value) => {
                        shared.resolve(Origin::Settings, "settings.version");
                        self.system_tab.version = Some(value);
                    }
                    Err(err) => {
                        shared.notify(
                            Level::Error,
                            Origin::Settings,
                            Place::Toast,
                            "settings.version",
                            "Could not read the version.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::LogLoaded(result) => {
                match result {
                    Ok(value) => {
                        shared.resolve(Origin::Settings, "settings.log");
                        self.system_tab.load_log(&value);
                    }
                    Err(err) => {
                        shared.notify(
                            Level::Error,
                            Origin::Settings,
                            Place::Toast,
                            "settings.log",
                            "Could not read the daemon log.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::Done {
                label,
                action,
                tab,
                reload,
                result,
            } => {
                shared.busy = false;
                match result {
                    Ok(_) => {
                        self.data.clear_save();
                        shared.resolve(Origin::Settings, &action);
                        shared.notify(
                            Level::Success,
                            Origin::Settings,
                            Place::Toast,
                            action,
                            label,
                            None,
                        );
                        self.reload_for(reload, shared)
                    }
                    Err(err) => {
                        self.data.restore_save();
                        shared.fail_settings_with(
                            tab,
                            &action,
                            format!("{} failed: {}", label.trim_end_matches('.'), err.summary()),
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::ConfirmCancel => {
                self.data.confirm = None;
                Task::none()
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
            Message::OpenDoc(topic) => {
                if let Err(err) = client::open_url(&topic.url()) {
                    return shared.fail_settings(self.tab, "settings.open-doc", err);
                }
                Task::none()
            }
            Message::ProfileTab(message) => {
                self.profile_tab.update(message, &mut self.data, shared)
            }
            Message::ModesTab(message) => self.modes_tab.update(message, &mut self.data, shared),
            Message::ProjectorTab(message) => {
                let monitors = self
                    .monitors_tab
                    .data
                    .as_ref()
                    .map(|data| data.monitors.clone())
                    .unwrap_or_default();
                self.projector_tab
                    .update(message, &mut self.data, shared, &monitors)
            }
            Message::InputTab(message) => self.input_tab.update(message, &mut self.data, shared),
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

    pub fn view<'a>(&'a self, shared: &'a Shared) -> Element<'a, Message> {
        // The current profile's identity colour, shown as a dot beside the name
        // so it matches the profile chips on the main screen. Colour is a
        // supplement only; the name stays visible for contrast and a11y.
        let profile_color = shared
            .profiles
            .iter()
            .find(|entry| entry.name == shared.profile)
            .and_then(|entry| entry.color);
        let mut profile_line = row![].spacing(6).align_y(Alignment::Center);
        if let Some(color) = profile_color {
            let dot: Element<'_, Message> = container(text(""))
                .width(10)
                .height(10)
                .style(style::dot(style::profile_swatch(color)))
                .into();
            profile_line = profile_line.push(dot);
        }
        let profile_label: Element<'_, Message> = t_muted(format!("Profile: {}", shared.profile))
            .size(12)
            .into();
        profile_line = profile_line.push(profile_label);

        let header = row![
            column![text("Settings").size(24), profile_line].spacing(2),
            space::horizontal(),
            tip(
                button(text("Learn more"))
                    .on_press(Message::OpenDoc(self.tab.doc_topic()))
                    .style(style::secondary_button),
                self.tab.doc_topic().hint(),
            ),
            button(text("Refresh"))
                .on_press(Message::Refresh)
                .style(style::secondary_button),
            icon_button(
                "×",
                "Close settings",
                Message::Close,
                style::secondary_button,
            ),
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

        let monitors: &[hyprmcsr_core::protocol::MonitorInfo] = self
            .monitors_tab
            .data
            .as_ref()
            .map(|data| data.monitors.as_slice())
            .unwrap_or(&[]);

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
                SettingsTab::Projector => self
                    .projector_tab
                    .view(&self.data, shared, monitors)
                    .map(Message::ProjectorTab),
                SettingsTab::Input => self
                    .input_tab
                    .view(&self.data, shared)
                    .map(Message::InputTab),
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
        for notice in shared.notices.at(Place::SettingsTab(self.tab)) {
            stack = stack.push(notice::view(
                notice,
                Message::NoticeDismiss,
                Message::NoticeToggle,
                Message::Copy,
            ));
        }
        let body: Element<'_, Message> = if self.editor_expanded() {
            container(body).width(Fill).height(Fill).into()
        } else {
            scrollable(body).height(Fill).width(Fill).into()
        };
        stack = stack.push(body);

        let base: Element<'_, Message> = container(stack)
            .padding(18)
            .width(Fill)
            .height(Fill)
            .style(style::window)
            .into();

        let toasts = shared
            .notices
            .in_window(Origin::Settings)
            .filter(|notice| notice.place == Place::Toast);
        let toasts = notice::overlay(
            toasts,
            Message::NoticeDismiss,
            Message::NoticeToggle,
            Message::Copy,
        );
        // The projector editor is a separate top-level window now; only the
        // Input tab still draws a modal over Settings.
        let modal = if shared.locked() {
            None
        } else {
            match self.tab {
                SettingsTab::Input => self
                    .input_tab
                    .modal()
                    .map(|modal| modal.map(Message::InputTab)),
                _ => None,
            }
        };

        // Keep the base (and therefore the scrollable) at the same tree
        // position every frame. Replacing the root with/without an overlay
        // resets Iced's scroll state and jumps the page to the top.
        let overlay: Element<'_, Message> = match (toasts, modal) {
            (Some(toasts), Some(modal)) => Stack::with_children([toasts, modal])
                .width(Fill)
                .height(Fill)
                .into(),
            (Some(toasts), None) => toasts,
            (None, Some(modal)) => modal,
            (None, None) => container(text(""))
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(0.0))
                .into(),
        };

        Stack::with_children([base, overlay])
            .width(Fill)
            .height(Fill)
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
            space::horizontal(),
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
    use super::{Message, ProfileRefresh, Reload, Settings, SettingsTab, config_payload};
    use crate::app::Shared;
    use crate::client::CallError;
    use crate::data::{Binds, MonitorData, ProfileDetail};
    use hyprmcsr_core::config::{Command, ModeConfig, Profile};
    use iced::widget::text_editor;
    use serde_json::json;

    fn profile_with_mode() -> Profile {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "tall".to_string(),
            ModeConfig {
                size: Some("350x750".to_string()),
                on_enter: vec![Command::Simple("enter".to_string())],
                ..ModeConfig::default()
            },
        );
        profile
            .binds
            .mode_switch
            .insert("tall".to_string(), ",H".to_string());
        profile
    }

    fn settings_with(profile: Profile) -> Settings {
        let mut settings = Settings::default();
        settings.data.config = Some(profile);
        settings.data.sync_advanced();
        settings
    }

    fn done(label: &str, action: &str, tab: SettingsTab, result: Result<(), CallError>) -> Message {
        Message::Done {
            label: label.to_string(),
            action: action.to_string(),
            tab,
            reload: Reload::Config,
            result,
        }
    }

    fn rejected() -> CallError {
        CallError::message("rejected")
    }

    fn begin_mode_edit(settings: &mut Settings, shared: &mut Shared) {
        settings.modes_tab.load_binds(Binds {
            mode_switch: std::collections::BTreeMap::from([("tall".to_string(), ",H".to_string())]),
            ..Binds::default()
        });
        let _ = settings.modes_tab.update(
            super::modes_tab::Message::ModeEdit("tall".to_string()),
            &mut settings.data,
            shared,
        );
        let _ = settings.modes_tab.update(
            super::modes_tab::Message::ModeSize("400x800".to_string()),
            &mut settings.data,
            shared,
        );
    }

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
            config: Some(json!({ "enabled": true, "gameMonitor": "DP-2" })),
            ..MonitorData::default()
        };
        let _ = settings.update(Message::MonitorsLoaded(Ok(data)), &mut shared);

        let payload = config_payload(&settings.data.config).expect("profile payload");
        assert_eq!(payload["monitors"]["gameMonitor"], json!("DP-2"));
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

    #[test]
    fn failed_mode_save_restores_profile_and_editor() {
        let mut settings = settings_with(profile_with_mode());
        let old =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        let old_editor = settings.data.advanced_json.text();
        let mut shared = Shared::default();

        begin_mode_edit(&mut settings, &mut shared);
        let _ = settings.modes_tab.update(
            super::modes_tab::Message::ModeSave,
            &mut settings.data,
            &mut shared,
        );
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .mode_switch
                .modes["tall"]
                .size
                .as_deref(),
            Some("400x800")
        );

        let _ = settings.update(
            done(
                "Mode saved.",
                "modes.save",
                SettingsTab::Modes,
                Err(rejected()),
            ),
            &mut shared,
        );

        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("rejected"),
            "{}",
            shared.error_text()
        );
        assert_eq!(
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value"),
            old
        );
        assert_eq!(settings.data.advanced_json.text(), old_editor);
        let payload = config_payload(&settings.data.config).expect("payload");
        assert_eq!(
            payload["modeSwitch"]["modes"]["tall"]["size"],
            json!("350x750"),
            "a later save must not resend the rejected mode"
        );
    }

    #[test]
    fn successful_mode_save_applies_and_clears_pending() {
        let mut settings = settings_with(profile_with_mode());
        let mut shared = Shared::default();

        begin_mode_edit(&mut settings, &mut shared);
        let _ = settings.modes_tab.update(
            super::modes_tab::Message::ModeSave,
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.update(
            done("Mode saved.", "modes.save", SettingsTab::Modes, Ok(())),
            &mut shared,
        );

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .mode_switch
                .modes["tall"]
                .size
                .as_deref(),
            Some("400x800")
        );
        assert!(settings.data.pending_save.is_none());
    }

    fn profile_with_program() -> Profile {
        Profile {
            on_start: vec![
                Command::Simple("kanata & echo $! > \"$STATE_DIR/kanata.pid\"".to_string()),
                Command::Simple("obs".to_string()),
            ],
            on_destroy: vec![Command::Simple(
                "kill \"$(cat \"$STATE_DIR/kanata.pid\")\" >/dev/null 2>&1 || true".to_string(),
            )],
            ..Profile::default()
        }
    }

    #[test]
    fn failed_program_remove_restores_start_and_destroy_lists() {
        let mut settings = settings_with(profile_with_program());
        let old =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        let mut shared = Shared::default();

        let _ = settings.programs_tab.update(
            super::programs_tab::Message::ProgramRemove(0),
            &mut settings.data,
            &mut shared,
        );
        assert!(shared.busy, "{}", shared.error_text());
        let edited = settings.data.config.as_ref().expect("profile");
        assert_eq!(edited.on_start.len(), 1);
        assert!(edited.on_destroy.is_empty());

        let _ = settings.update(
            done(
                "Program removed.",
                "programs.remove",
                SettingsTab::Programs,
                Err(rejected()),
            ),
            &mut shared,
        );

        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("rejected"),
            "{}",
            shared.error_text()
        );
        assert_eq!(
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value"),
            old
        );
    }

    #[test]
    fn successful_program_remove_applies() {
        let mut settings = settings_with(profile_with_program());
        let mut shared = Shared::default();

        let _ = settings.programs_tab.update(
            super::programs_tab::Message::ProgramRemove(0),
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.update(
            done(
                "Program removed.",
                "programs.remove",
                SettingsTab::Programs,
                Ok(()),
            ),
            &mut shared,
        );

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let profile = settings.data.config.as_ref().expect("profile");
        assert_eq!(profile.on_start.len(), 1);
        assert_eq!(profile.on_start[0].exec(), "obs");
        assert!(profile.on_destroy.is_empty());
        assert!(settings.data.pending_save.is_none());
    }

    #[test]
    fn world_cleanup_save_writes_profile_and_removes_legacy_command() {
        let mut settings = settings_with(Profile {
            on_destroy: vec![
                Command::Simple("echo before".to_string()),
                Command::Simple("$HYPRMCSR delete-old-worlds \"Old .*\" 50".to_string()),
                Command::Simple("echo after".to_string()),
            ],
            ..Profile::default()
        });
        settings
            .system_tab
            .sync_world_cleanup(&settings.data.config);
        assert!(settings.system_tab.world_cleanup_enabled);
        assert_eq!(settings.system_tab.world_regex, "Old .*");
        assert_eq!(settings.system_tab.world_keep, "50");
        let mut shared = Shared::default();

        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldRegex("Random Speedrun .*".to_string()),
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldKeep("10".to_string()),
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldCleanupSave,
            &mut settings.data,
            &mut shared,
        );
        assert!(shared.busy, "{}", shared.error_text());

        let edited = settings.data.config.as_ref().expect("profile");
        let cleanup = edited.world_cleanup.as_ref().expect("worldCleanup");
        assert!(cleanup.enabled());
        assert_eq!(cleanup.regex(), "Random Speedrun .*");
        assert_eq!(cleanup.keep(), 10);
        assert_eq!(
            edited
                .on_destroy
                .iter()
                .map(|command| command.exec())
                .collect::<Vec<_>>(),
            ["echo before", "echo after"]
        );
    }

    #[test]
    fn failed_world_cleanup_save_restores_profile() {
        let mut settings = settings_with(Profile {
            on_destroy: vec![Command::Simple(
                "$HYPRMCSR delete-old-worlds \"Old .*\" 50".to_string(),
            )],
            ..Profile::default()
        });
        settings
            .system_tab
            .sync_world_cleanup(&settings.data.config);
        let old_editor = settings.data.advanced_json.text();
        let mut shared = Shared::default();

        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldRegex("Random Speedrun .*".to_string()),
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldKeep("10".to_string()),
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.system_tab.update(
            super::system_tab::Message::WorldCleanupSave,
            &mut settings.data,
            &mut shared,
        );
        assert!(shared.busy, "{}", shared.error_text());
        assert!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .world_cleanup
                .is_some()
        );

        let _ = settings.update(
            done(
                "World cleanup settings saved.",
                "system.world-cleanup",
                SettingsTab::System,
                Err(rejected()),
            ),
            &mut shared,
        );

        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("rejected"),
            "{}",
            shared.error_text()
        );
        let restored = settings.data.config.as_ref().expect("profile");
        assert!(restored.world_cleanup.is_none());
        assert_eq!(restored.on_destroy.len(), 1);
        assert_eq!(
            restored.on_destroy[0].exec(),
            "$HYPRMCSR delete-old-worlds \"Old .*\" 50"
        );
        assert_eq!(settings.data.advanced_json.text(), old_editor);
    }

    #[test]
    fn failed_advanced_save_restores_config_and_editor() {
        let mut settings = settings_with(Profile::default());
        let old =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        let old_editor = settings.data.advanced_json.text();
        let mut shared = Shared::default();

        let mut next = old.clone();
        next["downloadRoot"] = json!("/tmp/from-editor");
        let attempted = serde_json::to_string_pretty(&next).expect("json");
        settings.data.advanced_json = text_editor::Content::with_text(&attempted);

        let _ = settings.advanced_tab.update(
            super::advanced_tab::Message::AdvancedSave,
            &mut settings.data,
            &mut shared,
        );
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .download_root
                .as_deref(),
            Some("/tmp/from-editor")
        );

        let _ = settings.update(
            done(
                "Profile JSON saved.",
                "advanced.save",
                SettingsTab::Advanced,
                Err(rejected()),
            ),
            &mut shared,
        );

        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("rejected"),
            "{}",
            shared.error_text()
        );
        assert_eq!(
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value"),
            old
        );
        assert_eq!(settings.data.advanced_json.text(), old_editor);
    }

    fn detail_with(config: Profile, warnings: Vec<String>) -> Box<ProfileDetail> {
        Box::new(ProfileDetail {
            name: "tagged".to_string(),
            path: String::new(),
            config,
            warnings,
        })
    }

    #[test]
    fn stale_config_response_leaves_editor_untouched() {
        let mut settings = settings_with(profile_with_mode());
        settings.data.warnings = vec!["current warning".to_string()];
        let old_config =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        let old_editor = settings.data.advanced_json.text();
        let mut shared = Shared {
            profile: "b".to_string(),
            ..Shared::default()
        };

        let stale = Profile {
            download_root: Some("/tmp/stale".to_string()),
            ..Profile::default()
        };
        let _ = settings.update(
            Message::ConfigLoaded {
                profile: "a".to_string(),
                result: Ok(detail_with(stale, vec!["stale warning".to_string()])),
            },
            &mut shared,
        );

        assert_eq!(
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value"),
            old_config
        );
        assert_eq!(settings.data.warnings, vec!["current warning".to_string()]);
        assert_eq!(settings.data.advanced_json.text(), old_editor);
        assert!(!settings.data.advanced_json.text().contains("/tmp/stale"));
    }

    #[test]
    fn stale_config_response_does_not_clear_busy() {
        let mut settings = Settings::default();
        let mut shared = Shared {
            profile: "b".to_string(),
            busy: true,
            ..Shared::default()
        };

        let _ = settings.update(
            Message::ConfigLoaded {
                profile: "a".to_string(),
                result: Ok(detail_with(Profile::default(), Vec::new())),
            },
            &mut shared,
        );

        assert!(shared.busy);
    }

    #[test]
    fn current_profile_config_response_applies_and_resyncs() {
        let mut settings = settings_with(profile_with_mode());
        let mut shared = Shared {
            profile: "b".to_string(),
            busy: true,
            ..Shared::default()
        };

        let next = Profile {
            download_root: Some("/tmp/current".to_string()),
            ..Profile::default()
        };
        let _ = settings.update(
            Message::ConfigLoaded {
                profile: "b".to_string(),
                result: Ok(detail_with(next, vec!["fresh warning".to_string()])),
            },
            &mut shared,
        );

        assert_eq!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .download_root
                .as_deref(),
            Some("/tmp/current")
        );
        assert_eq!(settings.data.warnings, vec!["fresh warning".to_string()]);
        assert!(settings.data.advanced_json.text().contains("/tmp/current"));
        assert!(!shared.busy);
    }

    #[test]
    fn successful_advanced_save_applies_editor_content() {
        let mut settings = settings_with(Profile::default());
        let mut shared = Shared::default();

        let mut next =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        next["downloadRoot"] = json!("/tmp/from-editor");
        let attempted = serde_json::to_string_pretty(&next).expect("json");
        settings.data.advanced_json = text_editor::Content::with_text(&attempted);

        let _ = settings.advanced_tab.update(
            super::advanced_tab::Message::AdvancedSave,
            &mut settings.data,
            &mut shared,
        );
        let _ = settings.update(
            done(
                "Profile JSON saved.",
                "advanced.save",
                SettingsTab::Advanced,
                Ok(()),
            ),
            &mut shared,
        );

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .config
                .as_ref()
                .expect("profile")
                .download_root
                .as_deref(),
            Some("/tmp/from-editor")
        );
        assert_eq!(
            settings.data.advanced_json.text().trim_end(),
            attempted.trim_end()
        );
        assert!(settings.data.pending_save.is_none());
    }
}
