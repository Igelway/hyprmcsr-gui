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

use crate::commands::{ChildEnv, spawn_detached};
use crate::config::{Profile, ProjectorConfig, ViewerConfig};
use crate::error::Result;
use crate::hyprland::{Hyprland, Monitor, WindowPlacement};
use crate::paths::{Env, expand_tilde};
use crate::projector::ControlFile;
use crate::state::StateStore;

/// One viewer process: its state files (`<name>.pid`, `.args`, `.log`,
/// `.visible`) and its window class. The mode viewer and the projector run side
/// by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instance {
    name: &'static str,
    class: &'static str,
}

/// The per-mode viewer (`modeSwitch.*.viewer`).
pub const MAIN: Instance = Instance {
    name: "viewer",
    class: "hyprmcsr-viewer",
};
/// The projector (`projector`): one window with panes, driven by a control file.
pub const PROJECTOR: Instance = Instance {
    name: "projector",
    class: "hyprmcsr-projector",
};
const BINARY: &str = "hyprmcsr-viewer";

impl Instance {
    pub fn class(&self) -> &'static str {
        self.class
    }

    fn file(&self, kind: &str) -> String {
        format!("{}.{kind}", self.name)
    }
}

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
    // A fixed crop is independent of the window size, an explicit magnification
    // is not: the crop wins when both are set.
    if let Some([w, h]) = config.crop {
        args.extend(["--crop".to_string(), w.to_string(), h.to_string()]);
    } else if let Some([x, y]) = config.zoom {
        args.extend(["--zoom".to_string(), x.to_string(), y.to_string()]);
    }
    if let Some(overlay) = &config.overlay {
        args.extend([
            "--overlay".to_string(),
            expand_tilde(overlay, env).display().to_string(),
        ]);
    }
    // With a virtual output the capture *is* that output: a configured
    // `viewer.capture` would point at a physical monitor and show nothing.
    let capture = if config.source.is_virtual() {
        capture_monitor
    } else {
        config
            .capture
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .or(capture_monitor)
    };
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
pub fn stop(instance: Instance, store: &StateStore) -> Result<()> {
    if let Some(pid) = store
        .read(&instance.file("pid"))?
        .and_then(|text| text.trim().parse::<i32>().ok())
    {
        if is_viewer(pid) {
            // SAFETY: plain signal to a PID that was just checked to be our viewer.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            info!(pid, "viewer stopped");
        }
    }
    store.remove(&instance.file("pid"))?;
    store.remove(&instance.file("args"))?;
    store.remove(&instance.file("visible"))
}

/// Whether a viewer process is still running for this state directory.
pub fn running(instance: Instance, store: &StateStore) -> bool {
    store
        .read(&instance.file("pid"))
        .ok()
        .flatten()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .is_some_and(is_viewer)
}

/// Whether the running viewer was started with exactly these arguments.
pub fn args_match(instance: Instance, store: &StateStore, wanted: &[String]) -> bool {
    store
        .read(&instance.file("args"))
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .is_some_and(|stored| stored == wanted)
}

/// Symbolic `viewer.monitor` value: the monitor the game is *not* on.
pub const SECONDARY_MONITOR: &str = "secondary";
/// Symbolic `viewer.monitor` value: the monitor the game is on.
pub const PRIMARY_MONITOR: &str = "primary";

/// Replaces a symbolic `viewer.monitor` (`secondary` or `primary`) with a real
/// output name. The Monitors tab's output of that role wins when it is
/// connected; `secondary` otherwise takes the first enabled output that is not
/// the capture monitor, `primary` the capture monitor (where the game runs).
pub fn resolve_config(
    config: &ViewerConfig,
    profile: &Profile,
    hypr: &Hyprland,
    capture: Option<&str>,
) -> ViewerConfig {
    let mut resolved = config.clone();
    match config.monitor.as_deref() {
        Some(SECONDARY_MONITOR) => resolved.monitor = secondary_monitor(profile, hypr, capture),
        Some(PRIMARY_MONITOR) => resolved.monitor = primary_monitor(profile, hypr, capture),
        _ => {}
    }
    resolved
}

fn secondary_monitor(profile: &Profile, hypr: &Hyprland, capture: Option<&str>) -> Option<String> {
    let monitors: Vec<_> = hypr
        .monitors()
        .ok()?
        .into_iter()
        .filter(|monitor| {
            !monitor.disabled
                && !is_headless(&monitor.name)
                && Some(monitor.name.as_str()) != capture
        })
        .collect();
    let configured = profile.monitors.as_ref().map(|m| m.secondary().to_string());
    if let Some(configured) = configured {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == configured) {
            return Some(monitor.name.clone());
        }
    }
    monitors.into_iter().next().map(|monitor| monitor.name)
}

