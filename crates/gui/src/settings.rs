use iced::widget::text::Wrapping;
use iced::widget::{Stack, button, column, container, row, scrollable, space, text, text_editor};
use iced::{Alignment, Element, Fill, Length, Size, Task};

use crate::app::{self, Shared};
use crate::client::{CallError, Ignored};
use crate::data::{self, Binds, Instances, MonitorData, ProfileDetail};
use crate::icons::Icon;
use crate::notice::{self, HoverScope, Level, Origin, Place};
use crate::style;
use crate::ui::{icon_action_sized, t_muted, t_warn};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::{AudioStatusReport, LogTailReport, Request, VersionReport};

pub mod advanced_tab;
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
    InputClearRemaps,
    InputRefresh,
    SettingsRefresh,
    ProfileReload,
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
            ConfirmAction::InputClearRemaps => {
                Message::InputTab(input_tab::Message::ConfirmClearRemaps)
            }
            ConfirmAction::InputRefresh => Message::InputTab(input_tab::Message::ConfirmRefresh),
            ConfirmAction::SettingsRefresh => Message::ConfirmRefresh,
            ConfirmAction::ProfileReload => {
                Message::ProfileTab(profile_tab::Message::ConfirmReloadConfig)
            }
        }
    }
}

const REFRESH_ALL_PROMPT: &str = "Discard unsaved changes and reload?";

/// The loaded profile at the moment a tab starts building a save. A rejected
/// `config.replace` restores this so the rejected edit is not left on screen.
struct SaveSnapshot {
    config: Option<Profile>,
}

/// What the user chose in the unsaved-changes dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    Save,
    Discard,
    Cancel,
}

/// What a close request should do, given whether drafts exist and the user's
/// choice. Kept pure so the three outcomes are easy to test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    Close,
    Ask,
    Save,
    Stay,
}

pub fn close_decision(dirty: bool, choice: Option<CloseChoice>) -> CloseDecision {
    match choice {
        None if dirty => CloseDecision::Ask,
        None => CloseDecision::Close,
        Some(CloseChoice::Save) if dirty => CloseDecision::Save,
        Some(CloseChoice::Save) => CloseDecision::Close,
        Some(CloseChoice::Discard) => CloseDecision::Close,
        Some(CloseChoice::Cancel) => CloseDecision::Stay,
    }
}

/// One tab save as part of the close dialog's Save-all. Config-writing steps run
/// first so a later full-profile write cannot clobber an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveStep {
    Advanced,
    Projector,
    ModesMode,
    ModesCustom,
    System,
    Programs,
    Profile,
    Monitors,
    Input,
    Tools,
    SystemAudio,
    ModesToggle,
}

impl SaveStep {
    fn tab(self) -> SettingsTab {
        match self {
            SaveStep::Advanced => SettingsTab::Advanced,
            SaveStep::Projector => SettingsTab::Projector,
            SaveStep::ModesMode | SaveStep::ModesCustom | SaveStep::ModesToggle => {
                SettingsTab::Modes
            }
            SaveStep::System | SaveStep::SystemAudio => SettingsTab::System,
            SaveStep::Programs => SettingsTab::Programs,
            SaveStep::Profile => SettingsTab::Profile,
            SaveStep::Monitors => SettingsTab::Monitors,
            SaveStep::Input => SettingsTab::Input,
            SaveStep::Tools => SettingsTab::Tools,
        }
    }

    /// The `settings::Message::Done` action string this step produces, or
    /// `None` for a tab that reports completion with its own message.
    fn action(self) -> Option<&'static str> {
        match self {
            SaveStep::Advanced => Some("advanced.save"),
            SaveStep::Projector => Some("projector.save"),
            SaveStep::ModesMode => Some("modes.save"),
            SaveStep::ModesCustom => Some("modes.custom-bind"),
            SaveStep::ModesToggle => Some("modes.toggle-bind"),
            SaveStep::System => Some("system.world-cleanup"),
            SaveStep::SystemAudio => Some("system.audio"),
            SaveStep::Programs => Some("programs.add"),
            SaveStep::Profile => Some("profiles.save"),
            SaveStep::Monitors => Some("monitors.save"),
            SaveStep::Input => None,
            SaveStep::Tools => Some("tools.repo"),
        }
    }

    fn message(self) -> Message {
        match self {
            SaveStep::Advanced => Message::AdvancedTab(advanced_tab::Message::AdvancedSave),
            SaveStep::Projector => Message::ProjectorTab(projector_tab::Message::Save),
            SaveStep::ModesMode => Message::ModesTab(modes_tab::Message::ModeSave),
            SaveStep::ModesCustom => Message::ModesTab(modes_tab::Message::CustomSave),
            SaveStep::ModesToggle => Message::ModesTab(modes_tab::Message::ToggleBindSave),
            SaveStep::System => Message::SystemTab(system_tab::Message::WorldCleanupSave),
            SaveStep::SystemAudio => Message::SystemTab(system_tab::Message::AudioEnable),
            SaveStep::Programs => Message::ProgramsTab(programs_tab::Message::ProgramAdd),
            SaveStep::Profile => Message::ProfileTab(profile_tab::Message::SaveProfile),
            SaveStep::Monitors => Message::MonitorsTab(monitors_tab::Message::MonitorsSave),
            SaveStep::Input => Message::InputTab(input_tab::Message::Apply),
            SaveStep::Tools => Message::ToolsTab(tools_tab::Message::RepoSave),
        }
    }
}

/// The save that is currently running while the close dialog progresses.
#[derive(Debug, Clone)]
pub(crate) struct CloseSave {
    current: SaveStep,
    remaining: Vec<SaveStep>,
}

/// A pending closed-settings decision: the dirty tabs named in the dialog and,
/// once the user chose Save, the queued save steps.
#[derive(Debug, Clone, Default)]
pub(crate) struct ClosePrompt {
    dirty: Vec<SettingsTab>,
    saving: Option<CloseSave>,
}

/// Settings state shared by several tabs (the profile config and its warnings).
pub struct Data {
    pub config: Option<Profile>,
    pub warnings: Vec<String>,
    pub advanced_json: text_editor::Content,
    pub confirm: Option<(String, ConfirmAction)>,
    pub(crate) close: Option<ClosePrompt>,
    /// The server/profile state the current `config` was loaded from, used to
    /// tell whether direct `config` edits (Profile, Programs, System) are
    /// unsaved.
    saved_config: Option<Profile>,
    pending_save: Option<SaveSnapshot>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            config: None,
            warnings: Vec::new(),
            advanced_json: text_editor::Content::new(),
            confirm: None,
            close: None,
            saved_config: None,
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

    /// Whether the working config differs from the state it was loaded from.
    /// Catches edits the Profile, Programs and System tabs write directly into
    /// `config`.
    fn config_dirty(&self) -> bool {
        match (&self.config, &self.saved_config) {
            (Some(current), Some(saved)) => {
                serde_json::to_value(current).ok() != serde_json::to_value(saved).ok()
            }
            _ => false,
        }
    }

    /// The current config is now the server state (after a load or a save).
    fn mark_saved(&mut self) {
        self.saved_config = self.config.clone();
    }

    /// Drop direct `config` edits back to the last loaded/saved state.
    fn restore_saved_config(&mut self) {
        if let Some(saved) = self.saved_config.clone() {
            self.config = Some(saved);
            self.sync_advanced();
        }
    }

    /// Launcher/instance fields of the Profile tab compared to the loaded
    /// state. Other profile fields (colour, monitors, binds, ...) and other
    /// tabs' drafts do not count here.
    fn launcher_dirty(&self) -> bool {
        let (Some(current), Some(saved)) = (&self.config, &self.saved_config) else {
            return false;
        };
        launcher_fields(current) != launcher_fields(saved)
    }

