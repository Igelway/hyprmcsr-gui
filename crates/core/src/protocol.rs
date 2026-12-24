use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::audio::AudioStatus;
use crate::config::{Monitors, Profile, ProfileColor};
use crate::deps::DependencyReport;
use crate::kanata::{KanataState, Setup};
use crate::monitors::Layouts;
use crate::programs::ProgramPlan;
pub use crate::version::VersionInfo;

/// Optional request parameters are best-effort: a value of the wrong type is
/// treated as absent, matching the old daemon. Required parameters still fail
/// the typed deserialization and become `invalid params`.
fn lenient_option<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(serde_json::from_value(value).ok())
}

/// One JSON-RPC request from a client to the per-profile daemon.
///
/// The wire format stays a JSON object with `method` and `params`, so the
/// socket remains debuggable with ordinary tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all_fields = "camelCase")]
pub enum Request {
    #[serde(rename = "version")]
    Version {},
    #[serde(rename = "daemon.status")]
    DaemonStatus {},
    #[serde(rename = "daemon.stop")]
    DaemonStop {},
    #[serde(rename = "status")]
    Status {},
    #[serde(rename = "profiles.list")]
    ProfilesList {},
    #[serde(rename = "profiles.get")]
    ProfilesGet { name: String },
    #[serde(rename = "profiles.create")]
    ProfilesCreate {
        name: String,
        #[serde(default, deserialize_with = "lenient_option")]
        base: Option<String>,
    },
    #[serde(rename = "profiles.duplicate")]
    ProfilesDuplicate { from: String, to: String },
    #[serde(rename = "profiles.delete")]
    ProfilesDelete { name: String },
    #[serde(rename = "profiles.default")]
    ProfilesDefault { name: String },
    #[serde(rename = "config.validate")]
    ConfigValidate {
        #[serde(default, deserialize_with = "lenient_option")]
        name: Option<String>,
    },
    #[serde(rename = "config.validateValue")]
    ConfigValidateValue { value: Value },
    #[serde(rename = "config.get")]
    ConfigGet {
        #[serde(default, deserialize_with = "lenient_option")]
        name: Option<String>,
        #[serde(default, deserialize_with = "lenient_option")]
        path: Option<String>,
    },
    #[serde(rename = "config.set")]
    ConfigSet {
        path: String,
        value: Value,
        #[serde(default, deserialize_with = "lenient_option")]
        name: Option<String>,
    },
    #[serde(rename = "config.replace")]
    ConfigReplace {
        value: Value,
        #[serde(default, deserialize_with = "lenient_option")]
        name: Option<String>,
    },
    #[serde(rename = "instances.list")]
    InstancesList {},
    #[serde(rename = "deps.check")]
    DepsCheck {},
    #[serde(rename = "session.start")]
    SessionStart {
        #[serde(default, deserialize_with = "lenient_option")]
        start_tools: Option<bool>,
        #[serde(default, deserialize_with = "lenient_option")]
        close_prism: Option<bool>,
    },
    #[serde(rename = "session.stop")]
    SessionStop {},
    #[serde(rename = "session.lease")]
    SessionLease {},
    #[serde(rename = "session.status")]
    SessionStatus {},
    /// Launches only Minecraft for the current running session.
    #[serde(rename = "minecraft.launch")]
    MinecraftLaunch {},
    #[serde(rename = "binds.list")]
    BindsList {},
    #[serde(rename = "binds.set")]
    BindsSet {
        kind: String,
        key: String,
        #[serde(default, deserialize_with = "lenient_option")]
        value: Option<Value>,
    },
    #[serde(rename = "binds.remove")]
    BindsRemove {
        kind: String,
        #[serde(default, deserialize_with = "lenient_option")]
        key: Option<String>,
    },
    #[serde(rename = "binds.toggle")]
    BindsToggle {
        #[serde(default, deserialize_with = "lenient_option")]
        enabled: Option<bool>,
    },
    #[serde(rename = "binds.custom")]
    BindsCustom { key: String },
    #[serde(rename = "mode.get")]
    ModeGet {},
    #[serde(rename = "mode.set")]
    ModeSet {
        mode: String,
        #[serde(default, deserialize_with = "lenient_option")]
        force: Option<bool>,
    },
    #[serde(rename = "mode.apply")]
    ModeApply { mode: String },
    #[serde(rename = "state.get")]
    StateGet {},
    #[serde(rename = "state.watch")]
    StateWatch {},
    #[serde(rename = "events.subscribe")]
    EventsSubscribe {},
    #[serde(rename = "observer.start")]
    ObserverStart {},
    #[serde(rename = "observer.stop")]
    ObserverStop {},
    #[serde(rename = "monitors.get")]
    MonitorsGet {},
    #[serde(rename = "monitors.set")]
    MonitorsSet {
        #[serde(default, deserialize_with = "lenient_option")]
        config: Option<Value>,
    },
    #[serde(rename = "monitors.apply")]
    MonitorsApply {},
    #[serde(rename = "monitors.restore")]
    MonitorsRestore {},
    #[serde(rename = "programs.preview")]
    ProgramsPreview {
        command: String,
        #[serde(default, deserialize_with = "lenient_option")]
        name: Option<String>,
        #[serde(default, deserialize_with = "lenient_option")]
        remember_pid: Option<bool>,
    },
    #[serde(rename = "kanata.status")]
    KanataStatus {},
    #[serde(rename = "kanata.validate")]
    KanataValidate { setup: Setup },
    #[serde(rename = "kanata.apply")]
    KanataApply {
        setup: Setup,
        #[serde(default, deserialize_with = "lenient_option")]
        config_hash: Option<String>,
    },
    #[serde(rename = "kanata.disable")]
    KanataDisable {},
    #[serde(rename = "kanata.export")]
    KanataExport { path: String, setup: Setup },
    #[serde(rename = "kanata.setEnabled")]
    KanataSetEnabled { enabled: bool },
    #[serde(rename = "kanata.setExecutable")]
    KanataSetExecutable { path: String },
    #[serde(rename = "kanata.stop")]
    KanataStop {},
    #[serde(rename = "kanata.import")]
    KanataImport { path: String },
    #[serde(rename = "repositories.add")]
    RepositoriesAdd { name: String, repository: String },
    #[serde(rename = "repositories.update")]
    RepositoriesUpdate {
        name: String,
        repository: String,
        #[serde(default, deserialize_with = "lenient_option")]
        new_name: Option<String>,
    },
    #[serde(rename = "repositories.remove")]
    RepositoriesRemove { name: String },
    #[serde(rename = "jars.list")]
    JarsList {},
    #[serde(rename = "jars.run")]
    JarsRun {
        name: String,
        #[serde(default, deserialize_with = "lenient_option")]
        args: Option<Vec<String>>,
    },
    #[serde(rename = "audio.status")]
    AudioStatus {},
    #[serde(rename = "audio.enable")]
    AudioEnable {
        #[serde(default, deserialize_with = "lenient_option")]
        target: Option<String>,
    },
    #[serde(rename = "audio.disable")]
    AudioDisable {},
    #[serde(rename = "wrapper.configure")]
    WrapperConfigure {
        #[serde(default, deserialize_with = "lenient_option")]
        close_if_running: Option<bool>,
    },
    #[serde(rename = "worlds.delete")]
    WorldsDelete {
        regex: String,
        keep: u32,
        #[serde(default, deserialize_with = "lenient_option")]
        minecraft_root: Option<String>,
    },
    #[serde(rename = "log.tail")]
    LogTail {
        file: String,
        #[serde(default, deserialize_with = "lenient_option")]
        lines: Option<u32>,
    },
    /// Wire-only marker for an unknown `method` tag. It is never dispatched:
    /// the transport turns it into JSON-RPC `-32601` before calling `dispatch`.
    #[serde(other)]
    Unknown,
}

