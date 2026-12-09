//! The projector process: one `hyprmcsr-viewer --control` window per session
//! that draws panes of the game window. The daemon starts it once at session
//! start and it stays mapped: a mode switch only rewrites a control file,
//! because mapping a new toplevel would focus its monitor and warp the cursor
//! in the middle of a run. State lives in `$STATE_DIR/projector.*`; the daemon
//! is the only writer of the control file. The viewer polls that file, so it
//! stays a standalone renderer that can also be started by hand.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tracing::{info, warn};

use crate::commands::{ChildEnv, spawn_detached};
use crate::config::{Profile, ProjectorConfig};
use crate::error::Result;
use crate::hyprland::{Hyprland, WindowPlacement};
use crate::projector::ControlFile;
use crate::state::StateStore;

/// Window class (`app_id`) of the projector window, as the viewer sets it.
pub const WINDOW_CLASS: &str = "hyprmcsr-projector";
pub const PID_FILE: &str = "projector.pid";
pub const ARGS_FILE: &str = "projector.args";
pub const LOG_FILE: &str = "projector.log";
/// The control file the running projector polls.
pub const CONTROL_FILE: &str = "projector.json";
const BINARY: &str = "hyprmcsr-viewer";

/// Symbolic `projector.monitor` value: the monitor Minecraft runs on.
pub const GAME_MONITOR: &str = "game";
/// Symbolic `projector.monitor` value: the first enabled, non-headless output
/// that is not the resolved game monitor. There is no `primary`/`secondary`
/// role; a second screen is addressed only through this word.
pub const OTHER_MONITOR: &str = "other";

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

/// Stops a running projector, if any. Only kills a process that is really a
/// viewer.
pub fn stop(store: &StateStore) -> Result<()> {
    if let Some(pid) = store
        .read(PID_FILE)?
        .and_then(|text| text.trim().parse::<i32>().ok())
    {
        if is_viewer(pid) {
            // SAFETY: plain signal to a PID that was just checked to be our viewer.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            info!(pid, "projector stopped");
        }
    }
    store.remove(PID_FILE)?;
    store.remove(ARGS_FILE)?;
    store.remove(CONTROL_FILE)
}

/// Whether a projector process is still running for this state directory.
pub fn running(store: &StateStore) -> bool {
    store
        .read(PID_FILE)
        .ok()
        .flatten()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .is_some_and(is_viewer)
}

/// Headless outputs (the virtual output, `HEADLESS-n`) are never a place to
/// show a viewer: nobody looks at them.
pub fn is_headless(name: &str) -> bool {
    name.trim().to_ascii_uppercase().starts_with("HEADLESS-")
}

/// What the symbolic-target resolver needs to know about one output. Both the
/// live Hyprland monitor and the daemon's monitor snapshot implement it, so the
/// daemon and the GUI resolve `game`/`other` through the same code.
pub trait MonitorTarget {
    fn target_name(&self) -> &str;
    fn target_disabled(&self) -> bool;
    fn target_focused(&self) -> bool;
}

impl MonitorTarget for crate::hyprland::Monitor {
    fn target_name(&self) -> &str {
        &self.name
    }
    fn target_disabled(&self) -> bool {
        self.disabled
    }
    fn target_focused(&self) -> bool {
        self.focused
    }
}

impl MonitorTarget for crate::protocol::MonitorInfo {
    fn target_name(&self) -> &str {
        &self.name
    }
    fn target_disabled(&self) -> bool {
        self.disabled
    }
    fn target_focused(&self) -> bool {
        self.focused
    }
}

fn enabled_targets<T: MonitorTarget>(monitors: &[T]) -> Vec<&T> {
    monitors
        .iter()
        .filter(|monitor| !monitor.target_disabled() && !is_headless(monitor.target_name()))
        .collect()
}

fn game_target<T: MonitorTarget>(
    enabled: &[&T],
    configured_game_monitor: Option<&str>,
    game_monitor: Option<&str>,
) -> Option<String> {
    if let Some(configured) = configured_game_monitor {
        if let Some(monitor) = enabled
            .iter()
            .find(|monitor| monitor.target_name() == configured)
        {
            return Some(monitor.target_name().to_string());
        }
    }
    // The game's physical monitor is the natural fallback.
    if let Some(game_monitor) = game_monitor {
        if let Some(monitor) = enabled
            .iter()
            .find(|monitor| monitor.target_name() == game_monitor)
        {
            return Some(monitor.target_name().to_string());
        }
    }
    // Before the game window exists, the focused output is the best guess for
    // where it will appear.
    if game_monitor.is_none() {
        if let Some(monitor) = enabled.iter().find(|monitor| monitor.target_focused()) {
            return Some(monitor.target_name().to_string());
        }
    }
    enabled
        .first()
        .map(|monitor| monitor.target_name().to_string())
}

