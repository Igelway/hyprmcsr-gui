use std::time::{Duration, SystemTime};

use tracing::{info, warn};

use crate::commands::{ChildEnv, RunMode, run_commands};
use crate::config::{Profile, validate_size};
use crate::error::{Error, Result};
use crate::hyprland::{Hyprland, WindowPlacement};
use crate::paths::Env;
use crate::state::StateStore;
use crate::state_machine::{binds_allowed_reason, read_live, wall_lock_from_env};
use crate::viewer;

const MAX_PHYSICAL_SIZE: f64 = 16384.0;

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
    let mut placement = WindowPlacement::Centered;
    let (width, height) = if size == "fullscreen" {
        let monitor_id = client.monitor.as_deref().ok_or_else(|| {
            Error::Mode("cannot determine the monitor of the Minecraft window".to_string())
        })?;
        let monitor = hypr
            .monitor_by_id_or_name(monitor_id)?
            .ok_or_else(|| Error::Mode(format!("monitor {monitor_id:?} not found")))?;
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
    } else {
        let (w, h) = size
            .split_once('x')
            .ok_or_else(|| Error::Mode(format!("invalid size {size:?}")))?;
        (
            w.parse::<u32>()
                .map_err(|_| Error::Mode(format!("invalid width in {size:?}")))?,
            h.parse::<u32>()
                .map_err(|_| Error::Mode(format!("invalid height in {size:?}")))?,
        )
    };

    if size != "fullscreen" {
        let monitor_id = client.monitor.as_deref().ok_or_else(|| {
            Error::Mode("cannot determine the monitor of the Minecraft window".to_string())
        })?;
        let monitor = hypr
            .monitor_by_id_or_name(monitor_id)?
            .ok_or_else(|| Error::Mode(format!("monitor {monitor_id:?} not found")))?;
        validate_scaled_size(size, width, height, monitor.scale)?;
    }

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
            if let Err(err) = viewer::set_visible(store, false) {
                warn!(%err, "could not hide the viewer");
            }
        }
    }

    store.set_current_mode(&next)?;

    hypr.focus_window(&window_address)?;
    hypr.resize_and_place(&window_address, width, height, placement)?;
    if let Some(value) = &sensitivity {
        hypr.set_sensitivity(value)?;
    }
    hypr.focus_window(&window_address)?;

    if let Some(monitor_id) = client.monitor.as_deref() {
        let previous_monitor = store.read(crate::state::LAST_MONITOR)?;
        if previous_monitor.as_deref() != Some(monitor_id) {
            store.set_last_monitor(monitor_id)?;
        }
    }

    hook_env.insert("CURRENT_MODE", &next);
    let commands = hooks(profile, &next, true);
    let results = run_commands(&commands, &hook_env, None, None, RunMode::Detached);
    log_failures("onEnter", &results);
    if let Some(config) = viewer::resolved(profile, &next) {
        // The capture source is the monitor the game window is centred on;
        // `viewer.capture` overrides it.
        let capture_monitor = match client.monitor.as_deref() {
            Some(monitor_id) => hypr
                .monitor_by_id_or_name(monitor_id)
                .ok()
                .flatten()
                .map(|m| m.name),
            None => None,
        };
        let config = viewer::resolve_config(config, profile, hypr, capture_monitor.as_deref());
        let wanted = viewer::launch_args(
            &config,
            capture_monitor.as_deref(),
            store,
            &Env::from_process(),
        );
        if viewer::running(store) && viewer::args_match(store, &wanted) {
            if let Err(err) = viewer::set_visible(store, true) {
                warn!(%err, "could not show the viewer");
            }
        } else {
            if let Err(err) = viewer::install_focus_rule(hypr) {
                warn!(%err, "could not add the viewer no-focus rule");
            }
            viewer::start(
                &config,
                capture_monitor.as_deref(),
                store,
                &hook_env,
                &Env::from_process(),
            );
            if let Err(err) = viewer::set_visible(store, true) {
                warn!(%err, "could not show the viewer");
            }
            // Hyprland focuses a new toplevel when it maps, so a freshly started
            // viewer takes the keyboard from the game until we hand it back.
            refocus_after_viewer(window_address.clone(), config.monitor.clone());
        }
    }

    info!(previous, next, width, height, exact, "mode applied");
    Ok(ModeOutcome {
        changed: previous != next,
        previous,
        next,
        blocked: None,
    })
}

/// Rejects a window size that the monitor scale would turn into more than
/// 16384 physical pixels or a non-integer logical size. Minecraft renders in
/// physical pixels under XWayland, so such a resize crashes the game instead
/// of merely looking wrong.
fn validate_scaled_size(size: &str, width: u32, height: u32, scale: f64) -> Result<()> {
    let scale = if scale == 0.0 { 1.0 } else { scale };
    let physical_width = width as f64 * scale;
    let physical_height = height as f64 * scale;
    if physical_width > MAX_PHYSICAL_SIZE || physical_height > MAX_PHYSICAL_SIZE {
        return Err(Error::Mode(format!(
            "size {size} at monitor scale {scale} is {physical_width}x{physical_height} physical pixels, above the {MAX_PHYSICAL_SIZE} limit"
        )));
    }
    let logical_width = width as f64 / scale;
    let logical_height = height as f64 / scale;
    if !is_whole(logical_width) || !is_whole(logical_height) {
        return Err(Error::Mode(format!(
            "size {size} at monitor scale {scale} has a non-integer logical size of {logical_width}x{logical_height}"
        )));
    }
    Ok(())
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

/// Hands the keyboard back to the game once the viewer window is mapped. The
/// viewer runs as a separate process, so we poll briefly for its window; the
/// mode switch already focused the game, but that was before the viewer existed
/// and Hyprland focuses a new toplevel when it maps.
fn refocus_after_viewer(game_window: String, viewer_monitor: Option<String>) {
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            let Ok(clients) = hypr.clients() else {
                return;
            };
            let Some(address) = clients
                .iter()
                .find(|client| client.class.as_deref() == Some(viewer::WINDOW_CLASS))
                .map(|client| client.address.clone())
            else {
                continue;
            };
            viewer::prepare_window(&hypr, &address, viewer_monitor.as_deref());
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
}