/// Session lifecycle state. The serde names are the wire strings the daemon has
/// always emitted, so the public shape is unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    #[default]
    Stopped,
    Starting,
    Running,
    Stopping,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionStatus::Stopped => "stopped",
            SessionStatus::Starting => "starting",
            SessionStatus::Running => "running",
            SessionStatus::Stopping => "stopping",
        }
    }
}

impl std::fmt::Display for SessionStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    #[serde(default)]
    pub status: SessionStatus,
    #[serde(default)]
    pub started_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub valid: bool,
    /// Optional identity colour from the profile file, so the main window can
    /// tint the Start-session button without loading the whole config.
    #[serde(default)]
    pub color: Option<ProfileColor>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profiles {
    #[serde(default)]
    pub profiles: Vec<ProfileEntry>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveState {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub world: Option<String>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub pause: Option<bool>,
    #[serde(default)]
    pub legacy: Option<String>,
    #[serde(default)]
    pub wall_lock_active: bool,
    #[serde(default)]
    pub modified_ms: Option<u64>,
}

impl LiveState {
    pub fn source_label(&self) -> &str {
        match self.source.as_deref() {
            Some("wall") => "Wall",
            Some("in-world") | Some("inworld") => "In world",
            Some("loading") => "Loading",
            Some("menu") => "Menu",
            Some("none") | None | Some("") => "Unknown",
            Some(other) => other,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub exists: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserverInfo {
    #[serde(default)]
    pub observing: bool,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub session: SessionInfo,
    #[serde(default)]
    pub live_state: LiveState,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub available_modes: Vec<String>,
    #[serde(default)]
    pub binds_enabled: bool,
    #[serde(default)]
    pub kanata: KanataState,
    #[serde(default)]
    pub window: WindowInfo,
    #[serde(default)]
    pub minecraft_root: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
    /// Whether the current profile has enough launcher configuration for the
    /// dedicated `minecraft.launch` action.
    #[serde(default)]
    pub minecraft_launchable: bool,
    #[serde(default)]
    pub observer: ObserverInfo,
    #[serde(default)]
    pub wall_lock_ms: u64,
}

impl Status {
    pub fn running(&self) -> bool {
        self.session.status == SessionStatus::Running
    }

    pub fn session_label(&self) -> &'static str {
        match self.session.status {
            SessionStatus::Stopped => "Stopped",
            SessionStatus::Starting => "Starting",
            SessionStatus::Running => "Running",
            SessionStatus::Stopping => "Stopping",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonStatus {
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub socket: String,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub uptime_ms: u64,
    #[serde(default)]
    pub observing: bool,
    #[serde(default)]
    pub session: SessionInfo,
    #[serde(default)]
    pub lease: bool,
    #[serde(default)]
    pub protocol: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDetail {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    pub config: Profile,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilePath {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedProfile {
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultProfile {
    #[serde(default)]
    pub default: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidateReport {
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindRefresh {
    #[serde(default)]
    pub refreshed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigValue {
    #[serde(default)]
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<BindRefresh>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub minecraft_root: String,
    #[serde(default)]
    pub has_hermes: bool,
    #[serde(default)]
    pub has_instance_cfg: bool,
}

impl InstanceEntry {
    pub fn label(&self) -> String {
        if self.name.is_empty() || self.name == self.id {
            self.id.clone()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instances {
    #[serde(default)]
    pub launcher: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub flatpak: bool,
    #[serde(default)]
    pub instances: Vec<InstanceEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStartReport {
    #[serde(default)]
    pub session: SessionInfo,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub binds_applied: usize,
    #[serde(default)]
    pub binds_errors: Vec<String>,
    #[serde(default)]
    pub wrapper_updated: usize,
    #[serde(default)]
    pub autolaunch: Option<String>,
    #[serde(default)]
    pub observe_state: bool,
    #[serde(default)]
    pub monitors_applied: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kanata_config_hash: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStopReport {
    #[serde(default)]
    pub session: SessionInfo,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub binds_removed: usize,
    #[serde(default)]
    pub monitors_restored: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusReport {
    #[serde(default)]
    pub session: SessionInfo,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MinecraftLaunchReport {
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaseReport {
    #[serde(default)]
    pub leased: bool,
    #[serde(default)]
    pub owner: u64,
    #[serde(default)]
    pub session: SessionInfo,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binds {
    #[serde(default)]
    pub toggle_binds: Option<String>,
    #[serde(default)]
    pub mode_switch: BTreeMap<String, String>,
    #[serde(default)]
    pub custom: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<BindRefresh>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindsToggleReport {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub changed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindsCustomReport {
    #[serde(default)]
    pub ran: bool,
    #[serde(default)]
    pub key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeGetReport {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub available: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeSetReport {
    #[serde(default)]
    pub previous: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub changed: bool,
    #[serde(default)]
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeApplyReport {
    #[serde(default)]
    pub applied: bool,
    #[serde(default)]
    pub previous: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub changed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateGetReport {
    #[serde(default)]
    pub live_state: LiveState,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub raw: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribedReport {
    #[serde(default)]
    pub subscribed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserverReport {
    #[serde(default)]
    pub observing: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub scale: f64,
    #[serde(default)]
    pub refresh_rate: f64,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub available_modes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorData {
    #[serde(default)]
    pub config: Option<Value>,
    #[serde(default)]
    pub defaults: Value,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub layouts: Option<Layouts>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorsSetReport {
    #[serde(default)]
    pub config: Option<Monitors>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoriesReport {
    #[serde(default)]
    pub repositories: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JarsInfo {
    #[serde(default)]
    pub repositories: BTreeMap<String, String>,
    #[serde(default)]
    pub installed: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JarsRunReport {
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub jar: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrapperReport {
    #[serde(default)]
    pub updated: Value,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldsDeleteReport {
    #[serde(default)]
    pub deleted: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogTailReport {
    #[serde(default)]
    pub lines: Vec<String>,
}

/// Responses that carry an existing core type unchanged.
pub type VersionReport = VersionInfo;
pub type DependencyCheckReport = DependencyReport;
pub type AudioStatusReport = AudioStatus;
pub type ProgramsPreviewReport = ProgramPlan;
pub type KanataStatusReport = crate::kanata::StatusReport;
pub type KanataCheckReport = crate::kanata::CheckReport;
pub type KanataApplyReport = crate::kanata::ApplyReport;
pub type KanataDisableReport = crate::kanata::DisableReport;
pub type KanataExportReport = crate::kanata::ExportReport;
pub type KanataImportReport = crate::kanata::ImportReport;
pub type KanataEnabledReport = crate::kanata::EnabledReport;
pub type KanataExecutableReport = crate::kanata::ExecutableReport;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_params_of_wrong_type_are_ignored() {
        let request: Request = serde_json::from_value(serde_json::json!({
            "method": "binds.toggle",
            "params": { "enabled": "yes" }
        }))
        .expect("request with lenient optional param");
        match request {
            Request::BindsToggle { enabled } => assert_eq!(enabled, None),
            other => panic!("unexpected request: {other:?}"),
        }
    }

    #[test]
    fn minecraft_launch_has_a_dedicated_request_and_report() {
        let request: Request = serde_json::from_value(serde_json::json!({
            "method": "minecraft.launch",
            "params": {}
        }))
        .expect("minecraft.launch request");
        assert!(matches!(request, Request::MinecraftLaunch {}));

        let report = round_trip(&MinecraftLaunchReport {
            instance_id: "1.16.1".into(),
            warnings: vec!["fallback".into()],
        });
        assert_eq!(report["instanceId"], "1.16.1");
        assert_eq!(report["warnings"][0], "fallback");
    }

    #[test]
    fn start_minecraft_preserves_window_exists_on_the_wire() {
        let without_exists: WindowInfo = serde_json::from_value(serde_json::json!({
            "address": "0x1"
        }))
        .expect("older status without exists");
        assert_eq!(without_exists.exists, None);

        let value = serde_json::to_value(Status {
            minecraft_launchable: true,
            window: WindowInfo {
                address: Some("0x1".into()),
                exists: Some(true),
            },
            ..Status::default()
        })
        .expect("status json");
        assert_eq!(value["window"]["exists"], true);
        assert_eq!(value["minecraftLaunchable"], true);
    }

    #[test]
    fn unknown_method_tag_selects_the_marker() {
        let request: Request = serde_json::from_value(serde_json::json!({
            "method": "does.not.exist"
        }))
        .expect("unknown tag is captured");
        assert!(matches!(request, Request::Unknown));
    }

    #[test]
    fn kanata_apply_types_its_remap_list() {
        let request: Request = serde_json::from_value(serde_json::json!({
            "method": "kanata.apply",
            "params": {
                "setup": {
                    "toggleKey": "f8",
                    "remaps": [{ "source": "caps", "target": "ret" }]
                }
            }
        }))
        .expect("kanata.apply request");
        match request {
            Request::KanataApply { setup, config_hash } => {
                assert_eq!(setup.toggle_key, "f8");
                assert_eq!(setup.remaps.len(), 1);
                assert_eq!(setup.remaps[0].source, "caps");
                assert_eq!(setup.remaps[0].target, "ret");
                assert_eq!(config_hash, None);
            }
            other => panic!("unexpected request: {other:?}"),
        }

        let with_hash: Request = serde_json::from_value(serde_json::json!({
            "method": "kanata.apply",
            "params": {
                "setup": {
                    "toggleKey": "f8",
                    "remaps": [{ "source": "caps", "target": "ret" }]
                },
                "configHash": "abc123"
            }
        }))
        .expect("kanata.apply request with baseline hash");
        match with_hash {
            Request::KanataApply { config_hash, .. } => {
                assert_eq!(config_hash.as_deref(), Some("abc123"));
            }
            other => panic!("unexpected request: {other:?}"),
        }

        let apply_report = round_trip(&crate::kanata::ApplyReport {
            config_path: "/tmp/hyprmcsr.kbd".into(),
            config_hash: "def456".into(),
            ..Default::default()
        });
        assert_eq!(apply_report["configHash"], "def456");

        let status_report = round_trip(&crate::kanata::StatusReport {
            config_hash: Some("abc123".into()),
            ..Default::default()
        });
        assert_eq!(status_report["configHash"], "abc123");
    }

    #[test]
    fn status_carries_compact_kanata_state_and_tolerates_old_payloads() {
        let value = serde_json::to_value(Status {
            binds_enabled: true,
            kanata: crate::kanata::KanataState {
                configured: true,
                enabled: true,
                applied: true,
            },
            ..Status::default()
        })
        .expect("status json");
        assert_eq!(value["bindsEnabled"], true);
        assert_eq!(value["kanata"]["configured"], true);
        assert_eq!(value["kanata"]["enabled"], true);
        assert_eq!(value["kanata"]["applied"], true);

        let legacy: Status = serde_json::from_value(serde_json::json!({
            "profile": "test",
            "session": { "status": "running" },
            "bindsEnabled": false
        }))
        .expect("older status without kanata state");
        assert!(!legacy.kanata.configured);
        assert!(!legacy.kanata.enabled);
        assert!(!legacy.kanata.applied);
    }

    #[test]
    fn live_state_serialises_legacy_fields() {
        let value = serde_json::to_value(LiveState {
            legacy: Some("wall\n".to_string()),
            wall_lock_active: true,
            modified_ms: Some(42),
            ..LiveState::default()
        })
        .expect("live state json");
        assert_eq!(value["legacy"], "wall\n");
        assert_eq!(value["wallLockActive"], true);
        assert_eq!(value["modifiedMs"], 42);
    }

    fn round_trip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> Value {
        let wire = serde_json::to_value(value).expect("serialize report");
        let decoded: T = serde_json::from_value(wire.clone()).expect("deserialize report");
        assert_eq!(
            serde_json::to_value(decoded).expect("reserialize report"),
            wire,
            "report did not round-trip"
        );
        wire
    }

    #[test]
    fn session_status_keeps_the_wire_strings() {
        for (status, wire) in [
            (SessionStatus::Stopped, "stopped"),
            (SessionStatus::Starting, "starting"),
            (SessionStatus::Running, "running"),
            (SessionStatus::Stopping, "stopping"),
        ] {
            assert_eq!(
                serde_json::to_value(status).unwrap(),
                Value::String(wire.into())
            );
            let decoded: SessionStatus =
                serde_json::from_value(Value::String(wire.into())).unwrap();
            assert_eq!(decoded, status);
            assert_eq!(status.as_str(), wire);
        }
        assert_eq!(SessionStatus::default(), SessionStatus::Stopped);
    }

    #[test]
    fn session_reports_round_trip() {
        let session = SessionInfo {
            status: SessionStatus::Running,
            started_ms: Some(1234),
        };
        assert_eq!(round_trip(&session)["status"], "running");

        let info = round_trip(&LeaseReport {
            leased: true,
            owner: 7,
            session: session.clone(),
        });
        assert_eq!(info["leased"], true);
        assert_eq!(info["session"]["status"], "running");

        let start = round_trip(&SessionStartReport {
            session: session.clone(),
            warnings: vec!["warn".into()],
            binds_applied: 3,
            binds_errors: Vec::new(),
            wrapper_updated: 1,
            autolaunch: Some("prism".into()),
            observe_state: true,
            monitors_applied: 2,
            kanata_config_hash: Some("abc".into()),
        });
        assert_eq!(start["bindsApplied"], 3);
        assert_eq!(start["autolaunch"], "prism");

        let stop = round_trip(&SessionStopReport {
            session: SessionInfo::default(),
            warnings: Vec::new(),
            binds_removed: 3,
            monitors_restored: 2,
        });
        assert_eq!(stop["session"]["status"], "stopped");
        assert_eq!(stop["monitorsRestored"], 2);

        let status = round_trip(&SessionStatusReport {
            session: session.clone(),
        });
        assert_eq!(status["session"]["status"], "running");
    }

    #[test]
    fn daemon_mode_bind_and_state_reports_round_trip() {
        let daemon = round_trip(&DaemonStatus {
            pid: 1,
            profile: "p".into(),
            socket: "/tmp/s".into(),
            started_ms: 10,
            uptime_ms: 20,
            observing: true,
            session: SessionInfo {
                status: SessionStatus::Running,
                started_ms: Some(11),
            },
            lease: true,
            protocol: 1,
        });
        assert_eq!(daemon["session"]["status"], "running");
        assert_eq!(daemon["protocol"], 1);

        let mode = round_trip(&ModeGetReport {
            mode: "tall".into(),
            available: vec!["normal".into(), "tall".into()],
        });
        assert_eq!(mode["mode"], "tall");

        let set = round_trip(&ModeSetReport {
            previous: "normal".into(),
            mode: "tall".into(),
            changed: true,
            blocked: None,
        });
        assert_eq!(set["blocked"], Value::Null);

        let apply = round_trip(&ModeApplyReport {
            applied: true,
            previous: "normal".into(),
            mode: "tall".into(),
            changed: true,
        });
        assert_eq!(apply["applied"], true);

        let toggle = round_trip(&BindsToggleReport {
            enabled: true,
            changed: true,
        });
        assert_eq!(toggle["enabled"], true);
        let custom = round_trip(&BindsCustomReport {
            ran: true,
            key: ",F1".into(),
        });
        assert_eq!(custom["key"], ",F1");

        let subscribed = round_trip(&SubscribedReport { subscribed: true });
        assert_eq!(subscribed["subscribed"], true);
        let observer = round_trip(&ObserverReport { observing: false });
        assert_eq!(observer["observing"], false);
    }

    #[test]
    fn config_and_worlds_reports_round_trip() {
        let config = round_trip(&ConfigValue {
            value: serde_json::json!({ "enabled": true }),
            refresh: None,
        });
        assert_eq!(config["value"]["enabled"], true);
        assert!(config.get("refresh").is_none());

        let worlds = round_trip(&WorldsDeleteReport {
            deleted: vec!["old".into()],
        });
        assert_eq!(worlds["deleted"][0], "old");
    }
}
