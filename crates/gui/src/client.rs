use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize};

use hyprmcsr_core::client::ClientError;
use hyprmcsr_core::hyprland::{Client, Hyprland, WindowPlacement};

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

use crate::quick_launch::QuickLaunchBar;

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

/// Small, GUI-local settings file (not part of the profile).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSettings {
    pub profile: String,
    /// Ask Hyprland to keep the hyprmcsr windows floating instead of tiling.
    pub float_window: bool,
    /// Stop the current profile's daemon when the main window is closed.
    pub stop_daemon_on_exit: bool,
    /// Show the main window compact and floating while a session runs. Toggling
    /// expand/collapse in the running window persists the choice here.
    pub compact_main_window: bool,
    /// How much of the quick-launch bar is shown. Remembered across restarts.
    pub quick_launch_bar: QuickLaunchBar,
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            profile: "default".to_string(),
            float_window: false,
            stop_daemon_on_exit: true,
            compact_main_window: true,
            quick_launch_bar: QuickLaunchBar::Collapsed,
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
const GUI_MAIN_NO_FRAME_RULE: &str = "hyprmcsr-main-no-frame";
const GUI_WINDOW_CLASS: &str = "hyprmcsr";

/// Installs or disables the named Hyprland float rule for the GUI window class.
/// This runs before a window is opened, so Hyprland treats the next window as
/// floating from its first frame instead of tiling it briefly.
pub fn set_float_rule(enabled: bool) {
    let hypr = hyprmcsr_core::hyprland::Hyprland::process();
    let _ = hypr.set_float_rule(GUI_FLOAT_RULE, GUI_WINDOW_CLASS, enabled);
}

/// Toggles Hyprland's own border/shadow on the main window. Only the compact
/// running window enables it, because its self-drawn rounded frame should be
/// the only outline independent of the user's `decoration:rounding` setting.
pub fn set_main_no_frame_rule(enabled: bool) {
    let hypr = hyprmcsr_core::hyprland::Hyprland::process();
    let _ = hypr.set_no_frame_rule(
        GUI_MAIN_NO_FRAME_RULE,
        GUI_WINDOW_CLASS,
        GUI_WINDOW_CLASS,
        enabled,
    );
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

/// Top-left corner to hold while a running main window is resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowAnchor {
    pub x: i32,
    pub y: i32,
}

pub(crate) fn anchor_from_at(at: (f64, f64)) -> WindowAnchor {
    WindowAnchor {
        x: at.0.round() as i32,
        y: at.1.round() as i32,
    }
}

/// Captures the main window's top-left before a UI resize task can move it.
pub fn capture_main_window_anchor() -> Option<WindowAnchor> {
    let hypr = Hyprland::process();
    let pid = std::process::id() as i64;
    hypr.clients()
        .ok()?
        .into_iter()
        .find(|client| is_main_gui_client(client, pid))
        .and_then(|client| client.at)
        .map(anchor_from_at)
}

/// Applies floating/tiling and an optional exact size to the running main
/// window, leaving it on the monitor it already occupies. Call it off the UI
/// thread: it waits briefly for Hyprland to list the window after a map.
pub fn configure_main_window(
    floating: bool,
    size: Option<(u32, u32)>,
    anchor: Option<WindowAnchor>,
) {
    let hypr = Hyprland::process();
    let pid = std::process::id() as i64;
    for _ in 0..60 {
        let Ok(clients) = hypr.clients() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Some(client) = clients
            .into_iter()
            .find(|client| is_main_gui_client(client, pid))
        else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        // Hyprland 0.57.x treats xdg_toplevel.unset_maximized() on an
        // unmaximized window as a toggle and maximizes it, so clear real
        // fullscreen/maximized state explicitly through Hyprland IPC instead of
        // asking the Wayland client to do it.
        if client.fullscreen != 0 {
            let _ = hypr.unset_fullscreen(&client.address);
        }
        let _ = if floating {
            hypr.set_floating(&client.address)
        } else {
            hypr.set_tiled(&client.address)
        };
        if floating {
            if let Some((width, height)) = size {
                // The compositor may still be processing the fresh min/max
                // hints from winit when this thread starts. Retry the exact
                // resize briefly until Hyprland reports the requested size.
                for _ in 0..10 {
                    match anchor {
                        Some(anchor) => {
                            let _ = hypr.resize_and_place(
                                &client.address,
                                width,
                                height,
                                WindowPlacement::Corner {
                                    x: anchor.x,
                                    y: anchor.y,
                                },
                            );
                        }
                        None => {
                            let _ = hypr.resize_window(&client.address, width, height);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(40));
                    let matches = hypr
                        .clients()
                        .ok()
                        .and_then(|clients| {
                            clients
                                .into_iter()
                                .find(|candidate| candidate.address == client.address)
                        })
                        .and_then(|candidate| candidate.size)
                        .is_some_and(|(w, h)| {
                            (w - f64::from(width)).abs() <= 1.0
                                && (h - f64::from(height)).abs() <= 1.0
                        });
                    if matches {
                        break;
                    }
                }
            }
        }
        return;
    }
}

fn is_main_gui_client(client: &Client, pid: i64) -> bool {
    if client.pid != Some(pid) {
        return false;
    }
    match client.title.as_deref() {
        Some(title) => title == GUI_WINDOW_CLASS,
        None => true,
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
    use super::{GuiSettings, WindowAnchor, anchor_from_at};
    use crate::quick_launch::QuickLaunchBar;

    #[test]
    fn daemon_stops_with_the_gui_by_default() {
        assert!(GuiSettings::default().stop_daemon_on_exit);
    }

    #[test]
    fn main_window_defaults_to_compact_with_a_collapsed_bar() {
        let settings = GuiSettings::default();
        assert!(settings.compact_main_window);
        assert_eq!(settings.quick_launch_bar, QuickLaunchBar::Collapsed);
    }

    #[test]
    fn new_main_window_fields_round_trip() {
        let settings = GuiSettings {
            compact_main_window: false,
            quick_launch_bar: QuickLaunchBar::Hidden,
            ..GuiSettings::default()
        };
        let text = serde_json::to_string(&settings).unwrap();
        let back: GuiSettings = serde_json::from_str(&text).unwrap();
        assert!(!back.compact_main_window);
        assert_eq!(back.quick_launch_bar, QuickLaunchBar::Hidden);
    }

    #[test]
    fn older_gui_settings_without_main_window_fields_keep_working() {
        let legacy = r#"{"profile":"teams","float_window":true,"stop_daemon_on_exit":false}"#;
        let settings: GuiSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(settings.profile, "teams");
        assert!(settings.float_window);
        assert!(!settings.stop_daemon_on_exit);
        assert!(settings.compact_main_window);
        assert_eq!(settings.quick_launch_bar, QuickLaunchBar::Collapsed);
    }
    #[test]
    fn window_anchor_rounds_client_top_left_to_pixels() {
        assert_eq!(
            anchor_from_at((2560.0, 0.0)),
            WindowAnchor { x: 2560, y: 0 }
        );
        assert_eq!(anchor_from_at((10.6, 20.4)), WindowAnchor { x: 11, y: 20 });
        assert_eq!(anchor_from_at((-5.6, -0.4)), WindowAnchor { x: -6, y: 0 });
    }
}
