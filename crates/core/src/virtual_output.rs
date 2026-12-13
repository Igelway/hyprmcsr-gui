//! A headless output exactly the size of a mode, used by
//! `modeSwitch.*.virtualOutput`.
//!
//! A boat-eye window is 384x16384: only a 1080-row band of it is ever on a
//! monitor, and capturing the *window* through the compositor stops at the
//! monitor height (Hyprland's `renderWindow` has a TODO for that). A headless
//! output of the full size does not have that limit: the game window fills it
//! 1:1 and the existing wlr-screencopy capture can read any region of it.
//!
//! The output is created once per session and reused: Hyprland names it
//! (`HEADLESS-1`, …), so the name is kept in the state directory. Modes of
//! different sizes reconfigure the same output.

use tracing::{info, warn};

use crate::error::{Error, Result};
use crate::hyprland::{Hyprland, Monitor};
use crate::state::{self, StateStore};

/// Gap between the last physical monitor and the virtual output. Without a gap
/// the pointer could walk straight from the monitor onto the invisible output.
const GAP: f64 = 128.0;

/// The output name recorded for this session, if any.
pub fn configured_name(store: &StateStore) -> Result<Option<String>> {
    Ok(store
        .read(state::VIRTUAL_OUTPUT)?
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty()))
}

/// The virtual output for a mode of `width`x`height` game pixels, created if
/// needed and configured to exactly that size at scale 1.
pub fn ensure(
    hypr: &Hyprland,
    store: &StateStore,
    width: u32,
    height: u32,
    refresh: f64,
) -> Result<String> {
    if width == 0 || height == 0 {
        return Err(Error::Mode(format!(
            "virtual output needs a real mode size, got {width}x{height}"
        )));
    }
    let monitors = hypr.monitors()?;

    if let Some(name) = configured_name(store)? {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == name) {
            // Reconfiguring an output that already has the requested mode
            // rebuilds the compositor layout for nothing; skip it so repeated
            // switches into the same virtual mode do no `apply_monitor`.
            if mode_matches(monitor, width, height, refresh) {
                return Ok(name);
            }
            configure(hypr, &name, width, height, refresh, monitor.x)?;
            return Ok(name);
        }
        // Hyprland restarted: the recorded output is gone.
        let _ = store.remove(state::VIRTUAL_OUTPUT);
    }

    let x = next_position(&monitors);
    let name = hypr.create_headless_output()?;
    match configure(hypr, &name, width, height, refresh, x) {
        Ok(()) => {
            store.write(state::VIRTUAL_OUTPUT, &name)?;
            info!(output = %name, width, height, refresh, "virtual output created");
            Ok(name)
        }
        Err(err) => {
            let _ = hypr.remove_output(&name);
            Err(err)
        }
    }
}

/// Applies the mode and position and verifies that Hyprland accepted it.
fn configure(
    hypr: &Hyprland,
    name: &str,
    width: u32,
    height: u32,
    refresh: f64,
    x: f64,
) -> Result<()> {
    let position = format!("{}x0", x.round() as i32);
    let mode = mode_string(width, height, refresh);
    hypr.apply_monitor(name, &mode, &position, 1.0)?;
    if size_matches(hypr, name, width, height)? {
        return Ok(());
    }
    // Some refresh rates are rejected for unusual sizes; 60 always works.
    let fallback = mode_string(width, height, 60.0);
    warn!(output = %name, mode, fallback, "virtual output mode not applied, retrying");
    hypr.apply_monitor(name, &fallback, &position, 1.0)?;
    if size_matches(hypr, name, width, height)? {
        return Ok(());
    }
    Err(Error::Mode(format!(
        "hyprland did not apply {mode} to the virtual output {name}"
    )))
}

fn size_matches(hypr: &Hyprland, name: &str, width: u32, height: u32) -> Result<bool> {
    Ok(hypr
        .monitors()?
        .iter()
        .find(|monitor| monitor.name == name)
        .is_some_and(|monitor| {
            monitor.width.round() as u32 == width
                && monitor.height.round() as u32 == height
                && (monitor.scale - 1.0).abs() < 1e-6
        }))
}

/// Whether a monitor is already at the requested mode. Rates compare with a
/// small tolerance because Hyprland reports crystal-derived values (143.98,
/// 59.94) for a nominal 144/60 request.
fn mode_matches(monitor: &Monitor, width: u32, height: u32, refresh: f64) -> bool {
    monitor.width.round() as u32 == width
        && monitor.height.round() as u32 == height
        && (monitor.scale - 1.0).abs() < 1e-6
        && (monitor.refresh_rate - refresh).abs() <= 0.5
}

/// The recorded physical monitor as a name, resolved from the id in the state
/// file (Hyprland's Lua dispatcher and `movewindow mon:` want a name).
pub fn last_monitor_name(hypr: &Hyprland, store: &StateStore) -> Result<Option<String>> {
    let Some(id) = recorded_last_monitor(store)? else {
        return Ok(None);
    };
    Ok(resolve_last_monitor(&hypr.monitors()?, &id))
}

