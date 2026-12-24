use std::path::Path;
use std::thread;
use std::time::Duration;

use tracing::{debug, info, warn};

use crate::binds;
use crate::commands::{ChildEnv, RunMode, spawn_detached};
use crate::config::{self, LauncherBackend, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::mcsrlauncher;
use crate::observer::Engine;
use crate::paths::Paths;
use crate::prism::{self, PrismContext};
use crate::projector_process;
use crate::state::{self, StateStore};

#[derive(Debug, Clone)]
pub struct StartOptions {
    pub start_tools: bool,
    pub close_prism: bool,
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            start_tools: true,
            close_prism: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SessionReport {
    pub warnings: Vec<String>,
    pub binds_applied: usize,
    pub binds_errors: Vec<String>,
    pub wrapper_updated: usize,
    pub autolaunch: Option<String>,
    pub observe_state: bool,
    pub monitors_applied: usize,
    pub kanata_config_hash: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DestroyReport {
    pub warnings: Vec<String>,
    pub binds_removed: usize,
    pub monitors_restored: usize,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchReport {
    pub instance_id: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum MinecraftLaunchPlan {
    Mcsr(mcsrlauncher::LaunchPlan),
    Prism {
        prism_ctx: PrismContext,
        instance_id: String,
    },
}

impl MinecraftLaunchPlan {
    pub fn instance_id(&self) -> &str {
        match self {
            MinecraftLaunchPlan::Mcsr(plan) => &plan.instance_id,
            MinecraftLaunchPlan::Prism { instance_id, .. } => instance_id,
        }
    }
}

/// Resolves the configured launcher without spawning anything. `Ok(None)` means
/// the profile is simply not configured to auto-launch an instance (Prism
/// without an `instanceId`); the explicit RPC turns that into a typed error.
pub fn plan_minecraft_launch(
    paths: &Paths,
    profile: &Profile,
) -> Result<Option<MinecraftLaunchPlan>> {
    match profile.minecraft.launcher() {
        LauncherBackend::Mcsr => Ok(Some(MinecraftLaunchPlan::Mcsr(mcsrlauncher::launch_plan(
            profile, &paths.env,
        )?))),
        LauncherBackend::Prism => {
            let Some(instance_id) = prism::resolve_instance_ids(paths, profile)?
                .into_iter()
                .next()
            else {
                return Ok(None);
            };
            Ok(Some(MinecraftLaunchPlan::Prism {
                prism_ctx: PrismContext::resolve(profile, &paths.env),
                instance_id,
            }))
        }
    }
}

/// Cheap, non-I/O check for the GUI button. The launch RPC still resolves and
/// validates the real plan before spawning.
pub fn minecraft_launch_configured(profile: &Profile) -> bool {
    match profile.minecraft.launcher() {
        LauncherBackend::Mcsr => profile
            .minecraft
            .mcsr_launcher
            .as_ref()
            .is_some_and(|launcher| {
                launcher.base_dir().is_some()
                    && launcher.launcher().is_some()
                    && launcher.instance_id().is_some()
            }),
        LauncherBackend::Prism => {
            profile
                .minecraft
                .prism_launcher
                .as_ref()
                .is_some_and(|launcher| {
                    let instance = launcher
                        .instance_id
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty() && id != "null");
                    let script = launcher
                        .instance_id_script
                        .as_deref()
                        .is_some_and(|script| !script.trim().is_empty() && script != "null");
                    instance || script
                })
        }
    }
}

/// Spawns the launcher described by `plan` with the existing session
/// environment and log files. It does not touch binds, monitors, the observer
/// or the state machine.
pub fn launch_minecraft(
    plan: &MinecraftLaunchPlan,
    env: &ChildEnv,
    log_dir: &Path,
) -> Result<LaunchReport> {
    match plan {
        MinecraftLaunchPlan::Mcsr(plan) => {
            thread::sleep(Duration::from_secs(2));
            spawn_detached(
                &plan.program,
                &plan.args,
                env,
                Some(&plan.cwd),
                Some(&log_dir.join("mcsrlauncher.log")),
                true,
            )?;
            Ok(LaunchReport {
                instance_id: plan.instance_id.clone(),
                warnings: Vec::new(),
            })
        }
        MinecraftLaunchPlan::Prism {
            prism_ctx,
            instance_id,
        } => {
            thread::sleep(Duration::from_secs(2));
            let argv = prism_ctx.launch_argv(instance_id);
            let args: Vec<String> = argv.into_iter().skip(1).collect();
            spawn_detached(
                &argv_program(prism_ctx),
                &args,
                env,
                None,
                Some(&log_dir.join("prismlauncher.log")),
                true,
            )?;
            Ok(LaunchReport {
                instance_id: instance_id.clone(),
                warnings: Vec::new(),
            })
        }
    }
}

fn launch_env(
    paths: &Paths,
    profile: &Profile,
    store: &StateStore,
    prism_ctx: &PrismContext,
) -> Result<ChildEnv> {
    let snapshot = store.snapshot()?;
    let backend = profile.minecraft.launcher();
    let mut env = ChildEnv::from_state(paths, &snapshot);
    env.insert("PRISM_PREFIX", prism_ctx.prefix.display().to_string());
    let minecraft_root = match backend {
        LauncherBackend::Mcsr => {
            mcsrlauncher::minecraft_root(profile, &paths.env).map(|root| root.display().to_string())
        }
        LauncherBackend::Prism => snapshot.minecraft_root.clone(),
    };
    if let Some(root) = &minecraft_root {
        env.insert("MINECRAFT_ROOT", root);
        if backend == LauncherBackend::Mcsr {
            // Let the observer follow the selected instance even before the
            // wrapper monitor has seen `INST_MC_DIR`.
            let _ = store.set_minecraft_root(root);
            if let Some(id) = profile
                .minecraft
                .mcsr_launcher
                .as_ref()
                .and_then(|launcher| launcher.instance_id())
            {
                let _ = store.set_prism_instance_id(id);
            }
        }
    }
    Ok(env)
}

fn configure_wrapper_for_session(
    paths: &Paths,
    profile: &Profile,
    hypr: &Hyprland,
    prism_ctx: &PrismContext,
    binary: &str,
    close_prism: bool,
) -> (usize, Vec<String>) {
    match profile.minecraft.launcher() {
        LauncherBackend::Mcsr => match mcsrlauncher::configure_wrapper(paths, profile, binary) {
            Ok(outcome) => (outcome.updated, outcome.warning.into_iter().collect()),
            Err(err) => (
                0,
                vec![format!("could not configure MCSR Launcher wrapper: {err}")],
            ),
        },
        LauncherBackend::Prism => {
            match prism::configure_wrapper(paths, profile, prism_ctx, hypr, binary, close_prism) {
                Ok(updated) => (updated, Vec::new()),
                Err(Error::PrismRunning) => (
                    0,
                    vec!["PrismLauncher is running; wrapper command was not updated".to_string()],
                ),
                Err(err) => (
                    0,
                    vec![format!("could not configure PrismLauncher wrapper: {err}")],
                ),
            }
        }
    }
}

pub fn start(
    paths: &Paths,
    profile: &Profile,
    hypr: &Hyprland,
    store: &StateStore,
    options: &StartOptions,
) -> Result<SessionReport> {
    let mut report = SessionReport::default();

    store.write(state::PROFILE, &paths.profile)?;

    let stale = store
        .clear_stale_instance_if_missing(|address| hypr.window_exists(address).unwrap_or(false))?;
    if stale {
        info!("cleared stale window/instance state");
    }

    if store.read(state::ORIGINAL_SENSITIVITY)?.is_none() {
        match hypr.get_sensitivity() {
            Ok(Some(value)) => {
                store.write(state::ORIGINAL_SENSITIVITY, &value)?;
            }
            Ok(None) => debug!("could not read current sensitivity"),
            Err(err) => debug!(%err, "could not read current sensitivity"),
        }
    }

    if profile
        .monitors
        .as_ref()
        .is_some_and(|config| config.enabled())
    {
        match crate::monitors::apply_start(hypr, store, profile) {
            Ok(monitor_report) => {
                report.monitors_applied = monitor_report.applied.len();
                report.warnings.extend(monitor_report.warnings);
            }
            Err(err) => report
                .warnings
                .push(format!("could not apply the monitor layout: {err}")),
        }
    }

    let binary = binary_path();
    let bind_report = binds::install_binds(hypr, profile, &binary, &paths.profile)?;
    report.binds_applied = bind_report.applied;
    report.binds_errors = bind_report.errors;
    store.set_binds_enabled(true)?;

    let backend = profile.minecraft.launcher();
    let prism_ctx = PrismContext::resolve(profile, &paths.env);
    let (wrapper_updated, wrapper_warnings) = configure_wrapper_for_session(
        paths,
        profile,
        hypr,
        &prism_ctx,
        &binary,
        options.close_prism,
    );
    report.wrapper_updated = wrapper_updated;
    report.warnings.extend(wrapper_warnings);

    let env = launch_env(paths, profile, store, &prism_ctx)?;
    let log_dir = paths.log_dir()?;

    if options.start_tools && !profile.on_start.is_empty() {
        for command in &profile.on_start {
            if let Some(hint) = crate::commands::sudo_hint(command.exec()) {
                report.warnings.push(hint);
            }
        }
        let results = crate::commands::run_commands(
            &profile.on_start,
            &env,
            Some(&log_dir),
            Some("onStart"),
            RunMode::Detached,
        );
        for result in results {
            if let Err(err) = result {
                report
                    .warnings
                    .push(format!("onStart command failed to start: {err}"));
            }
        }
    }

    let auto_launch = match backend {
        LauncherBackend::Mcsr => profile
            .minecraft
            .mcsr_launcher
            .as_ref()
            .map(|launcher| launcher.auto_launch())
            .unwrap_or(false),
        LauncherBackend::Prism => profile
            .minecraft
            .prism_launcher
            .as_ref()
            .map(|launcher| launcher.auto_launch())
            .unwrap_or(false),
    };
    if auto_launch {
        let label = match backend {
            LauncherBackend::Mcsr => "MCSR Launcher",
            LauncherBackend::Prism => "PrismLauncher",
        };
        let plan = match plan_minecraft_launch(paths, profile) {
            Ok(plan) => plan,
            Err(err) => {
                if backend == LauncherBackend::Prism {
                    return Err(err);
                }
                report
                    .warnings
                    .push(format!("could not autolaunch {label}: {err}"));
                None
            }
        };
        if let Some(plan) = plan {
            match launch_minecraft(&plan, &env, &log_dir) {
                Ok(launched) => {
                    report.autolaunch = Some(launched.instance_id);
                    report.warnings.extend(launched.warnings);
                    info!(launcher = label, "autolaunched Minecraft instance");
                }
                Err(err) => report
                    .warnings
                    .push(format!("could not autolaunch {label}: {err}")),
            }
        }
    }

    if let Err(err) = cache_monitor_centers(hypr, store) {
        report
            .warnings
            .push(format!("could not cache monitor centers: {err}"));
    }

    start_session_projector(paths, profile, hypr, store, &mut report);

    report.observe_state = profile.observe_state_enabled();
    report.kanata_config_hash = crate::kanata::load_state(paths).config_hash;

    Ok(report)
}

/// Starts the projector for the whole session, not for the game window, so it
/// is already mapped when Minecraft appears. Called last in [`start`], where
/// nothing can fail any more: a failed start must not leave a viewer behind.
/// Failures are warnings.
fn start_session_projector(
    paths: &Paths,
    profile: &Profile,
    hypr: &Hyprland,
    store: &StateStore,
    report: &mut SessionReport,
) {
    if !profile.wants_projector() {
        return;
    }
    let game_window = store
        .window_address()
        .ok()
        .flatten()
        .filter(|address| !address.is_empty() && hypr.window_exists(address).unwrap_or(false));
    let game_monitor = game_window
        .as_deref()
        .and_then(|address| hypr.monitor_for_window(address).ok().flatten())
        .map(|monitor| monitor.name);
    let monitor = crate::projector_process::resolve_projector_monitor(
        &profile.projector_settings(),
        profile,
        hypr,
        game_monitor.as_deref(),
    );
    match monitor {
        Some(monitor) => match store.snapshot() {
            Ok(snapshot) => {
                let env_base = ChildEnv::from_state(paths, &snapshot);
                crate::projector_process::start_projector(
                    profile,
                    &monitor,
                    game_window.as_deref(),
                    store,
                    &env_base,
                );
            }
            Err(err) => report
                .warnings
                .push(format!("could not read the state for the projector: {err}")),
        },
        None => report
            .warnings
            .push("no monitor to show the projector on".to_string()),
    }
}

fn argv_program(ctx: &PrismContext) -> String {
    if ctx.flatpak {
        "flatpak".to_string()
    } else {
        "prismlauncher".to_string()
    }
}

pub fn destroy(
    paths: &Paths,
    profile: &Profile,
    hypr: &Hyprland,
    store: &StateStore,
    exclude_observer_pid: Option<u32>,
) -> Result<DestroyReport> {
    let mut report = DestroyReport::default();

    // First, so an error further down never leaves the viewer running.
    if let Err(err) = crate::projector_process::stop(store) {
        report
            .warnings
            .push(format!("could not stop the projector: {err}"));
    }

    let bind_report = binds::unbind_all(hypr, profile)?;
    report.binds_removed = bind_report.applied;
    if !bind_report.errors.is_empty() {
        report.warnings.extend(bind_report.errors);
    }

    if let Err(err) = crate::virtual_output::restore(hypr, store) {
        report
            .warnings
            .push(format!("could not remove the virtual output: {err}"));
    }

    let snapshot = store.snapshot()?;
    let env = ChildEnv::from_state(paths, &snapshot);
    let on_destroy: Vec<_> = profile
        .on_destroy
        .iter()
        .filter(|command| config::parse_legacy_world_cleanup(command.exec()).is_none())
        .cloned()
        .collect();
    if !on_destroy.is_empty() {
        let log_dir = paths.log_dir()?;
        let results = crate::commands::run_commands(
            &on_destroy,
            &env,
            Some(&log_dir),
            Some("onDestroy"),
            RunMode::Wait,
        );
        for result in results {
            if let Err(err) = result {
                report
                    .warnings
                    .push(format!("onDestroy command failed: {err}"));
            }
        }
    }

    run_world_cleanup(paths, profile, store, &mut report);

    if profile
        .monitors
        .as_ref()
        .is_some_and(|config| config.enabled())
    {
        match crate::monitors::apply_restore(hypr, store, profile) {
            Ok(monitor_report) => {
                report.monitors_restored = monitor_report.applied.len();
                report.warnings.extend(monitor_report.warnings);
            }
            Err(err) => report
                .warnings
                .push(format!("could not restore the monitor layout: {err}")),
        }
    }

    stop_observer_process(store, exclude_observer_pid)?;

    if let Some(value) = store.read(state::ORIGINAL_SENSITIVITY)? {
        if !value.trim().is_empty() {
            if let Err(err) = hypr.set_sensitivity(&value) {
                report
                    .warnings
                    .push(format!("could not restore sensitivity: {err}"));
            }
        }
    }

    store.clear_transient()?;
    Ok(report)
}

/// Applies the profile's automatic world cleanup once per session stop. The
/// structured setting wins over the legacy onDestroy command; missing roots and
/// cleanup errors become warnings so the rest of the stop still succeeds.
fn run_world_cleanup(
    paths: &Paths,
    profile: &Profile,
    store: &StateStore,
    report: &mut DestroyReport,
) {
    let Some(cleanup) = profile.effective_world_cleanup() else {
        return;
    };
    if !cleanup.enabled() {
        return;
    }
    match crate::worlds::delete(
        paths,
        profile,
        store,
        cleanup.regex(),
        cleanup.keep() as usize,
        None,
    ) {
        Ok(deleted) if !deleted.is_empty() => {
            info!(count = deleted.len(), "deleted old Minecraft worlds");
        }
        Ok(_) => {}
        Err(err) => report
            .warnings
            .push(format!("automatic world cleanup failed: {err}")),
    }
}

pub fn stop_observer_process(store: &StateStore, exclude_pid: Option<u32>) -> Result<()> {
    let Some(raw) = store.read(state::OBSERVE_STATE_PID)? else {
        return Ok(());
    };
    let pid = raw.trim().parse::<i32>().ok();
    if let Some(pid) = pid {
        if pid > 0 && Some(pid as u32) != exclude_pid {
            // SAFETY: negative pid targets the process group; the reference
            // does the same and falls back to the single process.
            unsafe {
                if libc::kill(-pid, libc::SIGTERM) != 0 {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
    }
    let _ = store.remove(state::OBSERVE_STATE_PID);
    Ok(())
}

pub fn write_observer_pid(store: &StateStore, pid: u32) -> Result<()> {
    store.write(state::OBSERVE_STATE_PID, &pid.to_string())
}

pub fn binary_path() -> String {
    crate::exe::current_exe()
        .and_then(|path| path.to_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "hyprmcsr".to_string())
}

/// Chooses the monitor id a cursor warp targets, plus whether it is the
/// headless virtual output. The input is the remembered physical monitor and
/// the monitor the game window is on.
///
/// While the game sits on the headless virtual output, warping to *that* output
/// is correct: the game window fills it, so `input:follow_mouse = 1` keeps (or
/// gives) the game focus instead of focusing whatever is under a remembered
/// physical monitor. That was the pause-unfocus bug. A headless id is never a
/// fallback from the remembered monitor, and the remembered physical monitor
/// still wins when the game is on a physical one.
fn cursor_target(
    last_monitor: Option<(&str, bool)>,
    window_monitor: Option<(&str, bool)>,
) -> Option<(String, bool)> {
    if let Some((id, headless)) = window_monitor {
        if headless && !id.trim().is_empty() {
            return Some((id.to_string(), true));
        }
    }
    last_monitor
        .filter(|(id, headless)| !id.trim().is_empty() && !headless)
        .map(|(id, _)| (id.to_string(), false))
        .or_else(|| {
            window_monitor
                .filter(|(id, headless)| !id.trim().is_empty() && !headless)
                .map(|(id, _)| (id.to_string(), false))
        })
}

/// Mirrors `util/center_cursor.sh`, including the last-monitor cache and the
/// per-monitor center cache.
///
/// If the game is on the headless virtual output, the warp goes to that output
/// (the game lives there, so focus stays on the game). A headless output is
/// never written to `LAST_MONITOR` and never used as the cache fallback; its
/// centre is recomputed because the output is resized per virtual mode.
pub fn center_cursor(hypr: &Hyprland, store: &StateStore) -> Result<bool> {
    let last_monitor = match store.read(state::LAST_MONITOR)?.as_deref() {
        Some(id) if !id.trim().is_empty() => hypr.monitor_by_id_or_name(id)?.map(|monitor| {
            (
                id.to_string(),
                projector_process::is_headless(&monitor.name),
            )
        }),
        _ => None,
    };
    let window_monitor = match store.window_address()? {
        Some(address) if !address.is_empty() => hypr.monitor_for_window(&address)?.map(|monitor| {
            let headless = projector_process::is_headless(&monitor.name);
            (monitor.id, headless)
        }),
        _ => None,
    };
    let target = cursor_target(
        last_monitor
            .as_ref()
            .map(|(id, headless)| (id.as_str(), *headless)),
        window_monitor
            .as_ref()
            .map(|(id, headless)| (id.as_str(), *headless)),
    );
    let Some((monitor_id, headless)) = target else {
        debug!("no physical monitor for cursor centering");
        return Ok(false);
    };
    // Self-heal a missing or stale headless cache with the physical target.
    if !headless && store.read(state::LAST_MONITOR)?.as_deref() != Some(monitor_id.as_str()) {
        store.set_last_monitor(&monitor_id)?;
    }

    let cached = if headless {
        None
    } else {
        store.monitor_center(&monitor_id)?
    };
    let center = match cached {
        Some(center) => Some(center),
        None => match hypr.cursor_center(&monitor_id)? {
            Some((x, y)) => {
                if !headless {
                    store.set_monitor_center(&monitor_id, x, y)?;
                }
                Some((x, y))
            }
            None => None,
        },
    };
    let Some((x, y)) = center else {
        warn!(monitor = %monitor_id, "could not determine monitor center");
        return Ok(false);
    };
    hypr.move_cursor(x, y)?;
    Ok(true)
}

pub fn cache_monitor_centers(hypr: &Hyprland, store: &StateStore) -> Result<()> {
    let monitors = hypr.monitors()?;
    let centers: Vec<(String, f64, f64)> = monitors
        .into_iter()
        .filter(|monitor| !monitor.id.is_empty() && !projector_process::is_headless(&monitor.name))
        .map(|monitor| {
            let (x, y) = monitor.center();
            (monitor.id, x, y)
        })
        .collect();
    store.cache_monitor_centers(&centers)
}

pub fn load_profile_for_session(paths: &Paths) -> Result<Profile> {
    config::load_profile(paths)
}

pub fn ensure_idle(session_running: bool, action: &str) -> Result<()> {
    if session_running {
        return Err(Error::Config(format!(
            "cannot {action} while a session is running; stop the session first"
        )));
    }
    Ok(())
}

/// The daemon-facing session start: reloads the cached profile, applies the
/// session, remembers the installed binds and updates the observer state.
pub fn start_session(
    engine: &mut Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
    options: &StartOptions,
) -> Result<SessionReport> {
    if session_running {
        return Err(Error::Session("a session is already running".to_string()));
    }
    engine.reload_profile()?;
    let loaded_kanata = crate::kanata::reload(engine);
    let profile = engine.profile().clone();
    let mut report = start(
        &engine.paths,
        &profile,
        &engine.hypr,
        &engine.store,
        options,
    )?;
    report.kanata_config_hash = loaded_kanata.config_hash;
    let binary = binary_path();
    *installed_binds = binds::planned_binds(&profile, &binary, &engine.paths.profile)
        .into_iter()
        .map(|plan| plan.key)
        .collect();
    engine.set_observing(report.observe_state);
    if report.observe_state {
        let _ = write_observer_pid(&engine.store, std::process::id());
    } else {
        let _ = engine.store.remove(state::OBSERVE_STATE_PID);
    }
    Ok(report)
}

/// Launches only Minecraft for the current running session. Unlike
/// [`start_session`], it does not install binds, apply monitors, run `onStart`,
/// restart the observer or change the session lifecycle.
pub fn launch_minecraft_session(
    engine: &mut Engine,
    session_running: bool,
) -> Result<LaunchReport> {
    if !session_running {
        return Err(Error::Session(
            "no running session to launch Minecraft for".to_string(),
        ));
    }
    engine.reload_profile()?;
    let profile = engine.profile().clone();
    if let Some(address) = engine.store.window_address()? {
        if !address.is_empty() && engine.hypr.window_exists(&address).unwrap_or(false) {
            return Err(Error::Session("Minecraft is already running".to_string()));
        }
    }
    let plan = plan_minecraft_launch(&engine.paths, &profile)?.ok_or_else(|| {
        Error::Config(
            "minecraft.prismLauncher.instanceId is not set, so Minecraft cannot be launched"
                .to_string(),
        )
    })?;
    let prism_ctx = PrismContext::resolve(&profile, &engine.paths.env);
    let (_, wrapper_warnings) = configure_wrapper_for_session(
        &engine.paths,
        &profile,
        &engine.hypr,
        &prism_ctx,
        &binary_path(),
        false,
    );
    let env = launch_env(&engine.paths, &profile, &engine.store, &prism_ctx)?;
    let log_dir = engine.paths.log_dir()?;
    let mut report = launch_minecraft(&plan, &env, &log_dir)?;
    report.warnings.extend(wrapper_warnings);
    Ok(report)
}

pub fn stop_session(
    engine: &mut Engine,
    installed_binds: &mut Vec<String>,
) -> Result<DestroyReport> {
    // Stopping must always work: a profile that no longer parses is reported as
    // a warning and the last valid configuration is used for the cleanup.
    let profile_warning = engine.reload_profile_lenient();
    let profile = engine.profile().clone();
    engine.set_observing(false);
    let mut report = destroy(
        &engine.paths,
        &profile,
        &engine.hypr,
        &engine.store,
        Some(std::process::id()),
    )?;
    if let Some(error) = profile_warning {
        report.warnings.push(format!(
            "the profile is invalid ({error}); stopped with the last valid configuration"
        ));
    }
    installed_binds.clear();
    Ok(report)
}

pub fn start_observer(engine: &mut Engine) -> Result<()> {
    engine.reload_profile()?;
    engine.set_observing(true);
    let _ = write_observer_pid(&engine.store, std::process::id());
    Ok(())
}

pub fn stop_observer(engine: &mut Engine) -> Result<()> {
    engine.set_observing(false);
    let _ = engine.store.remove(state::OBSERVE_STATE_PID);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::hyprland::{HyprctlRunner, IpcMode};
    use std::sync::Mutex;

    struct FakeHypr {
        clients: Mutex<String>,
        monitors: Mutex<String>,
        sensitivity: Mutex<Option<String>>,
    }

    impl HyprctlRunner for FakeHypr {
        fn run(&self, args: &[String]) -> Result<String> {
            match args.first().map(String::as_str) {
                Some("clients") => Ok(self.clients.lock().unwrap().clone()),
                Some("monitors") => Ok(self.monitors.lock().unwrap().clone()),
                Some("getoption") => Ok(format!(
                    "{{\"float\": {}}}",
                    self.sensitivity
                        .lock()
                        .unwrap()
                        .clone()
                        .unwrap_or_else(|| "0.5".to_string())
                )),
                _ => Ok(String::new()),
            }
        }
    }

    #[test]
    fn center_uses_cached_monitor() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store.set_last_monitor("0").unwrap();
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new("[]".into()),
                monitors: Mutex::new(
                    r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0}]"#
                        .into(),
                ),
                sensitivity: Mutex::new(None),
            }),
        );
        assert!(center_cursor(&hypr, &store).unwrap());
        assert_eq!(store.monitor_center("0").unwrap(), Some((960.0, 540.0)));
    }

    #[test]
    fn cursor_target_uses_the_game_output_and_keeps_the_physical_monitor() {
        // A remembered physical monitor wins over the window's monitor.
        assert_eq!(
            cursor_target(Some(("0", false)), Some(("1", false))),
            Some(("0".into(), false))
        );
        // A stale headless last monitor is dropped in favour of the window's
        // physical monitor.
        assert_eq!(
            cursor_target(Some(("1", true)), Some(("0", false))),
            Some(("0".into(), false))
        );
        assert_eq!(
            cursor_target(None, Some(("0", false))),
            Some(("0".into(), false))
        );
        assert_eq!(
            cursor_target(Some(("0", false)), None),
            Some(("0".into(), false))
        );
        // The game on the headless output: warp to that output (the game is
        // there), never to a remembered physical monitor.
        assert_eq!(
            cursor_target(Some(("0", false)), Some(("1", true))),
            Some(("1".into(), true))
        );
        assert_eq!(
            cursor_target(Some(("1", true)), Some(("2", true))),
            Some(("2".into(), true))
        );
        assert_eq!(cursor_target(None, None), None);
        assert_eq!(cursor_target(Some(("  ", false)), None), None);
        assert_eq!(cursor_target(Some(("1", true)), None), None);
    }

    #[test]
    fn center_cursor_centers_on_the_headless_output_without_caching_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store.set_window_address("0x1").unwrap();
        store.set_last_monitor("0").unwrap();
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new(
                    r#"[{"address":"0x1","pid":42,"class":"Minecraft","title":"Minecraft 1.16.1","monitor":1}]"#
                        .into(),
                ),
                monitors: Mutex::new(
                    r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0},
                        {"id":1,"name":"HEADLESS-1","x":2048,"y":0,"width":384,"height":16384,"scale":1.0}]"#
                        .into(),
                ),
                sensitivity: Mutex::new(None),
            }),
        );
        assert!(center_cursor(&hypr, &store).unwrap());
        // The physical monitor is still remembered for leaving the virtual mode.
        assert_eq!(
            store.read(state::LAST_MONITOR).unwrap().as_deref(),
            Some("0")
        );
        // The headless output is resized per mode, so its centre is not cached.
        assert_eq!(store.monitor_center("1").unwrap(), None);
    }

    #[test]
    fn center_cursor_replaces_a_headless_last_monitor_with_the_physical_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store.set_window_address("0x1").unwrap();
        store.set_last_monitor("1").unwrap();
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new(
                    r#"[{"address":"0x1","pid":42,"class":"Minecraft","title":"Minecraft 1.16.1","monitor":0}]"#
                        .into(),
                ),
                monitors: Mutex::new(
                    r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0},
                        {"id":1,"name":"HEADLESS-1","x":2048,"y":0,"width":384,"height":16384,"scale":1.0}]"#
                        .into(),
                ),
                sensitivity: Mutex::new(None),
            }),
        );
        assert!(center_cursor(&hypr, &store).unwrap());
        assert_eq!(
            store.read(state::LAST_MONITOR).unwrap().as_deref(),
            Some("0")
        );
        assert_eq!(store.monitor_center("0").unwrap(), Some((960.0, 540.0)));
    }

    #[test]
    fn cache_monitor_centers_works() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new("[]".into()),
                monitors: Mutex::new(
                    r#"[{"id":1,"name":"X","x":0,"y":0,"width":1000,"height":500,"scale":2.0},
                        {"id":2,"name":"HEADLESS-1","x":1000,"y":0,"width":384,"height":16384,"scale":1.0}]"#
                        .into(),
                ),
                sensitivity: Mutex::new(None),
            }),
        );
        cache_monitor_centers(&hypr, &store).unwrap();
        assert_eq!(store.monitor_center("1").unwrap(), Some((250.0, 125.0)));
        // The headless virtual output is never a cursor-centring target.
        assert_eq!(store.monitor_center("2").unwrap(), None);
    }

    fn _profile() -> Profile {
        Profile::template()
    }

    #[test]
    fn minecraft_launch_configured_checks_launcher_fields() {
        let mut profile = Profile::template();
        assert!(!minecraft_launch_configured(&profile));

        profile
            .minecraft
            .prism_launcher
            .as_mut()
            .unwrap()
            .instance_id = Some("1.16.1".into());
        assert!(minecraft_launch_configured(&profile));

        let mut mcsr = Profile::default();
        mcsr.minecraft.launcher = Some("mcsr".into());
        mcsr.minecraft.mcsr_launcher = Some(crate::config::McsrLauncher {
            base_dir: Some("/mcsr".into()),
            launcher: Some("MCSRLauncher.jar".into()),
            instance_id: Some("rsg".into()),
            ..Default::default()
        });
        assert!(minecraft_launch_configured(&mcsr));
    }

    fn destroy_fixture(dir: &std::path::Path) -> (crate::paths::Paths, StateStore, Hyprland) {
        let env = crate::paths::Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("default".into()),
        };
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let paths = crate::paths::Paths::discover(None, env).unwrap();
        let store = StateStore::new(dir.join("state"));
        std::fs::create_dir_all(store.dir()).unwrap();
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new("[]".into()),
                monitors: Mutex::new("[]".into()),
                sensitivity: Mutex::new(None),
            }),
        );
        (paths, store, hypr)
    }

    fn touch(dir: &std::path::Path, name: &str, age_secs: u64) {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        let time = std::time::SystemTime::now() - Duration::from_secs(age_secs);
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    fn cleanup(regex: &str, keep: u32) -> crate::config::WorldCleanup {
        crate::config::WorldCleanup {
            enabled: Some(true),
            regex: Some(regex.to_string()),
            keep: Some(keep as i64),
            ..Default::default()
        }
    }

    #[test]
    fn destroy_deletes_worlds_only_when_enabled_and_uses_the_resolved_root() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, store, hypr) = destroy_fixture(dir.path());
        let mc = dir.path().join("mc");
        let saves = mc.join("saves");
        touch(&saves, "old world", 300);
        touch(&saves, "new world", 100);
        store.set_minecraft_root(mc.to_str().unwrap()).unwrap();

        let profile = Profile {
            world_cleanup: Some(cleanup("^old ", 0)),
            ..Default::default()
        };
        destroy(&paths, &profile, &hypr, &store, None).unwrap();
        assert!(!saves.join("old world").is_dir());
        assert!(saves.join("new world").is_dir());
    }

    #[test]
    fn destroy_uses_structured_cleanup_once_when_legacy_also_exists() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, store, hypr) = destroy_fixture(dir.path());
        let mc = dir.path().join("mc");
        let saves = mc.join("saves");
        touch(&saves, "legacy world", 300);
        touch(&saves, "structured world", 200);
        store.set_minecraft_root(mc.to_str().unwrap()).unwrap();

        let profile = Profile {
            world_cleanup: Some(cleanup("^structured ", 0)),
            on_destroy: vec![config::Command::Simple(
                "$HYPRMCSR delete-old-worlds \"^legacy \" 0".to_string(),
            )],
            ..Default::default()
        };
        destroy(&paths, &profile, &hypr, &store, None).unwrap();
        assert!(!saves.join("structured world").is_dir());
        assert!(
            saves.join("legacy world").is_dir(),
            "the structured setting must win and the legacy command must not run"
        );
    }

    #[test]
    fn destroy_uses_legacy_cleanup_as_a_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, store, hypr) = destroy_fixture(dir.path());
        let mc = dir.path().join("mc");
        let saves = mc.join("saves");
        touch(&saves, "legacy world", 300);
        touch(&saves, "other world", 100);
        store.set_minecraft_root(mc.to_str().unwrap()).unwrap();

        let profile = Profile {
            on_destroy: vec![config::Command::Simple(
                "$HYPRMCSR delete-old-worlds \"^legacy \" 0".to_string(),
            )],
            ..Default::default()
        };
        let report = destroy(&paths, &profile, &hypr, &store, None).unwrap();
        assert!(!saves.join("legacy world").is_dir());
        assert!(saves.join("other world").is_dir());
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.contains("onDestroy command failed")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn disabled_cleanup_does_not_delete_or_fail() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, store, hypr) = destroy_fixture(dir.path());
        let mc = dir.path().join("mc");
        let saves = mc.join("saves");
        touch(&saves, "keep world", 300);
        store.set_minecraft_root(mc.to_str().unwrap()).unwrap();

        let profile = Profile {
            world_cleanup: Some(crate::config::WorldCleanup {
                enabled: Some(false),
                regex: Some("^keep ".to_string()),
                keep: Some(0),
                ..Default::default()
            }),
            on_destroy: vec![config::Command::Simple(
                "$HYPRMCSR delete-old-worlds \"^keep \" 0".to_string(),
            )],
            ..Default::default()
        };
        let report = destroy(&paths, &profile, &hypr, &store, None).unwrap();
        assert!(saves.join("keep world").is_dir());
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn missing_root_warns_but_does_not_fail_the_session_stop() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, store, hypr) = destroy_fixture(dir.path());
        let profile = Profile {
            world_cleanup: Some(cleanup("^world ", 0)),
            ..Default::default()
        };

        let report = destroy(&paths, &profile, &hypr, &store, None)
            .expect("a missing Minecraft root must not fail the stop");
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.contains("automatic world cleanup failed"))
            .unwrap_or_else(|| panic!("no cleanup warning in {:?}", report.warnings));
        assert!(warning.contains("minecraft_root"), "{warning}");
    }

    #[test]
    fn stop_session_uses_the_cached_profile_when_the_file_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, _store, hypr) = destroy_fixture(dir.path());
        std::fs::write(&paths.profile_file, "{ this is not a profile").unwrap();
        let mut engine = Engine::new(paths.clone(), Profile::template(), hypr);
        engine.store.set_binds_enabled(true).unwrap();
        engine.store.write(state::PROFILE, &paths.profile).unwrap();
        let mut installed = vec![",B".to_string()];

        let report = stop_session(&mut engine, &mut installed)
            .expect("a stop must not depend on a valid profile file");

        assert!(installed.is_empty(), "planned binds are forgotten");
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("profile is invalid")),
            "missing warning in {:?}",
            report.warnings
        );
        assert!(
            engine.store.read(state::PROFILE).unwrap().is_none(),
            "the session marker is cleared by the stop"
        );
        assert!(!engine.store.binds_enabled().unwrap());
    }

    #[test]
    fn minecraft_launch_requires_a_running_session() {
        let dir = tempfile::tempdir().unwrap();
        let env = crate::paths::Env {
            config_home: Some(dir.path().join("cfg")),
            home: Some(dir.path().join("home")),
            runtime_dir: Some(dir.path().join("run")),
            cache_home: Some(dir.path().join("cache")),
            data_home: Some(dir.path().join("data")),
            uid: 1000,
            profile: Some("default".into()),
        };
        std::fs::create_dir_all(dir.path().join("run")).unwrap();
        let paths = crate::paths::Paths::discover(None, env).unwrap();
        let mut engine = Engine::new(
            paths,
            Profile::template(),
            Hyprland::with_runner(
                IpcMode::Legacy,
                Box::new(FakeHypr {
                    clients: Mutex::new("[]".into()),
                    monitors: Mutex::new("[]".into()),
                    sensitivity: Mutex::new(None),
                }),
            ),
        );
        let err = launch_minecraft_session(&mut engine, false).unwrap_err();
        assert!(err.to_string().contains("no running session"), "{err}");
    }
}
