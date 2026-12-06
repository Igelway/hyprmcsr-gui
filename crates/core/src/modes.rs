use std::time::{Duration, SystemTime};

use tracing::{info, warn};

use crate::commands::{ChildEnv, RunMode, run_commands};
use crate::config::{Profile, validate_size};
use crate::error::{Error, Result};
use crate::hyprland::{Hyprland, Monitor, WindowPlacement};
use crate::paths::Env;
use crate::projector::{self, ControlFile, Geometry};
use crate::state::StateStore;
use crate::state_machine::{binds_allowed_reason, read_live, wall_lock_from_env};
use crate::viewer;
use crate::virtual_output;

/// GL max texture size. Minecraft renders into a framebuffer of the window
/// size in physical pixels, so a mode that needs more than this crashes.
const MAX_PHYSICAL_SIZE: f64 = 16384.0;

/// A mode that puts the game on the headless output: the `virtualOutput` flag
/// or the older `viewer.source: "virtual"`.
fn is_virtual(profile: &Profile, mode: &str) -> bool {
    profile.virtual_output(mode)
        || viewer::resolved(profile, mode).is_some_and(|config| config.source.is_virtual())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeOutcome {
    pub previous: String,
    pub next: String,
    pub changed: bool,
    pub blocked: Option<String>,
}

impl ModeOutcome {
    pub fn no_change(previous: impl Into<String>, next: impl Into<String>) -> Self {
        Self {
            previous: previous.into(),
            next: next.into(),
            changed: false,
            blocked: None,
        }
    }
}

pub fn available_modes(profile: &Profile) -> Vec<String> {
    let mut modes: Vec<String> = profile.mode_switch.modes.keys().cloned().collect();
    if !modes.iter().any(|m| m == "normal") {
        modes.push("normal".to_string());
    }
    modes.sort();
    modes.dedup();
    modes
}

/// User-facing mode switch. Mirrors `toggle_mode.sh` including the
/// `binds_guard.sh` check. A blocked switch is not an error.
pub fn switch_mode(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
    requested: &str,
    force: bool,
    env_base: &ChildEnv,
) -> Result<ModeOutcome> {
    switch_impl(hypr, store, profile, requested, force, env_base, false)
}

/// Applies a mode exactly, without the "press the active mode again -> normal"
/// toggle. Used by the GUI's Test button and `mode apply`; it bypasses the
/// keypress guard because it is an explicit, user-initiated action.
pub fn apply_exact(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
    requested: &str,
    env_base: &ChildEnv,
) -> Result<ModeOutcome> {
    switch_impl(hypr, store, profile, requested, true, env_base, true)
}

fn switch_impl(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
    requested: &str,
    force: bool,
    env_base: &ChildEnv,
    exact: bool,
) -> Result<ModeOutcome> {
    if !force {
        let snapshot = store.snapshot()?;
        let live = read_live(snapshot.minecraft_root.as_deref().map(std::path::Path::new));
        let (allowed, reason) = binds_allowed_reason(
            snapshot.binds_enabled,
            &live,
            SystemTime::now(),
            wall_lock_from_env(),
        );
        if !allowed {
            info!(%requested, reason, "mode switch ignored");
            return Ok(ModeOutcome {
                previous: snapshot.current_mode.unwrap_or_default(),
                next: requested.to_string(),
                changed: false,
                blocked: Some(reason.to_string()),
            });
        }
    }

    let window_address = store
        .window_address()?
        .filter(|value| !value.is_empty())
        .ok_or(Error::WindowNotFound)?;
    if !hypr.window_exists(&window_address)? {
        return Err(Error::WindowNotFound);
    }

    let previous = store.current_mode()?;
    let next = if exact {
        requested.to_string()
    } else if previous == requested {
        "normal".to_string()
    } else {
        requested.to_string()
    };
    if !exact && previous == next {
        return Ok(ModeOutcome::no_change(previous, next));
    }

    let target = resolved_mode(profile, &next);
    let size = target
        .size
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            Error::Mode(format!(
                "no size configured for mode {next:?} and no default size"
            ))
        })?;
    validate_size(size)?;

    let client = hypr.window(&window_address)?.ok_or(Error::WindowNotFound)?;
    let origin_monitor = client.monitor.clone();

    // A virtual viewer puts the game on a headless output the size of the mode.
    // Move first, then measure: the resize and its scale must use the monitor
    // the window ends up on, not the one it came from.
    let previous_virtual = !previous.is_empty() && is_virtual(profile, &previous);
    let target_virtual = size != "fullscreen" && is_virtual(profile, &next);
    let virtual_size = if target_virtual {
        let (w, h) = parse_dimensions(size)?;
        Some((w, h))
    } else {
        None
    };

    let mut virtual_capture = None;
    if let Some((w, h)) = virtual_size {
        let viewer_monitor = viewer::resolved(profile, &next)
            .and_then(|config| config.monitor.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "primary" && *name != "secondary")
            .map(str::to_string);
        let origin_name = origin_monitor
            .as_deref()
            .and_then(|id| hypr.monitor_by_id_or_name(id).ok().flatten())
            .map(|monitor| monitor.name);
        let explicit = viewer::resolved(profile, &next).and_then(|config| config.virtual_refresh);
        let refresh = virtual_output::refresh_for(
            hypr,
            viewer_monitor.as_deref(),
            origin_name.as_deref(),
            explicit,
        );
        let output = virtual_output::ensure(hypr, store, w, h, refresh)?;
        // Remember the physical monitor on the switch *into* the virtual mode:
        // once the window is there, its monitor is the headless output.
        if let Some(id) = origin_monitor.as_deref() {
            let previous_monitor = store.read(crate::state::LAST_MONITOR)?;
            if previous_monitor.as_deref() != Some(id) {
                store.set_last_monitor(id)?;
            }
        }
        hypr.move_window_to_monitor(&window_address, &output)?;
        info!(output = %output, "game window moved to the virtual output");
        virtual_capture = Some(output);
    } else if previous_virtual {
        // Leave the headless output through a real monitor move (coordinates
        // alone would keep the window on the output's workspace).
        match virtual_output::last_monitor_name(hypr, store) {
            Ok(Some(target)) => {
                if let Err(err) = hypr.move_window_to_monitor(&window_address, &target) {
                    warn!(%err, "could not move the game window off the virtual output");
                }
            }
            Ok(None) => warn!("no physical monitor recorded to leave the virtual output"),
            Err(err) => warn!(%err, "could not resolve the physical monitor"),
        }
    }

    let client = hypr.window(&window_address)?.ok_or(Error::WindowNotFound)?;
    let monitor_id = client.monitor.as_deref().ok_or_else(|| {
        Error::Mode("cannot determine the monitor of the Minecraft window".to_string())
    })?;
    let monitor = hypr
        .monitor_by_id_or_name(monitor_id)?
        .ok_or_else(|| Error::Mode(format!("monitor {monitor_id:?} not found")))?;
    let mut placement = WindowPlacement::Centered;
    let (width, height) = if size == "fullscreen" {
        let (w, h) = monitor.logical_size();
        // Anchor fullscreen at the monitor's top-left corner: the window
        // covers the full monitor and layer surfaces like waybar simply
        // overlay the top edge. Centering in the usable area would instead
        // hide the top edge behind the bar and push the bottom edge
        // off-screen.
        placement = WindowPlacement::Corner {
            x: monitor.x.round() as i32,
            y: monitor.y.round() as i32,
        };
        (w.round() as u32, h.round() as u32)
    } else if let Some((w, h)) = virtual_size {
        // The virtual output is exactly the mode size at scale 1, so the
        // logical size is the game pixel size; anchor it at the output's
        // corner to stay 1:1 even if a bar reserves space on it.
        placement = WindowPlacement::Corner {
            x: monitor.x.round() as i32,
            y: monitor.y.round() as i32,
        };
        (w, h)
    } else {
        let (w, h) = parse_dimensions(size)?;
        scaled_logical_size(size, w, h, &monitor.name, monitor.scale)?
    };

    let sensitivity = target
        .sensitivity
        .as_ref()
        .map(|v| v.as_hypr_value())
        .filter(|v| !v.trim().is_empty() && v.trim() != "null");

    let mut hook_env = env_base.merged_with(&{
        let mut extra = ChildEnv::new();
        extra.insert("WINDOW_ADDRESS", &window_address);
        extra.insert("PREVIOUS_MODE", &previous);
        extra.insert("NEXT_MODE", &next);
        extra
    });

    if !previous.is_empty() {
        let commands = hooks(profile, &previous, false);
        let results = run_commands(&commands, &hook_env, None, None, RunMode::Detached);
        log_failures("onExit", &results);
        if viewer::resolved(profile, &previous).is_some()
            && viewer::resolved(profile, &next).is_none()
        {
            // The viewer stays mapped and switches to black; mapping it again on
            // the next switch would steal focus and warp the cursor.
            if let Err(err) = viewer::set_visible(viewer::MAIN, store, false) {
                warn!(%err, "could not hide the viewer");
            }
        }
    }

    store.set_current_mode(&next)?;

    hypr.focus_window(&window_address)?;
    if let Err(err) = hypr.resize_and_place(&window_address, width, height, placement) {
        // The window is already on the virtual output; do not leave it there
        // where the user cannot see it.
        if virtual_capture.is_some() {
            if let Ok(Some(target)) = virtual_output::last_monitor_name(hypr, store) {
                let _ = hypr.move_window_to_monitor(&window_address, &target);
            }
        }
        return Err(err);
    }
    if let Some(value) = &sensitivity {
        hypr.set_sensitivity(value)?;
    }
    hypr.focus_window(&window_address)?;

    // On the virtual output the window's monitor is the headless output; the
    // last physical monitor was recorded when the mode was entered.
    if !target_virtual {
        if let Some(monitor_id) = client.monitor.as_deref() {
            let previous_monitor = store.read(crate::state::LAST_MONITOR)?;
            if previous_monitor.as_deref() != Some(monitor_id) {
                store.set_last_monitor(monitor_id)?;
            }
        }
    }

    // The projector window was mapped once at preload and is never touched
    // here: entering a mode only rewrites its control file.
    if profile.projector.is_some() {
        let game_monitor = if target_virtual {
            virtual_output::last_monitor_name(hypr, store)
                .ok()
                .flatten()
        } else {
            client.monitor.as_deref().and_then(|monitor_id| {
                hypr.monitor_by_id_or_name(monitor_id)
                    .ok()
                    .flatten()
                    .map(|monitor| monitor.name)
            })
        };
        update_projector(
            profile,
            &next,
            hypr,
            store,
            size,
            target_virtual,
            game_monitor.as_deref(),
            &monitor,
        );
    }

    hook_env.insert("CURRENT_MODE", &next);
    let commands = hooks(profile, &next, true);
    let results = run_commands(&commands, &hook_env, None, None, RunMode::Detached);
    log_failures("onEnter", &results);
    if let Some(config) = viewer::resolved(profile, &next) {
        // The capture source is the virtual output for `source: "virtual"`,
        // otherwise the monitor the game window is centred on;
        // `viewer.capture` still overrides both.
        let capture_monitor = match &virtual_capture {
            Some(output) => Some(output.clone()),
            None => match client.monitor.as_deref() {
                Some(monitor_id) => hypr
                    .monitor_by_id_or_name(monitor_id)
                    .ok()
                    .flatten()
                    .map(|m| m.name),
                None => None,
            },
        };
        let config = viewer::resolve_config(config, profile, hypr, capture_monitor.as_deref());
        let wanted = viewer::launch_args(
            viewer::MAIN,
            &config,
            capture_monitor.as_deref(),
            store,
            &Env::from_process(),
        );
        if viewer::running(viewer::MAIN, store) && viewer::args_match(viewer::MAIN, store, &wanted)
        {
            if let Err(err) = viewer::set_visible(viewer::MAIN, store, true) {
                warn!(%err, "could not show the viewer");
            }
        } else {
            if let Err(err) = viewer::install_focus_rule(viewer::MAIN, hypr) {
                warn!(%err, "could not add the viewer no-focus rule");
            }
            viewer::start(
                viewer::MAIN,
                &config,
                capture_monitor.as_deref(),
                store,
                &hook_env,
                &Env::from_process(),
            );
            if let Err(err) = viewer::set_visible(viewer::MAIN, store, true) {
                warn!(%err, "could not show the viewer");
            }
            // Hyprland focuses a new toplevel when it maps, so a freshly started
            // viewer takes the keyboard from the game until we hand it back.
            // Only a viewer that actually started can steal focus.
            if viewer::running(viewer::MAIN, store) {
                refocus_after_viewer(viewer::MAIN, window_address.clone(), config.clone());
            }
        }
    }

    // `width`/`height` are the requested logical window size; `size` stays the
    // configured game pixel size that hooks and the GUI know.
    info!(
        previous,
        next,
        mode_size = size,
        width,
        height,
        exact,
        "mode applied"
    );
    Ok(ModeOutcome {
        changed: previous != next,
        previous,
        next,
        blocked: None,
    })
}

