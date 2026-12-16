use std::sync::OnceLock;
use std::time::{Instant, SystemTime};

use tracing::{info, warn};

use crate::commands::{ChildEnv, RunMode, run_commands};
use crate::config::{Profile, validate_size};
use crate::error::{Error, Result};
use crate::hyprland::{Hyprland, Monitor, WindowPlacement};
use crate::projector::{self, ControlFile, Geometry};
use crate::projector_process;
use crate::state::StateStore;
use crate::state_machine::{binds_allowed_reason, read_live, wall_lock_from_env};
use crate::virtual_output;

/// GL max texture size. Minecraft renders into a framebuffer of the window
/// size in physical pixels, so a mode that needs more than this crashes.
const MAX_PHYSICAL_SIZE: f64 = 16384.0;

/// Opt-in timing for the mode-switch path, enabled with
/// `HYPRMCSR_SWITCH_TRACE=1`. When off it records one `Instant` and formats
/// nothing: every `mark` is a single boolean check.
struct SwitchTrace {
    start: Instant,
    enabled: bool,
}

impl SwitchTrace {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            enabled: switch_trace_enabled(),
        }
    }

    /// Monotonic milliseconds since the switch started, emitted as one line per
    /// step so a caller can see where the time went. Plain stderr (not `tracing`)
    /// so the opt-in trace also works from a bare example without a subscriber;
    /// the daemon's stderr is already redirected to `daemon.log`.
    fn mark(&self, step: &'static str) {
        if self.enabled {
            let elapsed_ms = self.start.elapsed().as_secs_f64() * 1000.0;
            eprintln!("hyprmcsr switch trace: {step} at {elapsed_ms:.3} ms");
        }
    }
}

fn switch_trace_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| matches!(std::env::var("HYPRMCSR_SWITCH_TRACE").as_deref(), Ok("1")))
}

/// A mode that puts the game on the headless output (`virtualOutput`).
fn is_virtual(profile: &Profile, mode: &str) -> bool {
    profile.virtual_output(mode)
}

/// Remembers the physical monitor a later switch back from the virtual output
/// should restore. A headless output never qualifies: on a virtual→virtual
/// switch the window's monitor is already the headless output, so the physical
/// monitor stored by the switch *into* the virtual mode is kept.
fn remember_last_physical_monitor(
    hypr: &Hyprland,
    store: &StateStore,
    monitor_id: Option<&str>,
) -> Result<()> {
    let Some(id) = monitor_id.filter(|id| !id.trim().is_empty()) else {
        return Ok(());
    };
    let monitor = match hypr.monitor_by_id_or_name(id) {
        Ok(Some(monitor)) => monitor,
        Ok(None) => return Ok(()),
        Err(err) => {
            // A failed lookup must not fail the mode switch; keep the monitor
            // that was remembered before.
            warn!(%err, "could not resolve the monitor for the last-monitor cache");
            return Ok(());
        }
    };
    if projector_process::is_headless(&monitor.name) {
        return Ok(());
    }
    store_last_monitor(store, id, &monitor)
}

/// Like [`remember_last_physical_monitor`], but against an already-fetched
/// monitor list. A failed lookup is not an error here either.
fn remember_last_physical_monitor_in(
    monitors: &[Monitor],
    store: &StateStore,
    monitor_id: Option<&str>,
) -> Result<()> {
    let Some(id) = monitor_id.filter(|id| !id.trim().is_empty()) else {
        return Ok(());
    };
    let Some(monitor) = crate::hyprland::monitor_in(monitors, id) else {
        return Ok(());
    };
    if projector_process::is_headless(&monitor.name) {
        return Ok(());
    }
    store_last_monitor(store, id, monitor)
}

