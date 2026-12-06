use std::collections::BTreeSet;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use regex::Regex;
use tracing::{info, warn};

use crate::audio;
use crate::commands::{self, ChildEnv, RunMode, spawn_detached};
use crate::config::{LauncherBackend, Profile};
use crate::error::{Error, Result};
use crate::hyprland::{Client, Hyprland};
use crate::mcsrlauncher;
use crate::observer::Engine;
use crate::paths::{Env, Paths};
use crate::prism::PrismContext;
use crate::protocol::WrapperReport;
use crate::session;
use crate::state::StateStore;
use crate::viewer;

#[derive(Debug, Clone, Default)]
pub struct BeforeState {
    pub java_pids: Vec<u32>,
    pub sink_inputs: Vec<i64>,
}

pub fn capture_before() -> BeforeState {
    BeforeState {
        java_pids: java_pids().into_iter().collect(),
        sink_inputs: audio::sink_input_indices(),
    }
}

/// Runs inside the PrismLauncher wrapper before `exec` of the JVM. Persists
/// instance data, forks a detached monitor that survives the exec, then execs
/// the actual Minecraft command.
pub fn instance_wrapper(paths: &Paths, store: &StateStore, args: &[String]) -> Result<()> {
    if let Ok(instance) = std::env::var("INST_ID") {
        if !instance.trim().is_empty() {
            store.set_prism_instance_id(instance.trim())?;
        }
    }
    if let Ok(root) = std::env::var("INST_MC_DIR") {
        if !root.trim().is_empty() {
            store.set_minecraft_root(root.trim())?;
        }
    }

    let before = capture_before();
    let snapshot = store.snapshot()?;
    let mut env = ChildEnv::from_state(paths, &snapshot);
    env.insert(
        "HYPRMCSR_BEFORE_JAVA_PIDS",
        before
            .java_pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(","),
    );
    env.insert(
        "HYPRMCSR_BEFORE_SINKS",
        before
            .sink_inputs
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(","),
    );

    let exe = crate::session::binary_path();
    let log_dir = paths.log_dir()?;
    let log = log_dir.join("wrapper-monitor.log");
    if let Err(err) = spawn_detached(
        &exe,
        &["__wrapper-monitor".to_string()],
        &env,
        None,
        Some(&log),
        true,
    ) {
        warn!(%err, "could not start wrapper monitor");
    }

    if args.is_empty() {
        return Ok(());
    }
    let error = Command::new(&args[0]).args(&args[1..]).exec();
    Err(Error::Command(format!(
        "cannot exec {:?}: {error}",
        args[0]
    )))
}