/// Parses a `WxH` mode size into its two pixel dimensions.
fn parse_dimensions(size: &str) -> Result<(u32, u32)> {
    let (width, height) = size
        .split_once('x')
        .ok_or_else(|| Error::Mode(format!("invalid size {size:?}")))?;
    Ok((
        width
            .parse::<u32>()
            .map_err(|_| Error::Mode(format!("invalid width in {size:?}")))?,
        height
            .parse::<u32>()
            .map_err(|_| Error::Mode(format!("invalid height in {size:?}")))?,
    ))
}

/// Converts a configured game pixel size into the logical window size
/// Hyprland expects. Hyprland window geometry is in logical layout pixels,
/// while under XWayland with `xwayland:force_zero_scaling` the game renders in
/// physical pixels (`logical * monitor scale`). Dividing by the scale keeps
/// `size` meaning the game's pixel size.
///
/// Refuses sizes whose logical size is not whole, and sizes above the GL
/// texture limit; both would crash the game instead of merely looking wrong.
fn scaled_logical_size(
    size: &str,
    width: u32,
    height: u32,
    monitor_name: &str,
    scale: f64,
) -> Result<(u32, u32)> {
    let scale = if scale == 0.0 { 1.0 } else { scale };
    let logical_width = width as f64 / scale;
    let logical_height = height as f64 / scale;
    let logical_size = format!(
        "{}x{}",
        format_dimension(logical_width),
        format_dimension(logical_height)
    );
    if width as f64 > MAX_PHYSICAL_SIZE || height as f64 > MAX_PHYSICAL_SIZE {
        return Err(Error::Mode(format!(
            "mode size {size} on monitor {monitor_name} (scale {scale}) exceeds the {MAX_PHYSICAL_SIZE} GL texture limit (logical size {logical_size}); use a smaller mode size"
        )));
    }
    if !is_whole(logical_width) || !is_whole(logical_height) {
        return Err(Error::Mode(format!(
            "mode size {size} on monitor {monitor_name} (scale {scale}) needs the non-whole logical size {logical_size}; use a monitor with scale 1.0 or set the monitor scale to 1 for the session"
        )));
    }
    Ok((logical_width.round() as u32, logical_height.round() as u32))
}