fn store_last_monitor(store: &StateStore, id: &str, monitor: &Monitor) -> Result<()> {
    let stored = if monitor.id.is_empty() {
        id
    } else {
        monitor.id.as_str()
    };
    let previous_monitor = store.read(crate::state::LAST_MONITOR)?;
    if previous_monitor.as_deref() != Some(stored) {
        store.set_last_monitor(stored)?;
    }
    Ok(())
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
    let trace = SwitchTrace::new();
    trace.mark("start");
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
    let client = hypr.window(&window_address)?.ok_or(Error::WindowNotFound)?;
    trace.mark("window_resolved");
    let origin_monitor = client.monitor.clone();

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

    let mut moved_to_output = None;
    if let Some((w, h)) = virtual_size {
        // One monitor query for the origin name and the refresh it carries;
        // `ensure` still fetches its own list because it may have to create an
        // output first.
        let origin_monitors = hypr.monitors()?;
        let origin_name = origin_monitor
            .as_deref()
            .and_then(|id| crate::hyprland::monitor_in(&origin_monitors, id))
            .map(|monitor| monitor.name.clone());
        let refresh = virtual_output::refresh_for(&origin_monitors, origin_name.as_deref());
        let output = virtual_output::ensure(hypr, store, w, h, refresh)?;
        trace.mark("virtual_output.ensure");
        // Remember the physical monitor on the switch *into* the virtual mode:
        // once the window is there, its monitor is the headless output. On a
        // virtual→virtual switch the origin is already headless and is ignored,
        // keeping the earlier physical monitor. The pre-`ensure` list is still
        // valid: creating the headless output does not move a physical monitor.
        remember_last_physical_monitor_in(&origin_monitors, store, origin_monitor.as_deref())?;
        trace.mark("remember_monitor");
        hypr.move_window_to_monitor(&window_address, &output)?;
        trace.mark("move_window");
        info!(output = %output, "game window moved to the virtual output");
        moved_to_output = Some(output);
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
        trace.mark("leave_virtual");
    }

    let client = hypr.window(&window_address)?.ok_or(Error::WindowNotFound)?;
    let monitor_id = client.monitor.as_deref().ok_or_else(|| {
        Error::Mode("cannot determine the monitor of the Minecraft window".to_string())
    })?;
    let monitor = hypr
        .monitor_by_id_or_name(monitor_id)?
        .ok_or_else(|| Error::Mode(format!("monitor {monitor_id:?} not found")))?;
    trace.mark("monitor.query");
    let placement;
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
        let (logical_w, logical_h) = scaled_logical_size(size, w, h, &monitor.name, monitor.scale)?;
        // Centre on the whole monitor, not in the area a bar leaves free: the
        // projector draws on the monitor's geometry, and a bar must not shift
        // the window away from the centre. `centerwindow` would do exactly
        // that, so the corner is computed here.
        let (monitor_w, monitor_h) = monitor.logical_size();
        placement = WindowPlacement::Corner {
            x: (monitor.x + (monitor_w - logical_w as f64) / 2.0).round() as i32,
            y: (monitor.y + (monitor_h - logical_h as f64) / 2.0).round() as i32,
        };
        (logical_w, logical_h)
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
    }
    trace.mark("hooks.exit");

    store.set_current_mode(&next)?;
    trace.mark("mode.persisted");

    hypr.focus_window(&window_address)?;
    trace.mark("focus");
    if let Err(err) = hypr.resize_and_place(&window_address, width, height, placement) {
        // The window is already on the virtual output; do not leave it there
        // where the user cannot see it.
        if moved_to_output.is_some() {
            if let Ok(Some(target)) = virtual_output::last_monitor_name(hypr, store) {
                let _ = hypr.move_window_to_monitor(&window_address, &target);
            }
        }
        return Err(err);
    }
    trace.mark("resize_and_place");
    if let Some(value) = &sensitivity {
        hypr.set_sensitivity(value)?;
        trace.mark("sensitivity");
    }
    hypr.focus_window(&window_address)?;
    trace.mark("focus_restored");

    // On the virtual output the window's monitor is the headless output; the
    // last physical monitor was recorded when the mode was entered.
    if !target_virtual {
        remember_last_physical_monitor(hypr, store, client.monitor.as_deref())?;
    }

    // The projector window was mapped once at session start and is never
    // touched here: entering a mode only rewrites its control file.
    {
        trace.mark("update_projector.start");
        // One monitor query serves the game-monitor lookup, the projector
        // target resolution and the projector monitor itself.
        let monitors = hypr.monitors().unwrap_or_default();
        let game_monitor = if target_virtual {
            virtual_output::last_monitor_name_in(&monitors, store)
                .ok()
                .flatten()
        } else {
            client
                .monitor
                .as_deref()
                .and_then(|monitor_id| crate::hyprland::monitor_in(&monitors, monitor_id))
                .map(|monitor| monitor.name.clone())
        };
        // Where the window really is: Hyprland centres it in the usable area,
        // so a bar (waybar) shifts it away from the monitor centre.
        let window_at = hypr
            .window(&window_address)
            .ok()
            .flatten()
            .and_then(|client| client.at);
        update_projector(
            profile,
            &next,
            &monitors,
            store,
            size,
            target_virtual,
            game_monitor.as_deref(),
            &monitor,
            window_at,
        );
        trace.mark("update_projector.done");
    }
    trace.mark("control_written");

    hook_env.insert("CURRENT_MODE", &next);
    let commands = hooks(profile, &next, true);
    let results = run_commands(&commands, &hook_env, None, None, RunMode::Detached);
    log_failures("onEnter", &results);
    trace.mark("hooks.enter");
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
    trace.mark("end");
    Ok(ModeOutcome {
        changed: previous != next,
        previous,
        next,
        blocked: None,
    })
}

