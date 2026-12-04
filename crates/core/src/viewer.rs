//! Mode viewers: a `hyprmcsr-viewer` process that shows the centre of the game
//! window's monitor, magnified. It is preloaded once when the game window
//! appears and then stays mapped for the session: entering a viewer mode only
//! toggles its content (image vs. black), because mapping a new toplevel would
//! focus its monitor and warp the cursor in Hyprland. Started by
//! `viewer::preload` or as a fallback by `modes::switch_impl`, stopped in
//! `session::destroy`. State is kept in `$STATE_DIR/viewer.*` because mode
//! switches may run in short-lived CLI processes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tracing::{info, warn};

use crate::commands::{spawn_detached, ChildEnv};
use crate::config::{Profile, ViewerConfig};
use crate::error::Result;
use crate::hyprland::{Hyprland, WindowPlacement};
use crate::paths::{expand_tilde, Env};
use crate::state::StateStore;

pub const PID_FILE: &str = "viewer.pid";
pub const LOG_FILE: &str = "viewer.log";
pub const ARGS_FILE: &str = "viewer.args";
/// `1` while a viewer mode is active, `0` while the viewer shows black.
pub const VISIBLE_FILE: &str = "viewer.visible";
/// Window class (`app_id`) of the viewer window, as the viewer sets it.
pub const WINDOW_CLASS: &str = "hyprmcsr-viewer";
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
    store.remove(PID_FILE)?;
    store.remove(ARGS_FILE)?;
    store.remove(VISIBLE_FILE)
}

/// Whether a viewer process is still running for this state directory.
pub fn running(store: &StateStore) -> bool {
    store
        .read(PID_FILE)
        .ok()
        .flatten()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .is_some_and(is_viewer)
}

/// Whether the running viewer was started with exactly these arguments.
pub fn args_match(store: &StateStore, wanted: &[String]) -> bool {
    store
        .read(ARGS_FILE)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .is_some_and(|stored| stored == wanted)
}

/// Symbolic `viewer.monitor` value: the monitor the game is *not* on.
pub const SECONDARY_MONITOR: &str = "secondary";

/// Replaces a symbolic `viewer.monitor` (`secondary`) with a real output name.
/// The Monitors tab's secondary output wins when it is connected; otherwise the
/// first enabled output that is not the capture monitor is used.
pub fn resolve_config(
    config: &ViewerConfig,
    profile: &Profile,
    hypr: &Hyprland,
    capture: Option<&str>,
) -> ViewerConfig {
    let mut resolved = config.clone();
    if resolved.monitor.as_deref() == Some(SECONDARY_MONITOR) {
        resolved.monitor = secondary_monitor(profile, hypr, capture);
    }
    resolved
}

fn secondary_monitor(profile: &Profile, hypr: &Hyprland, capture: Option<&str>) -> Option<String> {
    let monitors: Vec<_> = hypr
        .monitors()
        .ok()?
        .into_iter()
        .filter(|monitor| !monitor.disabled && Some(monitor.name.as_str()) != capture)
        .collect();
    let configured = profile.monitors.as_ref().map(|m| m.secondary().to_string());
    if let Some(configured) = configured {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == configured) {
            return Some(monitor.name.clone());
        }
    }
    monitors.into_iter().next().map(|monitor| monitor.name)
}

/// The viewer's window address, if the window is mapped.
pub fn window_address(hypr: &Hyprland) -> Result<Option<String>> {
    Ok(hypr
        .clients()?
        .into_iter()
        .find(|client| client.class.as_deref() == Some(WINDOW_CLASS))
        .map(|client| client.address))
}

/// Shows the captured image (`true`) or black (`false`). The viewer window stays
/// mapped at its size, so switching never maps a new toplevel: no focus steal,
/// no cursor warp, no animation. The viewer polls the file every frame.
pub fn set_visible(store: &StateStore, visible: bool) -> Result<()> {
    store.write(VISIBLE_FILE, if visible { "1" } else { "0" })
}

/// Hyprland's window animations are for humans, not for a view that has to be
/// there at the same instant as the mode switch. Called once per viewer window.
pub fn disable_animations(hypr: &Hyprland, address: &str) {
    for (prop, value) in [("no_anim", "true"), ("rounding", "0")] {
        if let Err(err) = hypr.set_window_prop(address, prop, value) {
            warn!(prop, %err, "could not set viewer window property");
        }
    }
}

/// The viewer config shared by every mode (and the default), if there is one.
/// Preloading only makes sense when no mode needs different arguments later;
/// otherwise the viewer would have to be restarted on the mode switch.
pub fn preload_config(profile: &Profile) -> Option<&ViewerConfig> {
    let mut configs: Vec<&ViewerConfig> = profile.mode_switch.default.viewer.iter().collect();
    configs.extend(
        profile
            .mode_switch
            .modes
            .values()
            .filter_map(|mode| mode.viewer.as_ref()),
    );
    let first = *configs.first()?;
    configs.iter().all(|config| *config == first).then_some(first)
}

/// Keeps the viewer out of the focus stack. With `follow_mouse` a permanently
/// mapped overlay on another monitor would otherwise take the keyboard away as
/// soon as the pointer crosses it.
pub fn install_focus_rule(hypr: &Hyprland) -> Result<()> {
    hypr.add_no_focus_rule("hyprmcsr-viewer", WINDOW_CLASS)
}