/// Formats a possibly fractional pixel count without floating-point noise.
fn format_dimension(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if is_whole(rounded) {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn is_whole(value: f64) -> bool {
    (value - value.round()).abs() < 1e-9
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedMode {
    pub size: Option<String>,
    pub sensitivity: Option<crate::config::Sensitivity>,
}

/// Per-field fallback to `modeSwitch.default`, matching jq's `//`.
pub fn resolved_mode(profile: &Profile, mode: &str) -> ResolvedMode {
    let specific = profile.mode_switch.modes.get(mode);
    let size = specific
        .and_then(|config| config.size.clone())
        .or_else(|| profile.mode_switch.default.size.clone());
    let sensitivity = match specific.and_then(|config| config.sensitivity.clone()) {
        Some(value) => Some(value),
        None => profile.mode_switch.default.sensitivity.clone(),
    };
    ResolvedMode { size, sensitivity }
}

/// Whole-array fallback exactly like jq's `a[]? // default[]?`.
pub fn hooks(profile: &Profile, mode: &str, entering: bool) -> Vec<crate::config::Command> {
    let specific = profile.mode_switch.modes.get(mode);
    let selected = specific.map(|config| {
        if entering {
            &config.on_enter
        } else {
            &config.on_exit
        }
    });
    match selected {
        Some(commands) if !commands.is_empty() => commands.clone(),
        _ => {
            if entering {
                profile.mode_switch.default.on_enter.clone()
            } else {
                profile.mode_switch.default.on_exit.clone()
            }
        }
    }
}

/// Writes the projector's control file for the mode just entered: the layout's
/// panes with the capture geometry of this mode, or black when the mode has no
/// layout. Never starts or re-maps the projector (decision: only the preload
/// does that), so a crashed projector stays absent for the rest of the session.
#[allow(clippy::too_many_arguments)]
fn update_projector(
    profile: &Profile,
    mode: &str,
    hypr: &Hyprland,
    store: &StateStore,
    size: &str,
    virtual_mode: bool,
    game_monitor: Option<&str>,
    game_output: &Monitor,
) {
    let Some(projector_config) = profile.projector.as_ref() else {
        return;
    };
    let Some((layout_name, layout)) = profile.projector_layout(mode) else {
        if let Err(err) = viewer::write_control(store, &ControlFile::hidden()) {
            warn!(%err, "could not hide the projector");
        }
        return;
    };
    if !viewer::running(viewer::PROJECTOR, store) {
        warn!(
            mode,
            "projector is not running; there will be no projector this session"
        );
    }
    let Some(monitor_name) =
        viewer::resolve_projector_monitor(projector_config, profile, hypr, game_monitor)
    else {
        warn!(mode, "no monitor to show the projector on");
        return;
    };
    let Some(monitor) = hypr.monitor_by_id_or_name(&monitor_name).ok().flatten() else {
        warn!(monitor = %monitor_name, "projector monitor not found");
        return;
    };
    let output_size = (
        game_output.width.round().max(1.0) as u32,
        game_output.height.round().max(1.0) as u32,
    );
    // The window fills the output in `fullscreen`, is anchored at its corner on
    // a virtual output and is centred on a monitor otherwise.
    let window = if size == "fullscreen" {
        output_size
    } else {
        match parse_dimensions(size) {
            Ok(window) => window,
            Err(err) => {
                warn!(%err, "projector: invalid mode size");
                return;
            }
        }
    };
    let origin = if virtual_mode || size == "fullscreen" {
        (0, 0)
    } else {
        (
            (output_size.0 as i64 - window.0 as i64) / 2,
            (output_size.1 as i64 - window.1 as i64) / 2,
        )
    };
    let geometry = Geometry {
        window,
        capture: output_size,
        origin,
        projector: (
            monitor.width.round().max(1.0) as u32,
            monitor.height.round().max(1.0) as u32,
        ),
    };
    let (control, warnings) = projector::control(layout_name, layout, &geometry, &game_output.name);
    for warning in warnings {
        warn!("{warning}");
    }
    if let Err(err) = viewer::write_control(store, &control) {
        warn!(%err, "could not write the projector state");
    }
}

/// Hands the keyboard back to the game once the viewer window is mapped. The
/// viewer runs as a separate process, so we poll briefly for its window; the
/// mode switch already focused the game, but that was before the viewer existed
/// and Hyprland focuses a new toplevel when it maps.
fn refocus_after_viewer(
    instance: viewer::Instance,
    game_window: String,
    viewer_config: crate::config::ViewerConfig,
) {
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            let Ok(clients) = hypr.clients() else {
                return;
            };
            let Some(address) = clients
                .iter()
                .find(|client| client.class.as_deref() == Some(instance.class()))
                .map(|client| client.address.clone())
            else {
                continue;
            };
            viewer::prepare_window(&hypr, &address, &viewer_config);
            if let Err(err) = hypr.focus_window(&game_window) {
                warn!(%err, "could not hand focus back to the game window");
            }
            return;
        }
    });
}