/// Like [`last_monitor_name`], but against an already-fetched monitor list.
pub fn last_monitor_name_in(monitors: &[Monitor], store: &StateStore) -> Result<Option<String>> {
    let Some(id) = recorded_last_monitor(store)? else {
        return Ok(None);
    };
    Ok(resolve_last_monitor(monitors, &id))
}

fn recorded_last_monitor(store: &StateStore) -> Result<Option<String>> {
    let Some(id) = store.read(state::LAST_MONITOR)? else {
        return Ok(None);
    };
    let id = id.trim().to_string();
    Ok((!id.is_empty()).then_some(id))
}

fn resolve_last_monitor(monitors: &[Monitor], id: &str) -> Option<String> {
    // A stored headless output is never a place to return the game to; older
    // state files may still carry one.
    crate::hyprland::monitor_in(monitors, id)
        .filter(|monitor| !crate::projector_process::is_headless(&monitor.name))
        .map(|monitor| monitor.name.clone())
}

/// Moves the game window off the virtual output and removes it. Used on session
/// end, daemon shutdown and daemon start (orphan cleanup). Returns whether the
/// window had to be moved.
pub fn restore(hypr: &Hyprland, store: &StateStore) -> Result<bool> {
    let Some(name) = configured_name(store)? else {
        return Ok(false);
    };
    let mut moved = false;
    if let Some(address) = store.window_address()?.filter(|value| !value.is_empty()) {
        if hypr.window_exists(&address).unwrap_or(false) && window_on_output(hypr, &address, &name)?
        {
            match last_monitor_name(hypr, store)? {
                Some(target) => {
                    hypr.move_window_to_monitor(&address, &target)?;
                    moved = true;
                }
                None => {
                    warn!("virtual output: no physical monitor recorded to move the game back to")
                }
            }
        }
    }
    if hypr.monitors()?.iter().any(|monitor| monitor.name == name) {
        hypr.remove_output(&name)?;
        info!(output = %name, "virtual output removed");
    }
    store.remove(state::VIRTUAL_OUTPUT)?;
    Ok(moved)
}

/// Whether the window is currently on the named output.
pub fn window_on_output(hypr: &Hyprland, address: &str, name: &str) -> Result<bool> {
    let Some(client) = hypr.window(address)? else {
        return Ok(false);
    };
    let Some(monitor_id) = client.monitor.as_deref() else {
        return Ok(false);
    };
    Ok(hypr
        .monitor_by_id_or_name(monitor_id)?
        .is_some_and(|monitor| monitor.name == name))
}

/// Where a new virtual output goes: right of every enabled physical output, in
/// logical layout coordinates, with a gap so the pointer cannot walk onto it.
pub fn next_position(monitors: &[Monitor]) -> f64 {
    monitors
        .iter()
        .filter(|monitor| !monitor.disabled)
        .map(|monitor| monitor.x + monitor.logical_size().0)
        .fold(0.0, f64::max)
        + GAP
}

/// Refresh rate for the virtual output: the monitor the game was on, else 60.
/// Takes an already-fetched monitor list so the caller can reuse one query for
/// the origin lookup and the refresh.
pub fn refresh_for(monitors: &[Monitor], origin: Option<&str>) -> f64 {
    for name in [origin].into_iter().flatten() {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.name == name) {
            if monitor.refresh_rate > 1.0 {
                return monitor.refresh_rate;
            }
        }
    }
    60.0
}

/// `384x16384@144`, the monitor mode string Hyprland expects.
pub fn mode_string(width: u32, height: u32, refresh: f64) -> String {
    format!("{width}x{height}@{}", format_rate(refresh))
}

