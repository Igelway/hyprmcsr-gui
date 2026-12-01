use std::thread;
use std::time::Duration;

use tracing::{debug, info, warn};

use crate::binds;
use crate::commands::{spawn_detached, ChildEnv, RunMode};
use crate::config::{self, LauncherBackend, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::mcsrlauncher;
use crate::observer::Engine;
use crate::paths::Paths;
use crate::prism::{self, PrismContext};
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
}

#[derive(Debug, Clone, Default)]
pub struct DestroyReport {
    pub warnings: Vec<String>,
    pub binds_removed: usize,
    pub monitors_restored: usize,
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

    if profile.require_sudo() {
        let outcome =
            crate::commands::run_shell("sudo -v", &ChildEnv::new(), None, RunMode::Wait, true)?;
        if !outcome.success {
            return Err(Error::Command("sudo authentication failed".to_string()));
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

    let backend = profile.minecraft.launcher();
    let prism_ctx = PrismContext::resolve(profile, &paths.env);
    match backend {
        LauncherBackend::Mcsr => match mcsrlauncher::configure_wrapper(paths, profile, &binary) {
            Ok(outcome) => {
                report.wrapper_updated = outcome.updated;
                if let Some(warning) = outcome.warning {
                    report.warnings.push(warning);
                }
            }
            Err(err) => report
                .warnings
                .push(format!("could not configure MCSR Launcher wrapper: {err}")),
        },
        LauncherBackend::Prism => {
            match prism::configure_wrapper(
                paths,
                profile,
                &prism_ctx,
                hypr,
                &binary,
                options.close_prism,
            ) {
                Ok(updated) => report.wrapper_updated = updated,
                Err(Error::PrismRunning) => report
                    .warnings
                    .push("PrismLauncher is running; wrapper command was not updated".to_string()),
                Err(err) => report
                    .warnings
                    .push(format!("could not configure PrismLauncher wrapper: {err}")),
            }
        }
    }

    let snapshot = store.snapshot()?;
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

    let log_dir = paths.log_dir()?;

    if options.start_tools && !profile.on_start.is_empty() {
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

    match backend {
        LauncherBackend::Mcsr => {
            let auto_launch = profile
                .minecraft
                .mcsr_launcher
                .as_ref()
                .map(|launcher| launcher.auto_launch())
                .unwrap_or(false);
            if auto_launch {
                match mcsrlauncher::launch_plan(profile, &paths.env) {
                    Ok(plan) => {
                        thread::sleep(Duration::from_secs(2));
                        match spawn_detached(
                            &plan.program,
                            &plan.args,
                            &env,
                            Some(&plan.cwd),
                            Some(&log_dir.join("mcsrlauncher.log")),
                            true,
                        ) {
                            Ok(_) => {
                                report.autolaunch = Some(plan.instance_id);
                                info!("autolaunched MCSR Launcher instance");
                            }
                            Err(err) => report
                                .warnings
                                .push(format!("could not autolaunch MCSR Launcher: {err}")),
                        }
                    }
                    Err(err) => report
                        .warnings
                        .push(format!("could not autolaunch MCSR Launcher: {err}")),
                }
            }
        }
        LauncherBackend::Prism => {
            let auto_launch = profile
                .minecraft
                .prism_launcher
                .as_ref()
                .map(|launcher| launcher.auto_launch())
                .unwrap_or(false);
            if auto_launch {
                if let Some(id) = prism::resolve_instance_ids(paths, profile)?
                    .into_iter()
                    .next()
                {
                    thread::sleep(Duration::from_secs(2));
                    let argv = prism_ctx.launch_argv(&id);
                    let extra_args: Vec<String> = argv.into_iter().skip(1).collect();
                    match spawn_detached(
                        &argv_program(&prism_ctx),
                        &extra_args,
                        &env,
                        None,
                        Some(&log_dir.join("prismlauncher.log")),
                        true,
                    ) {
                        Ok(_) => {
                            report.autolaunch = Some(id);
                            info!("autolaunched Minecraft instance");
                        }
                        Err(err) => report
                            .warnings
                            .push(format!("could not autolaunch PrismLauncher: {err}")),
                    }
                }
            }
        }
    }

    if let Err(err) = cache_monitor_centers(hypr, store) {
        report
            .warnings
            .push(format!("could not cache monitor centers: {err}"));
    }

    report.observe_state = profile.observe_state_enabled();

    Ok(report)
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

    let bind_report = binds::unbind_all(hypr, profile)?;
    report.binds_removed = bind_report.applied;
    if !bind_report.errors.is_empty() {
        report.warnings.extend(bind_report.errors);
    }

    if let Err(err) = crate::viewer::stop(store) {
        report
            .warnings
            .push(format!("could not stop viewer: {err}"));
    }

    let snapshot = store.snapshot()?;
    let env = ChildEnv::from_state(paths, &snapshot);
    if !profile.on_destroy.is_empty() {
        let log_dir = paths.log_dir()?;
        let results = crate::commands::run_commands(
            &profile.on_destroy,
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

/// Mirrors `util/center_cursor.sh`, including the last-monitor cache and the
/// per-monitor center cache.
pub fn center_cursor(hypr: &Hyprland, store: &StateStore) -> Result<bool> {
    let mut monitor_id = store.read(state::LAST_MONITOR)?;
    if monitor_id.is_none() {
        if let Some(address) = store.window_address()? {
            if !address.is_empty() {
                if let Some(monitor) = hypr.monitor_for_window(&address)? {
                    if !monitor.id.is_empty() {
                        store.set_last_monitor(&monitor.id)?;
                        monitor_id = Some(monitor.id);
                    }
                }
            }
        }
    }
    let Some(monitor_id) = monitor_id.filter(|id| !id.is_empty()) else {
        debug!("no monitor for cursor centering");
        return Ok(false);
    };

    let cached = store.monitor_center(&monitor_id)?;
    let center = match cached {
        Some(center) => Some(center),
        None => match hypr.cursor_center(&monitor_id)? {
            Some((x, y)) => {
                store.set_monitor_center(&monitor_id, x, y)?;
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
        .filter(|monitor| !monitor.id.is_empty())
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
    let profile = engine.profile().clone();
    let report = start(
        &engine.paths,
        &profile,
        &engine.hypr,
        &engine.store,
        options,
    )?;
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

pub fn stop_session(
    engine: &mut Engine,
    installed_binds: &mut Vec<String>,
) -> Result<DestroyReport> {
    engine.reload_profile()?;
    let profile = engine.profile().clone();
    engine.set_observing(false);
    let report = destroy(
        &engine.paths,
        &profile,
        &engine.hypr,
        &engine.store,
        Some(std::process::id()),
    )?;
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
    fn cache_monitor_centers_works() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: Mutex::new("[]".into()),
                monitors: Mutex::new(
                    r#"[{"id":1,"name":"X","x":0,"y":0,"width":1000,"height":500,"scale":2.0}]"#
                        .into(),
                ),
                sensitivity: Mutex::new(None),
            }),
        );
        cache_monitor_centers(&hypr, &store).unwrap();
        assert_eq!(store.monitor_center("1").unwrap(), Some((250.0, 125.0)));
    }

    fn _profile() -> Profile {
        Profile::template()
    }
}