/// Parses a `WxH` mode size into its two pixel dimensions.
pub fn parse_dimensions(size: &str) -> Result<(u32, u32)> {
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

/// Rewrites the control file for the mode recorded as active. Called after a
/// profile save so a changed projector setup or background reaches the running
/// viewer without a manual mode switch. Failures keep the previous control
/// file on screen.
pub fn refresh_projector(hypr: &Hyprland, store: &StateStore, profile: &Profile) {
    let mode = match store.current_mode() {
        Ok(mode) if !mode.trim().is_empty() => mode,
        Ok(_) => return,
        Err(err) => {
            warn!(%err, "could not read the active mode to refresh the projector");
            return;
        }
    };
    let Some(address) = store
        .window_address()
        .ok()
        .flatten()
        .filter(|address| !address.trim().is_empty())
    else {
        return;
    };
    let client = match hypr.window(&address) {
        Ok(Some(client)) => client,
        Ok(None) => return,
        Err(err) => {
            warn!(%err, "could not read the game window to refresh the projector");
            return;
        }
    };
    let target = resolved_mode(profile, &mode);
    let Some(size) = target
        .size
        .as_deref()
        .map(str::trim)
        .filter(|size| !size.is_empty())
    else {
        warn!(mode, "projector: no size for the active mode");
        return;
    };
    if let Err(err) = validate_size(size) {
        warn!(%err, %mode, "projector: invalid mode size");
        return;
    }
    let target_virtual = size != "fullscreen" && is_virtual(profile, &mode);
    let monitors = match hypr.monitors() {
        Ok(monitors) => monitors,
        Err(err) => {
            warn!(%err, "could not read monitors to refresh the projector");
            return;
        }
    };
    let Some(monitor_id) = client.monitor.as_deref() else {
        warn!(%mode, "cannot determine the monitor of the Minecraft window");
        return;
    };
    let Some(monitor) = crate::hyprland::monitor_in(&monitors, monitor_id) else {
        warn!(monitor = %monitor_id, "projector monitor not found");
        return;
    };
    let game_monitor = if target_virtual {
        virtual_output::last_monitor_name_in(&monitors, store)
            .ok()
            .flatten()
    } else {
        Some(monitor.name.clone())
    };
    update_projector(
        profile,
        &mode,
        &monitors,
        store,
        size,
        target_virtual,
        game_monitor.as_deref(),
        monitor,
        client.at,
    );
}

/// Writes the projector's control file for the mode just entered: the layout's
/// panes with the capture geometry of this mode, or black when the mode has no
/// layout. Never starts or re-maps the projector (only session start does
/// that), so a crashed projector stays absent for the rest of the session.
#[allow(clippy::too_many_arguments)]
fn update_projector(
    profile: &Profile,
    mode: &str,
    monitors: &[Monitor],
    store: &StateStore,
    size: &str,
    virtual_mode: bool,
    game_monitor: Option<&str>,
    game_output: &Monitor,
    window_at: Option<(f64, f64)>,
) {
    let Some(mut setup) = profile.projector_setup(mode) else {
        if let Err(err) = projector_process::write_control(store, &ControlFile::hidden()) {
            warn!(%err, "could not hide the projector");
        }
        return;
    };
    // The `game` widget follows the virtual output: a virtual mode always shows
    // the centred game band, while a non-virtual mode never projects the game
    // (it would only copy what the projector monitor already shows).
    if !virtual_mode && setup.widgets.iter().any(|widget| widget.name == "game") {
        warn!(
            mode,
            "the game widget is only shown on a virtual output; leaving it out"
        );
    }
    setup.sync_game_widget(virtual_mode);
    if setup.widgets.is_empty() && !setup.has_background() {
        if let Err(err) = projector_process::write_control(store, &ControlFile::hidden()) {
            warn!(%err, "could not hide the projector");
        }
        return;
    }
    if !projector_process::running(store) {
        warn!(
            mode,
            "projector is not running; there will be no projector this session"
        );
    }
    let settings = profile.projector_settings();
    let configured_game_monitor = profile
        .monitors
        .as_ref()
        .and_then(|monitors| monitors.game_monitor());
    let Some(monitor_name) = projector_process::resolve_projector_monitor_name(
        settings.monitor(),
        monitors,
        configured_game_monitor,
        game_monitor,
    ) else {
        warn!(mode, "no monitor to show the projector on");
        return;
    };
    let Some(monitor) = crate::hyprland::monitor_in(monitors, &monitor_name) else {
        warn!(monitor = %monitor_name, "projector monitor not found");
        return;
    };
    let output_size = (
        game_output.width.round().max(1.0) as u32,
        game_output.height.round().max(1.0) as u32,
    );
    // The window fills the output in `fullscreen` and is anchored at its corner
    // on a virtual output. Otherwise its real position counts (Hyprland
    // centres it in the area a bar leaves free); the monitor centre is only
    // the fallback when Hyprland does not report it.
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
    } else if let Some(at) = window_at {
        window_origin(game_output, at)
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
    let minecraft_root = store
        .read(crate::state::MINECRAFT_ROOT)
        .ok()
        .flatten()
        .filter(|root| !root.is_empty());
    let configured =
        projector::read_client_options(minecraft_root.as_deref().map(std::path::Path::new));
    let gui_scale = projector::effective_gui_scale(window.0, window.1, configured);
    let shows_game = setup.widgets.iter().any(|widget| widget.name == "game");
    let layout = profile.projector_layout(mode);
    // The middle the widgets keep free: the band of a virtual mode that shows
    // the game, the real window when the projector is on the game's monitor,
    // otherwise nothing (the whole monitor is free). The `game` widget, if
    // shown, reserves its own centred rect in `place`.
    let game = projector::reserved_game_rect(
        &geometry,
        virtual_mode,
        shows_game,
        game_monitor == Some(monitor_name.as_str()),
    );
    let (specs, skips) = projector::widget_specs_with_skips(&setup, &geometry, gui_scale);
    for skip in skips {
        warn!("{skip}");
    }
    let flow = crate::projector_flow::effective_flow(&setup, geometry.projector, game, layout);
    let (placed, warnings) = match flow.as_ref() {
        Some(flow) => crate::projector_flow::place_with_flow(
            mode,
            geometry.projector,
            game,
            &specs,
            flow,
            layout,
        ),
        None => projector::place(mode, geometry.projector, game, &specs, layout),
    };
    for warning in warnings {
        warn!("{warning}");
    }
    let (control, warnings) = projector::control(
        &placed,
        &geometry,
        &game_output.name,
        setup.background.as_deref(),
    );
    for warning in warnings {
        warn!("{warning}");
    }
    if let Err(err) = projector_process::write_control(store, &control) {
        warn!(%err, "could not write the projector state");
    }
}

/// The window's top-left corner inside its monitor in physical pixels.
/// Hyprland reports positions in the logical layout; the monitor's pixels are
/// physical, so the offset is scaled.
fn window_origin(monitor: &Monitor, at: (f64, f64)) -> (i64, i64) {
    let scale = if monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    (
        ((at.0 - monitor.x) * scale).round() as i64,
        ((at.1 - monitor.y) * scale).round() as i64,
    )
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

    #[test]
    fn the_window_origin_follows_the_real_position() {
        let monitor = Monitor {
            id: "3".into(),
            name: "DP-10".into(),
            description: String::new(),
            x: 2560.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
            refresh_rate: 144.0,
            disabled: false,
            focused: true,
            available_modes: Vec::new(),
        };
        // Tall 350x750 centred below a 30 px bar: y 180, not the centre 165.
        assert_eq!(window_origin(&monitor, (3345.0, 180.0)), (785, 180));
        // On a scaled monitor the logical offset is scaled to pixels.
        let scaled = Monitor {
            scale: 1.5,
            width: 2880.0,
            height: 1620.0,
            ..monitor
        };
        assert_eq!(window_origin(&scaled, (2560.0 + 100.0, 20.0)), (150, 30));
    }
}