/// Turns the freshly mapped (fullscreen, at the right output) viewer window into
/// a normal floating window covering its output, pushed below every other
/// window: Ninjabrain or notes stay visible on top of it.
pub fn prepare_window(hypr: &Hyprland, address: &str, monitor: Option<&str>) {
    // Without a monitor the viewer is a plain window, not a full-output panel.
    let Some(monitor) = monitor else {
        disable_animations(hypr, address);
        return;
    };
    if let Err(err) = hypr.set_floating(address) {
        warn!(%err, "could not float the viewer window");
    }
    match hypr.window(address) {
        Ok(Some(client)) if client.fullscreen == 2 => {
            if let Err(err) = hypr.unset_fullscreen(address) {
                warn!(%err, "could not leave fullscreen");
            }
        }
        Ok(_) => {}
        Err(err) => warn!(%err, "could not read the viewer window state"),
    }
    if let Ok(Some(output)) = hypr.monitor_by_id_or_name(monitor) {
        let (width, height) = output.logical_size();
        let placement = WindowPlacement::Corner {
            x: output.x.round() as i32,
            y: output.y.round() as i32,
        };
        if let Err(err) = hypr.resize_and_place(
            address,
            width.round() as u32,
            height.round() as u32,
            placement,
        ) {
            warn!(%err, "could not place the viewer window");
        }
    }
    if let Err(err) = hypr.alter_zorder(address, true) {
        warn!(%err, "could not send the viewer window to the back");
    }
    disable_animations(hypr, address);
}

/// Starts the viewer ahead of the first mode switch. From then on it stays
/// mapped on its monitor and only toggles between image and black.
pub fn preload(
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    game_window: &str,
    store: &StateStore,
    env_base: &ChildEnv,
    env: &Env,
) {
    if let Err(err) = install_focus_rule(&Hyprland::process()) {
        warn!(%err, "could not add the viewer no-focus rule");
    }
    start(config, capture_monitor, store, env_base, env);
    let game_window = game_window.to_string();
    let viewer_monitor = config.monitor.clone();
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            let Some(address) = window_address(&hypr).ok().flatten() else {
                continue;
            };
            prepare_window(&hypr, &address, viewer_monitor.as_deref());
            if let Err(err) = hypr.focus_window(&game_window) {
                warn!(%err, "could not hand focus back to the game window");
            }
            return;
        }
    });
}

/// The full argument list, including the state file that drives visibility.
pub fn launch_args(
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    store: &StateStore,
    env: &Env,
) -> Vec<String> {
    let mut args = args(config, capture_monitor, env);
    args.extend([
        "--visible-file".to_string(),
        store.path(VISIBLE_FILE).display().to_string(),
    ]);
    args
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
    // A fresh viewer starts black; the mode switch that starts it sets this to
    // `1` right away.
    if let Err(err) = set_visible(store, false) {
        warn!(%err, "could not reset viewer visibility");
    }
    let args = launch_args(config, capture_monitor, store, env);
    let log = store.path(LOG_FILE);
    match spawn_detached(
        &binary().display().to_string(),
        &args,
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
            if let Err(err) = store.write(
                ARGS_FILE,
                &serde_json::to_string(&args).unwrap_or_default(),
            ) {
                warn!(%err, "could not record viewer arguments");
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
    fn secondary_monitor_resolves_to_the_other_output() {
        struct Fake(&'static str);
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, _args: &[String]) -> Result<String> {
                Ok(self.0.to_string())
            }
        }
        let monitors = r#"[
            {"id":"0","name":"DP-2","width":1920,"height":1080,"scale":1,"refreshRate":60,"disabled":false,"focused":false},
            {"id":"2","name":"DP-4","width":2560,"height":1440,"scale":1.25,"refreshRate":120,"disabled":false,"focused":true},
            {"id":"3","name":"DP-9","width":1920,"height":1080,"scale":1,"refreshRate":144,"disabled":false,"focused":false}
        ]"#;
        let hypr = Hyprland::with_runner(
            crate::hyprland::IpcMode::Lua,
            Box::new(Fake(monitors)),
        );
        let config = ViewerConfig {
            monitor: Some(SECONDARY_MONITOR.to_string()),
            ..Default::default()
        };

        // The Monitors tab's secondary output wins when it is connected.
        let profile = Profile {
            monitors: Some(serde_json::from_str(r#"{"secondary":"DP-4"}"#).unwrap()),
            ..Default::default()
        };
        let resolved = resolve_config(&config, &profile, &hypr, Some("DP-9"));
        assert_eq!(resolved.monitor.as_deref(), Some("DP-4"));

        // Otherwise the first output that is not the capture monitor.
        let profile = Profile::default();
        let resolved = resolve_config(&config, &profile, &hypr, Some("DP-9"));
        assert_eq!(resolved.monitor.as_deref(), Some("DP-2"));

        // A concrete monitor is left alone.
        let config = ViewerConfig {
            monitor: Some("DP-4".into()),
            ..Default::default()
        };
        let resolved = resolve_config(&config, &profile, &hypr, Some("DP-9"));
        assert_eq!(resolved.monitor.as_deref(), Some("DP-4"));
    }

    #[test]
    fn preload_config_needs_one_shared_viewer_config() {
        let mut profile = Profile::default();
        assert!(preload_config(&profile).is_none());

        profile.mode_switch.modes.insert(
            "boat-eye".into(),
            ModeConfig {
                viewer: Some(ViewerConfig::default()),
                ..Default::default()
            },
        );
        assert!(preload_config(&profile).is_some());

        // A mode with different viewer arguments cannot be preloaded: it would
        // have to restart the viewer on the switch.
        profile.mode_switch.modes.insert(
            "tall".into(),
            ModeConfig {
                viewer: Some(ViewerConfig {
                    zoom: Some([8.0, 8.0]),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert!(preload_config(&profile).is_none());

        // A default viewer with the same settings keeps it preloadable.
        profile.mode_switch.modes.remove("tall");
        profile.mode_switch.default.viewer = Some(ViewerConfig::default());
        assert!(preload_config(&profile).is_some());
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