fn format_rate(rate: f64) -> String {
    let rate = if rate > 1.0 { rate } else { 60.0 };
    if (rate - rate.round()).abs() < 0.005 {
        format!("{}", rate.round() as i64)
    } else {
        format!("{rate:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, name: &str, x: f64, width: f64, scale: f64) -> Monitor {
        Monitor {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            x,
            y: 0.0,
            width,
            height: 1080.0,
            scale,
            refresh_rate: 144.0,
            disabled: false,
            focused: false,
            available_modes: Vec::new(),
        }
    }

    #[test]
    fn position_is_right_of_scaled_monitors() {
        let monitors = [
            monitor("3", "DP-9", 2560.0, 1920.0, 1.0),
            monitor("2", "DP-4", 4480.0, 2560.0, 1.25),
            monitor("0", "DP-2", 6528.0, 1920.0, 1.0),
        ];
        // 6528 + 1920 is the right edge; a scaled monitor to the right would
        // count with its logical width, not its physical one.
        assert_eq!(next_position(&monitors), 6528.0 + 1920.0 + GAP);
        assert_eq!(
            next_position(&[monitor("2", "DP-4", 0.0, 2560.0, 1.25)]),
            2048.0 + GAP
        );
        assert_eq!(next_position(&[]), GAP);
    }

    #[test]
    fn mode_strings() {
        assert_eq!(mode_string(384, 16384, 144.0), "384x16384@144");
        assert_eq!(mode_string(350, 750, 143.98), "350x750@143.98");
        assert_eq!(mode_string(350, 750, 0.0), "350x750@60");
    }

    #[test]
    fn last_monitor_name_never_returns_a_headless_output() {
        struct Fake;
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, args: &[String]) -> Result<String> {
                assert_eq!(args.first().map(String::as_str), Some("monitors"));
                Ok(r#"[
                    {"id":0,"name":"DP-2","x":0,"y":0,"width":1920,"height":1080,"scale":1},
                    {"id":1,"name":"HEADLESS-1","x":2048,"y":0,"width":384,"height":16384,"scale":1}
                ]"#
                .to_string())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let store = crate::state::StateStore::new(dir.path());
        let hypr = Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake));

        store.set_last_monitor("0").unwrap();
        assert_eq!(
            last_monitor_name(&hypr, &store).unwrap().as_deref(),
            Some("DP-2")
        );
        // A legacy headless id is not a physical monitor to move back to.
        store.set_last_monitor("1").unwrap();
        assert_eq!(last_monitor_name(&hypr, &store).unwrap(), None);
    }

    #[test]
    fn rate_follows_the_game_monitor() {
        struct Fake;
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, args: &[String]) -> Result<String> {
                assert_eq!(args.first().map(String::as_str), Some("monitors"));
                Ok(r#"[
                    {"id":0,"name":"DP-2","x":0,"y":0,"width":1920,"height":1080,"scale":1,"refreshRate":60},
                    {"id":3,"name":"DP-9","x":1920,"y":0,"width":1920,"height":1080,"scale":1,"refreshRate":144}
                ]"#
                .to_string())
            }
        }
        let hypr = Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake));
        let monitors = hypr.monitors().unwrap();
        assert_eq!(refresh_for(&monitors, Some("DP-2")), 60.0);
        assert_eq!(refresh_for(&monitors, Some("DP-9")), 144.0);
        assert_eq!(refresh_for(&monitors, Some("missing")), 60.0);
        assert_eq!(refresh_for(&monitors, None), 60.0);
    }

    #[test]
    fn an_output_with_the_requested_mode_is_not_reconfigured() {
        use std::sync::{Arc, Mutex};

        struct Fake(Arc<Mutex<Vec<String>>>);
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, args: &[String]) -> Result<String> {
                self.0.lock().unwrap().push(args.join(" "));
                Ok(r#"[
                    {"id":0,"name":"DP-2","x":0,"y":0,"width":1920,"height":1080,"scale":1,"refreshRate":60},
                    {"id":3,"name":"HEADLESS-1","x":3000,"y":0,"width":384,"height":16384,"scale":1,"refreshRate":144.006}
                ]"#
                .to_string())
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let hypr =
            Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(calls.clone())));
        let dir = tempfile::tempdir().unwrap();
        let store = crate::state::StateStore::new(dir.path());
        store.write(state::VIRTUAL_OUTPUT, "HEADLESS-1").unwrap();

        // Already 384x16384 at a nominal 144 Hz: reuse it without an
        // `apply_monitor` (which would rebuild the layout).
        assert_eq!(
            ensure(&hypr, &store, 384, 16384, 144.0).unwrap(),
            "HEADLESS-1"
        );
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .all(|call| !call.contains("hl.monitor")),
            "{:?}",
            calls.lock().unwrap()
        );
    }

    #[test]
    fn a_size_or_rate_change_reconfigures_the_output() {
        use std::sync::{Arc, Mutex};

        struct Fake(Arc<Mutex<Vec<String>>>);
        impl crate::hyprland::HyprctlRunner for Fake {
            fn run(&self, args: &[String]) -> Result<String> {
                self.0.lock().unwrap().push(args.join(" "));
                Ok(r#"[
                    {"id":0,"name":"DP-2","x":0,"y":0,"width":1920,"height":1080,"scale":1,"refreshRate":60},
                    {"id":3,"name":"HEADLESS-1","x":3000,"y":0,"width":384,"height":16384,"scale":1,"refreshRate":60}
                ]"#
                .to_string())
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let hypr =
            Hyprland::with_runner(crate::hyprland::IpcMode::Lua, Box::new(Fake(calls.clone())));
        let dir = tempfile::tempdir().unwrap();
        let store = crate::state::StateStore::new(dir.path());
        store.write(state::VIRTUAL_OUTPUT, "HEADLESS-1").unwrap();

        // A different requested rate must still reconfigure.
        ensure(&hypr, &store, 384, 16384, 144.0).unwrap();
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.contains("hl.monitor")),
            "{:?}",
            calls.lock().unwrap()
        );
    }
}
