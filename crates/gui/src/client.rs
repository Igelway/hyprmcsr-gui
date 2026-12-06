use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize};

use hyprmcsr_core::client::ClientError;

/// A cloneable error carried through iced messages. It keeps the structured
/// RPC fields (method/code/kind) so the UI can show a short human message and
/// put the raw text behind a "Details" affordance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallError {
    pub message: String,
    pub method: Option<String>,
    pub code: Option<i32>,
    pub kind: Option<String>,
}

impl CallError {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            method: None,
            code: None,
            kind: None,
        }
    }

    /// Short, user-facing text. The daemon's message is already written for
    /// humans; the method/code/kind stay in [`Self::details`].
    pub fn summary(&self) -> String {
        if self.message.is_empty() {
            return self
                .kind
                .clone()
                .unwrap_or_else(|| "unknown error".to_string());
        }
        self.message.clone()
    }

    pub fn details(&self) -> String {
        let mut lines = Vec::new();
        if let Some(method) = &self.method {
            lines.push(format!("method: {method}"));
        }
        if let Some(code) = self.code {
            lines.push(format!("code: {code}"));
        }
        if let Some(kind) = &self.kind {
            lines.push(format!("kind: {kind}"));
        }
        lines.push(format!("message: {}", self.message));
        lines.join("\n")
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

impl From<ClientError> for CallError {
    fn from(err: ClientError) -> Self {
        match err {
            ClientError::Rpc {
                method,
                code,
                message,
                kind,
            } => Self {
                message,
                method: Some(method),
                code: Some(code),
                kind,
            },
            other => Self::message(other.to_string()),
        }
    }
}

impl From<String> for CallError {
    fn from(message: String) -> Self {
        Self::message(message)
    }
}

/// Marker used by RPCs whose reply body is not used. It accepts any JSON value,
/// so the shared task can ignore the payload without falling back to `Value`.
pub struct Ignored;

impl<'de> Deserialize<'de> for Ignored {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        IgnoredAny::deserialize(deserializer)?;
        Ok(Ignored)
    }
}

use hyprmcsr_core::paths::{Env, Paths};
use hyprmcsr_core::protocol::Request;
use hyprmcsr_core::version::VersionInfo;

/// Profiles whose daemon this GUI process started. Used to stop them when the
/// window closes, while leaving daemons that another client started untouched.
static STARTED_DAEMONS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Calls a daemon RPC for the given profile, starting the per-profile daemon
/// through the `hyprmcsr` CLI when the socket is not answering yet.
pub fn call<T: DeserializeOwned>(profile: Option<&str>, request: Request) -> Result<T, CallError> {
    let mut env = Env::from_process();
    if let Some(profile) = profile {
        env.profile = Some(profile.to_string());
    }
    let paths = Paths::discover(None, env).map_err(|err| CallError::message(err.to_string()))?;
    let socket = paths.socket_path();
    if !hyprmcsr_core::client::is_running(&socket) {
        let exe = find_cli_binary().map_err(CallError::message)?;
        hyprmcsr_core::client::ensure_daemon_with(&exe, &paths, Duration::from_secs(12))
            .map_err(|err| CallError::message(err.to_string()))?;
        if hyprmcsr_core::client::is_running(&socket) {
            STARTED_DAEMONS
                .lock()
                .unwrap()
                .insert(paths.profile.clone());
        }
    }
    hyprmcsr_core::client::request(&socket, &request, Duration::from_secs(120))
        .map_err(CallError::from)
}

/// Stops every daemon this GUI process started. Called on shutdown so no
/// per-profile daemon is left behind once the window is closed. Daemons started
/// by another client are not tracked and keep running.
pub fn stop_started_daemons() {
    let profiles = {
        let mut started = STARTED_DAEMONS.lock().unwrap();
        started.drain().collect::<Vec<_>>()
    };
    for profile in profiles {
        stop_daemon(Some(&profile));
    }
}

/// Stops the per-profile daemon if it is currently running. Unlike `call` it
/// never starts a daemon, so it is safe to use on GUI shutdown.
pub fn stop_daemon(profile: Option<&str>) {
    let mut env = Env::from_process();
    if let Some(profile) = profile {
        env.profile = Some(profile.to_string());
    }
    let Ok(paths) = Paths::discover(None, env) else {
        return;
    };
    let socket = paths.socket_path();
    if hyprmcsr_core::client::is_running(&socket) {
        let _ = hyprmcsr_core::client::stop(&socket, Duration::from_secs(5));
    }
}

