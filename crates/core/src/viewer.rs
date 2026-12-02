//! Mode viewers: a `hyprmcsr-viewer` process that lives exactly as long as a mode
//! with a `viewer` block is active. Started by `modes::switch_impl`, stopped on
//! mode exit and in `session::destroy`. The PID is kept in `$STATE_DIR/viewer.pid`
//! because mode switches may run in short-lived CLI processes.

use std::path::{Path, PathBuf};

use tracing::{info, warn};

use crate::commands::{spawn_detached, ChildEnv};
use crate::config::{Profile, ViewerConfig};
use crate::error::Result;
use crate::paths::{expand_tilde, Env};
use crate::state::StateStore;

pub const PID_FILE: &str = "viewer.pid";
pub const LOG_FILE: &str = "viewer.log";
const BINARY: &str = "hyprmcsr-viewer";

/// The viewer of a mode, falling back to `modeSwitch.default.viewer`.
pub fn resolved<'a>(profile: &'a Profile, mode: &str) -> Option<&'a ViewerConfig> {
    profile
        .mode_switch
        .modes
        .get(mode)
        .and_then(|m| m.viewer.as_ref())
        .or(profile.mode_switch.default.viewer.as_ref())
}

/// Command-line arguments for `hyprmcsr-viewer`. `capture_monitor` is the
/// fallback for `viewer.capture` (the monitor the game window is centred on).
pub fn args(config: &ViewerConfig, capture_monitor: Option<&str>, env: &Env) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(monitor) = &config.monitor {
        args.extend(["--monitor".to_string(), monitor.trim().to_string()]);
    }
    if let Some([x, y]) = config.zoom {
        args.extend(["--zoom".to_string(), x.to_string(), y.to_string()]);
    }
    if let Some(overlay) = &config.overlay {
        args.extend([
            "--overlay".to_string(),
            expand_tilde(overlay, env).display().to_string(),
        ]);
    }
    let capture = config
        .capture
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .or(capture_monitor);
    if let Some(capture) = capture {
        args.extend(["--capture".to_string(), capture.to_string()]);
    }
    if let Some(fps) = config.fps {
        args.extend(["--fps".to_string(), fps.to_string()]);
    }
    args
}

/// Prefers the binary next to the running executable, then `$PATH`.
fn binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(BINARY)))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(BINARY))
}

fn is_viewer(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|comm| comm.trim() == BINARY)
        .unwrap_or(false)
}

/// Stops a running viewer, if any. Only kills a process that is really a viewer.
pub fn stop(store: &StateStore) -> Result<()> {
    if let Some(pid) = store
        .read(PID_FILE)?
        .and_then(|text| text.trim().parse::<i32>().ok())
    {
        if is_viewer(pid) {
            // SAFETY: plain signal to a PID that was just checked to be our viewer.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            info!(pid, "viewer stopped");
        }
    }
    store.remove(PID_FILE)
}

/// Replaces any running viewer with a new one. `capture_monitor` is the fallback
/// for `viewer.capture` (the monitor the game window is centred on). A viewer
/// that cannot start is logged, never an error: the mode switch itself must not
/// fail because of it.
pub fn start(
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    store: &StateStore,
    env_base: &ChildEnv,
    env: &Env,
) {
    if let Err(err) = stop(store) {
        warn!(%err, "could not stop previous viewer");
    }
    let log = store.path(LOG_FILE);
    match spawn_detached(
        &binary().display().to_string(),
        &args(config, capture_monitor, env),
        env_base,
        None,
        Some(&log as &Path),
        true,
    ) {
        Ok(child) => {
            info!(pid = child.pid, "viewer started");
            if let Err(err) = store.write(PID_FILE, &child.pid.to_string()) {
                warn!(%err, "could not record viewer pid");
            }
        }
        Err(err) => warn!(%err, "could not start viewer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ModeConfig, Profile};

    fn env() -> Env {
        Env {
            config_home: None,
            home: Some(PathBuf::from("/home/u")),
            runtime_dir: None,
            cache_home: None,
            data_home: None,
            uid: 1000,
            profile: None,
        }
    }

    #[test]
    fn args_expand_overlay_and_zoom() {
        let cfg = ViewerConfig {
            monitor: Some("DP-2".into()),
            capture: Some("DP-9".into()),
            zoom: Some([32.0, 2.0]),
            overlay: Some("~/o.png".into()),
            fps: Some(144),
        };
        assert_eq!(
            args(&cfg, Some("DP-4"), &env()),
            [
                "--monitor",
                "DP-2",
                "--zoom",
                "32",
                "2",
                "--overlay",
                "/home/u/o.png",
                "--capture",
                "DP-9",
                "--fps",
                "144"
            ]
        );
        assert!(args(&ViewerConfig::default(), None, &env()).is_empty());
        // The monitor of the game window is the capture fallback.
        assert_eq!(
            args(&ViewerConfig::default(), Some("DP-9"), &env()),
            ["--capture", "DP-9"]
        );
        // An explicit capture wins over the fallback.
        assert_eq!(
            args(
                &ViewerConfig {
                    capture: Some("DP-2".into()),
                    ..Default::default()
                },
                Some("DP-9"),
                &env()
            ),
            ["--capture", "DP-2"]
        );
    }

    #[test]
    fn mode_viewer_falls_back_to_default() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "boat-eye".into(),
            ModeConfig {
                viewer: Some(ViewerConfig::default()),
                ..Default::default()
            },
        );
        assert!(resolved(&profile, "boat-eye").is_some());
        assert!(resolved(&profile, "tall").is_none());
        profile.mode_switch.default.viewer = Some(ViewerConfig::default());
        assert!(resolved(&profile, "tall").is_some());
    }
}