/// Resolves a `projector.monitor` selector against one ordered monitor list:
/// `game`, `other`, or an explicit output name/index (returned as-is). This is
/// the one place symbolic targets are resolved, so the daemon and the GUI
/// agree. A headless output is never returned, and `other` is `None` when no
/// second enabled output exists.
pub fn resolve_projector_monitor_name<T: MonitorTarget>(
    selector: &str,
    monitors: &[T],
    configured_game_monitor: Option<&str>,
    game_monitor: Option<&str>,
) -> Option<String> {
    let enabled = enabled_targets(monitors);
    match selector {
        GAME_MONITOR => game_target(&enabled, configured_game_monitor, game_monitor),
        OTHER_MONITOR => {
            let game = game_target(&enabled, configured_game_monitor, game_monitor)?;
            enabled
                .iter()
                .find(|monitor| monitor.target_name() != game)
                .map(|monitor| monitor.target_name().to_string())
        }
        name if is_headless(name) => None,
        name => Some(name.to_string()),
    }
}

/// The monitor the projector is shown on: the configured game monitor when it
/// is connected, otherwise the game's physical monitor, otherwise the focused
/// output while the game window does not exist yet, otherwise the first
/// enabled non-headless output. A headless output is never returned.
pub fn resolve_projector_monitor(
    projector: &ProjectorConfig,
    profile: &Profile,
    hypr: &Hyprland,
    game_monitor: Option<&str>,
) -> Option<String> {
    let monitors = hypr.monitors().ok()?;
    let configured_game_monitor = profile
        .monitors
        .as_ref()
        .and_then(|monitors| monitors.game_monitor());
    resolve_projector_monitor_name(
        projector.monitor(),
        &monitors,
        configured_game_monitor,
        game_monitor,
    )
}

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
        WINDOW_CLASS.to_string(),
        "--control".to_string(),
        store.path(CONTROL_FILE).display().to_string(),
    ];
    if let Some(fps) = projector.fps {
        args.extend(["--fps".to_string(), fps.to_string()]);
    }
    args
}

/// Writes the control file the running projector polls. Atomic like every state
/// file, so the viewer never reads half a file.
pub fn write_control(store: &StateStore, control: &ControlFile) -> Result<()> {
    store.write(CONTROL_FILE, &control.to_json())
}

/// The projector's window address, if the window is mapped.
pub fn window_address(hypr: &Hyprland) -> Result<Option<String>> {
    Ok(hypr
        .clients()?
        .into_iter()
        .find(|client| client.class.as_deref() == Some(WINDOW_CLASS))
        .map(|client| client.address))
}

/// Hyprland's window animations are for humans, not for a view that has to be
/// there at the same instant as the mode switch. Called once per window.
fn disable_animations(hypr: &Hyprland, address: &str) {
    for (prop, value) in [("no_anim", "true"), ("rounding", "0")] {
        if let Err(err) = hypr.set_window_prop(address, prop, value) {
            warn!(prop, %err, "could not set projector window property");
        }
    }
}

/// Keeps the projector out of the focus stack. With `follow_mouse` a
/// permanently mapped overlay would otherwise take the keyboard away as soon as
/// the pointer crosses it.
pub fn install_focus_rule(hypr: &Hyprland) -> Result<()> {
    hypr.add_no_focus_rule(WINDOW_CLASS, WINDOW_CLASS)
}

/// Turns the freshly mapped (fullscreen, at the right output) projector window
/// into a floating window covering its whole monitor, pushed below every other
/// window: Ninjabrain or notes stay visible on top of it.
pub fn prepare_window(hypr: &Hyprland, address: &str, monitor: &str) {
    if let Err(err) = hypr.set_floating(address) {
        warn!(%err, "could not float the projector window");
    }
    match hypr.window(address) {
        Ok(Some(client)) if client.fullscreen == 2 => {
            if let Err(err) = hypr.unset_fullscreen(address) {
                warn!(%err, "could not leave fullscreen");
            }
        }
        Ok(_) => {}
        Err(err) => warn!(%err, "could not read the projector window state"),
    }
    if let Ok(Some(output)) = hypr.monitor_by_id_or_name(monitor) {
        let (width, height) = output.logical_size();
        let placement = WindowPlacement::Corner {
            x: output.x.round() as i32,
            y: output.y.round() as i32,
        };
        if let Err(err) = hypr.resize_and_place(
            address,
            width.round().max(1.0) as u32,
            height.round().max(1.0) as u32,
            placement,
        ) {
            warn!(%err, "could not place the projector window");
        }
    }
    if let Err(err) = hypr.alter_zorder(address, true) {
        warn!(%err, "could not send the projector window to the back");
    }
    disable_animations(hypr, address);
}