/// The detached half of `instance_wrapper.sh`: window discovery, window props,
/// audio split and `minecraft.onStart`.
pub fn monitor(paths: &Paths, profile: &Profile, hypr: &Hyprland) -> Result<()> {
    let store = StateStore::from_paths(paths);
    let before_pids: BTreeSet<u32> = std::env::var("HYPRMCSR_BEFORE_JAVA_PIDS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .filter_map(|value| value.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default();
    let mut before_sinks: BTreeSet<i64> = std::env::var("HYPRMCSR_BEFORE_SINKS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .filter_map(|value| value.trim().parse::<i64>().ok())
                .collect()
        })
        .unwrap_or_default();

    let matcher = WindowMatcher::new(profile)?;
    let mut found: Option<Client> = None;

    for elapsed in 0..20 {
        let clients = hypr.clients().unwrap_or_default();
        if elapsed < 15 {
            let after = java_pids();
            let new_pids: Vec<u32> = after.difference(&before_pids).copied().collect();
            if !new_pids.is_empty() {
                info!(pids = ?new_pids, "new Java PIDs detected");
            }
            for pid in new_pids {
                let candidate = clients
                    .iter()
                    .find(|client| client.pid == Some(pid as i64) && matcher.matches(client));
                if let Some(client) = candidate {
                    found = Some(client.clone());
                    info!(pid, address = %client.address, "Minecraft window found");
                    break;
                }
            }
        } else {
            if elapsed == 15 {
                info!("using fallback window detection (regex only)");
            }
            if let Some(client) = clients.iter().find(|client| matcher.matches(client)) {
                found = Some(client.clone());
                info!(address = %client.address, "Minecraft window found (fallback)");
            }
        }
        if found.is_some() {
            break;
        }
        thread::sleep(Duration::from_secs(1));
    }

    if let Some(window) = &found {
        store.set_window_address(&window.address)?;
        for (prop, value) in [("no_anim", "true"), ("rounding", "0")] {
            if let Err(err) = hypr.set_window_prop(&window.address, prop, value) {
                warn!(prop, %err, "could not set window property");
            }
        }
        for result in [
            hypr.focus_window(&window.address),
            hypr.set_floating(&window.address),
            hypr.center_window(&window.address),
        ] {
            if let Err(err) = result {
                warn!(%err, "window setup step failed");
            }
        }
    } else {
        // The reference still performs audio routing and minecraft.onStart when
        // window detection fails (e.g. xwayland titles that never match).
        warn!("Minecraft window not found within 20s");
    }

    // Preload the viewer while the player is still in the menu. Entering the
    // mode later only moves the already mapped window, so no new toplevel
    // steals the focus or warps the cursor in the middle of a run.
    if let (Some(window), Some(config)) = (&found, viewer::preload_config(profile)) {
        let capture = hypr
            .monitor_for_window(&window.address)
            .ok()
            .flatten()
            .map(|monitor| monitor.name);
        let config = viewer::resolve_config(config, profile, hypr, capture.as_deref());
        if let Ok(snapshot) = store.snapshot() {
            let env_base = ChildEnv::from_state(paths, &snapshot);
            viewer::preload(
                viewer::MAIN,
                &config,
                capture.as_deref(),
                &window.address,
                &store,
                &env_base,
                &Env::from_process(),
            );
        }
    }

    // The projector is started once, when the game window appears, and never
    // re-mapped afterwards: a mode switch only rewrites its control file.
    if let Some(window) = found.as_ref().filter(|_| profile.wants_projector()) {
        let physical = hypr
            .monitor_for_window(&window.address)
            .ok()
            .flatten()
            .map(|monitor| monitor.name);
        let monitor = profile.projector.as_ref().and_then(|projector| {
            viewer::resolve_projector_monitor(projector, profile, hypr, physical.as_deref())
        });
        match monitor {
            Some(monitor) => {
                if let Ok(snapshot) = store.snapshot() {
                    let env_base = ChildEnv::from_state(paths, &snapshot);
                    viewer::preload_projector(
                        profile,
                        &monitor,
                        &window.address,
                        &store,
                        &env_base,
                    );
                }
            }
            None => warn!("no monitor to show the projector on"),
        }
    }

    if audio::config_path(&paths.env)?.is_file() {
        move_game_audio(&mut before_sinks);
    }

    let snapshot = store.snapshot()?;
    let env = ChildEnv::from_state(paths, &snapshot);
    let results = commands::run_commands(
        &profile.minecraft.on_start,
        &env,
        None,
        None,
        RunMode::Detached,
    );
    for result in results {
        if let Err(err) = result {
            warn!(%err, "minecraft.onStart command failed to start");
        }
    }
    Ok(())
}

fn move_game_audio(before: &mut BTreeSet<i64>) {
    for _ in 0..20 {
        let inputs = audio::list_sink_inputs().unwrap_or_default();
        let current: BTreeSet<i64> = inputs.iter().map(|input| input.index).collect();
        let new_inputs: Vec<_> = inputs
            .iter()
            .filter(|input| !before.contains(&input.index))
            .collect();
        for input in new_inputs {
            let is_java = input.node_name.to_ascii_lowercase().contains("java");
            let is_game = input.media_role.to_ascii_lowercase().contains("game");
            if is_java && is_game {
                if let Err(err) = audio::move_sink_input(&input.index.to_string(), "virtual_game") {
                    warn!(%err, "could not move game audio");
                } else {
                    info!("moved game audio to virtual_game");
                }
                return;
            }
        }
        *before = current;
        thread::sleep(Duration::from_secs(1));
    }
}

