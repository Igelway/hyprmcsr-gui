use std::time::Duration;

use iced::widget::text_editor;
use iced::{window, Task, Theme};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::client::{self, GuiSettings, RpcResult};
use crate::data::{
    self, Binds, InstanceEntry, Instances, JarsInfo, MonitorData, ProfileDetail, ProfileEntry,
    Status,
};
use crate::monitor_editor::MonitorBox;
use crate::style;
use crate::view;
use hyprmcsr_core::protocol::Request;

pub const APP_ID: &str = "hyprmcsr";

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

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    Profile,
    Mode(String),
    Repo(String),
    Worlds,
}

impl ConfirmAction {
    pub(crate) fn message(&self) -> Message {
        match self {
            ConfirmAction::Profile => Message::ConfirmDeleteProfile,
            ConfirmAction::Mode(name) => Message::ConfirmDeleteMode(name.clone()),
            ConfirmAction::Repo(name) => Message::ConfirmDeleteRepo(name.clone()),
            ConfirmAction::Worlds => Message::ConfirmDeleteWorlds,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModeForm {
    pub original: Option<String>,
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProgramForm {
    pub name: String,
    pub command: String,
    pub remember_pid: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RepoForm {
    pub original: Option<String>,
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutKind {
    #[default]
    Start,
    Restore,
}

impl LayoutKind {
    pub fn label(self) -> &'static str {
        match self {
            LayoutKind::Start => "Start layout",
            LayoutKind::Restore => "Restore layout",
        }
    }

    fn config_key(self) -> &'static str {
        match self {
            LayoutKind::Start => "startLayout",
            LayoutKind::Restore => "restoreLayout",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EditorOutput {
    pub mode: Option<String>,
    pub position: Option<String>,
    pub scale: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct MonitorEditor {
    pub kind: LayoutKind,
    pub start: std::collections::BTreeMap<String, EditorOutput>,
    pub restore: std::collections::BTreeMap<String, EditorOutput>,
    pub selected: Option<String>,
    pub snap: bool,
    pub advanced: bool,
    pub message: String,
    pub input_mode: String,
    pub input_x: String,
    pub input_y: String,
    pub input_scale: String,
    pub form_scale: String,
}

impl Default for MonitorEditor {
    fn default() -> Self {
        Self {
            kind: LayoutKind::Start,
            start: std::collections::BTreeMap::new(),
            restore: std::collections::BTreeMap::new(),
            selected: None,
            snap: true,
            advanced: false,
            message: String::new(),
            input_mode: String::new(),
            input_x: String::new(),
            input_y: String::new(),
            input_scale: "1".to_string(),
            form_scale: "1".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModeRow {
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
}

#[derive(Debug, Clone)]
pub struct RunJarProgram {
    pub name: String,
    pub repository: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    OpenSettings,
    CloseSettings,

    Tick,
    Refresh,

    ProfilesLoaded(Result<data::Profiles, String>),
    StatusLoaded(Result<Status, String>),
    StateLoaded(RpcResult),
    ConfigLoaded(Result<Box<ProfileDetail>, String>),
    InstancesLoaded(Result<Instances, String>),
    BindsLoaded(Result<Binds, String>),
    MonitorsLoaded(Result<MonitorData, String>),
    JarsLoaded(Result<JarsInfo, String>),
    DepsLoaded(RpcResult),
    AudioLoaded(RpcResult),
    VersionLoaded(RpcResult),
    LogLoaded(RpcResult),

    SelectProfile(String),
    StartSession,
    StopSession,
    SessionDone {
        start: bool,
        result: RpcResult,
    },

    SwitchTab(SettingsTab),
    SetFloatWindow(bool),

    NewProfileName(String),
    CreateProfile,
    ProfileCreated {
        name: String,
        result: RpcResult,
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

    ModeName(String),
    ModeSize(String),
    ModeSensitivity(String),
    ModeHotkey(String),
    ModeEdit(String),
    ModeReset,
    ModeSave,
    RequestDeleteMode(String),
    ConfirmDeleteMode(String),
    ToggleKey(String),
    ToggleBindSave,
    ToggleBindRemove,

    ProgramName(String),
    ProgramCommand(String),
    ProgramRememberPid(bool),
    ProgramAdd,
    ProgramsPreviewed(RpcResult),
    ProgramRemove(usize),
    RunJarToggle {
        name: String,
        enabled: bool,
    },
    RunJar(String),
    RunJarDone {
        name: String,
        result: RpcResult,
    },

    RepoName(String),
    RepoSlug(String),
    RepoSave,
    RepoEdit(String),
    RepoReset,
    RequestDeleteRepo(String),
    ConfirmDeleteRepo(String),
    OpenRepo(String),

    MonitorEnabled(bool),
    MonitorSetText {
        field: String,
        value: String,
    },
    MonitorSetBool {
        field: String,
        value: bool,
    },
    MonitorScaleText(String),
    MonitorAdvancedToggle,
    MonitorEditorKind(LayoutKind),
    MonitorSelect(String),
    MonitorCanvasDrag {
        name: String,
        position: String,
    },
    MonitorModeInput(String),
    MonitorModePick(String),
    MonitorXInput(String),
    MonitorYInput(String),
    MonitorScaleInput(String),
    MonitorSnap(bool),
    MonitorUseCurrent,
    MonitorResetLayout,
    MonitorJsonAction(text_editor::Action),
    MonitorJsonApply,
    MonitorsSave,
    MonitorsApply,
    MonitorsRestore,

    AdvancedAction(text_editor::Action),
    AdvancedValidate,
    ValidateDone(RpcResult),
    AdvancedSave,
    AdvancedReload,

    AudioTarget(String),
    AudioEnable,
    AudioDisable,
    WorldCleanupEnabled(bool),
    WorldRegex(String),
    WorldKeep(String),
    WorldCleanupSave,
    RequestDeleteWorlds,
    ConfirmDeleteWorlds,

    Done {
        label: String,
        reload: Reload,
        result: RpcResult,
    },
    ConfirmCancel,
}

#[derive(Default)]
pub struct App {
    pub main_id: Option<window::Id>,
    pub settings_id: Option<window::Id>,
    pub gui: GuiSettings,

    pub profiles: Vec<ProfileEntry>,
    pub profile: String,
    pub status: Option<Status>,
    pub state: Option<Value>,

    pub tab: SettingsTab,
    pub config: Option<Value>,
    pub warnings: Vec<String>,
    pub instances: Vec<InstanceEntry>,
    pub instances_prefix: String,
    pub binds: Option<Binds>,
    pub monitor_data: Option<MonitorData>,
    pub monitor_config: Value,
    pub monitor_editor: MonitorEditor,
    pub monitor_json: text_editor::Content,
    pub jars: Option<JarsInfo>,
    pub deps: Option<Value>,
    pub audio: Option<Value>,
    pub version: Option<Value>,
    pub log: String,

    pub advanced_json: text_editor::Content,

    pub new_profile: String,
    pub duplicate_name: String,
    pub mode_form: ModeForm,
    pub toggle_key: String,
    pub program_form: ProgramForm,
    pub repo_form: RepoForm,
    pub audio_target: String,
    pub world_regex: String,
    pub world_keep: String,
    pub world_cleanup_enabled: bool,

    pub busy: bool,
    pub error: String,
    pub notice: String,
    pub confirm: Option<(String, ConfirmAction)>,
}

fn rpc_task<T, M>(
    profile: Option<String>,
    request: Request,
    map: impl Fn(Result<T, String>) -> M + Send + 'static,
) -> Task<M>
where
    T: DeserializeOwned + Send + 'static,
    M: Send + 'static,
{
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || client::call(profile.as_deref(), request))
                .await
                .unwrap_or_else(|err| Err(format!("worker failed: {err}")))
        },
        map,
    )
}

fn command_text(entry: &Value) -> String {
    if let Some(text) = entry.as_str() {
        return text.to_string();
    }
    if let Some(text) = entry.get("exec").and_then(Value::as_str) {
        return text.to_string();
    }
    entry.to_string()
}

fn run_jar_name(command: &str) -> Option<String> {
    let lower = command.to_lowercase();
    if !lower.contains("run-jar") {
        return None;
    }
    if !(command.contains("$HYPRMCSR") || lower.contains("hyprmcsr")) {
        return None;
    }
    let re = Regex::new(r#"(?i)\brun-jar\s+["']?([^\s"';&|]+)"#).ok()?;
    re.captures(command)
        .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
}

fn find_world_cleanup(config: &Value) -> Option<(String, u64)> {
    let entries = config.get("onDestroy")?.as_array()?;
    let re =
        Regex::new(r#"(?i)delete-old-worlds\s+(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))\s+(\d+)"#)
            .ok()?;
    for entry in entries {
        let command = command_text(entry);
        if !command.contains("$HYPRMCSR") && !command.to_lowercase().contains("hyprmcsr") {
            continue;
        }
        if let Some(caps) = re.captures(&command) {
            let regex = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let keep = caps
                .get(4)
                .and_then(|m| m.as_str().parse::<u64>().ok())
                .unwrap_or(0);
            return Some((regex, keep));
        }
    }
    None
}

fn is_valid_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn is_valid_size(value: &str) -> bool {
    Regex::new(r"^[1-9]\d*x[1-9]\d*$")
        .map(|re| re.is_match(value))
        .unwrap_or(false)
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn nonempty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_position(value: &str) -> (f64, f64) {
    let mut parts = value.split(['x', ',']);
    let x = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok());
    let y = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok());
    (x.unwrap_or(0.0), y.unwrap_or(0.0))
}

fn parse_mode_size(value: &str) -> Option<(f64, f64)> {
    let size = value.split('@').next()?;
    let (width, height) = size.split_once('x')?;
    let width = width.trim().parse::<f64>().ok()?;
    let height = height.trim().parse::<f64>().ok()?;
    (width > 0.0 && height > 0.0).then_some((width, height))
}

fn strip_layout(
    layout: &std::collections::BTreeMap<String, EditorOutput>,
) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, entry) in layout {
        let mut output = serde_json::Map::new();
        if let Some(mode) = entry.mode.as_deref().and_then(|v| nonempty(v.to_string())) {
            output.insert("mode".to_string(), json!(mode));
        }
        if let Some(position) = entry
            .position
            .as_deref()
            .and_then(|v| nonempty(v.to_string()))
        {
            output.insert("position".to_string(), json!(position));
        }
        if let Some(scale) = entry.scale.filter(|v| v.is_finite() && *v > 0.0) {
            output.insert("scale".to_string(), json!(scale));
        }
        if output.is_empty() {
            continue;
        }
        out.insert(name.clone(), Value::Object(output));
    }
    out
}

fn outputs_from_layouts(
    layout: &std::collections::BTreeMap<String, data::ResolvedOutput>,
) -> std::collections::BTreeMap<String, EditorOutput> {
    layout
        .iter()
        .map(|(name, output)| {
            (
                name.clone(),
                EditorOutput {
                    mode: nonempty(output.mode.clone()),
                    position: nonempty(output.position.clone()),
                    scale: Some(output.scale),
                },
            )
        })
        .collect()
}

fn outputs_from_config(
    config: &Value,
    key: &str,
) -> std::collections::BTreeMap<String, EditorOutput> {
    let mut out = std::collections::BTreeMap::new();
    let Some(outputs) = config
        .get(key)
        .and_then(|value| value.get("outputs"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (name, value) in outputs {
        out.insert(
            name.clone(),
            EditorOutput {
                mode: value
                    .get("mode")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                position: value
                    .get("position")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                scale: value.get("scale").and_then(Value::as_f64),
            },
        );
    }
    out
}

impl App {
    pub fn new() -> (Self, Task<Message>) {
        let gui = GuiSettings::load();
        let (main_id, open) = window::open(main_window_settings());
        let mut app = Self {
            main_id: Some(main_id),
            profile: gui.profile.clone(),
            gui,
            ..Self::default()
        };
        app.world_keep = "50".to_string();
        app.world_regex = "^Random Speedrun ".to_string();
        app.program_form.remember_pid = true;

        let default_profile = app.profile.clone();
        let task = Task::batch([
            open.map(Message::WindowOpened),
            rpc_task(None, Request::ProfilesList {}, Message::ProfilesLoaded),
            rpc_task(
                Some(default_profile.clone()),
                Request::Status {},
                Message::StatusLoaded,
            ),
            rpc_task(
                Some(default_profile.clone()),
                Request::StateGet {},
                Message::StateLoaded,
            ),
            rpc_task(
                Some(default_profile),
                Request::JarsList {},
                Message::JarsLoaded,
            ),
        ]);
        (app, task)
    }

    pub fn title(&self, window: window::Id) -> String {
        if Some(window) == self.settings_id {
            "hyprmcsr — Settings".to_string()
        } else {
            "hyprmcsr".to_string()
        }
    }

    pub fn theme(&self, _window: window::Id) -> Theme {
        Theme::Dark
    }

    pub fn view(&self, window: window::Id) -> iced::Element<'_, Message> {
        if Some(window) == self.settings_id {
            view::settings(self)
        } else {
            view::main(self)
        }
    }

    pub fn subscription(&self) -> iced::Subscription<Message> {
        iced::Subscription::batch([
            window::close_events().map(Message::WindowClosed),
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick),
        ])
    }

    pub(crate) fn locked(&self) -> bool {
        self.status.as_ref().map(Status::running).unwrap_or(false)
    }

    fn open_window_count(&self) -> usize {
        usize::from(self.main_id.is_some()) + usize::from(self.settings_id.is_some())
    }

    fn requires_unlocked(message: &Message) -> bool {
        matches!(
            message,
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
                | Message::ModeName(_)
                | Message::ModeSize(_)
                | Message::ModeSensitivity(_)
                | Message::ModeHotkey(_)
                | Message::ModeEdit(_)
                | Message::ModeReset
                | Message::ModeSave
                | Message::RequestDeleteMode(_)
                | Message::ConfirmDeleteMode(_)
                | Message::ToggleKey(_)
                | Message::ToggleBindSave
                | Message::ToggleBindRemove
                | Message::ProgramName(_)
                | Message::ProgramCommand(_)
                | Message::ProgramRememberPid(_)
                | Message::ProgramAdd
                | Message::ProgramRemove(_)
                | Message::RunJarToggle { .. }
                | Message::RepoName(_)
                | Message::RepoSlug(_)
                | Message::RepoSave
                | Message::RepoEdit(_)
                | Message::RepoReset
                | Message::RequestDeleteRepo(_)
                | Message::ConfirmDeleteRepo(_)
                | Message::MonitorEnabled(_)
                | Message::MonitorSetText { .. }
                | Message::MonitorSetBool { .. }
                | Message::MonitorScaleText(_)
                | Message::MonitorCanvasDrag { .. }
                | Message::MonitorModeInput(_)
                | Message::MonitorModePick(_)
                | Message::MonitorXInput(_)
                | Message::MonitorYInput(_)
                | Message::MonitorScaleInput(_)
                | Message::MonitorUseCurrent
                | Message::MonitorResetLayout
                | Message::MonitorJsonAction(_)
                | Message::MonitorJsonApply
                | Message::MonitorsSave
                | Message::AdvancedAction(_)
                | Message::AdvancedSave
                | Message::WorldCleanupEnabled(_)
                | Message::WorldRegex(_)
                | Message::WorldKeep(_)
                | Message::WorldCleanupSave
                | Message::RequestDeleteWorlds
                | Message::ConfirmDeleteWorlds
        )
    }

    fn persist_gui(&mut self) {
        self.gui.profile = self.profile.clone();
        self.gui.save();
    }

    fn status_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::Status {},
            Message::StatusLoaded,
        )
    }

    fn state_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::StateGet {},
            Message::StateLoaded,
        )
    }

    fn config_task(&self) -> Task<Message> {
        rpc_task(
            None,
            Request::ProfilesGet {
                name: self.profile.clone(),
            },
            Message::ConfigLoaded,
        )
    }

    fn instances_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::InstancesList {},
            Message::InstancesLoaded,
        )
    }

    fn binds_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::BindsList {},
            Message::BindsLoaded,
        )
    }