/// Waits for the freshly started projector window, turns it into a panel and
/// hands the keyboard back to the game when there is a game window.
fn prepare_later(monitor: String, game_window: Option<String>) {
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            let Some(address) = window_address(&hypr).ok().flatten() else {
                continue;
            };
            prepare_window(&hypr, &address, &monitor);
            if let Some(game_window) = &game_window {
                if let Err(err) = hypr.focus_window(game_window) {
                    warn!(%err, "could not hand focus back to the game window");
                }
            }
            return;
        }
    });
}

/// Starts the projector once at session start: initial black control file, then
/// the window (mapped once and never re-mapped).
pub fn start_projector(
    profile: &Profile,
    monitor: &str,
    game_window: Option<&str>,
    store: &StateStore,
    env_base: &ChildEnv,
) {
    let projector = profile.projector_settings();
    if let Err(err) = stop(store) {
        warn!(%err, "could not stop the previous projector");
    }
    // The initial state comes before the process: it starts black.
    if let Err(err) = write_control(store, &ControlFile::hidden()) {
        warn!(%err, "could not write the initial projector state");
    }
    if let Err(err) = install_focus_rule(&Hyprland::process()) {
        warn!(%err, "could not add the projector no-focus rule");
    }
    let args = projector_args(&projector, monitor, store);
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
            info!(pid = child.pid, monitor, "projector started");
            if let Err(err) = store.write(PID_FILE, &child.pid.to_string()) {
                warn!(%err, "could not record the projector pid");
            }
            if let Err(err) =
                store.write(ARGS_FILE, &serde_json::to_string(&args).unwrap_or_default())
            {
                warn!(%err, "could not record the projector arguments");
            }
        }
        Err(err) => warn!(%err, "could not start the projector"),
    }
    prepare_later(monitor.to_string(), game_window.map(ToOwned::to_owned));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, width: f64, height: f64) -> crate::hyprland::Monitor {
        crate::hyprland::Monitor {
            id: "3".into(),
            name: name.into(),
            description: String::new(),
            x: 2560.0,
            y: 0.0,
            width,
            height,
            scale: 1.0,
            refresh_rate: 144.0,
            disabled: false,
            focused: false,
            available_modes: Vec::new(),
        }
    }

    struct Fake(&'static str);
    impl crate::hyprland::HyprctlRunner for Fake {
        fn run(&self, _args: &[String]) -> Result<String> {
            Ok(self.0.to_string())
        }
    }

    fn hypr(monitors: &'static str) -> Hyprland {
        Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(monitors)))
    }

    const MONITORS: &str = r#"[
        {"id":"0","name":"DP-2","width":1920,"height":1080,"scale":1,"refreshRate":60,"disabled":false},
        {"id":"2","name":"DP-4","width":2560,"height":1440,"scale":1,"refreshRate":120,"disabled":false},
        {"id":"3","name":"HEADLESS-1","x":3000,"width":384,"height":16384,"scale":1,"refreshRate":60,"disabled":false}
    ]"#;

    /// The focused output is DP-4: while the game window does not exist yet,
    /// the projector should go there.
    const FOCUSED_MONITORS: &str = r#"[
        {"id":"0","name":"DP-2","width":1920,"height":1080,"scale":1,"refreshRate":60,"disabled":false},
        {"id":"2","name":"DP-4","width":2560,"height":1440,"scale":1,"refreshRate":120,"disabled":false,"focused":true},
        {"id":"3","name":"HEADLESS-1","x":3000,"width":384,"height":16384,"scale":1,"refreshRate":60,"disabled":false}
    ]"#;

    #[test]
    fn projector_args_carry_their_class_and_control_file() {
        let store = StateStore::new("/run/hyprmcsr");
        let projector = ProjectorConfig {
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
            projector_args(&ProjectorConfig::default(), "DP-9", &store).len(),
            6
        );
    }

    #[test]
    fn the_projector_never_resolves_to_a_headless_output() {
        let hypr = hypr(MONITORS);
        let projector = ProjectorConfig::default();

        // Default (`game`): the game's physical monitor.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            Some("DP-2".to_string())
        );
        // ... but never a headless one: the first enabled physical output.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("HEADLESS-1")),
            Some("DP-2".to_string())
        );
        // The configured game monitor wins over the window's current output.
        let profile = Profile {
            monitors: Some(crate::config::Monitors {
                game_monitor: Some("DP-4".into()),
                ..crate::config::Monitors::defaults()
            }),
            ..Profile::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &profile, &hypr, Some("DP-2")),
            Some("DP-4".to_string())
        );
        // An unplugged configuration falls back to the game's output.
        let profile = Profile {
            monitors: Some(crate::config::Monitors {
                game_monitor: Some("DP-9".into()),
                ..crate::config::Monitors::defaults()
            }),
            ..Profile::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &profile, &hypr, Some("DP-2")),
            Some("DP-2".to_string())
        );
        // A concrete headless name is refused.
        let projector = ProjectorConfig {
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
    fn explicit_projector_output_names_are_returned_as_is() {
        let hypr = hypr(MONITORS);
        let projector = ProjectorConfig {
            monitor: Some("DP-4".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            Some("DP-4".to_string())
        );
    }

    #[test]
    fn other_picks_the_first_non_game_enabled_non_headless_output() {
        let hypr = hypr(MONITORS);
        let projector = ProjectorConfig {
            monitor: Some(OTHER_MONITOR.into()),
            ..Default::default()
        };
        // The game monitor is DP-2; `other` is the next enabled physical output
        // in Hyprland order, and never the headless one.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            Some("DP-4".to_string())
        );
        // With DP-4 configured as the game monitor, `other` is DP-2.
        let profile = Profile {
            monitors: Some(crate::config::Monitors {
                game_monitor: Some("DP-4".into()),
                ..crate::config::Monitors::defaults()
            }),
            ..Profile::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &profile, &hypr, Some("DP-4")),
            Some("DP-2".to_string())
        );
        assert!(!is_headless("DP-4"));
    }

    #[test]
    fn other_without_a_second_output_resolves_to_none() {
        const ONE_OUTPUT: &str = r#"[
            {"id":"0","name":"DP-2","width":1920,"height":1080,"scale":1,"refreshRate":60,"disabled":false},
            {"id":"3","name":"HEADLESS-1","width":384,"height":16384,"scale":1,"refreshRate":60,"disabled":false}
        ]"#;
        let hypr = hypr(ONE_OUTPUT);
        let projector = ProjectorConfig {
            monitor: Some(OTHER_MONITOR.into()),
            ..Default::default()
        };
        // The only physical output is the game monitor; the headless output is
        // not a second screen, so no projector starts.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, Some("DP-2")),
            None
        );
    }

    #[test]
    fn the_daemon_monitor_snapshot_resolves_through_the_same_helper() {
        let monitors = [
            crate::protocol::MonitorInfo {
                name: "DP-2".into(),
                ..Default::default()
            },
            crate::protocol::MonitorInfo {
                name: "DP-4".into(),
                ..Default::default()
            },
            crate::protocol::MonitorInfo {
                name: "HEADLESS-1".into(),
                ..Default::default()
            },
        ];
        // The GUI holds `MonitorInfo`, not live `Monitor`s; it gets the same
        // answer for `other` and never sees the headless output.
        assert_eq!(
            resolve_projector_monitor_name(OTHER_MONITOR, &monitors, Some("DP-2"), None),
            Some("DP-4".to_string())
        );
    }

    #[test]
    fn without_a_game_window_the_projector_takes_the_focused_monitor() {
        let hypr = hypr(FOCUSED_MONITORS);
        let projector = ProjectorConfig::default();

        // No game window yet: the game will most likely appear on the focused
        // output, and that is where a `game` projector goes too.
        assert_eq!(
            resolve_projector_monitor(&projector, &Profile::default(), &hypr, None),
            Some("DP-4".to_string())
        );
        // A configured game monitor still wins over the focused output.
        let profile = Profile {
            monitors: Some(crate::config::Monitors {
                game_monitor: Some("DP-2".into()),
                ..crate::config::Monitors::defaults()
            }),
            ..Profile::default()
        };
        assert_eq!(
            resolve_projector_monitor(&projector, &profile, &hypr, None),
            Some("DP-2".to_string())
        );
    }

    #[test]
    fn a_projector_window_covers_its_whole_monitor() {
        // `prepare_window` uses the monitor's logical size: 2560x1440 at scale
        // 2 would be a 1280x720 logical window. The rect helper is Hyprland's,
        // so the test only pins the monitor lookup the code relies on.
        let mut monitor = screen("DP-4", 2560.0, 1440.0);
        monitor.scale = 2.0;
        assert_eq!(monitor.logical_size(), (1280.0, 720.0));
    }
}