    /// Drop only the Profile tab's launcher/instance edits back to the loaded
    /// profile. Drafts in other tabs stay untouched.
    fn restore_launcher_config(&mut self) {
        let Some(saved) = self.saved_config.clone() else {
            return;
        };
        let advanced_in_sync = self.advanced_in_sync();
        if let Some(config) = self.config.as_mut() {
            config.minecraft.launcher = saved.minecraft.launcher;
            config.minecraft.observe_state = saved.minecraft.observe_state;
            config.minecraft.mcsr_launcher = saved.minecraft.mcsr_launcher;
            config.minecraft.prism_launcher = saved.minecraft.prism_launcher;
        }
        if advanced_in_sync {
            self.sync_advanced();
        }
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

fn launcher_fields(profile: &Profile) -> serde_json::Value {
    serde_json::json!({
        "launcher": &profile.minecraft.launcher,
        "observeState": &profile.minecraft.observe_state,
        "mcsrLauncher": &profile.minecraft.mcsr_launcher,
        "prismLauncher": &profile.minecraft.prism_launcher,
    })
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
    /// The next same-profile config load comes from a Profile-tab launcher
    /// reload and must not overwrite drafts in other tabs.
    preserve_config_drafts: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    SwitchTab(SettingsTab),
    Refresh,
    ConfirmRefresh,
    Close,
    CloseSave,
    CloseDiscard,
    CloseCancel,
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
    NoticeHover(HoverScope, bool),
    Copy(String),
    ConfirmCancel,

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
    if shared.no_profile() {
        return Task::none();
    }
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

fn resolve_field_feedback(message: &Message, shared: &mut Shared) {
    match message {
        Message::ProgramsTab(
            programs_tab::Message::ProgramName(_)
            | programs_tab::Message::ProgramCommand(_)
            | programs_tab::Message::ProgramRememberPid(_),
        ) => {
            shared.resolve(Origin::Settings, "programs.add");
        }
        Message::ProfileTab(profile_tab::Message::NewProfileName(_)) => {
            shared.resolve(Origin::Settings, "profiles.create");
        }
        Message::ProfileTab(profile_tab::Message::DuplicateName(_)) => {
            shared.resolve(Origin::Settings, "profiles.duplicate");
        }
        Message::ProfileTab(
            profile_tab::Message::ObserveEnabled(_)
            | profile_tab::Message::McsrBaseDir(_)
            | profile_tab::Message::McsrLauncherPath(_)
            | profile_tab::Message::McsrAutoLaunch(_)
            | profile_tab::Message::McsrManageWrapper(_)
            | profile_tab::Message::PrismFlatpak(_)
            | profile_tab::Message::PrismAutoLaunch(_)
            | profile_tab::Message::PrismAutoWrapper(_)
            | profile_tab::Message::LauncherSelected(_)
            | profile_tab::Message::InstanceSelected(_),
        ) => {
            shared.resolve(Origin::Settings, "profiles.save");
        }
        Message::ProfileTab(profile_tab::Message::ProfileColor(_)) => {
            shared.resolve(Origin::Settings, "profiles.color");
            shared.resolve(Origin::Settings, "profiles.save");
        }
        Message::ModesTab(
            modes_tab::Message::ModeName(_)
            | modes_tab::Message::ModeSize(_)
            | modes_tab::Message::ModeSensitivity(_)
            | modes_tab::Message::ModeHotkey(_)
            | modes_tab::Message::ModeEdit(_)
            | modes_tab::Message::ModeReset,
        ) => {
            shared.resolve(Origin::Settings, "modes.save");
        }
        Message::ModesTab(modes_tab::Message::ToggleKey(_)) => {
            shared.resolve(Origin::Settings, "modes.toggle-bind");
        }
        Message::ModesTab(
            modes_tab::Message::CustomKey(_)
            | modes_tab::Message::CustomAction(_)
            | modes_tab::Message::CustomEdit(_)
            | modes_tab::Message::CustomReset,
        ) => {
            shared.resolve(Origin::Settings, "modes.custom-bind");
        }
        Message::AdvancedTab(advanced_tab::Message::AdvancedAction(action)) if action.is_edit() => {
            shared.resolve(Origin::Settings, "advanced.validate");
            shared.resolve(Origin::Settings, "advanced.save");
        }
        Message::ToolsTab(
            tools_tab::Message::RepoName(_)
            | tools_tab::Message::RepoSlug(_)
            | tools_tab::Message::RepoEdit(_)
            | tools_tab::Message::RepoReset,
        ) => {
            shared.resolve(Origin::Settings, "tools.repo");
        }
        Message::SystemTab(
            system_tab::Message::WorldCleanupEnabled(_)
            | system_tab::Message::WorldRegex(_)
            | system_tab::Message::WorldKeep(_),
        ) => {
            shared.resolve(Origin::Settings, "system.world-cleanup");
        }
        Message::SystemTab(system_tab::Message::AudioTarget(_)) => {
            shared.resolve(Origin::Settings, "system.audio");
        }
        Message::MonitorsTab(monitors_tab::Message::MonitorEnabled(_)) => {
            shared.resolve(Origin::Settings, "monitors.toggle");
        }
        Message::MonitorsTab(monitors_tab::Message::GameMonitor(_)) => {
            shared.resolve(Origin::Settings, "monitors.game-monitor");
        }
        Message::MonitorsTab(
            monitors_tab::Message::MonitorModeSet { .. }
            | monitors_tab::Message::MonitorCanvasDrag { .. }
            | monitors_tab::Message::MonitorModeInput(_)
            | monitors_tab::Message::MonitorModePick(_)
            | monitors_tab::Message::MonitorXInput(_)
            | monitors_tab::Message::MonitorYInput(_)
            | monitors_tab::Message::MonitorScaleInput(_)
            | monitors_tab::Message::MonitorUseCurrent
            | monitors_tab::Message::MonitorResetLayout
            | monitors_tab::Message::MonitorJsonApply,
        ) => {
            shared.resolve(Origin::Settings, "monitors.save");
        }
        Message::MonitorsTab(monitors_tab::Message::MonitorJsonAction(action))
            if action.is_edit() =>
        {
            shared.resolve(Origin::Settings, "monitors.save");
        }
        Message::ProjectorTab(
            projector_tab::Message::Toggle(_)
            | projector_tab::Message::Monitor(_)
            | projector_tab::Message::Fps(_)
            | projector_tab::Message::Background(_)
            | projector_tab::Message::PickerFile(_),
        ) => {
            shared.resolve(Origin::Settings, "projector.save");
        }
        Message::ProjectorTab(
            projector_tab::Message::ManualX(_)
            | projector_tab::Message::ManualY(_)
            | projector_tab::Message::EditorWidth(_)
            | projector_tab::Message::EditorHeight(_),
        ) => {
            shared.resolve(Origin::Settings, "projector.editor");
        }
        Message::ProjectorTab(projector_tab::Message::CopySourceSelected(_)) => {
            shared.resolve(Origin::Settings, "projector.copy");
        }
        Message::InputTab(
            input_tab::Message::ToggleKey(_)
            | input_tab::Message::EditorSource(_)
            | input_tab::Message::EditorTarget(_)
            | input_tab::Message::RawAction(_)
            | input_tab::Message::ClearRemaps
            | input_tab::Message::ConfirmClearRemaps
            | input_tab::Message::RemoveRemap(_)
            | input_tab::Message::KeyEvent(_)
            | input_tab::Message::SaveEditor,
        ) => {
            shared.resolve(Origin::Settings, "input.enable");
        }
        _ => {}
    }
}

fn clear_reload_feedback(message: &Message, shared: &mut Shared) {
    match message {
        Message::ProfileTab(
            profile_tab::Message::ReloadConfig | profile_tab::Message::ConfirmReloadConfig,
        ) => {
            shared
                .notices
                .clear_place(Place::SettingsTab(SettingsTab::Profile));
        }
        Message::AdvancedTab(advanced_tab::Message::AdvancedReload) => {
            shared
                .notices
                .clear_place(Place::SettingsTab(SettingsTab::Advanced));
        }
        Message::InputTab(
            input_tab::Message::ReloadFromDisk | input_tab::Message::ConfirmRefresh,
        ) => {
            shared
                .notices
                .clear_place(Place::SettingsTab(SettingsTab::Input));
        }
        Message::MonitorsTab(monitors_tab::Message::Refresh) => {
            shared.notices.clear_tab_notices();
        }
        _ => {}
    }
}

fn done_failure_title(label: &str, err: &CallError) -> String {
    let base = label.trim_end_matches('.');
    let head = base.split(';').next().unwrap_or(base).trim();
    match head.strip_suffix(" saved") {
        Some(subject) => {
            let mut chars = subject.chars();
            let subject: String = match chars.next() {
                Some(first) => first.to_lowercase().chain(chars).collect(),
                None => String::new(),
            };
            format!("Could not save {subject}: {}", err.summary())
        }
        None => format!("{base} failed: {}", err.summary()),
    }
}

fn allowed_without_profile(message: &Message) -> bool {
    matches!(
        message,
        Message::SwitchTab(_)
            | Message::Refresh
            | Message::ConfirmRefresh
            | Message::Close
            | Message::CloseSave
            | Message::CloseDiscard
            | Message::CloseCancel
            | Message::ConfirmCancel
            | Message::NoticeDismiss(_)
            | Message::NoticeToggle(_)
            | Message::NoticeHover(_, _)
            | Message::Copy(_)
            | Message::ConfigLoaded { .. }
            | Message::InstancesLoaded(_)
            | Message::BindsLoaded(_)
            | Message::MonitorsLoaded(_)
            | Message::AudioLoaded(_)
            | Message::VersionLoaded(_)
            | Message::LogLoaded(_)
            | Message::Done { .. }
    ) || matches!(
        message,
        Message::ProfileTab(
            profile_tab::Message::NewProfileName(_)
                | profile_tab::Message::CreateProfile
                | profile_tab::Message::ProfileCreated { .. }
                | profile_tab::Message::DuplicateName(_)
        )
    )
}

impl Settings {
    pub fn new() -> Self {
        let mut settings = Self::default();
        settings.system_tab.world_keep = system_tab::DEFAULT_WORLD_KEEP.to_string();
        settings.system_tab.world_regex = system_tab::DEFAULT_WORLD_REGEX.to_string();
        settings
    }

    /// Session start re-read the shared Kanata config from disk. Refresh the
    /// Input tab status so its baseline/hash follows the current file; a dirty
    /// draft stays untouched and surfaces a disk conflict instead.
    pub fn refresh_input_after_session(&mut self, profile: &str) -> Task<app::Message> {
        self.input_tab.refresh_from_disk_after_session();
        input_tab::load_task(profile)
    }

    pub fn reset_for_profile(&mut self) {
        self.data.config = None;
        self.data.warnings.clear();
        self.data.advanced_json = text_editor::Content::new();
        self.data.confirm = None;
        self.data.close = None;
        self.data.saved_config = None;
        self.data.clear_save();
        self.preserve_config_drafts = false;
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
    pub fn projector_editor_view<'a>(
        &'a self,
        window: Size,
        shared: &'a Shared,
    ) -> Element<'a, Message> {
        let monitors = self
            .monitors_tab
            .data
            .as_ref()
            .map(|data| data.monitors.as_slice())
            .unwrap_or(&[]);
        let content: Element<'a, Message> = self
            .projector_tab
            .editor_window(&self.data, monitors, window)
            .map(Message::ProjectorTab);
        let toasts = notice::overlay(
            shared.notices.at(Place::ProjectorEditor),
            Message::NoticeDismiss,
            Message::NoticeToggle,
            Message::Copy,
            move |hovered| Message::NoticeHover(HoverScope::ProjectorEditor, hovered),
        );
        let overlay: Element<'a, Message> = match toasts {
            Some(toasts) => toasts,
            None => container(text(""))
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(0.0))
                .into(),
        };
        Stack::with_children([content, overlay])
            .width(Fill)
            .height(Fill)
            .into()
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

    /// Tabs holding drafts that a close would lose, in tab-bar order.
    pub(crate) fn dirty_tabs(&self, shared: &Shared) -> Vec<SettingsTab> {
        SettingsTab::ALL
            .into_iter()
            .filter(|tab| self.tab_dirty(*tab, shared))
            .collect()
    }

    fn tab_dirty(&self, tab: SettingsTab, shared: &Shared) -> bool {
        match tab {
            SettingsTab::Profile => self.data.config_dirty(),
            SettingsTab::Modes => self.modes_tab.has_unsaved_changes(&self.data),
            SettingsTab::Projector => self.projector_tab.has_unsaved_changes(&self.data),
            SettingsTab::Input => self.input_tab.has_unsaved_changes(),
            SettingsTab::Programs => self.programs_tab.has_unsaved_changes(),
            SettingsTab::Tools => self.tools_tab.has_unsaved_changes(shared),
            SettingsTab::Monitors => self.monitors_tab.has_unsaved_changes(),
            SettingsTab::Advanced => !self.data.advanced_in_sync(),
            SettingsTab::System => self.system_tab.has_unsaved_changes(&self.data),
        }
    }

    fn close_saving(&self) -> bool {
        self.data
            .close
            .as_ref()
            .and_then(|prompt| prompt.saving.as_ref())
            .is_some()
    }

    fn close_step_matches(&self, tab: SettingsTab, action: Option<&str>) -> bool {
        let Some(prompt) = self.data.close.as_ref() else {
            return false;
        };
        let Some(saving) = prompt.saving.as_ref() else {
            return false;
        };
        saving.current.tab() == tab && saving.current.action() == action
    }

    /// Build the ordered save plan for the tabs that were dirty when the dialog
    /// opened. Advanced runs first so later tabs' `sync_advanced` calls cannot
    /// overwrite its unsaved JSON, and tabs using their own RPC run last.
    fn close_save_steps(&self, dirty: &[SettingsTab]) -> Vec<SaveStep> {
        let mut steps = Vec::new();
        if dirty.contains(&SettingsTab::Advanced) {
            steps.push(SaveStep::Advanced);
        }
        if dirty.contains(&SettingsTab::Projector) {
            steps.push(SaveStep::Projector);
        }
        if dirty.contains(&SettingsTab::Modes) {
            if self.modes_tab.mode_form_dirty(&self.data) {
                steps.push(SaveStep::ModesMode);
            }
            if self.modes_tab.custom_form_dirty(&self.data) {
                steps.push(SaveStep::ModesCustom);
            }
        }
        if dirty.contains(&SettingsTab::System) && self.system_tab.world_cleanup_dirty(&self.data) {
            steps.push(SaveStep::System);
        }
        if dirty.contains(&SettingsTab::Programs) {
            steps.push(SaveStep::Programs);
        }
        if dirty.contains(&SettingsTab::Profile) {
            steps.push(SaveStep::Profile);
        }
        if dirty.contains(&SettingsTab::Monitors) {
            steps.push(SaveStep::Monitors);
        }
        if dirty.contains(&SettingsTab::Input) {
            steps.push(SaveStep::Input);
        }
        if dirty.contains(&SettingsTab::Tools) {
            steps.push(SaveStep::Tools);
        }
        if dirty.contains(&SettingsTab::System) && self.system_tab.audio_target_dirty() {
            steps.push(SaveStep::SystemAudio);
        }
        if dirty.contains(&SettingsTab::Modes) && self.modes_tab.toggle_key_dirty(&self.data) {
            steps.push(SaveStep::ModesToggle);
        }
        steps
    }

    fn start_close_save(&mut self, shared: &mut Shared) -> Task<app::Message> {
        let steps = {
            let Some(prompt) = self.data.close.as_ref() else {
                return Task::none();
            };
            if prompt.saving.is_some() {
                return Task::none();
            }
            self.close_save_steps(&prompt.dirty)
        };
        if steps.is_empty() {
            self.data.close = None;
            return Task::done(app::Message::CloseSettings);
        }
        let mut remaining = steps;
        let current = remaining.remove(0);
        if let Some(prompt) = self.data.close.as_mut() {
            prompt.saving = Some(CloseSave { current, remaining });
        }
        self.dispatch_save_step(current, shared)
    }

    fn advance_close_save(&mut self, ok: bool, shared: &mut Shared) -> Task<app::Message> {
        if !ok {
            self.data.close = None;
            return Task::none();
        }
        let next = {
            let Some(prompt) = self.data.close.as_mut() else {
                return Task::none();
            };
            let Some(saving) = prompt.saving.as_mut() else {
                return Task::none();
            };
            if saving.remaining.is_empty() {
                None
            } else {
                let next = saving.remaining.remove(0);
                saving.current = next;
                Some(next)
            }
        };
        match next {
            Some(step) => self.dispatch_save_step(step, shared),
            None => {
                self.data.close = None;
                Task::done(app::Message::CloseSettings)
            }
        }
    }

    /// Run one save step through the tab's existing Save entry point. A step
    /// that fails validation (or is blocked while locked) never sets `busy`, so
    /// the close is abandoned instead of waiting for a completion that will
    /// never arrive.
    fn dispatch_save_step(&mut self, step: SaveStep, shared: &mut Shared) -> Task<app::Message> {
        let tab = step.tab();
        let task = self.update(step.message(), shared);
        if !shared.busy {
            self.tab = tab;
            self.data.close = None;
        }
        task
    }

    fn discard_all_drafts(&mut self) {
        self.data.restore_saved_config();
        self.modes_tab.discard(&self.data);
        self.projector_tab.discard(&self.data);
        self.input_tab.discard();
        self.data.sync_advanced();
        self.programs_tab.discard();
        self.monitors_tab.discard();
        self.tools_tab.discard();
        self.system_tab.discard(&self.data);
    }

    fn discard_drafts(&mut self, shared: &Shared) -> Task<app::Message> {
        self.discard_all_drafts();
        input_tab::load_task(&shared.profile)
    }

    fn reload_settings(&mut self, shared: &mut Shared) -> Task<app::Message> {
        shared.notices.clear_tab_notices();
        self.data.confirm = None;
        if shared.no_profile() {
            return app::profiles_task();
        }
        self.input_tab.request_refresh(&mut self.data);
        Task::batch([app::core_tasks(&shared.profile), tasks(&shared.profile)])
    }

    pub fn update(&mut self, message: Message, shared: &mut Shared) -> Task<app::Message> {
        if shared.locked() && requires_unlocked(&message) {
            return shared.warn_settings(
                self.tab,
                "settings.locked",
                "Stop the running session before editing the profile.",
            );
        }
        clear_reload_feedback(&message, shared);
        resolve_field_feedback(&message, shared);
        if shared.no_profile() && !allowed_without_profile(&message) {
            return Task::none();
        }

        match message {
            Message::SwitchTab(tab) => {
                shared.notices.clear_tab_notices();
                self.tab = tab;
                if shared.no_profile() {
                    return Task::none();
                }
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
                if !self.dirty_tabs(shared).is_empty() {
                    self.data.confirm = Some((
                        REFRESH_ALL_PROMPT.to_string(),
                        ConfirmAction::SettingsRefresh,
                    ));
                    return Task::none();
                }
                self.reload_settings(shared)
            }
            Message::ConfirmRefresh => {
                self.data.confirm = None;
                self.discard_all_drafts();
                self.reload_settings(shared)
            }
            Message::Close => {
                let dirty = self.dirty_tabs(shared);
                match close_decision(!dirty.is_empty(), None) {
                    CloseDecision::Close => Task::done(app::Message::CloseSettings),
                    CloseDecision::Ask => {
                        self.data.close = Some(ClosePrompt {
                            dirty,
                            saving: None,
                        });
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::CloseSave => {
                if shared.busy {
                    return Task::none();
                }
                match close_decision(self.data.close.is_some(), Some(CloseChoice::Save)) {
                    CloseDecision::Save => self.start_close_save(shared),
                    _ => Task::none(),
                }
            }
            Message::CloseDiscard => {
                if self.close_saving() {
                    return Task::none();
                }
                match close_decision(self.data.close.is_some(), Some(CloseChoice::Discard)) {
                    CloseDecision::Close => {
                        self.data.close = None;
                        let reload = self.discard_drafts(shared);
                        Task::batch([reload, Task::done(app::Message::CloseSettings)])
                    }
                    _ => Task::none(),
                }
            }
            Message::CloseCancel => {
                if self.close_saving() {
                    return Task::none();
                }
                if close_decision(self.data.close.is_some(), Some(CloseChoice::Cancel))
                    == CloseDecision::Stay
                {
                    self.data.close = None;
                }
                Task::none()
            }
            Message::ConfigLoaded { profile, result } => {
                // A slow `profiles.get` for a profile that is no longer selected
                // must not touch the editor or clear the busy state.
                if profile != shared.profile {
                    return Task::none();
                }
                if shared.no_profile() {
                    shared.busy = false;
                    return Task::none();
                }
                let preserve_drafts = std::mem::take(&mut self.preserve_config_drafts);
                match result {
                    Ok(detail) => {
                        shared.resolve(Origin::Settings, "settings.config");
                        shared.notices.clear_tab_notices();
                        let detail = *detail;
                        let advanced_dirty = !self.data.advanced_in_sync();
                        let projector_dirty = self.projector_tab.has_unsaved_changes(&self.data);
                        let system_dirty = self.system_tab.world_cleanup_dirty(&self.data);
                        self.data.config = Some(detail.config);
                        self.data.warnings = detail.warnings;
                        self.data.saved_config = self.data.config.clone();
                        if !(preserve_drafts && advanced_dirty) {
                            self.data.sync_advanced();
                        }
                        if !(preserve_drafts && projector_dirty) {
                            self.projector_tab.sync(&self.data.config);
                        }
                        self.projector_tab.load_client_options(&shared.profile);
                        if !(preserve_drafts && system_dirty) {
                            self.system_tab.sync_world_cleanup(&self.data.config);
                        }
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
                _ if shared.no_profile() => Task::none(),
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
                _ if shared.no_profile() => Task::none(),
                Ok(binds) => {
                    shared.resolve(Origin::Settings, "settings.binds");
                    shared
                        .notices
                        .clear_place(Place::SettingsTab(SettingsTab::Modes));
                    let clean = !self.data.config_dirty();
                    self.data.apply_binds(&binds);
                    if clean {
                        self.data.mark_saved();
                    }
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
                _ if shared.no_profile() => Task::none(),
                Ok(data) => {
                    shared.resolve(Origin::Settings, "settings.monitors");
                    shared
                        .notices
                        .clear_place(Place::SettingsTab(SettingsTab::Monitors));
                    let clean = !self.data.config_dirty();
                    self.data.apply_monitors(data.config.clone());
                    if clean {
                        self.data.mark_saved();
                    }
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
                if shared.no_profile() {
                    return Task::none();
                }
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
                if shared.no_profile() {
                    return Task::none();
                }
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
                let close_matched = self.close_step_matches(tab, Some(&action));
                match result {
                    Ok(_) => {
                        self.data.clear_save();
                        shared.resolve(Origin::Settings, &action);
                        let place =
                            if action == "projector.save" && self.projector_tab.is_editor_open() {
                                Place::ProjectorEditor
                            } else {
                                Place::Toast
                            };
                        let profile_deleted = action == "profiles.delete";
                        shared.notify(Level::Success, Origin::Settings, place, action, label, None);
                        if profile_deleted {
                            // The deleted profile is no longer loadable; list
                            // profiles so the app switches to the remaining
                            // default/first profile or the no-profile state.
                            app::profiles_task()
                        } else if close_matched {
                            self.advance_close_save(true, shared)
                        } else if self.close_saving() {
                            // A save that was already in flight when the dialog
                            // opened. Do not reload: it would rebuild the drafts
                            // of tabs still queued for Save-all.
                            Task::none()
                        } else {
                            self.reload_for(reload, shared)
                        }
                    }
                    Err(err) => {
                        self.data.restore_save();
                        let title = done_failure_title(&label, &err);
                        let task = if action == "projector.save" {
                            shared.fail_projector_with(
                                self.projector_tab.is_editor_open(),
                                &action,
                                title,
                                Some(err.details()),
                            )
                        } else {
                            shared.fail_settings_with(tab, &action, title, Some(err.details()))
                        };
                        if close_matched {
                            self.tab = tab;
                            let _ = self.advance_close_save(false, shared);
                        }
                        task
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
            Message::NoticeHover(scope, hovered) => {
                let now = std::time::Instant::now();
                if hovered {
                    shared.notices.pause(scope, now);
                } else {
                    shared.notices.resume(scope, now);
                }
                Task::none()
            }
            Message::Copy(text) => Task::done(app::Message::CopyToClipboard(text)),
            Message::ProfileTab(message) => {
                let reload = matches!(&message, profile_tab::Message::ConfirmReloadConfig)
                    || (matches!(&message, profile_tab::Message::ReloadConfig)
                        && !self.data.launcher_dirty());
                let task = self.profile_tab.update(message, &mut self.data, shared);
                if reload {
                    self.preserve_config_drafts = true;
                }
                task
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
            Message::InputTab(message) => {
                let applied = matches!(&message, input_tab::Message::Applied(_));
                let ok = matches!(&message, input_tab::Message::Applied(Ok(_)));
                let task = self.input_tab.update(message, &mut self.data, shared);
                if applied && self.close_step_matches(SettingsTab::Input, None) {
                    if ok {
                        return self.advance_close_save(true, shared);
                    }
                    let _ = self.advance_close_save(false, shared);
                }
                task
            }
            Message::ProgramsTab(message) => {
                let previewed = matches!(&message, programs_tab::Message::ProgramsPreviewed(_));
                let task = self.programs_tab.update(message, &mut self.data, shared);
                if previewed
                    && self.close_step_matches(SettingsTab::Programs, Some("programs.add"))
                    && !shared.busy
                {
                    self.tab = SettingsTab::Programs;
                    let _ = self.advance_close_save(false, shared);
                }
                task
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
        let profile_label: Element<'_, Message> = if shared.no_profile() {
            t_muted("No profile yet").size(12).into()
        } else {
            t_muted(format!("Profile: {}", shared.profile))
                .size(12)
                .into()
        };
        profile_line = profile_line.push(profile_label);

        let header = row![
            column![text("Settings").size(24), profile_line].spacing(2),
            space::horizontal(),
            button(text("Refresh"))
                .on_press(Message::Refresh)
                .style(style::secondary_button),
            icon_action_sized(
                Icon::Close,
                "Close settings",
                Some(Message::Close),
                style::secondary_button,
                30.0,
                30.0,
                16.0,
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

        let body: Element<'_, Message> = if shared.no_profile() && self.tab != SettingsTab::Profile
        {
            no_profile_panel()
        } else if shared.locked()
            && self.tab != SettingsTab::System
            && self.tab != SettingsTab::Profile
        {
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

        let toasts = shared.notices.toasts(Origin::Settings);
        let toasts = notice::overlay(
            toasts,
            Message::NoticeDismiss,
            Message::NoticeToggle,
            Message::Copy,
            move |hovered| Message::NoticeHover(HoverScope::Settings, hovered),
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

        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        if let Some(toasts) = toasts {
            layers.push(toasts);
        }
        if let Some(modal) = modal {
            layers.push(modal);
        }
        if let Some(prompt) = &self.data.close {
            layers.push(close_prompt_view(prompt));
        }

        // Keep the base (and therefore the scrollable) at the same tree
        // position every frame. Replacing the root with/without an overlay
        // resets Iced's scroll state and jumps the page to the top.
        let overlay: Element<'_, Message> = if layers.is_empty() {
            container(text(""))
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(0.0))
                .into()
        } else {
            Stack::with_children(layers).width(Fill).height(Fill).into()
        };

        Stack::with_children([base, overlay])
            .width(Fill)
            .height(Fill)
            .into()
    }
}

fn close_prompt_view(prompt: &ClosePrompt) -> Element<'static, Message> {
    let names = tab_names(&prompt.dirty);
    let mut content = column![
        text(format!("Unsaved changes in {names}.")).size(16),
        t_muted(if prompt.saving.is_some() {
            "Saving your changes before closing…"
        } else {
            "Save them, discard them, or keep editing."
        })
        .size(13),
    ]
    .spacing(8);

    if prompt.saving.is_none() {
        content = content.push(
            row![
                button(text("Save"))
                    .on_press(Message::CloseSave)
                    .style(style::primary_button),
                button(text("Discard"))
                    .on_press(Message::CloseDiscard)
                    .style(style::danger_button),
                button(text("Cancel"))
                    .on_press(Message::CloseCancel)
                    .style(style::secondary_button),
            ]
            .spacing(10),
        );
    }

    let card = container(content)
        .padding(18)
        .width(Length::Fixed(460.0))
        .style(style::card);
    close_modal_layer(card.into())
}

fn close_modal_layer<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    let scrim: Element<'a, Message> = button(text(""))
        .width(Fill)
        .height(Fill)
        .on_press(Message::CloseCancel)
        .style(style::scrim)
        .into();
    let layer: Element<'a, Message> = container(content)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    Stack::with_children([scrim, layer])
        .width(Fill)
        .height(Fill)
        .into()
}

fn tab_names(tabs: &[SettingsTab]) -> String {
    let labels: Vec<&str> = tabs.iter().map(|tab| tab.label()).collect();
    match labels.as_slice() {
        [] => "them".to_string(),
        [only] => (*only).to_string(),
        [first, second] => format!("{first} and {second}"),
        _ => {
            let (last, rest) = labels.split_last().expect("non-empty checked above");
            format!("{} and {}", rest.join(", "), last)
        }
    }
}

fn no_profile_panel() -> Element<'static, Message> {
    container(
        column![
            text("No profile yet").size(18),
            t_muted("Create your first profile in the Profile tab before editing settings.")
                .size(13),
            button(text("Open Profile tab"))
                .on_press(Message::SwitchTab(SettingsTab::Profile))
                .style(style::secondary_button),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(Fill)
    .style(style::banner_lock)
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
            text(prompt.to_string())
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph),
            button(text("Confirm"))
                .on_press(action.message())
                .style(style::danger_button),
            button(text("Cancel"))
                .on_press(Message::ConfirmCancel)
                .style(style::secondary_button),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .padding(12)
    .width(Fill)
    .style(style::banner_lock)
    .into()
}

#[cfg(test)]
mod tests {
    use super::{
        CloseChoice, CloseDecision, Message, ProfileRefresh, Reload, Settings, SettingsTab,
        close_decision, config_payload,
    };
    use crate::app::Shared;
    use crate::client::CallError;
    use crate::data::{Binds, MonitorData, ProfileDetail};
    use crate::notice::{HoverScope, Level, Origin, Place};
    use hyprmcsr_core::config::{Command, ModeConfig, Profile};
    use hyprmcsr_core::protocol::AudioStatusReport;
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
        settings.projector_tab.sync(&settings.data.config);
        settings
            .system_tab
            .sync_world_cleanup(&settings.data.config);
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
    fn confirm_bar_keeps_actions_inside_the_default_settings_width() {
        use super::{ConfirmAction, confirm_bar};
        use iced::advanced::layout::{Layout, Limits};
        use iced::advanced::renderer::Headless;
        use iced::advanced::widget::Tree;

        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            iced::Font::default(),
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("headless renderer");
        // Default 980 px Settings window minus the 18 px root padding on both sides.
        let width = 944.0;

        for prompt in [
            "Delete old worlds matching “^Random Speedrun ” now? Keep is 0, so all matching worlds will be deleted. This cannot be undone.",
            "Delete profile?",
        ] {
            let mut element = confirm_bar(prompt, &ConfirmAction::Worlds);
            let mut tree = Tree::new(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &Limits::new(iced::Size::ZERO, iced::Size::new(width, f32::INFINITY)),
            );
            let layout = Layout::new(&node);
            let row = layout.children().next().expect("confirm bar content");
            let children: Vec<_> = row.children().collect();
            assert!(children.len() >= 3, "confirm bar has actions: {prompt}");
            let prompt_bounds = children[0].bounds();
            assert!(
                prompt_bounds.x + prompt_bounds.width <= width + 0.5,
                "prompt clips at width {width}: {prompt_bounds:?}"
            );
            for (label, child) in [
                ("Confirm", children[children.len() - 2]),
                ("Cancel", children[children.len() - 1]),
            ] {
                let bounds = child.bounds();
                assert!(
                    bounds.width >= 40.0,
                    "{label} button is only {} px wide with prompt: {prompt}",
                    bounds.width
                );
                assert!(
                    bounds.x >= 0.0 && bounds.x + bounds.width <= width + 0.5,
                    "{label} button clips at window width {width}: {bounds:?}"
                );
            }
        }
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

    fn make_advanced_dirty(settings: &mut Settings) {
        let mut next =
            serde_json::to_value(settings.data.config.as_ref().expect("profile")).expect("value");
        next["downloadRoot"] = json!("/tmp/unsaved-close");
        settings.data.advanced_json =
            text_editor::Content::with_text(&serde_json::to_string_pretty(&next).expect("json"));
    }

    fn monitors_with_output() -> MonitorData {
        let monitor = hyprmcsr_core::protocol::MonitorInfo {
            name: "DP-1".to_string(),
            mode: "1920x1080".to_string(),
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
            ..hyprmcsr_core::protocol::MonitorInfo::default()
        };
        MonitorData {
            monitors: vec![monitor],
            ..MonitorData::default()
        }
    }

    #[test]
    fn close_decision_covers_all_three_choices() {
        assert_eq!(close_decision(false, None), CloseDecision::Close);
        assert_eq!(close_decision(true, None), CloseDecision::Ask);
        assert_eq!(
            close_decision(true, Some(CloseChoice::Save)),
            CloseDecision::Save
        );
        assert_eq!(
            close_decision(true, Some(CloseChoice::Discard)),
            CloseDecision::Close
        );
        assert_eq!(
            close_decision(true, Some(CloseChoice::Cancel)),
            CloseDecision::Stay
        );
    }

    #[test]
    fn clean_settings_close_without_a_dialog() {
        let mut settings = settings_with(Profile::default());
        let mut shared = Shared::default();
        assert!(
            settings.dirty_tabs(&shared).is_empty(),
            "{:?}",
            settings.dirty_tabs(&shared)
        );

        let _ = settings.update(Message::Close, &mut shared);

        assert!(settings.data.close.is_none());
    }

    #[test]
    fn per_tab_dirty_detection() {
        let mut settings = settings_with(Profile::default());
        let mut shared = Shared::default();
        assert!(settings.dirty_tabs(&shared).is_empty());

        settings.input_tab.dirty = true;
        assert_eq!(settings.dirty_tabs(&shared), vec![SettingsTab::Input]);
        settings.input_tab.dirty = false;

        make_advanced_dirty(&mut settings);
        assert_eq!(settings.dirty_tabs(&shared), vec![SettingsTab::Advanced]);
        settings.data.sync_advanced();

        begin_mode_edit(&mut settings, &mut shared);
        assert!(settings.dirty_tabs(&shared).contains(&SettingsTab::Modes));
        settings.modes_tab.discard(&settings.data);
        assert!(!settings.dirty_tabs(&shared).contains(&SettingsTab::Modes));

        let _ = settings.update(
            Message::ProjectorTab(super::projector_tab::Message::Toggle(false)),
            &mut shared,
        );
        assert!(
            settings
                .dirty_tabs(&shared)
                .contains(&SettingsTab::Projector)
        );
        settings.projector_tab.discard(&settings.data);
        assert!(
            !settings
                .dirty_tabs(&shared)
                .contains(&SettingsTab::Projector)
        );

        settings.monitors_tab.load(monitors_with_output());
        assert!(
            !settings
                .dirty_tabs(&shared)
                .contains(&SettingsTab::Monitors)
        );
        let _ = settings.update(
            Message::MonitorsTab(super::monitors_tab::Message::MonitorResetLayout),
            &mut shared,
        );
        assert!(
            settings
                .dirty_tabs(&shared)
                .contains(&SettingsTab::Monitors)
        );

        settings.system_tab.world_regex = "custom".to_string();
        assert!(settings.dirty_tabs(&shared).contains(&SettingsTab::System));

        settings.data.saved_config = Some(Profile::default());
        settings.data.config = Some(profile_with_mode());
        assert!(settings.dirty_tabs(&shared).contains(&SettingsTab::Profile));
    }

    #[test]
    fn staged_programs_tools_and_system_audio_drafts_block_silent_close() {
        let mut shared = Shared::default();

        let mut programs = settings_with(Profile::default());
        let _ = programs.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramCommand(
                "kanata".to_string(),
            )),
            &mut shared,
        );
        assert_eq!(programs.dirty_tabs(&shared), vec![SettingsTab::Programs]);
        let _ = programs.update(Message::Close, &mut shared);
        assert!(programs.data.close.is_some());
        let _ = programs.update(Message::CloseDiscard, &mut shared);
        assert!(!programs.programs_tab.has_unsaved_changes());
        assert!(programs.data.close.is_none());

        let mut tools = settings_with(Profile::default());
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoName("Map".to_string())),
            &mut shared,
        );
        assert_eq!(tools.dirty_tabs(&shared), vec![SettingsTab::Tools]);
        let _ = tools.update(Message::Close, &mut shared);
        assert!(tools.data.close.is_some());
        let _ = tools.update(Message::CloseDiscard, &mut shared);
        assert!(!tools.tools_tab.has_unsaved_changes(&shared));
        assert!(tools.data.close.is_none());

        let mut system = settings_with(Profile::default());
        let _ = system.update(
            Message::AudioLoaded(Ok(AudioStatusReport {
                enabled: false,
                target: Some("sink-a".to_string()),
                path: "/tmp/split.conf".to_string(),
                sinks: vec!["sink-a".to_string()],
                default_sink: None,
                pactl_available: true,
            })),
            &mut shared,
        );
        assert!(!system.system_tab.has_unsaved_changes(&system.data));
        let _ = system.update(
            Message::SystemTab(super::system_tab::Message::AudioTarget(
                "sink-b".to_string(),
            )),
            &mut shared,
        );
        assert_eq!(system.dirty_tabs(&shared), vec![SettingsTab::System]);
        let _ = system.update(Message::Close, &mut shared);
        assert!(system.data.close.is_some());
        let _ = system.update(Message::CloseDiscard, &mut shared);
        assert_eq!(system.system_tab.audio_target, "sink-a");
        assert!(!system.system_tab.has_unsaved_changes(&system.data));
        assert!(system.data.close.is_none());
    }

    #[test]
    fn save_all_routes_staged_forms_to_their_save_actions() {
        let mut shared = Shared::default();

        let mut programs = settings_with(Profile::default());
        let _ = programs.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramCommand(
                "kanata".to_string(),
            )),
            &mut shared,
        );
        let _ = programs.update(Message::Close, &mut shared);
        let _ = programs.update(Message::CloseSave, &mut shared);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            programs
                .data
                .close
                .as_ref()
                .and_then(|prompt| prompt.saving.as_ref())
                .map(|saving| saving.current),
            Some(super::SaveStep::Programs)
        );
        let _ = programs.update(
            done(
                "Program added.",
                "programs.add",
                SettingsTab::Programs,
                Ok(()),
            ),
            &mut shared,
        );
        assert!(programs.data.close.is_none());

        let mut tools = settings_with(Profile::default());
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoName("Map".to_string())),
            &mut shared,
        );
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoSlug(
                "owner/repo".to_string(),
            )),
            &mut shared,
        );
        let _ = tools.update(Message::Close, &mut shared);
        let _ = tools.update(Message::CloseSave, &mut shared);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            tools
                .data
                .close
                .as_ref()
                .and_then(|prompt| prompt.saving.as_ref())
                .map(|saving| saving.current),
            Some(super::SaveStep::Tools)
        );
        let _ = tools.update(
            done(
                "Repository “Map” added.",
                "tools.repo",
                SettingsTab::Tools,
                Ok(()),
            ),
            &mut shared,
        );
        assert!(tools.data.close.is_none());

        let mut system = settings_with(Profile::default());
        let _ = system.update(
            Message::AudioLoaded(Ok(AudioStatusReport {
                enabled: false,
                target: Some("sink-a".to_string()),
                path: "/tmp/split.conf".to_string(),
                sinks: vec!["sink-a".to_string()],
                default_sink: None,
                pactl_available: true,
            })),
            &mut shared,
        );
        let _ = system.update(
            Message::SystemTab(super::system_tab::Message::AudioTarget(
                "sink-b".to_string(),
            )),
            &mut shared,
        );
        let _ = system.update(Message::Close, &mut shared);
        let _ = system.update(Message::CloseSave, &mut shared);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            system
                .data
                .close
                .as_ref()
                .and_then(|prompt| prompt.saving.as_ref())
                .map(|saving| saving.current),
            Some(super::SaveStep::SystemAudio)
        );
        let _ = system.update(
            done(
                "Audio splitter enabled.",
                "system.audio",
                SettingsTab::System,
                Ok(()),
            ),
            &mut shared,
        );
        assert!(system.data.close.is_none());
    }

    #[test]
    fn sync_save_failure_selects_the_failing_tab() {
        let mut shared = Shared::default();
        let mut tools = settings_with(Profile::default());
        tools.tab = SettingsTab::Profile;
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoName("repo".to_string())),
            &mut shared,
        );
        let _ = tools.update(Message::Close, &mut shared);
        assert!(tools.data.close.is_some());
        let _ = tools.update(Message::CloseSave, &mut shared);
        assert_eq!(tools.tab, SettingsTab::Tools);
        assert!(tools.data.close.is_none());
        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("Invalid GitHub repository"),
            "{}",
            shared.error_text()
        );

        let mut programs = settings_with(Profile::default());
        programs.tab = SettingsTab::Profile;
        let _ = programs.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramName(
                "kanata".to_string(),
            )),
            &mut shared,
        );
        let _ = programs.update(Message::Close, &mut shared);
        assert!(programs.data.close.is_some());
        let _ = programs.update(Message::CloseSave, &mut shared);
        assert_eq!(programs.tab, SettingsTab::Programs);
        assert!(programs.data.close.is_none());
        assert!(!shared.busy);
        assert!(
            shared.error_text().contains("Please enter a command"),
            "{}",
            shared.error_text()
        );
    }

    #[test]
    fn cancel_keeps_the_window_and_drafts() {
        let mut settings = settings_with(Profile::default());
        settings.input_tab.dirty = true;
        let mut shared = Shared::default();

        let _ = settings.update(Message::Close, &mut shared);
        assert!(settings.data.close.is_some());
        let _ = settings.update(Message::CloseCancel, &mut shared);

        assert!(settings.data.close.is_none());
        assert!(settings.input_tab.dirty);
    }

    #[test]
    fn discard_drops_drafts_and_closes() {
        let mut settings = settings_with(Profile::default());
        make_advanced_dirty(&mut settings);
        settings.input_tab.dirty = true;
        let mut shared = Shared::default();

        let _ = settings.update(Message::Close, &mut shared);
        assert!(settings.data.close.is_some());
        let _ = settings.update(Message::CloseDiscard, &mut shared);

        assert!(settings.data.close.is_none());
        assert!(settings.data.advanced_in_sync());
        assert!(!settings.input_tab.dirty);
        assert!(
            settings.dirty_tabs(&shared).is_empty(),
            "{:?}",
            settings.dirty_tabs(&shared)
        );
    }

    #[test]
    fn save_all_writes_each_dirty_tab_then_closes() {
        let mut settings = settings_with(Profile::default());
        make_advanced_dirty(&mut settings);
        let _ = settings.update(
            Message::ProjectorTab(super::projector_tab::Message::Toggle(false)),
            &mut Shared::default(),
        );
        let mut shared = Shared::default();

        let _ = settings.update(Message::Close, &mut shared);
        assert!(settings.data.close.is_some());
        let _ = settings.update(Message::CloseSave, &mut shared);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .close
                .as_ref()
                .and_then(|prompt| prompt.saving.as_ref())
                .map(|saving| saving.current),
            Some(super::SaveStep::Advanced)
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
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            settings
                .data
                .close
                .as_ref()
                .and_then(|prompt| prompt.saving.as_ref())
                .map(|saving| saving.current),
            Some(super::SaveStep::Projector)
        );

        let _ = settings.update(
            done(
                "Projector settings saved.",
                "projector.save",
                SettingsTab::Projector,
                Ok(()),
            ),
            &mut shared,
        );
        assert!(!shared.busy);
        assert!(settings.data.close.is_none());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
    }

    #[test]
    fn failed_save_keeps_the_window_open_with_the_error() {
        let mut settings = settings_with(Profile::default());
        make_advanced_dirty(&mut settings);
        let mut shared = Shared::default();

        let _ = settings.update(Message::Close, &mut shared);
        let _ = settings.update(Message::CloseSave, &mut shared);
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
        assert!(settings.data.close.is_none());
        assert!(
            shared.error_text().contains("rejected"),
            "{}",
            shared.error_text()
        );
        assert_eq!(settings.tab, SettingsTab::Advanced);
    }

    #[test]
    fn projector_save_success_routes_to_the_editor_while_it_is_open() {
        let mut settings = settings_with(profile_with_mode());
        let mut shared = Shared::default();
        let _ = settings.update(
            Message::ProjectorTab(super::projector_tab::Message::EditorOpen),
            &mut shared,
        );
        assert!(settings.projector_tab.is_editor_open());

        let success = done(
            "Projector settings saved.",
            "projector.save",
            SettingsTab::Projector,
            Ok(()),
        );
        let _ = settings.update(success.clone(), &mut shared);
        let _ = settings.update(success, &mut shared);

        let editor: Vec<_> = shared.notices.at(Place::ProjectorEditor).collect();
        assert_eq!(editor.len(), 1);
        assert_eq!(editor[0].level, Level::Success);
        assert_eq!(editor[0].title, "Projector settings saved.");
        assert_eq!(shared.notices.toasts(Origin::Settings).count(), 0);
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Projector))
                .next()
                .is_none()
        );
    }

    #[test]
    fn projector_save_failure_routes_to_the_editor_when_open_and_settings_when_closed() {
        let mut settings = settings_with(profile_with_mode());
        let mut shared = Shared::default();
        let _ = settings.update(
            Message::ProjectorTab(super::projector_tab::Message::EditorOpen),
            &mut shared,
        );
        assert!(settings.projector_tab.is_editor_open());

        let _ = settings.update(
            done(
                "Projector settings saved.",
                "projector.save",
                SettingsTab::Projector,
                Err(rejected()),
            ),
            &mut shared,
        );
        let editor: Vec<_> = shared.notices.at(Place::ProjectorEditor).collect();
        assert_eq!(editor.len(), 1);
        assert_eq!(editor[0].level, Level::Error);
        assert!(editor[0].title.contains("rejected"), "{}", editor[0].title);
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Projector))
                .next()
                .is_none()
        );

        let mut closed = settings_with(profile_with_mode());
        let mut closed_shared = Shared::default();
        assert!(!closed.projector_tab.is_editor_open());
        let _ = closed.update(
            done(
                "Projector settings saved.",
                "projector.save",
                SettingsTab::Projector,
                Err(rejected()),
            ),
            &mut closed_shared,
        );
        assert!(
            closed_shared
                .notices
                .at(Place::ProjectorEditor)
                .next()
                .is_none()
        );
        let settings_notices: Vec<_> = closed_shared
            .notices
            .at(Place::SettingsTab(SettingsTab::Projector))
            .collect();
        assert_eq!(settings_notices.len(), 1);
        assert_eq!(settings_notices[0].level, Level::Error);
        assert!(settings_notices[0].title.contains("rejected"));
    }

    #[test]
    fn projector_save_success_stays_in_settings_when_the_editor_is_closed() {
        let mut settings = settings_with(profile_with_mode());
        let mut shared = Shared::default();
        assert!(!settings.projector_tab.is_editor_open());

        let _ = settings.update(
            done(
                "Projector settings saved.",
                "projector.save",
                SettingsTab::Projector,
                Ok(()),
            ),
            &mut shared,
        );

        assert!(shared.notices.at(Place::ProjectorEditor).next().is_none());
        let toasts: Vec<_> = shared.notices.toasts(Origin::Settings).collect();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].level, Level::Success);
        assert_eq!(toasts[0].title, "Projector settings saved.");
    }

    #[test]
    fn settings_hover_uses_the_settings_scope() {
        let mut settings = Settings::default();
        let mut shared = Shared::default();
        shared.notify(
            Level::Info,
            Origin::Settings,
            Place::Toast,
            "settings.hover",
            "toast",
            None,
        );
        let _ = settings.update(
            Message::NoticeHover(HoverScope::Settings, true),
            &mut shared,
        );
        shared
            .notices
            .expire(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        assert!(
            shared
                .notices
                .items()
                .iter()
                .any(|notice| notice.action == "settings.hover")
        );

        let _ = settings.update(
            Message::NoticeHover(HoverScope::Settings, false),
            &mut shared,
        );
        shared
            .notices
            .expire(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        assert!(shared.notices.items().is_empty());
    }

    #[test]
    fn projector_editor_hover_uses_the_projector_editor_scope() {
        let mut settings = Settings::default();
        let mut shared = Shared::default();
        shared.notify(
            Level::Info,
            Origin::Settings,
            Place::ProjectorEditor,
            "editor.hover",
            "toast",
            None,
        );
        let _ = settings.update(
            Message::NoticeHover(HoverScope::ProjectorEditor, true),
            &mut shared,
        );
        shared
            .notices
            .expire(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        assert!(
            shared
                .notices
                .items()
                .iter()
                .any(|notice| notice.action == "editor.hover")
        );

        let _ = settings.update(
            Message::NoticeHover(HoverScope::ProjectorEditor, false),
            &mut shared,
        );
        shared
            .notices
            .expire(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        assert!(shared.notices.items().is_empty());
    }

    #[test]
    fn refresh_with_dirty_input_draft_asks_before_discarding() {
        let mut settings = Settings {
            tab: SettingsTab::Input,
            ..Settings::default()
        };
        settings.input_tab.dirty = true;
        settings.input_tab.remaps = vec![super::input_tab::RemapRow {
            label: "Caps Lock".to_string(),
            source: "caps".to_string(),
            target: "esc".to_string(),
        }];
        let mut shared = Shared::default();
        let _ = settings.update(Message::Refresh, &mut shared);
        assert!(settings.data.confirm.is_some());
        assert!(settings.input_tab.dirty);
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
    }

    #[test]
    fn refresh_with_clean_input_reloads_the_baseline() {
        let mut settings = Settings {
            tab: SettingsTab::Input,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        let profile = shared.profile.clone();
        let status = |target: &str| {
            Message::InputTab(super::input_tab::Message::StatusLoaded {
                profile: profile.clone(),
                result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                    available: true,
                    enabled: true,
                    setup: hyprmcsr_core::kanata::Setup {
                        toggle_key: "f8".to_string(),
                        remaps: vec![hyprmcsr_core::kanata::Remap {
                            source: "caps".to_string(),
                            target: target.to_string(),
                        }],
                        raw: None,
                    },
                    ..Default::default()
                })),
            })
        };
        let _ = settings.update(status("esc"), &mut shared);
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
        let _ = settings.update(Message::Refresh, &mut shared);
        let _ = settings.update(status("ret"), &mut shared);
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "ret");
        assert!(!settings.input_tab.dirty);
    }

    #[test]
    fn cancelling_refresh_keeps_the_dirty_input_draft() {
        let mut settings = Settings {
            tab: SettingsTab::Input,
            ..Settings::default()
        };
        settings.input_tab.dirty = true;
        settings.input_tab.remaps = vec![super::input_tab::RemapRow {
            label: "Caps Lock".to_string(),
            source: "caps".to_string(),
            target: "esc".to_string(),
        }];
        let mut shared = Shared::default();
        let _ = settings.update(Message::Refresh, &mut shared);
        assert!(settings.data.confirm.is_some());
        let _ = settings.update(Message::ConfirmCancel, &mut shared);
        assert!(settings.data.confirm.is_none());
        assert!(settings.input_tab.dirty);
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
    }

    #[test]
    fn cancelling_clear_list_keeps_the_remaps() {
        let mut settings = Settings {
            tab: SettingsTab::Input,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                    available: true,
                    enabled: true,
                    setup: hyprmcsr_core::kanata::Setup {
                        toggle_key: "f8".to_string(),
                        remaps: vec![hyprmcsr_core::kanata::Remap {
                            source: "caps".to_string(),
                            target: "ret".to_string(),
                        }],
                        raw: None,
                    },
                    ..Default::default()
                })),
            }),
            &mut shared,
        );
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::ClearRemaps),
            &mut shared,
        );
        assert!(settings.data.confirm.is_some());
        let _ = settings.update(Message::ConfirmCancel, &mut shared);
        assert!(settings.data.confirm.is_none());
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "ret");
    }

    #[test]
    fn refresh_after_clear_confirms_and_restores_the_baseline() {
        let mut settings = Settings {
            tab: SettingsTab::Input,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        let profile = shared.profile.clone();
        let status = Message::InputTab(super::input_tab::Message::StatusLoaded {
            profile,
            result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                available: true,
                enabled: true,
                setup: hyprmcsr_core::kanata::Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "ret".to_string(),
                    }],
                    raw: None,
                },
                ..Default::default()
            })),
        });
        let _ = settings.update(status, &mut shared);
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::ClearRemaps),
            &mut shared,
        );
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::ConfirmClearRemaps),
            &mut shared,
        );
        assert!(settings.input_tab.remaps.is_empty());
        assert!(settings.input_tab.dirty);

        let _ = settings.update(Message::Refresh, &mut shared);
        assert!(settings.data.confirm.is_some());
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::ConfirmRefresh),
            &mut shared,
        );
        assert!(settings.data.confirm.is_none());
        assert!(!settings.input_tab.dirty);
        assert!(
            settings
                .input_tab
                .load_status
                .as_deref()
                .is_some_and(|status| status.contains("Draft discarded"))
        );

        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                    available: true,
                    enabled: true,
                    setup: hyprmcsr_core::kanata::Setup {
                        toggle_key: "f8".to_string(),
                        remaps: vec![hyprmcsr_core::kanata::Remap {
                            source: "caps".to_string(),
                            target: "ret".to_string(),
                        }],
                        raw: None,
                    },
                    ..Default::default()
                })),
            }),
            &mut shared,
        );
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "ret");
        assert!(!settings.input_tab.dirty);
    }

    #[test]
    fn refresh_with_clean_settings_reloads_without_confirm() {
        let mut settings = settings_with(profile_with_mode());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        assert!(settings.dirty_tabs(&shared).is_empty());

        let _ = settings.update(Message::Refresh, &mut shared);
        assert!(
            settings.data.confirm.is_none(),
            "a clean refresh reloads directly without asking"
        );

        let profile = shared.profile.clone();
        let status = |target: &str| {
            Message::InputTab(super::input_tab::Message::StatusLoaded {
                profile: profile.clone(),
                result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                    available: true,
                    enabled: true,
                    setup: hyprmcsr_core::kanata::Setup {
                        toggle_key: "f8".to_string(),
                        remaps: vec![hyprmcsr_core::kanata::Remap {
                            source: "caps".to_string(),
                            target: target.to_string(),
                        }],
                        raw: None,
                    },
                    ..Default::default()
                })),
            })
        };
        let _ = settings.update(status("esc"), &mut shared);
        let _ = settings.update(Message::Refresh, &mut shared);
        assert!(settings.data.confirm.is_none());
        let _ = settings.update(status("ret"), &mut shared);
        assert_eq!(settings.input_tab.remaps[0].target, "ret");
        assert!(!settings.input_tab.dirty);
    }

    #[test]
    fn refresh_with_dirty_modes_form_asks_before_discarding() {
        let mut settings = settings_with(profile_with_mode());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        begin_mode_edit(&mut settings, &mut shared);

        let _ = settings.update(Message::Refresh, &mut shared);
        let (prompt, _) = settings
            .data
            .confirm
            .clone()
            .expect("dirty modes refresh asks before discarding");
        assert!(
            prompt.contains("Discard unsaved changes and reload"),
            "{prompt}"
        );
        assert_eq!(
            settings.modes_tab.mode_form.size, "400x800",
            "the draft stays while the prompt waits"
        );

        let _ = settings.update(Message::ConfirmCancel, &mut shared);
        assert!(settings.data.confirm.is_none());
        assert_eq!(
            settings.modes_tab.mode_form.size, "400x800",
            "cancel keeps the modes draft"
        );
        assert!(
            settings.dirty_tabs(&shared).contains(&SettingsTab::Modes),
            "cancel keeps the modes tab dirty"
        );

        let _ = settings.update(Message::Refresh, &mut shared);
        let action = settings.data.confirm.clone().expect("asks again").1;
        let _ = settings.update(action.message(), &mut shared);

        assert!(settings.data.confirm.is_none());
        assert!(settings.modes_tab.mode_form.size.is_empty());
        assert!(!settings.dirty_tabs(&shared).contains(&SettingsTab::Modes));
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
            Some("350x750"),
            "the discarded draft never reached the profile"
        );

        let mut persisted = profile_with_mode();
        persisted
            .mode_switch
            .modes
            .get_mut("tall")
            .expect("tall")
            .size = Some("500x900".to_string());
        let _ = settings.update(
            Message::ConfigLoaded {
                profile: shared.profile.clone(),
                result: Ok(detail_with(persisted, Vec::new())),
            },
            &mut shared,
        );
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
            Some("500x900")
        );
        assert!(
            settings.modes_tab.mode_form.size.is_empty(),
            "no stale draft after the reload"
        );
    }

    #[test]
    fn refresh_confirm_discards_the_input_draft_and_reloads_the_baseline() {
        let mut settings = settings_with(profile_with_mode());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        settings.input_tab.dirty = true;
        settings.input_tab.remaps = vec![super::input_tab::RemapRow {
            label: "Caps Lock".to_string(),
            source: "caps".to_string(),
            target: "esc".to_string(),
        }];

        let _ = settings.update(Message::Refresh, &mut shared);
        let action = settings.data.confirm.clone().expect("asks first").1;
        let _ = settings.update(action.message(), &mut shared);

        assert!(settings.data.confirm.is_none());
        assert!(!settings.input_tab.dirty);
        let profile = shared.profile.clone();
        let _ = settings.update(
            Message::InputTab(super::input_tab::Message::StatusLoaded {
                profile,
                result: Box::new(Ok(hyprmcsr_core::protocol::KanataStatusReport {
                    available: true,
                    enabled: true,
                    setup: hyprmcsr_core::kanata::Setup {
                        toggle_key: "f8".to_string(),
                        remaps: vec![hyprmcsr_core::kanata::Remap {
                            source: "caps".to_string(),
                            target: "ret".to_string(),
                        }],
                        raw: None,
                    },
                    ..Default::default()
                })),
            }),
            &mut shared,
        );
        assert_eq!(settings.input_tab.remaps.len(), 1);
        assert_eq!(settings.input_tab.remaps[0].target, "ret");
        assert!(!settings.input_tab.dirty);
    }

    #[test]
    fn refresh_confirm_discards_every_dirty_tab_and_keeps_others_untouched_on_cancel() {
        let mut settings = settings_with(profile_with_mode());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        settings.input_tab.dirty = true;
        settings.input_tab.remaps = vec![super::input_tab::RemapRow {
            label: "Caps Lock".to_string(),
            source: "caps".to_string(),
            target: "esc".to_string(),
        }];
        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::McsrBaseDir(
                "/tmp/draft".to_string(),
            )),
            &mut shared,
        );
        begin_mode_edit(&mut settings, &mut shared);
        make_advanced_dirty(&mut settings);

        let _ = settings.update(Message::Refresh, &mut shared);
        let (prompt, _) = settings
            .data
            .confirm
            .clone()
            .expect("dirty refresh asks once for all tabs");
        assert!(
            prompt.contains("Discard unsaved changes and reload"),
            "{prompt}"
        );
        assert!(settings.input_tab.dirty);
        assert!(!settings.data.advanced_in_sync());
        assert_eq!(settings.modes_tab.mode_form.size, "400x800");

        let _ = settings.update(Message::ConfirmCancel, &mut shared);
        assert!(settings.data.confirm.is_none());
        assert!(settings.input_tab.dirty);
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
        assert!(!settings.data.advanced_in_sync());
        assert_eq!(settings.modes_tab.mode_form.size, "400x800");
        assert!(
            settings
                .data
                .config
                .as_ref()
                .and_then(|profile| profile.minecraft.mcsr_launcher.as_ref())
                .and_then(|launcher| launcher.base_dir.as_deref())
                == Some("/tmp/draft"),
            "cancel keeps every draft"
        );

        let _ = settings.update(Message::Refresh, &mut shared);
        let action = settings.data.confirm.clone().expect("asks again").1;
        let _ = settings.update(action.message(), &mut shared);

        assert!(settings.data.confirm.is_none());
        assert!(
            settings.dirty_tabs(&shared).is_empty(),
            "confirm clears every dirty tab: {:?}",
            settings.dirty_tabs(&shared)
        );
        assert!(!settings.input_tab.dirty);
        assert!(settings.data.advanced_in_sync());
        assert!(settings.modes_tab.mode_form.size.is_empty());
        assert!(
            settings
                .data
                .config
                .as_ref()
                .and_then(|profile| profile.minecraft.mcsr_launcher.as_ref())
                .and_then(|launcher| launcher.base_dir.as_deref())
                .is_none(),
            "confirm drops the launcher draft too"
        );
    }

    fn launcher_profile() -> Profile {
        let mut profile = Profile::default();
        profile.minecraft.launcher = Some("mcsr".to_string());
        profile.minecraft.mcsr_launcher = Some(hyprmcsr_core::config::McsrLauncher {
            base_dir: Some("~/saved".to_string()),
            ..Default::default()
        });
        profile
    }

    fn launcher_saved_base_dir(settings: &Settings) -> Option<String> {
        settings
            .data
            .config
            .as_ref()
            .and_then(|profile| profile.minecraft.mcsr_launcher.as_ref())
            .and_then(|launcher| launcher.base_dir.clone())
    }

    #[test]
    fn launcher_reload_with_clean_fields_loads_directly() {
        let mut settings = settings_with(launcher_profile());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );

        assert!(settings.data.confirm.is_none());
    }

    #[test]
    fn launcher_reload_with_unsaved_changes_asks_and_cancel_keeps_the_draft() {
        let mut settings = settings_with(launcher_profile());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::McsrBaseDir(
                "~/draft".to_string(),
            )),
            &mut shared,
        );
        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );
        let (prompt, _) = settings
            .data
            .confirm
            .clone()
            .expect("unsaved launcher changes ask before reloading");
        assert!(
            prompt.contains("Discard unsaved launcher changes and reload"),
            "{prompt}"
        );
        assert_eq!(
            launcher_saved_base_dir(&settings).as_deref(),
            Some("~/draft"),
            "confirm waits before discarding"
        );

        let _ = settings.update(Message::ConfirmCancel, &mut shared);
        assert!(settings.data.confirm.is_none());
        assert_eq!(
            launcher_saved_base_dir(&settings).as_deref(),
            Some("~/draft"),
            "cancel keeps the launcher draft"
        );
    }

    #[test]
    fn launcher_reload_confirm_discards_only_the_launcher_draft() {
        let mut settings = settings_with(launcher_profile());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::InstanceSelected(
                "draft-instance".to_string(),
            )),
            &mut shared,
        );
        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );
        let action = settings
            .data
            .confirm
            .clone()
            .expect("unsaved launcher changes ask before reloading")
            .1;
        let _ = settings.update(action.message(), &mut shared);

        assert!(settings.data.confirm.is_none());
        assert!(
            !settings.dirty_tabs(&shared).contains(&SettingsTab::Profile),
            "{:?}",
            settings.dirty_tabs(&shared)
        );
        assert_eq!(
            launcher_saved_base_dir(&settings).as_deref(),
            Some("~/saved")
        );
        let payload = config_payload(&settings.data.config).expect("profile payload");
        assert_eq!(
            payload["minecraft"]["mcsrLauncher"]["baseDir"],
            json!("~/saved"),
            "a later save cannot write the discarded launcher value"
        );
        assert_eq!(
            payload["minecraft"]["mcsrLauncher"].get("instanceId"),
            None,
            "confirm discards the unsaved instance draft"
        );
    }

    #[test]
    fn prism_launcher_changes_also_require_confirmation() {
        let mut profile = Profile::default();
        profile.minecraft.prism_launcher = Some(hyprmcsr_core::config::PrismLauncher {
            flatpak: Some(false),
            ..Default::default()
        });
        let mut settings = settings_with(profile);
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::PrismFlatpak(true)),
            &mut shared,
        );
        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );

        assert!(settings.data.confirm.is_some());
    }

    #[test]
    fn unsaved_changes_in_other_tabs_do_not_trigger_launcher_reload_confirm() {
        let mut settings = settings_with(Profile::default());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        settings.input_tab.dirty = true;
        make_advanced_dirty(&mut settings);
        begin_mode_edit(&mut settings, &mut shared);

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );

        assert!(
            settings.data.confirm.is_none(),
            "only launcher/instance edits guard the launcher reload"
        );
    }

    #[test]
    fn launcher_reload_confirm_discards_only_launcher_changes_and_preserves_other_drafts() {
        let mut settings = settings_with(Profile::default());
        settings.data.saved_config = settings.data.config.clone();
        let mut shared = Shared::default();
        settings.input_tab.dirty = true;
        settings.input_tab.remaps = vec![super::input_tab::RemapRow {
            label: "Caps Lock".to_string(),
            source: "caps".to_string(),
            target: "esc".to_string(),
        }];
        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::McsrBaseDir(
                "/tmp/draft".to_string(),
            )),
            &mut shared,
        );
        make_advanced_dirty(&mut settings);

        let _ = settings.update(
            Message::ProfileTab(super::profile_tab::Message::ReloadConfig),
            &mut shared,
        );
        let (prompt, action) = settings
            .data
            .confirm
            .clone()
            .expect("unsaved launcher changes ask before reloading");
        assert!(
            prompt.contains("Discard unsaved launcher changes and reload"),
            "{prompt}"
        );
        let _ = settings.update(action.message(), &mut shared);

        assert!(settings.data.confirm.is_none());
        assert!(
            !settings.dirty_tabs(&shared).contains(&SettingsTab::Profile),
            "the launcher draft is discarded: {:?}",
            settings.dirty_tabs(&shared)
        );
        assert!(settings.input_tab.dirty, "input draft must survive");
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
        assert!(
            !settings.data.advanced_in_sync(),
            "advanced draft must survive"
        );

        let _ = settings.update(
            Message::ConfigLoaded {
                profile: shared.profile.clone(),
                result: Ok(detail_with(Profile::default(), Vec::new())),
            },
            &mut shared,
        );
        assert!(settings.input_tab.dirty);
        assert_eq!(settings.input_tab.remaps[0].target, "esc");
        assert!(
            !settings.data.advanced_in_sync(),
            "reloading the profile must not discard the advanced draft"
        );
        assert!(
            settings.dirty_tabs(&shared).contains(&SettingsTab::Input),
            "{:?}",
            settings.dirty_tabs(&shared)
        );
        assert!(
            settings
                .dirty_tabs(&shared)
                .contains(&SettingsTab::Advanced),
            "{:?}",
            settings.dirty_tabs(&shared)
        );
    }

    #[test]
    fn switching_tabs_clears_stale_tab_notices() {
        let mut settings = Settings {
            tab: SettingsTab::Programs,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        let _ = settings.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramAdd),
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_some()
        );

        let _ = settings.update(Message::SwitchTab(SettingsTab::Modes), &mut shared);
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_none()
        );

        let _ = settings.update(Message::SwitchTab(SettingsTab::Programs), &mut shared);
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_none(),
            "the old banner must not reappear after returning to the tab"
        );
    }

    #[test]
    fn refresh_clears_stale_tab_notices_but_keeps_main_notices() {
        let mut settings = Settings {
            tab: SettingsTab::Programs,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        shared.notify(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "main.keep",
            "Main error stays.",
            None,
        );
        let _ = settings.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramAdd),
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_some()
        );

        let _ = settings.update(Message::Refresh, &mut shared);

        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_none()
        );
        assert!(shared.error_text().contains("Main error stays."));
    }

    #[test]
    fn reloading_a_tab_clears_its_stale_error_banner() {
        let mut settings = settings_with(Profile::default());
        settings.tab = SettingsTab::Advanced;
        let mut shared = Shared::default();
        settings.data.advanced_json = text_editor::Content::with_text("{");
        let _ = settings.update(
            Message::AdvancedTab(super::advanced_tab::Message::AdvancedValidate),
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Advanced))
                .next()
                .is_some()
        );

        let _ = settings.update(
            Message::AdvancedTab(super::advanced_tab::Message::AdvancedReload),
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Advanced))
                .next()
                .is_none()
        );

        let mut reloaded = settings_with(Profile::default());
        let _ = reloaded.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramAdd),
            &mut shared,
        );
        assert!(shared.error_text().contains("Please enter a command"));
        let _ = reloaded.update(
            Message::ConfigLoaded {
                profile: shared.profile.clone(),
                result: Ok(detail_with(Profile::default(), Vec::new())),
            },
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Programs))
                .next()
                .is_none()
        );
    }

    #[test]
    fn correcting_program_command_clears_only_its_validation_notice() {
        let mut settings = Settings {
            tab: SettingsTab::Programs,
            ..Settings::default()
        };
        let mut shared = Shared::default();
        shared.notify(
            Level::Error,
            Origin::Settings,
            Place::SettingsTab(SettingsTab::Programs),
            "programs.remove",
            "Remove failed.",
            None,
        );
        let _ = settings.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramAdd),
            &mut shared,
        );
        assert!(shared.error_text().contains("Please enter a command."));

        let _ = settings.update(
            Message::ProgramsTab(super::programs_tab::Message::ProgramCommand(
                "kanata --cfg test.kbd".to_string(),
            )),
            &mut shared,
        );

        assert!(!shared.error_text().contains("Please enter a command."));
        assert!(
            shared.error_text().contains("Remove failed."),
            "unrelated acute errors must stay: {}",
            shared.error_text()
        );
    }

    #[test]
    fn correcting_fields_clears_matching_validation_notices_across_tabs() {
        let mut shared = Shared::default();

        let mut profile = Settings {
            tab: SettingsTab::Profile,
            ..Settings::default()
        };
        let _ = profile.update(
            Message::ProfileTab(super::profile_tab::Message::CreateProfile),
            &mut shared,
        );
        assert!(shared.error_text().contains("Invalid profile name"));
        let _ = profile.update(
            Message::ProfileTab(super::profile_tab::Message::NewProfileName(
                "valid-name".to_string(),
            )),
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let mut modes = Settings {
            tab: SettingsTab::Modes,
            ..Settings::default()
        };
        let _ = modes.update(
            Message::ModesTab(super::modes_tab::Message::ModeSave),
            &mut shared,
        );
        assert!(shared.error_text().contains("Invalid mode name"));
        let _ = modes.update(
            Message::ModesTab(super::modes_tab::Message::ModeName("tall".to_string())),
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let mut tools = Settings {
            tab: SettingsTab::Tools,
            ..Settings::default()
        };
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoSave),
            &mut shared,
        );
        assert!(shared.error_text().contains("Invalid repository name"));
        let _ = tools.update(
            Message::ToolsTab(super::tools_tab::Message::RepoName("Map".to_string())),
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let mut advanced = settings_with(Profile::default());
        advanced.tab = SettingsTab::Advanced;
        advanced.data.advanced_json = text_editor::Content::with_text("{");
        let _ = advanced.update(
            Message::AdvancedTab(super::advanced_tab::Message::AdvancedValidate),
            &mut shared,
        );
        assert!(shared.error_text().contains("Invalid JSON"));
        let _ = advanced.update(
            Message::AdvancedTab(super::advanced_tab::Message::AdvancedAction(
                text_editor::Action::Edit(text_editor::Edit::Insert('}')),
            )),
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
    }

    #[test]
    fn failed_save_error_wording_does_not_claim_the_change_was_saved() {
        for (label, expected) in [
            ("Profile saved.", "Could not save profile: rejected"),
            (
                "Profile saved; instances reloaded.",
                "Could not save profile: rejected",
            ),
            (
                "Profile colour saved.",
                "Could not save profile colour: rejected",
            ),
            ("Mode saved.", "Could not save mode: rejected"),
            ("Custom bind saved.", "Could not save custom bind: rejected"),
            (
                "Profile JSON saved.",
                "Could not save profile JSON: rejected",
            ),
            (
                "World cleanup settings saved.",
                "Could not save world cleanup settings: rejected",
            ),
            (
                "Projector settings saved.",
                "Could not save projector settings: rejected",
            ),
            (
                "Game monitor saved.",
                "Could not save game monitor: rejected",
            ),
        ] {
            let mut settings = settings_with(Profile::default());
            let mut shared = Shared::default();
            let _ = settings.update(
                Message::Done {
                    label: label.to_string(),
                    action: "profiles.save".to_string(),
                    tab: SettingsTab::Profile,
                    reload: Reload::Settings,
                    result: Err(rejected()),
                },
                &mut shared,
            );
            let errors = shared.error_text();
            assert_eq!(errors, expected, "label: {label}");
            assert!(
                !errors.to_lowercase().contains("saved"),
                "failure must not claim the change was saved for {label}: {errors}"
            );
        }
    }

    #[test]
    fn no_profile_settings_ignores_missing_profile_errors_and_saves() {
        let mut settings = Settings::new();
        let mut shared = Shared {
            profile: "default".to_string(),
            profiles_loaded: true,
            ..Shared::default()
        };

        let _ = settings.update(
            Message::ConfigLoaded {
                profile: "default".to_string(),
                result: Err(CallError::message(
                    "failed to read default.profile.json: No such file",
                )),
            },
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let _ = super::save_config_value(
            &mut shared,
            json!({ "modeSwitch": {} }),
            "Profile saved.",
            "profiles.save",
            SettingsTab::Profile,
            Reload::Config,
        );
        assert!(
            !shared.busy,
            "no-profile settings must not send a config.replace with a missing profile"
        );
        assert!(shared.error_text().is_empty());
    }
}