fn log_failures(kind: &str, results: &[Result<crate::commands::CommandOutcome>]) {
    for result in results {
        match result {
            Ok(outcome) if !outcome.success => {
                warn!(kind, "background hook command failed");
            }
            Err(err) => warn!(kind, %err, "could not start hook command"),
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Command, ModeConfig, ModeSwitch, Sensitivity};
    use std::collections::BTreeMap;

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn hook_fallback_is_whole_array() {
        let mut profile = Profile::default();
        profile.mode_switch = ModeSwitch {
            default: ModeConfig {
                on_enter: vec![Command::Simple("default-enter".into())],
                on_exit: vec![Command::Simple("default-exit".into())],
                ..ModeConfig::default()
            },
            modes: BTreeMap::from([(
                "tall".to_string(),
                ModeConfig {
                    on_enter: vec![Command::Simple("tall-enter".into())],
                    ..ModeConfig::default()
                },
            )]),
            extra: BTreeMap::new(),
        };
        assert_eq!(hooks(&profile, "tall", true)[0].exec(), "tall-enter");
        assert_eq!(hooks(&profile, "tall", false)[0].exec(), "default-exit");
        assert_eq!(hooks(&profile, "unknown", true)[0].exec(), "default-enter");
    }

    #[test]
    fn sensitivity_fallback() {
        let mut profile = Profile::default();
        profile.mode_switch.default.sensitivity = Some(Sensitivity::Text("0.5".into()));
        profile.mode_switch.modes.insert(
            "a".into(),
            ModeConfig {
                sensitivity: Some(Sensitivity::Text("-0.9".into())),
                ..ModeConfig::default()
            },
        );
        profile
            .mode_switch
            .modes
            .insert("b".into(), ModeConfig::default());
        assert_eq!(
            resolved_mode(&profile, "a")
                .sensitivity
                .unwrap()
                .as_hypr_value(),
            "-0.9"
        );
        assert_eq!(
            resolved_mode(&profile, "b")
                .sensitivity
                .unwrap()
                .as_hypr_value(),
            "0.5"
        );
        assert_eq!(
            resolved_mode(&profile, "unknown")
                .sensitivity
                .unwrap()
                .as_hypr_value(),
            "0.5"
        );
    }

    #[test]
    fn scaled_size_divides_game_pixels_by_monitor_scale() {
        // `size` stays the game's pixel size; Hyprland gets logical pixels.
        assert_eq!(
            scaled_logical_size("350x750", 350, 750, "DP-1", 1.0).unwrap(),
            (350, 750)
        );
        assert_eq!(
            scaled_logical_size("350x750", 350, 750, "DP-1", 1.25).unwrap(),
            (280, 600)
        );
        assert_eq!(
            scaled_logical_size("900x1500", 900, 1500, "DP-1", 1.5).unwrap(),
            (600, 1000)
        );
        assert_eq!(
            scaled_logical_size("350x750", 350, 750, "DP-1", 2.0).unwrap(),
            (175, 375)
        );
        // The GL limit itself is still renderable.
        assert_eq!(
            scaled_logical_size("16384x16384", 16384, 16384, "DP-1", 1.0).unwrap(),
            (16384, 16384)
        );
        // A monitor reporting scale 0 is treated as unscaled (defensive).
        assert_eq!(
            scaled_logical_size("350x750", 350, 750, "DP-1", 0.0).unwrap(),
            (350, 750)
        );
        assert_eq!(
            scaled_logical_size("384x16384", 384, 16384, "DP-1", 0.0).unwrap(),
            (384, 16384)
        );
    }

    #[test]
    fn scaled_size_refuses_non_whole_logical_sizes() {
        let err = scaled_logical_size("384x16384", 384, 16384, "DP-1", 1.25)
            .unwrap_err()
            .to_string();
        for needle in ["384x16384", "DP-1", "1.25", "307.2x13107.2", "scale 1.0"] {
            assert!(err.contains(needle), "{needle:?} missing from {err}");
        }

        let err = scaled_logical_size("350x750", 350, 750, "DP-1", 1.5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("233.33x500"), "{err}");
        assert!(err.contains("monitor scale to 1"), "{err}");
    }

    #[test]
    fn scaled_size_refuses_sizes_above_the_gl_limit() {
        let err = scaled_logical_size("384x20480", 384, 20480, "DP-1", 1.0)
            .unwrap_err()
            .to_string();
        for needle in ["384x20480", "DP-1", "16384"] {
            assert!(err.contains(needle), "{needle:?} missing from {err}");
        }
        assert!(scaled_logical_size("16385x750", 16385, 750, "DP-1", 1.0).is_err());
        // The configured size is the game's pixel size: scaling cannot rescue it.
        assert!(scaled_logical_size("384x20480", 384, 20480, "DP-1", 2.0).is_err());
    }
}