/// Headless outputs (the virtual output, `HEADLESS-n`) are never a place to
/// show a viewer: nobody looks at them.
pub fn is_headless(name: &str) -> bool {
    name.trim().to_ascii_uppercase().starts_with("HEADLESS-")
}

fn primary_monitor(profile: &Profile, hypr: &Hyprland, capture: Option<&str>) -> Option<String> {
    let monitors: Vec<_> = hypr
        .monitors()
        .ok()?
        .into_iter()
        .filter(|monitor| !monitor.disabled && !is_headless(&monitor.name))
        .collect();
    let configured = profile.monitors.as_ref().map(|m| m.primary().to_string());
    if let Some(configured) = configured {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == configured) {
            return Some(monitor.name.clone());
        }
    }
    // The game's monitor is the natural fallback for "primary".
    if let Some(capture) = capture {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == capture) {
            return Some(monitor.name.clone());
        }
    }
    monitors.into_iter().next().map(|monitor| monitor.name)
}

/// A viewer window size: pixels, or a fraction of the monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WindowSize {
    Pixels(u32, u32),
    Fraction(f64, f64),
}

/// Parses `viewer.size`: `"960x540"` in pixels, `"50%x50%"` of the monitor, or
/// a single percentage for both axes. `None` for anything unparsable.
pub fn parse_window_size(spec: &str) -> Option<WindowSize> {
    let spec = spec.trim();
    let (w, h) = match spec.split_once(['x', 'X']) {
        Some((w, h)) => (w.trim(), h.trim()),
        None => (spec, spec),
    };
    let fraction = |part: &str| -> Option<f64> {
        let value = part.strip_suffix('%')?.trim().parse::<f64>().ok()?;
        (value.is_finite() && value > 0.0).then_some(value / 100.0)
    };
    let pixels = |part: &str| -> Option<u32> { part.parse::<u32>().ok().filter(|p| *p > 0) };
    if let (Some(w), Some(h)) = (fraction(w), fraction(h)) {
        return Some(WindowSize::Fraction(w, h));
    }
    match (pixels(w), pixels(h)) {
        (Some(w), Some(h)) => Some(WindowSize::Pixels(w, h)),
        _ => None,
    }
}

/// The viewer window rectangle on `monitor`: absolute `(x, y, width, height)`
/// in layout coordinates. `viewer.size` shrinks the window from the monitor's
/// size, `viewer.position` shifts it away from the monitor's top-left corner.
/// Both are clamped, so the window never leaves the monitor.
pub fn window_rect(monitor: &Monitor, config: &ViewerConfig) -> (i32, i32, u32, u32) {
    let (monitor_w, monitor_h) = monitor.logical_size();
    let (full_w, full_h) = (monitor_w.round().max(1.0), monitor_h.round().max(1.0));
    let (width, height) = match config.size.as_deref().map(str::trim) {
        Some(spec) if !spec.is_empty() => match parse_window_size(spec) {
            Some(WindowSize::Pixels(w, h)) => (w as f64, h as f64),
            Some(WindowSize::Fraction(w, h)) => (full_w * w, full_h * h),
            None => (full_w, full_h),
        },
        _ => (full_w, full_h),
    };
    let width = width.round().clamp(1.0, full_w);
    let height = height.round().clamp(1.0, full_h);
    let [offset_x, offset_y] = config.position.unwrap_or([0, 0]);
    let x = (offset_x.max(0) as f64).min(full_w - width);
    let y = (offset_y.max(0) as f64).min(full_h - height);
    (
        monitor.x.round() as i32 + x as i32,
        monitor.y.round() as i32 + y as i32,
        width as u32,
        height as u32,
    )
}

/// The viewer's window address, if the window is mapped.
pub fn window_address(instance: Instance, hypr: &Hyprland) -> Result<Option<String>> {
    Ok(hypr
        .clients()?
        .into_iter()
        .find(|client| client.class.as_deref() == Some(instance.class))
        .map(|client| client.address))
}

/// Shows the captured image (`true`) or black (`false`). The viewer window stays
/// mapped at its size, so switching never maps a new toplevel: no focus steal,
/// no cursor warp, no animation. The viewer polls the file every frame.
pub fn set_visible(instance: Instance, store: &StateStore, visible: bool) -> Result<()> {
    store.write(&instance.file("visible"), if visible { "1" } else { "0" })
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
    configs
        .iter()
        .all(|config| *config == first)
        .then_some(first)
}