    fn monitors_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::MonitorsGet {},
            Message::MonitorsLoaded,
        )
    }

    fn jars_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::JarsList {},
            Message::JarsLoaded,
        )
    }

    fn deps_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::DepsCheck {},
            Message::DepsLoaded,
        )
    }

    fn audio_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::AudioStatus {},
            Message::AudioLoaded,
        )
    }

    fn version_task(&self) -> Task<Message> {
        rpc_task(None, Request::Version {}, Message::VersionLoaded)
    }

    fn log_task(&self) -> Task<Message> {
        rpc_task(
            Some(self.profile.clone()),
            Request::LogTail {
                file: "daemon.log".to_string(),
                lines: Some(80),
            },
            Message::LogLoaded,
        )
    }

    fn core_tasks(&self) -> Task<Message> {
        Task::batch([self.status_task(), self.state_task()])
    }

    fn settings_tasks(&self) -> Task<Message> {
        Task::batch([
            self.config_task(),
            self.instances_task(),
            self.binds_task(),
            self.monitors_task(),
            self.jars_task(),
            self.deps_task(),
            self.audio_task(),
            self.version_task(),
            self.log_task(),
        ])
    }

    fn reload_for(&self, reload: Reload) -> Task<Message> {
        match reload {
            Reload::None => Task::none(),
            Reload::Config => {
                Task::batch([self.config_task(), self.binds_task(), self.status_task()])
            }
            Reload::Binds => Task::batch([self.binds_task(), self.status_task()]),
            Reload::Jars => self.jars_task(),
            Reload::Monitors => self.monitors_task(),
            Reload::Audio => self.audio_task(),
            Reload::Settings => Task::batch([
                self.core_tasks(),
                self.settings_tasks(),
                rpc_task(None, Request::ProfilesList {}, Message::ProfilesLoaded),
            ]),
        }
    }

    fn switch_profile(&mut self, name: String) -> Task<Message> {
        self.profile = name;
        self.persist_gui();
        self.config = None;
        self.warnings.clear();
        self.binds = None;
        self.monitor_data = None;
        self.monitor_config = Value::Null;
        self.monitor_editor = MonitorEditor::default();
        self.advanced_json = text_editor::Content::new();
        self.monitor_json = text_editor::Content::new();
        self.mode_form = ModeForm::default();
        self.confirm = None;
        if self.settings_id.is_some() {
            Task::batch([self.core_tasks(), self.settings_tasks()])
        } else {
            self.core_tasks()
        }
    }

    fn sync_advanced(&mut self) {
        if let Some(config) = &self.config {
            self.advanced_json = text_editor::Content::with_text(&pretty(config));
        }
    }

    fn sync_world_cleanup(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        if let Some((regex, keep)) = find_world_cleanup(config) {
            self.world_cleanup_enabled = true;
            self.world_regex = regex;
            self.world_keep = keep.to_string();
        } else {
            self.world_cleanup_enabled = false;
        }
    }

    fn save_config(&mut self, label: &'static str) -> Task<Message> {
        self.save_config_with(label, Reload::Config)
    }

    fn save_config_with(&mut self, label: &'static str, reload: Reload) -> Task<Message> {
        if self.locked() {
            self.error = "Stop the running session before editing the profile.".to_string();
            return Task::none();
        }
        let Some(config) = self.config.clone() else {
            return Task::none();
        };
        self.busy = true;
        self.error.clear();
        let label = label.to_string();
        rpc_task(
            Some(self.profile.clone()),
            Request::ConfigReplace {
                value: config,
                name: None,
            },
            move |result| Message::Done {
                label: label.clone(),
                reload,
                result,
            },
        )
    }

    fn ask(&mut self, prompt: impl Into<String>, action: ConfirmAction) {
        self.confirm = Some((prompt.into(), action));
    }

    fn fail(&mut self, message: impl Into<String>) -> Task<Message> {
        self.busy = false;
        self.error = message.into();
        Task::none()
    }

    pub fn mode_rows(&self) -> Vec<ModeRow> {
        let mut rows = Vec::new();
        let Some(config) = &self.config else {
            return rows;
        };
        if let Some(modes) = data::get_path(config, "modeSwitch.modes").and_then(Value::as_object) {
            for (name, value) in modes {
                let size = value
                    .get("size")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let sensitivity = match value.get("sensitivity") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Number(number)) => number.to_string(),
                    _ => String::new(),
                };
                let hotkey = self
                    .binds
                    .as_ref()
                    .and_then(|binds| binds.mode_switch.get(name))
                    .cloned()
                    .unwrap_or_default();
                rows.push(ModeRow {
                    name: name.clone(),
                    size,
                    sensitivity,
                    hotkey,
                });
            }
        }
        rows.sort_by_key(|row| row.name.to_lowercase());
        rows
    }

    pub fn run_jar_programs(&self) -> Vec<RunJarProgram> {
        let mut rows: Vec<RunJarProgram> = Vec::new();
        let mut configured: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        if let Some(config) = &self.config {
            if let Some(entries) = config.get("onStart").and_then(Value::as_array) {
                for entry in entries {
                    if let Some(name) = run_jar_name(&command_text(entry)) {
                        configured.insert(name.to_lowercase(), name);
                    }
                }
            }
        }
        if let Some(jars) = &self.jars {
            for (name, repository) in &jars.repositories {
                let key = name.to_lowercase();
                rows.push(RunJarProgram {
                    name: name.clone(),
                    repository: Some(repository.clone()),
                    enabled: configured.contains_key(&key),
                });
            }
        }
        for (key, name) in configured {
            if !rows.iter().any(|row| row.name.to_lowercase() == key) {
                rows.push(RunJarProgram {
                    name,
                    repository: None,
                    enabled: true,
                });
            }
        }
        rows.sort_by_key(|row| row.name.to_lowercase());
        rows
    }

    pub fn start_on_start_entries(&self) -> Vec<(usize, String)> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        config
            .get("onStart")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| match entry {
                        Value::String(text) => Some((index, text.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn instance_options(&self) -> Vec<String> {
        let mut options = vec!["(none)".to_string()];
        options.extend(self.instances.iter().map(|entry| entry.id.clone()));
        options
    }

    pub fn launcher_backend(&self) -> String {
        self.config
            .as_ref()
            .map(|config| data::get_str(config, "minecraft.launcher"))
            .filter(|value| value.eq_ignore_ascii_case("mcsr"))
            .map(|_| "mcsr".to_string())
            .unwrap_or_else(|| "prism".to_string())
    }

    pub fn current_instance(&self) -> String {
        let path = if self.launcher_backend() == "mcsr" {
            "minecraft.mcsrLauncher.instanceId"
        } else {
            "minecraft.prismLauncher.instanceId"
        };
        self.config
            .as_ref()
            .map(|config| data::get_str(config, path))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "(none)".to_string())
    }

    pub fn find_world_cleanup(&self) -> Option<(String, u64)> {
        self.config.as_ref().and_then(find_world_cleanup)
    }

    fn editor_map(&self, kind: LayoutKind) -> &std::collections::BTreeMap<String, EditorOutput> {
        match kind {
            LayoutKind::Start => &self.monitor_editor.start,
            LayoutKind::Restore => &self.monitor_editor.restore,
        }
    }

    fn sync_monitor_json(&mut self) {
        self.monitor_json = text_editor::Content::with_text(&pretty(&self.monitor_config));
    }

    fn sync_monitor_layouts(&mut self) {
        if !self.monitor_config.is_object() {
            self.monitor_config = json!({});
        }
        for kind in [LayoutKind::Start, LayoutKind::Restore] {
            let key = kind.config_key();
            let stripped = {
                let map = self.editor_map(kind);
                strip_layout(map)
            };
            if stripped.is_empty() {
                data::remove_path(&mut self.monitor_config, key);
            } else {
                data::set_path(
                    &mut self.monitor_config,
                    key,
                    json!({ "outputs": stripped }),
                );
            }
        }
        self.sync_monitor_json();
    }

    /// Effective monitor boxes for the current editor state: explicit layout
    /// entries first, then every detected monitor at its current position.
    pub fn monitor_boxes(&self) -> Vec<MonitorBox> {
        let Some(data) = &self.monitor_data else {
            return Vec::new();
        };
        let explicit = self.editor_map(self.monitor_editor.kind);
        let mut names: Vec<String> = explicit.keys().cloned().collect();
        for monitor in &data.monitors {
            if !names.iter().any(|name| name == &monitor.name) {
                names.push(monitor.name.clone());
            }
        }

        names
            .into_iter()
            .map(|name| {
                let monitor = data.monitors.iter().find(|entry| entry.name == name);
                let entry = explicit.get(&name);
                let mode = entry
                    .and_then(|value| value.mode.as_deref())
                    .and_then(|value| nonempty(value.to_string()))
                    .or_else(|| monitor.and_then(|entry| nonempty(entry.mode.clone())))
                    .unwrap_or_else(|| "1920x1080".to_string());
                let scale = entry
                    .and_then(|value| value.scale)
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .or_else(|| {
                        monitor
                            .map(|entry| entry.scale)
                            .filter(|value| value.is_finite() && *value > 0.0)
                    })
                    .unwrap_or(1.0);
                let position = entry
                    .and_then(|value| value.position.as_deref())
                    .and_then(|value| nonempty(value.to_string()))
                    .or_else(|| {
                        monitor.map(|entry| {
                            format!("{}x{}", entry.x.round() as i64, entry.y.round() as i64)
                        })
                    })
                    .unwrap_or_else(|| "0x0".to_string());
                let (x, y) = parse_position(&position);
                let (width, height) = parse_mode_size(&mode)
                    .or_else(|| monitor.map(|entry| (entry.width, entry.height)))
                    .unwrap_or((1920.0, 1080.0));
                let mut modes = monitor
                    .map(|entry| entry.available_modes.clone())
                    .unwrap_or_default();
                if !modes.iter().any(|value| value == &mode) {
                    modes.push(mode.clone());
                }
                MonitorBox {
                    name,
                    x,
                    y,
                    width: (width / scale).max(1.0),
                    height: (height / scale).max(1.0),
                    mode,
                    scale,
                    connected: monitor.map(|entry| !entry.disabled).unwrap_or(false),
                    in_layout: entry.is_some(),
                    modes,
                }
            })
            .collect()
    }

    pub fn selected_monitor_box(&self) -> Option<MonitorBox> {
        let selected = self.monitor_editor.selected.as_deref()?;
        self.monitor_boxes()
            .into_iter()
            .find(|entry| entry.name == selected)
    }

    fn refresh_selected_inputs(&mut self) {
        match self.selected_monitor_box() {
            Some(monitor) => {
                self.monitor_editor.input_mode = monitor.mode;
                self.monitor_editor.input_x = format!("{}", monitor.x.round() as i64);
                self.monitor_editor.input_y = format!("{}", monitor.y.round() as i64);
                self.monitor_editor.input_scale = format!("{}", monitor.scale);
            }
            None => {
                self.monitor_editor.input_mode.clear();
                self.monitor_editor.input_x.clear();
                self.monitor_editor.input_y.clear();
                self.monitor_editor.input_scale = "1".to_string();
            }
        }
    }

    fn edit_selected_output(&mut self, patch: impl FnOnce(&mut EditorOutput)) {
        let Some(name) = self.monitor_editor.selected.clone() else {
            return;
        };
        let map = match self.monitor_editor.kind {
            LayoutKind::Start => &mut self.monitor_editor.start,
            LayoutKind::Restore => &mut self.monitor_editor.restore,
        };
        patch(map.entry(name).or_default());
        self.sync_monitor_layouts();
    }

    fn set_layout_output(&mut self, name: &str, patch: impl FnOnce(&mut EditorOutput)) {
        let map = match self.monitor_editor.kind {
            LayoutKind::Start => &mut self.monitor_editor.start,
            LayoutKind::Restore => &mut self.monitor_editor.restore,
        };
        patch(map.entry(name.to_string()).or_default());
        self.sync_monitor_layouts();
    }

    fn save_monitors_task(&mut self, label: &'static str) -> Task<Message> {
        if !self.monitor_config.is_object() {
            return self.fail("Monitor configuration is not loaded.");
        }
        let config = self.monitor_config.clone();
        self.busy = true;
        self.error.clear();
        let label = label.to_string();
        rpc_task(
            Some(self.profile.clone()),
            Request::MonitorsSet {
                config: if config.is_null() { None } else { Some(config) },
            },
            move |result| Message::Done {
                label: label.clone(),
                reload: Reload::Monitors,
                result,
            },
        )
    }

    fn world_cleanup_command(&self) -> String {
        let regex = if self.world_regex.trim().is_empty() {
            ".*".to_string()
        } else {
            self.world_regex.trim().to_string()
        };
        let keep = self.world_keep.trim().parse::<u64>().unwrap_or(0);
        let escaped = regex.replace('\\', "\\\\").replace('"', "\\\"");
        format!("$HYPRMCSR delete-old-worlds \"{escaped}\" {keep}")
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.locked() && Self::requires_unlocked(&message) {
            self.error = "Stop the running session before editing the profile.".to_string();
            return Task::none();
        }

        match message {
            Message::WindowOpened(id) => {
                let ours = Some(id) == self.main_id || Some(id) == self.settings_id;
                if ours && self.gui.float_window {
                    let expected = self.open_window_count();
                    std::thread::spawn(move || client::float_current(true, expected));
                }
                Task::none()
            }
            Message::WindowClosed(id) => {
                if Some(id) == self.main_id {
                    return iced::exit();
                }
                if Some(id) == self.settings_id {
                    self.settings_id = None;
                }
                Task::none()
            }
            Message::OpenSettings => {
                if self.settings_id.is_some() {
                    return Task::none();
                }
                let (id, open) = window::open(settings_window_settings());
                self.settings_id = Some(id);
                let open = open.map(Message::WindowOpened);
                Task::batch([open, self.settings_tasks()])
            }
            Message::CloseSettings => match self.settings_id {
                Some(id) => window::close(id),
                None => Task::none(),
            },
            Message::Tick => {
                if self.busy {
                    return Task::none();
                }
                self.core_tasks()
            }
            Message::Refresh => Task::batch([self.core_tasks(), self.settings_tasks()]),
            Message::ProfilesLoaded(result) => match result {
                Ok(response) => {
                    self.profiles = response.profiles;
                    if !self.profiles.iter().any(|entry| entry.name == self.profile) {
                        let next = self
                            .profiles
                            .iter()
                            .find(|entry| entry.is_default)
                            .or_else(|| self.profiles.first())
                            .map(|entry| entry.name.clone());
                        if let Some(next) = next {
                            return self.switch_profile(next);
                        }
                    }
                    Task::none()
                }
                Err(err) => self.fail(format!("profiles: {err}")),
            },
            Message::StatusLoaded(result) => match result {
                Ok(status) => {
                    self.status = Some(status);
                    Task::none()
                }
                Err(err) => self.fail(format!("status: {err}")),
            },
            Message::StateLoaded(result) => match result {
                Ok(value) => {
                    self.state = Some(value);
                    Task::none()
                }
                Err(_) => Task::none(),
            },
            Message::ConfigLoaded(result) => match result {
                Ok(detail) => {
                    let detail = *detail;
                    let mut config = serde_json::to_value(&detail.config).unwrap_or_default();
                    data::ensure_profile_shape(&mut config);
                    self.config = Some(config);
                    self.warnings = detail.warnings;
                    self.sync_advanced();
                    self.sync_world_cleanup();
                    self.busy = false;
                    Task::none()
                }
                Err(err) => self.fail(format!("profile: {err}")),
            },
            Message::InstancesLoaded(result) => match result {
                Ok(instances) => {
                    self.instances = instances.instances;
                    self.instances_prefix = instances.prefix;
                    Task::none()
                }
                Err(err) => self.fail(format!("instances: {err}")),
            },
            Message::BindsLoaded(result) => match result {
                Ok(binds) => {
                    self.toggle_key = binds.toggle_binds.clone().unwrap_or_default();
                    self.binds = Some(binds);
                    Task::none()
                }
                Err(err) => self.fail(format!("binds: {err}")),
            },
            Message::MonitorsLoaded(result) => match result {
                Ok(data) => {
                    let saved = data.config.is_some();
                    let mut config = data.defaults.clone();
                    if let (Some(base), Some(overrides)) = (
                        config.as_object_mut(),
                        data.config.as_ref().and_then(Value::as_object),
                    ) {
                        for (key, value) in overrides {
                            base.insert(key.clone(), value.clone());
                        }
                    }

                    // Minecraft opens on the focused monitor, so make the
                    // session monitor follow it instead of a stale default.
                    let connected: Vec<&data::MonitorInfo> =
                        data.monitors.iter().filter(|m| !m.disabled).collect();
                    let active = data
                        .monitors
                        .iter()
                        .find(|m| !m.disabled && m.focused)
                        .or_else(|| connected.first().copied());
                    let configured_primary = config
                        .get("primary")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let primary_connected = connected.iter().any(|m| m.name == configured_primary);
                    let single = connected.len() == 1;
                    let mut hint = String::new();
                    if let Some(active) = active {
                        if !saved || !primary_connected {
                            data::set_path(&mut config, "primary", json!(active.name));
                            data::set_path(
                                &mut config,
                                "primaryPosition",
                                json!(format!(
                                    "{}x{}",
                                    active.x.round() as i64,
                                    active.y.round() as i64
                                )),
                            );
                            data::set_path(&mut config, "scale", json!(active.scale));
                            if !saved {
                                data::set_path(
                                    &mut config,
                                    "primaryStartMode",
                                    json!(active.mode.clone()),
                                );
                                data::set_path(
                                    &mut config,
                                    "primaryRestoreMode",
                                    json!(active.mode.clone()),
                                );
                            }
                            hint = if saved {
                                format!(
                                    "Configured monitor was not connected; using the active monitor {}.",
                                    active.name
                                )
                            } else {
                                format!("Using the active monitor {}.", active.name)
                            };
                        } else if single {
                            hint = format!("Only one monitor detected: {}.", active.name);
                        }

                        if !saved {
                            match connected.iter().find(|m| m.name != active.name) {
                                Some(other) => {
                                    data::set_path(&mut config, "secondary", json!(other.name))
                                }
                                None => {
                                    data::set_path(&mut config, "secondary", json!("none"));
                                    data::set_path(&mut config, "alignSecondary", json!(false));
                                    data::set_path(&mut config, "restoreSecondary", json!(false));
                                }
                            }
                        }

                        if single {
                            let secondary = config
                                .get("secondary")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if secondary == active.name {
                                data::set_path(&mut config, "secondary", json!("none"));
                            }
                            data::set_path(&mut config, "alignSecondary", json!(false));
                            data::set_path(&mut config, "restoreSecondary", json!(false));
                        }
                    }

                    self.monitor_config = config;
                    self.sync_monitor_json();
                    self.monitor_editor.form_scale = format!(
                        "{}",
                        self.monitor_config
                            .get("scale")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0)
                    );
                    let layouts = data.layouts.clone().unwrap_or_default();
                    self.monitor_editor.start = outputs_from_layouts(&layouts.start);
                    self.monitor_editor.restore = outputs_from_layouts(&layouts.restore);
                    self.monitor_editor.message = data
                        .error
                        .clone()
                        .filter(|error| !error.is_empty())
                        .unwrap_or_default();
                    if self.monitor_editor.message.is_empty() && !hint.is_empty() {
                        self.monitor_editor.message = hint;
                    }
                    self.monitor_data = Some(data);
                    let selection_valid = self
                        .monitor_editor
                        .selected
                        .as_ref()
                        .map(|selected| {
                            self.monitor_boxes()
                                .iter()
                                .any(|entry| &entry.name == selected)
                        })
                        .unwrap_or(true);
                    if !selection_valid {
                        self.monitor_editor.selected = None;
                    }
                    self.refresh_selected_inputs();
                    Task::none()
                }
                Err(err) => self.fail(format!("monitors: {err}")),
            },
            Message::JarsLoaded(result) => match result {
                Ok(jars) => {
                    self.jars = Some(jars);
                    Task::none()
                }
                Err(err) => self.fail(format!("jars: {err}")),
            },
            Message::DepsLoaded(result) => {
                if let Ok(value) = result {
                    self.deps = Some(value);
                }
                Task::none()
            }
            Message::AudioLoaded(result) => {
                if let Ok(value) = result {
                    if let Some(target) = value.get("target").and_then(Value::as_str) {
                        if self.audio_target.is_empty() {
                            self.audio_target = target.to_string();
                        }
                    }
                    self.audio = Some(value);
                }
                Task::none()
            }
            Message::VersionLoaded(result) => {
                if let Ok(value) = result {
                    self.version = Some(value);
                }
                Task::none()
            }
            Message::LogLoaded(result) => {
                if let Ok(value) = result {
                    let lines = value
                        .get("lines")
                        .and_then(Value::as_array)
                        .map(|lines| {
                            lines
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    self.log = lines;
                }
                Task::none()
            }
            Message::SelectProfile(name) => {
                if name == self.profile {
                    return Task::none();
                }
                self.error.clear();
                self.notice.clear();
                self.switch_profile(name)
            }
            Message::StartSession => {
                self.busy = true;
                self.error.clear();
                self.notice.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::SessionStart {
                        start_tools: Some(true),
                        close_prism: Some(false),
                    },
                    |result| Message::SessionDone {
                        start: true,
                        result,
                    },
                )
            }
            Message::StopSession => {
                self.busy = true;
                self.error.clear();
                self.notice.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::SessionStop {},
                    |result| Message::SessionDone {
                        start: false,
                        result,
                    },
                )
            }
            Message::SessionDone { start, result } => {
                self.busy = false;
                match result {
                    Ok(_) => {
                        self.notice = if start {
                            "Session started.".to_string()
                        } else {
                            "Session stopped.".to_string()
                        };
                        self.error.clear();
                        self.core_tasks()
                    }
                    Err(err) => self.fail(format!(
                        "{} failed: {err}",
                        if start {
                            "Start session"
                        } else {
                            "Stop session"
                        }
                    )),
                }
            }
            Message::SwitchTab(tab) => {
                self.tab = tab;
                match tab {
                    SettingsTab::Monitors => self.monitors_task(),
                    _ => Task::none(),
                }
            }
            Message::SetFloatWindow(value) => {
                self.gui.float_window = value;
                self.gui.save();
                let expected = self.open_window_count();
                std::thread::spawn(move || client::float_current(value, expected));
                self.notice = if value {
                    "Hyprland: hyprmcsr windows are switched to floating.".to_string()
                } else {
                    "Hyprland: hyprmcsr windows are switched to tiling.".to_string()
                };
                Task::none()
            }
            Message::NewProfileName(value) => {
                self.new_profile = value;
                Task::none()
            }
            Message::CreateProfile => {
                let name = self.new_profile.trim().to_string();
                if !is_valid_name(&name) {
                    return self.fail(
                        "Invalid profile name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                if self.profiles.iter().any(|entry| entry.name == name) {
                    return self.fail(format!("Profile “{name}” already exists."));
                }
                self.busy = true;
                self.error.clear();
                rpc_task(
                    None,
                    Request::ProfilesCreate {
                        name: name.clone(),
                        base: None,
                    },
                    move |result| Message::ProfileCreated {
                        name: name.clone(),
                        result,
                    },
                )
            }
            Message::ProfileCreated { name, result } => {
                self.busy = false;
                match result {
                    Ok(_) => {
                        self.new_profile.clear();
                        self.notice = format!("Profile “{name}” created.");
                        let mut task = self.switch_profile(name);
                        task = Task::batch([
                            task,
                            rpc_task(None, Request::ProfilesList {}, Message::ProfilesLoaded),
                        ]);
                        task
                    }
                    Err(err) => self.fail(format!("Create profile failed: {err}")),
                }
            }
            Message::DuplicateName(value) => {
                self.duplicate_name = value;
                Task::none()
            }
            Message::DuplicateProfile => {
                let target = self.duplicate_name.trim().to_string();
                if !is_valid_name(&target) {
                    return self.fail("Invalid target profile name.");
                }
                self.busy = true;
                self.error.clear();
                let from = self.profile.clone();
                let label = format!("Profile copied to “{target}”.");
                rpc_task(
                    None,
                    Request::ProfilesDuplicate { from, to: target },
                    move |result| Message::Done {
                        label: label.clone(),
                        reload: Reload::Settings,
                        result,
                    },
                )
            }
            Message::SetDefaultProfile => {
                self.busy = true;
                self.error.clear();
                rpc_task(
                    None,
                    Request::ProfilesDefault {
                        name: self.profile.clone(),
                    },
                    |result| Message::Done {
                        label: "Default profile updated.".to_string(),
                        reload: Reload::Settings,
                        result,
                    },
                )
            }
            Message::RequestDeleteProfile => {
                self.ask(
                    format!("Delete profile “{}”? This cannot be undone.", self.profile),
                    ConfirmAction::Profile,
                );
                Task::none()
            }
            Message::ConfirmDeleteProfile => {
                self.confirm = None;
                self.busy = true;
                self.error.clear();
                rpc_task(
                    None,
                    Request::ProfilesDelete {
                        name: self.profile.clone(),
                    },
                    |result| Message::Done {
                        label: "Profile deleted.".to_string(),
                        reload: Reload::Settings,
                        result,
                    },
                )
            }
            Message::ConfigBool { path, value } => {
                if let Some(config) = self.config.as_mut() {
                    data::set_path(config, &path, json!(value));
                    self.sync_advanced();
                }
                Task::none()
            }
            Message::ConfigText { path, value } => {
                if let Some(config) = self.config.as_mut() {
                    data::set_path(config, &path, json!(value));
                    self.sync_advanced();
                }
                Task::none()
            }
            Message::LauncherSelected(value) => {
                if let Some(config) = self.config.as_mut() {
                    let backend = if value == "MCSR Launcher" {
                        "mcsr"
                    } else {
                        "prism"
                    };
                    data::set_path(config, "minecraft.launcher", json!(backend));
                    self.sync_advanced();
                }
                Task::none()
            }
            Message::InstanceSelected(value) => {
                let path = if self.launcher_backend() == "mcsr" {
                    "minecraft.mcsrLauncher.instanceId"
                } else {
                    "minecraft.prismLauncher.instanceId"
                };
                if let Some(config) = self.config.as_mut() {
                    if value == "(none)" {
                        data::remove_path(config, path);
                    } else {
                        data::set_path(config, path, json!(value));
                    }
                    self.sync_advanced();
                }
                Task::none()
            }
            Message::SaveProfile => self.save_config("Profile saved."),
            Message::SaveAndRefresh => {
                self.save_config_with("Profile saved; instances reloaded.", Reload::Settings)
            }
            Message::ReloadConfig => self.config_task(),
            Message::ModeName(value) => {
                self.mode_form.name = value;
                Task::none()
            }
            Message::ModeSize(value) => {
                self.mode_form.size = value;
                Task::none()
            }
            Message::ModeSensitivity(value) => {
                self.mode_form.sensitivity = value;
                Task::none()
            }
            Message::ModeHotkey(value) => {
                self.mode_form.hotkey = value;
                Task::none()
            }
            Message::ModeEdit(name) => {
                let config = self.config.as_ref();
                let value = config
                    .and_then(|config| data::get_path(config, "modeSwitch.modes"))
                    .and_then(|modes| modes.get(&name));
                self.mode_form = ModeForm {
                    original: Some(name.clone()),
                    name: name.clone(),
                    size: value
                        .and_then(|value| value.get("size"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    sensitivity: match value.and_then(|value| value.get("sensitivity")) {
                        Some(Value::String(text)) => text.clone(),
                        Some(Value::Number(number)) => number.to_string(),
                        _ => String::new(),
                    },
                    hotkey: self
                        .binds
                        .as_ref()
                        .and_then(|binds| binds.mode_switch.get(&name))
                        .cloned()
                        .unwrap_or_default(),
                };
                Task::none()
            }
            Message::ModeReset => {
                self.mode_form = ModeForm::default();
                Task::none()
            }
            Message::ModeSave => {
                let name = self.mode_form.name.trim().to_string();
                if !is_valid_name(&name) {
                    return self.fail(
                        "Invalid mode name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                let size = self.mode_form.size.trim().to_string();
                if !size.is_empty() && size != "fullscreen" && !is_valid_size(&size) {
                    return self.fail("Invalid size. Use WxH (e.g. 350x750) or fullscreen.");
                }
                let Some(mut config) = self.config.clone() else {
                    return self.fail("Profile is not loaded yet.");
                };
                let original = self.mode_form.original.clone();
                let sensitivity = self.mode_form.sensitivity.trim().to_string();
                let hotkey = self.mode_form.hotkey.trim().to_string();

                if !data::get_path(&config, "modeSwitch.modes").is_some_and(Value::is_object) {
                    data::set_path(&mut config, "modeSwitch.modes", json!({}));
                }
                if !data::get_path(&config, "binds.modeSwitch").is_some_and(Value::is_object) {
                    data::set_path(&mut config, "binds.modeSwitch", json!({}));
                }
                if let Some(original) = &original {
                    if original != &name {
                        data::remove_path(&mut config, &format!("modeSwitch.modes.{original}"));
                        data::remove_path(&mut config, &format!("binds.modeSwitch.{original}"));
                    }
                }
                let mode_path = format!("modeSwitch.modes.{name}");
                let mut mode = data::get_path(&config, &mode_path)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !mode.is_object() {
                    mode = json!({});
                }
                if size.is_empty() {
                    data::remove_path(&mut mode, "size");
                } else {
                    data::set_path(&mut mode, "size", json!(size));
                }
                if sensitivity.is_empty() {
                    data::remove_path(&mut mode, "sensitivity");
                } else if let Ok(number) = sensitivity.parse::<f64>() {
                    data::set_path(&mut mode, "sensitivity", json!(number));
                } else {
                    data::set_path(&mut mode, "sensitivity", json!(sensitivity));
                }
                data::set_path(&mut config, &mode_path, mode);
                if hotkey.is_empty() {
                    data::remove_path(&mut config, &format!("binds.modeSwitch.{name}"));
                } else {
                    data::set_path(
                        &mut config,
                        &format!("binds.modeSwitch.{name}"),
                        json!(hotkey),
                    );
                }
                self.config = Some(config);
                self.sync_advanced();
                self.mode_form = ModeForm::default();
                self.save_config("Mode saved.")
            }
            Message::RequestDeleteMode(name) => {
                self.ask(
                    format!("Delete mode “{name}” and its hotkey?"),
                    ConfirmAction::Mode(name),
                );
                Task::none()
            }
            Message::ConfirmDeleteMode(name) => {
                self.confirm = None;
                let Some(mut config) = self.config.clone() else {
                    return Task::none();
                };
                data::remove_path(&mut config, &format!("modeSwitch.modes.{name}"));
                data::remove_path(&mut config, &format!("binds.modeSwitch.{name}"));
                self.config = Some(config);
                self.sync_advanced();
                if self.mode_form.original.as_deref() == Some(name.as_str()) {
                    self.mode_form = ModeForm::default();
                }
                self.save_config("Mode removed.")
            }
            Message::ToggleKey(value) => {
                self.toggle_key = value;
                Task::none()
            }
            Message::ToggleBindSave => {
                let key = self.toggle_key.trim().to_string();
                if key.is_empty() {
                    return self.fail("Please enter a key combination.");
                }
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::BindsSet {
                        kind: "toggle".to_string(),
                        key,
                        value: None,
                    },
                    |result| Message::Done {
                        label: "Toggle bind saved.".to_string(),
                        reload: Reload::Binds,
                        result,
                    },
                )
            }
            Message::ToggleBindRemove => {
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::BindsRemove {
                        kind: "toggle".to_string(),
                        key: None,
                    },
                    |result| Message::Done {
                        label: "Toggle bind removed.".to_string(),
                        reload: Reload::Binds,
                        result,
                    },
                )
            }
            Message::ProgramName(value) => {
                self.program_form.name = value;
                Task::none()
            }
            Message::ProgramCommand(value) => {
                self.program_form.command = value;
                Task::none()
            }
            Message::ProgramRememberPid(value) => {
                self.program_form.remember_pid = value;
                Task::none()
            }
            Message::ProgramAdd => {
                let command = self.program_form.command.trim().to_string();
                if command.is_empty() {
                    return self.fail("Please enter a command.");
                }
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::ProgramsPreview {
                        command,
                        name: Some(self.program_form.name.trim().to_string()),
                        remember_pid: Some(self.program_form.remember_pid),
                    },
                    Message::ProgramsPreviewed,
                )
            }
            Message::ProgramsPreviewed(result) => match result {
                Ok(value) => {
                    let Some(mut config) = self.config.clone() else {
                        return self.fail("Profile is not loaded yet.");
                    };
                    if !config.get("onStart").is_some_and(Value::is_array) {
                        data::set_path(&mut config, "onStart", json!([]));
                    }
                    if !config.get("onDestroy").is_some_and(Value::is_array) {
                        data::set_path(&mut config, "onDestroy", json!([]));
                    }
                    if let Some(plan) = value.get("onStart") {
                        if let Some(entries) =
                            config.get_mut("onStart").and_then(Value::as_array_mut)
                        {
                            entries.push(plan.clone());
                        }
                    }
                    if let Some(plan) = value.get("onDestroy").filter(|entry| !entry.is_null()) {
                        if let Some(entries) =
                            config.get_mut("onDestroy").and_then(Value::as_array_mut)
                        {
                            entries.push(plan.clone());
                        }
                    }
                    self.config = Some(config);
                    self.sync_advanced();
                    self.program_form = ProgramForm {
                        remember_pid: true,
                        ..ProgramForm::default()
                    };
                    self.save_config("Program added.")
                }
                Err(err) => self.fail(format!("Add program failed: {err}")),
            },
            Message::ProgramRemove(index) => {
                let Some(mut config) = self.config.clone() else {
                    return Task::none();
                };
                let mut removed_pid = None;
                if let Some(entries) = config.get_mut("onStart").and_then(Value::as_array_mut) {
                    if index < entries.len() {
                        let removed = entries.remove(index);
                        let re = Regex::new(r"\$STATE_DIR/([A-Za-z0-9._-]+)\.pid").ok();
                        removed_pid = removed
                            .as_str()
                            .and_then(|text| re.and_then(|re| re.captures(text)))
                            .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()));
                    }
                }
                if let Some(pid) = removed_pid {
                    if let Some(entries) = config.get_mut("onDestroy").and_then(Value::as_array_mut)
                    {
                        entries
                            .retain(|entry| !command_text(entry).contains(&format!("{pid}.pid")));
                    }
                }
                self.config = Some(config);
                self.sync_advanced();
                self.save_config("Program removed.")
            }
            Message::RunJarToggle { name, enabled } => {
                let Some(mut config) = self.config.clone() else {
                    return Task::none();
                };
                if !config.get("onStart").is_some_and(Value::is_array) {
                    data::set_path(&mut config, "onStart", json!([]));
                }
                if let Some(entries) = config.get_mut("onStart").and_then(Value::as_array_mut) {
                    let key = name.to_lowercase();
                    entries.retain(|entry| match run_jar_name(&command_text(entry)) {
                        Some(existing) => existing.to_lowercase() != key,
                        None => true,
                    });
                    if enabled {
                        entries.push(json!(format!("$HYPRMCSR run-jar {name}")));
                    }
                }
                self.config = Some(config);
                self.sync_advanced();
                self.save_config(if enabled {
                    "run-jar program enabled."
                } else {
                    "run-jar program disabled."
                })
            }
            Message::RunJar(name) => {
                self.busy = true;
                self.error.clear();
                self.notice.clear();
                let launch_name = name.clone();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::JarsRun { name, args: None },
                    move |result| Message::RunJarDone {
                        name: launch_name.clone(),
                        result,
                    },
                )
            }
            Message::RunJarDone { name, result } => {
                self.busy = false;
                match result {
                    Ok(value) => {
                        let pid = value.get("pid").and_then(Value::as_u64);
                        self.notice = match pid {
                            Some(pid) => format!("Started {name} (pid {pid})."),
                            None => format!("Started {name}."),
                        };
                        self.error.clear();
                        self.jars_task()
                    }
                    Err(err) => self.fail(format!("Launch {name} failed: {err}")),
                }
            }
            Message::RepoName(value) => {
                self.repo_form.name = value;
                Task::none()
            }
            Message::RepoSlug(value) => {
                self.repo_form.slug = value;
                Task::none()
            }
            Message::RepoSave => {
                let name = self.repo_form.name.trim().to_string();
                let slug = self.repo_form.slug.trim().to_string();
                if !is_valid_name(&name) {
                    return self.fail("Invalid repository name.");
                }
                let slug_ok = Regex::new(r"^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$")
                    .map(|re| re.is_match(&slug))
                    .unwrap_or(false);
                if !slug_ok {
                    return self.fail("Invalid GitHub repository. Expected owner/repo.");
                }
                self.busy = true;
                self.error.clear();
                let original = self.repo_form.original.clone();
                let label = if original.is_some() {
                    format!("Repository “{name}” updated.")
                } else {
                    format!("Repository “{name}” added.")
                };
                let task = match original {
                    Some(original) => rpc_task(
                        Some(self.profile.clone()),
                        Request::RepositoriesUpdate {
                            name: original,
                            repository: slug,
                            new_name: Some(name),
                        },
                        move |result| Message::Done {
                            label: label.clone(),
                            reload: Reload::Jars,
                            result,
                        },
                    ),
                    None => rpc_task(
                        Some(self.profile.clone()),
                        Request::RepositoriesAdd {
                            name,
                            repository: slug,
                        },
                        move |result| Message::Done {
                            label: label.clone(),
                            reload: Reload::Jars,
                            result,
                        },
                    ),
                };
                self.repo_form = RepoForm::default();
                task
            }
            Message::RepoEdit(name) => {
                let slug = self
                    .jars
                    .as_ref()
                    .and_then(|jars| jars.repositories.get(&name))
                    .cloned()
                    .unwrap_or_default();
                self.repo_form = RepoForm {
                    original: Some(name.clone()),
                    name,
                    slug,
                };
                Task::none()
            }
            Message::RepoReset => {
                self.repo_form = RepoForm::default();
                Task::none()
            }
            Message::RequestDeleteRepo(name) => {
                self.ask(
                    format!("Delete repository “{name}”?"),
                    ConfirmAction::Repo(name),
                );
                Task::none()
            }
            Message::ConfirmDeleteRepo(name) => {
                self.confirm = None;
                self.busy = true;
                self.error.clear();
                let label = format!("Repository “{name}” removed.");
                rpc_task(
                    Some(self.profile.clone()),
                    Request::RepositoriesRemove { name },
                    move |result| Message::Done {
                        label: label.clone(),
                        reload: Reload::Jars,
                        result,
                    },
                )
            }
            Message::OpenRepo(slug) => {
                if let Err(err) = client::open_url(&format!("https://github.com/{slug}")) {
                    self.error = err;
                }
                Task::none()
            }
            Message::MonitorEnabled(value) => {
                if !self.monitor_config.is_object() {
                    self.monitor_config = json!({});
                }
                data::set_path(&mut self.monitor_config, "enabled", json!(value));
                self.sync_monitor_json();
                let config = self.monitor_config.clone();
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::MonitorsSet {
                        config: if config.is_null() { None } else { Some(config) },
                    },
                    move |result| Message::Done {
                        label: if value {
                            "Monitors enabled for sessions.".to_string()
                        } else {
                            "Monitors disabled for sessions.".to_string()
                        },
                        reload: Reload::Monitors,
                        result,
                    },
                )
            }
            Message::MonitorSetText { field, value } => {
                if !self.monitor_config.is_object() {
                    self.monitor_config = json!({});
                }
                data::set_path(&mut self.monitor_config, &field, json!(value));
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorSetBool { field, value } => {
                if !self.monitor_config.is_object() {
                    self.monitor_config = json!({});
                }
                data::set_path(&mut self.monitor_config, &field, json!(value));
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorScaleText(value) => {
                self.monitor_editor.form_scale = value.clone();
                if let Ok(scale) = value.trim().parse::<f64>() {
                    if scale.is_finite() && scale > 0.0 {
                        if !self.monitor_config.is_object() {
                            self.monitor_config = json!({});
                        }
                        data::set_path(&mut self.monitor_config, "scale", json!(scale));
                        self.sync_monitor_json();
                    }
                }
                Task::none()
            }
            Message::MonitorAdvancedToggle => {
                self.monitor_editor.advanced = !self.monitor_editor.advanced;
                Task::none()
            }
            Message::MonitorEditorKind(kind) => {
                self.monitor_editor.kind = kind;
                let selection_valid = self
                    .monitor_editor
                    .selected
                    .as_ref()
                    .map(|selected| {
                        self.monitor_boxes()
                            .iter()
                            .any(|entry| &entry.name == selected)
                    })
                    .unwrap_or(true);
                if !selection_valid {
                    self.monitor_editor.selected = None;
                }
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorSelect(name) => {
                self.monitor_editor.selected = Some(name);
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorCanvasDrag { name, position } => {
                self.set_layout_output(&name, |output| {
                    output.position = Some(position);
                });
                self.monitor_editor.selected = Some(name);
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorModeInput(value) => {
                self.monitor_editor.input_mode = value.clone();
                self.edit_selected_output(|output| {
                    output.mode = nonempty(value);
                });
                Task::none()
            }
            Message::MonitorModePick(value) => {
                self.monitor_editor.input_mode = value.clone();
                self.edit_selected_output(|output| {
                    output.mode = nonempty(value);
                });
                Task::none()
            }
            Message::MonitorXInput(value) => {
                self.monitor_editor.input_x = value;
                if let (Ok(x), Ok(y)) = (
                    self.monitor_editor.input_x.trim().parse::<f64>(),
                    self.monitor_editor.input_y.trim().parse::<f64>(),
                ) {
                    self.edit_selected_output(|output| {
                        output.position =
                            Some(format!("{}x{}", x.round() as i64, y.round() as i64));
                    });
                }
                Task::none()
            }
            Message::MonitorYInput(value) => {
                self.monitor_editor.input_y = value;
                if let (Ok(x), Ok(y)) = (
                    self.monitor_editor.input_x.trim().parse::<f64>(),
                    self.monitor_editor.input_y.trim().parse::<f64>(),
                ) {
                    self.edit_selected_output(|output| {
                        output.position =
                            Some(format!("{}x{}", x.round() as i64, y.round() as i64));
                    });
                }
                Task::none()
            }
            Message::MonitorScaleInput(value) => {
                self.monitor_editor.input_scale = value.clone();
                if let Ok(scale) = value.trim().parse::<f64>() {
                    if scale.is_finite() && scale > 0.0 {
                        self.edit_selected_output(|output| output.scale = Some(scale));
                    }
                }
                Task::none()
            }
            Message::MonitorSnap(value) => {
                self.monitor_editor.snap = value;
                Task::none()
            }
            Message::MonitorUseCurrent => {
                let Some(data) = self.monitor_data.as_ref() else {
                    return self.fail("No monitors detected to capture.");
                };
                let outputs: std::collections::BTreeMap<String, EditorOutput> = data
                    .monitors
                    .iter()
                    .map(|monitor| {
                        (
                            monitor.name.clone(),
                            EditorOutput {
                                mode: nonempty(monitor.mode.clone()),
                                position: Some(format!(
                                    "{}x{}",
                                    monitor.x.round() as i64,
                                    monitor.y.round() as i64
                                )),
                                scale: Some(monitor.scale),
                            },
                        )
                    })
                    .collect();
                if outputs.is_empty() {
                    return self.fail("No monitors detected to capture.");
                }
                self.monitor_editor.selected = outputs.keys().next().cloned();
                match self.monitor_editor.kind {
                    LayoutKind::Start => self.monitor_editor.start = outputs,
                    LayoutKind::Restore => self.monitor_editor.restore = outputs,
                }
                self.monitor_editor.message =
                    "Captured the current monitor positions. Save or apply to use them."
                        .to_string();
                self.sync_monitor_layouts();
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorResetLayout => {
                self.monitor_editor.start.clear();
                self.monitor_editor.restore.clear();
                data::remove_path(&mut self.monitor_config, "startLayout");
                data::remove_path(&mut self.monitor_config, "restoreLayout");
                self.sync_monitor_json();
                self.refresh_selected_inputs();
                self.monitor_editor.message =
                    "Layout reset in the editor. Save to write the automatic layout.".to_string();
                Task::none()
            }
            Message::MonitorJsonAction(action) => {
                self.monitor_json.perform(action);
                Task::none()
            }
            Message::MonitorJsonApply => {
                match serde_json::from_str::<Value>(&self.monitor_json.text()) {
                    Ok(value) if value.is_object() => {
                        self.monitor_config = value;
                        self.monitor_editor.start =
                            outputs_from_config(&self.monitor_config, "startLayout");
                        self.monitor_editor.restore =
                            outputs_from_config(&self.monitor_config, "restoreLayout");
                        self.monitor_editor.message =
                            "JSON applied in the editor. Save to write it to the profile."
                                .to_string();
                        self.refresh_selected_inputs();
                    }
                    _ => {
                        self.monitor_editor.message =
                            "Invalid JSON: expected an object.".to_string();
                    }
                }
                Task::none()
            }
            Message::MonitorsSave => self.save_monitors_task("Monitor configuration saved."),
            Message::MonitorsApply => {
                if !self.monitor_config.is_object() {
                    return self.fail("Monitor configuration is not loaded.");
                }
                let config = self.monitor_config.clone();
                let profile = self.profile.clone();
                self.busy = true;
                self.error.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || -> RpcResult {
                            client::call::<Value>(
                                Some(profile.as_str()),
                                Request::MonitorsSet {
                                    config: if config.is_null() { None } else { Some(config) },
                                },
                            )?;
                            client::call::<Value>(Some(profile.as_str()), Request::MonitorsApply {})
                        })
                        .await
                        .unwrap_or_else(|err| Err(format!("worker failed: {err}")))
                    },
                    |result| Message::Done {
                        label: "Monitor layout applied.".to_string(),
                        reload: Reload::Monitors,
                        result,
                    },
                )
            }
            Message::MonitorsRestore => {
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::MonitorsRestore {},
                    |result| Message::Done {
                        label: "Monitor layout restored.".to_string(),
                        reload: Reload::Monitors,
                        result,
                    },
                )
            }
            Message::AdvancedAction(action) => {
                self.advanced_json.perform(action);
                Task::none()
            }
            Message::AdvancedValidate => {
                match serde_json::from_str::<Value>(&self.advanced_json.text()) {
                    Ok(value) => {
                        self.busy = true;
                        rpc_task(
                            Some(self.profile.clone()),
                            Request::ConfigValidateValue { value },
                            Message::ValidateDone,
                        )
                    }
                    Err(err) => self.fail(format!("Invalid JSON: {err}")),
                }
            }
            Message::ValidateDone(result) => {
                self.busy = false;
                match result {
                    Ok(value) => {
                        let valid = value.get("valid").and_then(Value::as_bool).unwrap_or(false);
                        if valid {
                            let warnings = value
                                .get("warnings")
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                })
                                .unwrap_or_default();
                            self.notice = if warnings.is_empty() {
                                "JSON is valid.".to_string()
                            } else {
                                format!("JSON is valid · {warnings}")
                            };
                            self.error.clear();
                        } else {
                            let errors = value
                                .get("errors")
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                })
                                .unwrap_or_default();
                            self.error = format!("Invalid: {errors}");
                        }
                    }
                    Err(err) => self.error = format!("Validate failed: {err}"),
                }
                Task::none()
            }
            Message::AdvancedSave => {
                match serde_json::from_str::<Value>(&self.advanced_json.text()) {
                    Ok(mut value) => {
                        data::ensure_profile_shape(&mut value);
                        self.config = Some(value);
                        self.save_config("Profile JSON saved.")
                    }
                    Err(err) => self.fail(format!("Invalid JSON: {err}")),
                }
            }
            Message::AdvancedReload => {
                self.sync_advanced();
                self.config_task()
            }
            Message::AudioTarget(value) => {
                self.audio_target = value;
                Task::none()
            }
            Message::AudioEnable => {
                let target = self.audio_target.trim().to_string();
                let target = if target.is_empty() {
                    None
                } else {
                    Some(target)
                };
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::AudioEnable { target },
                    |result| Message::Done {
                        label: "Audio splitter enabled.".to_string(),
                        reload: Reload::Audio,
                        result,
                    },
                )
            }
            Message::AudioDisable => {
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::AudioDisable {},
                    |result| Message::Done {
                        label: "Audio splitter disabled.".to_string(),
                        reload: Reload::Audio,
                        result,
                    },
                )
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
                let Some(mut config) = self.config.clone() else {
                    return Task::none();
                };
                if !config.get("onDestroy").is_some_and(Value::is_array) {
                    data::set_path(&mut config, "onDestroy", json!([]));
                }
                if let Some(entries) = config.get_mut("onDestroy").and_then(Value::as_array_mut) {
                    entries.retain(|entry| {
                        let text = command_text(entry);
                        !(text.contains("delete-old-worlds")
                            && (text.contains("$HYPRMCSR")
                                || text.to_lowercase().contains("hyprmcsr")))
                    });
                    if self.world_cleanup_enabled {
                        entries.push(json!(self.world_cleanup_command()));
                    }
                }
                self.config = Some(config);
                self.sync_advanced();
                self.save_config("World cleanup settings saved.")
            }
            Message::RequestDeleteWorlds => {
                let regex = if self.world_regex.trim().is_empty() {
                    ".*".to_string()
                } else {
                    self.world_regex.trim().to_string()
                };
                self.ask(
                    format!("Delete old worlds matching “{regex}” now? This cannot be undone."),
                    ConfirmAction::Worlds,
                );
                Task::none()
            }
            Message::ConfirmDeleteWorlds => {
                self.confirm = None;
                let keep = self.world_keep.trim().parse::<u64>().unwrap_or(0);
                self.busy = true;
                self.error.clear();
                rpc_task(
                    Some(self.profile.clone()),
                    Request::WorldsDelete {
                        regex: self.world_regex.trim().to_string(),
                        keep: keep as u32,
                        minecraft_root: None,
                    },
                    |result| Message::Done {
                        label: "Old worlds deleted.".to_string(),
                        reload: Reload::None,
                        result,
                    },
                )
            }
            Message::Done {
                label,
                reload,
                result,
            } => {
                self.busy = false;
                match result {
                    Ok(_) => {
                        self.notice = label;
                        self.error.clear();
                        self.reload_for(reload)
                    }
                    Err(err) => self.fail(format!("{label} failed: {err}")),
                }
            }
            Message::ConfirmCancel => {
                self.confirm = None;
                Task::none()
            }
        }
    }
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(520.0, 660.0),
        min_size: Some(iced::Size::new(480.0, 620.0)),
        resizable: true,
        decorations: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

fn settings_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(980.0, 760.0),
        min_size: Some(iced::Size::new(760.0, 620.0)),
        resizable: true,
        decorations: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

// Keep `style` referenced from this module so helper types stay ergonomic.
#[allow(dead_code)]
fn _style_anchor() -> iced::Color {
    style::accent()
}