#[derive(Debug)]
struct WindowMatcher {
    class: Option<Regex>,
    title: Option<Regex>,
}

impl WindowMatcher {
    fn new(profile: &Profile) -> Result<Self> {
        let compile = |pattern: Option<&str>, label: &str| -> Result<Option<Regex>> {
            match pattern.map(str::trim).filter(|p| !p.is_empty()) {
                Some(pattern) => Regex::new(pattern)
                    .map(Some)
                    .map_err(|err| Error::Config(format!("invalid {label}: {err}"))),
                None => Ok(None),
            }
        };
        Ok(Self {
            class: compile(
                profile.minecraft.window_class_regex.as_deref(),
                "windowClassRegex",
            )?,
            title: compile(
                profile.minecraft.window_title_regex.as_deref(),
                "windowTitleRegex",
            )?,
        })
    }

    fn matches(&self, client: &Client) -> bool {
        let class_ok = self
            .class
            .as_ref()
            .map(|regex| {
                client
                    .class
                    .as_deref()
                    .map(|c| regex.is_match(c))
                    .unwrap_or(false)
            })
            .unwrap_or(true);
        let title_ok = self
            .title
            .as_ref()
            .map(|regex| {
                client
                    .title
                    .as_deref()
                    .map(|t| regex.is_match(t))
                    .unwrap_or(false)
            })
            .unwrap_or(true);
        class_ok && title_ok
    }
}

pub fn java_pids() -> BTreeSet<u32> {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let output = Command::new("pgrep")
        .arg("-u")
        .arg(uid.to_string())
        .arg("java")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

pub fn configure(engine: &mut Engine, close_if_running: bool) -> Result<WrapperReport> {
    engine.reload_profile()?;
    let profile = engine.profile().clone();
    let binary = session::binary_path();
    match profile.minecraft.launcher() {
        LauncherBackend::Mcsr => {
            let outcome = mcsrlauncher::configure_wrapper(&engine.paths, &profile, &binary)?;
            Ok(WrapperReport {
                updated: serde_json::json!(outcome.updated),
                warning: outcome.warning,
            })
        }
        LauncherBackend::Prism => {
            let ctx = PrismContext::resolve(&profile, &engine.paths.env);
            let updated = crate::prism::configure_wrapper(
                &engine.paths,
                &profile,
                &ctx,
                &engine.hypr,
                &binary,
                close_if_running,
            )?;
            Ok(WrapperReport {
                updated: serde_json::json!(updated),
                warning: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(class: Option<&str>, title: Option<&str>) -> Client {
        Client {
            address: "0x1".into(),
            pid: Some(1),
            class: class.map(ToOwned::to_owned),
            title: title.map(ToOwned::to_owned),
            monitor: Some("0".into()),
            fullscreen: 0,
        }
    }

    #[test]
    fn unset_regex_accepts_any_window() {
        let matcher = WindowMatcher {
            class: None,
            title: None,
        };
        assert!(matcher.matches(&client(Some("x"), None)));
    }

    #[test]
    fn regexes_must_all_match() {
        let matcher = WindowMatcher {
            class: Some(Regex::new("Minecraft").unwrap()),
            title: Some(Regex::new("1\\.16\\.1").unwrap()),
        };
        assert!(matcher.matches(&client(Some("Minecraft"), Some("Minecraft 1.16.1"))));
        assert!(!matcher.matches(&client(Some("Minecraft"), Some("Other"))));
        assert!(!matcher.matches(&client(Some("Other"), Some("Minecraft 1.16.1"))));
    }
}
