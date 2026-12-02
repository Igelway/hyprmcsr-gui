use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize};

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

/// Calls a daemon RPC for the given profile, starting the per-profile daemon
/// through the `hyprmcsr` CLI when the socket is not answering yet.
pub fn call<T: DeserializeOwned>(profile: Option<&str>, request: Request) -> Result<T, String> {
    let mut env = Env::from_process();
    if let Some(profile) = profile {
        env.profile = Some(profile.to_string());
    }
    let paths = Paths::discover(None, env).map_err(|err| err.to_string())?;
    if !hyprmcsr_core::client::is_running(&paths.socket_path()) {
        let exe = find_cli_binary()?;
        hyprmcsr_core::client::ensure_daemon_with(&exe, &paths, Duration::from_secs(12))
            .map_err(|err| err.to_string())?;
    }
    hyprmcsr_core::client::request(&paths.socket_path(), &request, Duration::from_secs(120))
        .map_err(|err| err.to_string())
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