/// Keeps the viewer out of the focus stack. With `follow_mouse` a permanently
/// mapped overlay on another monitor would otherwise take the keyboard away as
/// soon as the pointer crosses it.
pub fn install_focus_rule(instance: Instance, hypr: &Hyprland) -> Result<()> {
    hypr.add_no_focus_rule(instance.class, instance.class)
}

/// Turns the freshly mapped (fullscreen, at the right output) viewer window into
/// a normal floating window on its output, pushed below every other window:
/// Ninjabrain or notes stay visible on top of it. `viewer.size` and
/// `viewer.position` shrink and move it, so it does not have to cover the whole
/// monitor.
pub fn prepare_window(hypr: &Hyprland, address: &str, config: &ViewerConfig) {
    // Without a monitor the viewer is a plain window, not a full-output panel.
    let Some(monitor) = config.monitor.as_deref() else {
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
        let (x, y, width, height) = window_rect(&output, config);
        let placement = WindowPlacement::Corner { x, y };
        if let Err(err) = hypr.resize_and_place(address, width, height, placement) {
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
    instance: Instance,
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    game_window: &str,
    store: &StateStore,
    env_base: &ChildEnv,
    env: &Env,
) {
    if let Err(err) = install_focus_rule(instance, &Hyprland::process()) {
        warn!(%err, "could not add the viewer no-focus rule");
    }
    start(instance, config, capture_monitor, store, env_base, env);
    prepare_later(instance, config.clone(), game_window.to_string());
}

/// Waits for the freshly started viewer window and turns it into a floating
/// panel at the bottom of the stack, then hands the keyboard back to the game.
fn prepare_later(instance: Instance, config: ViewerConfig, game_window: String) {
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            let Some(address) = window_address(instance, &hypr).ok().flatten() else {
                continue;
            };
            prepare_window(&hypr, &address, &config);
            if let Err(err) = hypr.focus_window(&game_window) {
                warn!(%err, "could not hand focus back to the game window");
            }
            return;
        }
    });
}

/// The full argument list, including the state file that drives visibility.
pub fn launch_args(
    instance: Instance,
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    store: &StateStore,
    env: &Env,
) -> Vec<String> {
    let mut args = args(config, capture_monitor, env);
    if instance.class != MAIN.class {
        args.extend(["--class".to_string(), instance.class.to_string()]);
    }
    args.extend([
        "--visible-file".to_string(),
        store.path(&instance.file("visible")).display().to_string(),
    ]);
    args
}

/// Replaces any running viewer with a new one. `capture_monitor` is the fallback
/// for `viewer.capture` (the monitor the game window is centred on). A viewer
/// that cannot start is logged, never an error: the mode switch itself must not
/// fail because of it.
pub fn start(
    instance: Instance,
    config: &ViewerConfig,
    capture_monitor: Option<&str>,
    store: &StateStore,
    env_base: &ChildEnv,
    env: &Env,
) {
    if let Err(err) = stop(instance, store) {
        warn!(%err, "could not stop previous viewer");
    }
    // A fresh viewer starts black; the mode switch that starts it sets this to
    // `1` right away.
    if let Err(err) = set_visible(instance, store, false) {
        warn!(%err, "could not reset viewer visibility");
    }
    let args = launch_args(instance, config, capture_monitor, store, env);
    let log = store.path(&instance.file("log"));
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
            if let Err(err) = store.write(&instance.file("pid"), &child.pid.to_string()) {
                warn!(%err, "could not record viewer pid");
            }
            if let Err(err) = store.write(
                &instance.file("args"),
                &serde_json::to_string(&args).unwrap_or_default(),
            ) {
                warn!(%err, "could not record viewer arguments");
            }
        }
        Err(err) => warn!(%err, "could not start viewer"),
    }
}

// ---------- projector ----------

/// Command-line arguments for the projector. They never depend on the mode, so
/// the process is started once per session and only its control file changes.
pub fn projector_args(
    projector: &ProjectorConfig,
    monitor: &str,
    store: &StateStore,
) -> Vec<String> {
    let mut args = vec![
        "--monitor".to_string(),
        monitor.to_string(),
        "--class".to_string(),
        PROJECTOR.class().to_string(),
        "--control".to_string(),
        store.path(&PROJECTOR.file("json")).display().to_string(),
    ];
    if let Some(fps) = projector.fps {
        args.extend(["--fps".to_string(), fps.to_string()]);
    }
    args
}

/// A `ViewerConfig` that only says where the projector window goes: the whole
/// monitor, no overlay, pushed to the back by [`prepare_window`].
fn projector_panel(monitor: &str) -> ViewerConfig {
    ViewerConfig {
        monitor: Some(monitor.to_string()),
        ..Default::default()
    }
}