/// Locates the `hyprmcsr` CLI that understands `__daemon`. The GUI binary
/// itself is not a CLI, so it cannot use the current executable.
pub fn find_cli_binary() -> Result<PathBuf, String> {
    if let Ok(path) = std::env::var("HYPRMCSR_BIN") {
        let path = PathBuf::from(path);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    if let Ok(current) = std::env::current_exe() {
        if let Some(parent) = current.parent() {
            let candidate = parent.join("hyprmcsr");
            if is_executable(&candidate) {
                return Ok(candidate);
            }
        }
    }
    if let Some(path) = dev_cli_candidate() {
        return Ok(path);
    }
    if let Some(path) = search_path("hyprmcsr") {
        return Ok(path);
    }
    for candidate in ["/usr/bin/hyprmcsr", "/usr/local/bin/hyprmcsr"] {
        let candidate = PathBuf::from(candidate);
        if is_executable(&candidate) {
            return Ok(candidate);
        }
    }
    Err("hyprmcsr CLI not found; set HYPRMCSR_BIN or install hyprmcsr in PATH".to_string())
}

fn dev_cli_candidate() -> Option<PathBuf> {
    let current = std::env::current_exe().ok()?;
    let mut dir = current.parent()?;
    if !dir.components().any(|part| part.as_os_str() == "target") {
        return None;
    }
    while let Some(parent) = dir.parent() {
        for relative in ["target/debug/hyprmcsr", "target/release/hyprmcsr"] {
            let candidate = parent.join(relative);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        dir = parent;
    }
    None
}

fn search_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The daemon and the GUI are different builds when their versions differ, or
/// when both know their commit and the commits differ. A missing commit on
/// either side (a release build without git metadata) falls back to the
/// version.
pub fn builds_differ(daemon: &VersionInfo, gui: &VersionInfo) -> bool {
    if daemon.version != gui.version {
        return true;
    }
    match (&daemon.commit, &gui.commit) {
        (Some(daemon), Some(gui)) => daemon != gui,
        _ => false,
    }
}

/// Short human label for a build, e.g. `0.3.3 (abcdef1)`.
pub fn build_label(info: &VersionInfo) -> String {
    match &info.commit {
        Some(commit) if !commit.is_empty() => {
            let short = &commit[..commit.len().min(7)];
            format!("{} ({short})", info.version)
        }
        _ => info.version.clone(),
    }
}

/// Small, GUI-local settings file (not part of the profile).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSettings {
    pub profile: String,
    /// Ask Hyprland to keep the hyprmcsr windows floating instead of tiling.
    pub float_window: bool,
    /// Stop the current profile's daemon when the main window is closed.
    pub stop_daemon_on_exit: bool,
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            profile: "default".to_string(),
            float_window: false,
            stop_daemon_on_exit: true,
        }
    }
}

impl GuiSettings {
    pub fn load() -> Self {
        let Some(path) = gui_settings_path() else {
            return Self::default();
        };
        let mut settings = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default();
        if settings.profile.is_empty() {
            settings.profile = "default".to_string();
        }
        settings
    }

    pub fn save(&self) {
        let Some(path) = gui_settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, bytes);
        }
    }
}

fn gui_settings_path() -> Option<PathBuf> {
    Env::from_process()
        .config_root()
        .ok()
        .map(|root| root.join("gui.json"))
}

const GUI_FLOAT_RULE: &str = "hyprmcsr-gui-float";
const GUI_WINDOW_CLASS: &str = "hyprmcsr";

/// Installs or disables the named Hyprland float rule for the GUI window class.
/// This runs before a window is opened, so Hyprland treats the next window as
/// floating from its first frame instead of tiling it briefly.
pub fn set_float_rule(enabled: bool) {
    let hypr = hyprmcsr_core::hyprland::Hyprland::process();
    let _ = hypr.set_float_rule(GUI_FLOAT_RULE, GUI_WINDOW_CLASS, enabled);
}

/// Applies the floating/tiling state to the hyprmcsr windows of this process.
/// Works with both the legacy `hyprctl dispatch` and the Lua IPC provider,
/// because the command builders come from `hyprmcsr-core`. Call it off the UI
/// thread: it waits until `expected` of our windows (main plus settings when
/// open) are visible in `hyprctl clients`, so a freshly opened window is not
/// left tiled after the already-known window is found first.
pub fn float_current(enabled: bool, expected: usize) {
    let hypr = hyprmcsr_core::hyprland::Hyprland::process();
    let pid = std::process::id() as i64;
    let expected = expected.max(1);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        let Ok(clients) = hypr.clients() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let ours: Vec<_> = clients
            .into_iter()
            .filter(|client| client.pid == Some(pid))
            .collect();
        for client in ours {
            seen.insert(client.address.clone());
            let _ = if enabled {
                hypr.set_floating(&client.address)
            } else {
                hypr.set_tiled(&client.address)
            };
        }
        if seen.len() >= expected {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn open_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) URLs can be opened".to_string());
    }
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("cannot open browser: {err}"))
}

#[cfg(test)]
mod tests {
    use super::{GuiSettings, build_label, builds_differ};
    use hyprmcsr_core::version::VersionInfo;

    fn info(version: &str, commit: Option<&str>) -> VersionInfo {
        VersionInfo {
            version: version.to_string(),
            commit: commit.map(ToString::to_string),
            protocol: 1,
        }
    }

    #[test]
    fn daemon_stops_with_the_gui_by_default() {
        assert!(GuiSettings::default().stop_daemon_on_exit);
    }

    #[test]
    fn equal_builds_do_not_differ() {
        let daemon = info("0.3.3", Some("abcdef1"));
        assert!(!builds_differ(&daemon, &daemon.clone()));
    }

    #[test]
    fn a_different_version_or_commit_mismatches() {
        assert!(builds_differ(
            &info("0.3.3", Some("abcdef1")),
            &info("0.3.4", Some("abcdef1"))
        ));
        assert!(builds_differ(
            &info("0.3.3", Some("abcdef1")),
            &info("0.3.3", Some("1234567"))
        ));
    }

    #[test]
    fn a_missing_commit_falls_back_to_the_version() {
        assert!(!builds_differ(
            &info("0.3.3", Some("abcdef1")),
            &info("0.3.3", None)
        ));
        assert!(!builds_differ(&info("0.3.3", None), &info("0.3.3", None)));
        assert!(builds_differ(&info("0.3.3", None), &info("0.3.4", None)));
    }

    #[test]
    fn build_label_shortens_the_commit() {
        assert_eq!(
            build_label(&info("0.3.3", Some("0123456789abcdef"))),
            "0.3.3 (0123456)"
        );
        assert_eq!(build_label(&info("0.3.3", None)), "0.3.3");
    }
}