/// Writes the control file the running projector polls. Atomic like every state
/// file, so the viewer never reads half a file.
pub fn write_control(store: &StateStore, control: &ControlFile) -> Result<()> {
    store.write(&PROJECTOR.file("json"), &control.to_json())
}

/// The monitor the projector is shown on (decision: `primary` prefers the
/// Monitors tab's primary output, then the game's physical monitor, then the
/// first enabled non-headless output). Headless outputs are never a projector
/// monitor.
pub fn resolve_projector_monitor(
    projector: &ProjectorConfig,
    profile: &Profile,
    hypr: &Hyprland,
    game_monitor: Option<&str>,
) -> Option<String> {
    match projector.monitor() {
        SECONDARY_MONITOR => secondary_monitor(profile, hypr, game_monitor),
        PRIMARY_MONITOR => primary_monitor(profile, hypr, game_monitor),
        name if is_headless(name) => None,
        name => Some(name.to_string()),
    }
}

/// Starts the projector once, when the game window is found: initial black
/// control file, then the window (mapped once and never re-mapped).
pub fn preload_projector(
    profile: &Profile,
    monitor: &str,
    game_window: &str,
    store: &StateStore,
    env_base: &ChildEnv,
) {
    let Some(projector) = profile.projector.as_ref() else {
        return;
    };
    if let Err(err) = write_control(store, &ControlFile::hidden()) {
        warn!(%err, "could not write the initial projector state");
    }
    if let Err(err) = install_focus_rule(PROJECTOR, &Hyprland::process()) {
        warn!(%err, "could not add the projector no-focus rule");
    }
    if let Err(err) = stop(PROJECTOR, store) {
        warn!(%err, "could not stop the previous projector");
    }
    let args = projector_args(projector, monitor, store);
    let log = store.path(&PROJECTOR.file("log"));
    match spawn_detached(
        &binary().display().to_string(),
        &args,
        env_base,
        None,
        Some(&log as &Path),
        true,
    ) {
        Ok(child) => {
            info!(pid = child.pid, monitor, "projector started");
            if let Err(err) = store.write(&PROJECTOR.file("pid"), &child.pid.to_string()) {
                warn!(%err, "could not record the projector pid");
            }
            if let Err(err) = store.write(
                &PROJECTOR.file("args"),
                &serde_json::to_string(&args).unwrap_or_default(),
            ) {
                warn!(%err, "could not record the projector arguments");
            }
        }
        Err(err) => warn!(%err, "could not start the projector"),
    }
    prepare_later(PROJECTOR, projector_panel(monitor), game_window.to_string());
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
            ..Default::default()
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
        // A fixed crop replaces the magnification: it survives window resizes.
        assert_eq!(
            args(
                &ViewerConfig {
                    crop: Some([60, 540]),
                    zoom: Some([32.0, 2.0]),
                    ..Default::default()
                },
                None,
                &env()
            ),
            ["--crop", "60", "540"]
        );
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
        // A virtual source captures the output it is given; a stale
        // `viewer.capture` would point at the physical monitor.
        assert_eq!(
            args(
                &ViewerConfig {
                    source: crate::config::ViewerSource::Virtual,
                    capture: Some("DP-9".into()),
                    ..Default::default()
                },
                Some("HEADLESS-1"),
                &env()
            ),
            ["--capture", "HEADLESS-1"]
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
        let hypr = Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(monitors)));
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
    fn primary_monitor_resolves_to_the_game_output() {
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
        let hypr = Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(monitors)));
        let config = ViewerConfig {
            monitor: Some(PRIMARY_MONITOR.to_string()),
            ..Default::default()
        };

        // The Monitors tab's primary output wins when it is connected.
        let profile = Profile {
            monitors: Some(serde_json::from_str(r#"{"primary":"DP-9"}"#).unwrap()),
            ..Default::default()
        };
        let resolved = resolve_config(&config, &profile, &hypr, Some("DP-4"));
        assert_eq!(resolved.monitor.as_deref(), Some("DP-9"));

        // A configured primary that is not connected falls back to the capture
        // monitor (the game's output).
        let profile = Profile {
            monitors: Some(serde_json::from_str(r#"{"primary":"HDMI-A-1"}"#).unwrap()),
            ..Default::default()
        };
        let resolved = resolve_config(&config, &profile, &hypr, Some("DP-4"));
        assert_eq!(resolved.monitor.as_deref(), Some("DP-4"));

        // Without a capture monitor the first enabled output is used.
        let resolved = resolve_config(&config, &Profile::default(), &hypr, None);
        assert_eq!(resolved.monitor.as_deref(), Some("DP-2"));
    }

    #[test]
    fn window_size_specs() {
        assert_eq!(
            parse_window_size("960x540"),
            Some(WindowSize::Pixels(960, 540))
        );
        assert_eq!(
            parse_window_size(" 480 x 270 "),
            Some(WindowSize::Pixels(480, 270))
        );
        assert_eq!(
            parse_window_size("50%x25%"),
            Some(WindowSize::Fraction(0.5, 0.25))
        );
        assert_eq!(
            parse_window_size("50%"),
            Some(WindowSize::Fraction(0.5, 0.5))
        );
        for bad in ["", "0x540", "960x", "abc", "-1x-1", "50%x540"] {
            assert_eq!(parse_window_size(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn window_rect_shrinks_and_moves_within_the_monitor() {
        fn monitor() -> Monitor {
            Monitor {
                id: "3".into(),
                name: "DP-9".into(),
                x: 1920.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
                scale: 1.0,
                refresh_rate: 144.0,
                disabled: false,
                focused: false,
                available_modes: Vec::new(),
            }
        }

        // Unset: the whole monitor.
        assert_eq!(
            window_rect(&monitor(), &ViewerConfig::default()),
            (1920, 0, 1920, 1080)
        );

        // Pixels, offset from the monitor's corner.
        let config = ViewerConfig {
            size: Some("960x540".into()),
            position: Some([100, 200]),
            ..Default::default()
        };
        assert_eq!(window_rect(&monitor(), &config), (2020, 200, 960, 540));

        // Percentages of the monitor; the offset is clamped to the monitor.
        let config = ViewerConfig {
            size: Some("50%x50%".into()),
            position: Some([5000, 5000]),
            ..Default::default()
        };
        assert_eq!(window_rect(&monitor(), &config), (2880, 540, 960, 540));

        // Too large a window and a negative offset stay on the monitor.
        let config = ViewerConfig {
            size: Some("4000x4000".into()),
            position: Some([-50, -50]),
            ..Default::default()
        };
        assert_eq!(window_rect(&monitor(), &config), (1920, 0, 1920, 1080));

        // A scaled monitor is placed in logical coordinates.
        let scaled = Monitor {
            width: 2560.0,
            height: 1440.0,
            scale: 2.0,
            ..monitor()
        };
        let config = ViewerConfig {
            size: Some("50%x50%".into()),
            ..Default::default()
        };
        assert_eq!(window_rect(&scaled, &config), (1920, 0, 640, 360));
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
    fn projector_args_carry_their_class_and_control_file() {
        let store = StateStore::new("/run/hyprmcsr");
        let projector = crate::config::ProjectorConfig {
            fps: Some(144),
            ..Default::default()
        };
        assert_eq!(
            projector_args(&projector, "DP-9", &store),
            [
                "--monitor",
                "DP-9",
                "--class",
                "hyprmcsr-projector",
                "--control",
                "/run/hyprmcsr/projector.json",
                "--fps",
                "144"
            ]
        );
        // The default is uncapped; no mode-dependent argument is ever added.
        assert_eq!(
            projector_args(&crate::config::ProjectorConfig::default(), "DP-9", &store).len(),
            6
        );
    }

    #[test]
    fn the_projector_never_resolves_to_a_headless_output() {
        struct Fake(&'static str);
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, _args: &[String]) -> Result<String> {
                Ok(self.0.to_string())
            }
        }
        let monitors = r#"[
            {"id":"0","name":"DP-2","width":1920,"height":1080,"scale":1,"refreshRate":60,"disabled":false},
            {"id":"2","name":"DP-4","width":2560,"height":1440,"scale":1,"refreshRate":120,"disabled":false},
            {"id":"3","name":"HEADLESS-1","x":3000,"width":384,"height":16384,"scale":1,"refreshRate":60,"disabled":false}
        ]"#;
        let hypr = Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(monitors)));
        let projector = crate::config::ProjectorConfig::default();

        // Default (`primary`): the game's physical monitor.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            Some("DP-2".to_string())
        );
        // ... but never a headless one: the first enabled physical output.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("HEADLESS-1")),
            Some("DP-2".to_string())
        );
        // `secondary` skips the game's monitor and all headless outputs.
        let projector = crate::config::ProjectorConfig {
            monitor: Some(SECONDARY_MONITOR.into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            Some("DP-4".to_string())
        );
        // A concrete headless name is refused.
        let projector = crate::config::ProjectorConfig {
            monitor: Some("HEADLESS-1".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            None
        );
        assert!(is_headless("HEADLESS-2") && !is_headless("DP-2"));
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
