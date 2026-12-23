use std::time::SystemTime;

use serde_json::Value;
use tracing::{debug, info};

use crate::commands::{ChildEnv, RunMode, run_commands};
use crate::config::{self, BindCommands, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::observer::Engine;
use crate::protocol::{BindRefresh, Binds as BindsReport};
use crate::session;
use crate::state::StateStore;
use crate::state_machine::{binds_allowed_reason, read_live, wall_lock_from_env};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindPlan {
    pub key: String,
    pub command: String,
    pub flags: String,
}

#[derive(Debug, Default, Clone)]
pub struct BindReport {
    pub applied: usize,
    pub errors: Vec<String>,
}

pub fn planned_binds(profile: &Profile, binary: &str, profile_name: &str) -> Vec<BindPlan> {
    let mut plans = Vec::new();
    for (mode, key) in &profile.binds.mode_switch {
        if let Err(err) = config::validate_bind_spec(key) {
            tracing::warn!(%err, mode, key, "skipping invalid mode bind");
            continue;
        }
        plans.push(BindPlan {
            key: key.clone(),
            command: format!("{binary} -h {profile_name} toggle_mode {mode}"),
            flags: "ni".to_string(),
        });
    }
    if let Some(key) = profile
        .binds
        .toggle_binds
        .as_deref()
        .filter(|key| !key.trim().is_empty())
    {
        if let Err(err) = config::validate_bind_spec(key) {
            tracing::warn!(%err, key, "skipping invalid toggle bind");
        } else {
            plans.push(BindPlan {
                key: key.to_string(),
                command: format!("{binary} -h {profile_name} toggle-binds"),
                flags: String::new(),
            });
        }
    }
    for key in profile.binds.custom.keys() {
        if let Err(err) = config::validate_bind_spec(key) {
            tracing::warn!(%err, key, "skipping invalid custom bind");
            continue;
        }
        plans.push(BindPlan {
            key: key.clone(),
            command: format!(
                "{binary} -h {profile_name} custom-bind {}",
                shell_single_quote(key)
            ),
            // Custom binds are gameplay keys (F3+B, item keys, ...): the game
            // must still receive them, so they never consume the key press.
            flags: "n".to_string(),
        });
    }
    plans
}

pub fn install_binds(
    hypr: &Hyprland,
    profile: &Profile,
    binary: &str,
    profile_name: &str,
) -> Result<BindReport> {
    let mut report = BindReport::default();
    for plan in planned_binds(profile, binary, profile_name) {
        match hypr.bind(&plan.key, &plan.command, &plan.flags) {
            Ok(()) => report.applied += 1,
            Err(err) => report.errors.push(err.to_string()),
        }
    }
    Ok(report)
}

pub fn unbind_all(hypr: &Hyprland, profile: &Profile) -> Result<BindReport> {
    let mut report = BindReport::default();
    let mut keys = Vec::new();
    if let Some(key) = profile
        .binds
        .toggle_binds
        .as_deref()
        .filter(|key| !key.trim().is_empty())
    {
        keys.push(key.to_string());
    }
    keys.extend(profile.binds.custom.keys().cloned());
    keys.extend(profile.binds.mode_switch.values().cloned());
    for key in keys {
        match hypr.unbind(&key) {
            Ok(()) => report.applied += 1,
            Err(err) => report.errors.push(err.to_string()),
        }
    }
    Ok(report)
}

pub fn summary(profile: &Profile) -> BindsReport {
    BindsReport {
        toggle_binds: profile.binds.toggle_binds.clone(),
        mode_switch: profile.binds.mode_switch.clone(),
        custom: serde_json::to_value(&profile.binds.custom).unwrap_or(Value::Null),
        refresh: None,
    }
}

pub fn set(
    engine: &mut Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
    kind: &str,
    key: &str,
    value: Option<Value>,
) -> Result<BindsReport> {
    session::ensure_idle(session_running, "edit binds")?;
    let mut profile = engine.profile().clone();
    match kind {
        "toggle" => {
            config::validate_bind_spec(key)?;
            profile.binds.toggle_binds = Some(key.to_string());
        }
        "mode" => {
            let value = value
                .as_ref()
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Invalid("missing value".to_string()))?;
            config::validate_bind_spec(value)?;
            profile
                .binds
                .mode_switch
                .insert(key.to_string(), value.to_string());
        }
        "custom" => {
            config::validate_bind_spec(key)?;
            let value = value.ok_or_else(|| Error::Invalid("missing value".to_string()))?;
            let commands: BindCommands = serde_json::from_value(value)
                .map_err(|err| Error::Invalid(format!("invalid custom bind value: {err}")))?;
            if matches!(commands, BindCommands::Other(_)) {
                return Err(Error::Invalid(
                    "invalid custom bind value: expected a command string or an array of strings"
                        .to_string(),
                ));
            }
            profile.binds.custom.insert(key.to_string(), commands);
        }
        other => return Err(Error::Invalid(format!("unknown bind kind {other:?}"))),
    }
    config::validate_profile(&profile)?;
    config::save_profile(&engine.paths, &profile)?;
    engine.set_profile(profile);
    let refresh = refresh(engine, session_running, installed_binds);
    let mut report = summary(engine.profile());
    report.refresh = Some(refresh);
    Ok(report)
}

pub fn remove(
    engine: &mut Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
    kind: &str,
    key: Option<&str>,
) -> Result<BindsReport> {
    session::ensure_idle(session_running, "edit binds")?;
    let key = key.unwrap_or_default();
    let mut profile = engine.profile().clone();
    match kind {
        "toggle" => profile.binds.toggle_binds = None,
        "mode" => {
            profile.binds.mode_switch.remove(key);
        }
        "custom" => {
            profile.binds.custom.remove(key);
        }
        other => return Err(Error::Invalid(format!("unknown bind kind {other:?}"))),
    }
    config::validate_profile(&profile)?;
    config::save_profile(&engine.paths, &profile)?;
    engine.set_profile(profile);
    let refresh = refresh(engine, session_running, installed_binds);
    let mut report = summary(engine.profile());
    report.refresh = Some(refresh);
    Ok(report)
}

/// Re-applies the binds of the cached profile when a session is running.
/// Without a running session this is a no-op report, because the bindings are
/// installed by the next session start.
pub fn refresh_installed(
    engine: &Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
) -> Result<BindRefresh> {
    if !session_running {
        return Ok(BindRefresh {
            refreshed: false,
            reason: Some("no running session".to_string()),
            ..BindRefresh::default()
        });
    }
    let profile = engine.profile();
    let binary = session::binary_path();
    let old = std::mem::take(installed_binds);
    for key in old {
        if let Err(err) = engine.hypr.unbind(&key) {
            debug!(%err, key, "could not remove old bind");
        }
    }
    let report = install_binds(&engine.hypr, profile, &binary, &engine.paths.profile)?;
    *installed_binds = planned_binds(profile, &binary, &engine.paths.profile)
        .into_iter()
        .map(|plan| plan.key)
        .collect();
    Ok(BindRefresh {
        refreshed: true,
        applied: Some(report.applied),
        errors: Some(report.errors),
        ..BindRefresh::default()
    })
}

pub(crate) fn refresh(
    engine: &Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
) -> BindRefresh {
    refresh_installed(engine, session_running, installed_binds).unwrap_or_else(|err| BindRefresh {
        refreshed: false,
        error: Some(err.to_string()),
        ..BindRefresh::default()
    })
}

#[derive(Debug, Clone)]
pub struct ToggleOutcome {
    pub enabled: bool,
    pub changed: bool,
}

pub fn toggle_binds(
    store: &StateStore,
    profile: &Profile,
    explicit: Option<bool>,
    env_base: &ChildEnv,
) -> Result<ToggleOutcome> {
    let previous = store.binds_enabled()?;
    let enabled = explicit.unwrap_or(!previous);
    store.set_binds_enabled(enabled)?;
    let mut env = env_base.merged_with(&{
        let mut extra = ChildEnv::new();
        extra.insert("BINDS_ENABLED", if enabled { "1" } else { "0" });
        extra
    });
    env.insert("BINDS_ENABLED", if enabled { "1" } else { "0" });
    let results = run_commands(
        &profile.on_toggle_binds,
        &env,
        None,
        None,
        RunMode::Detached,
    );
    for result in results {
        if let Err(err) = result {
            tracing::warn!(%err, "onToggleBinds command failed to start");
        }
    }
    info!(enabled, "binds toggled");
    Ok(ToggleOutcome {
        enabled,
        changed: previous != enabled,
    })
}

/// The custom-bind wrapper: guard, look up the command in the profile, and run
/// each command in parallel with `bash -c` (no login shell), like the reference.
pub fn custom_bind(
    store: &StateStore,
    profile: &Profile,
    key: &str,
    env_base: &ChildEnv,
) -> Result<bool> {
    let snapshot = store.snapshot()?;
    let live = read_live(snapshot.minecraft_root.as_deref().map(std::path::Path::new));
    let (allowed, reason) = binds_allowed_reason(
        snapshot.binds_enabled,
        &live,
        SystemTime::now(),
        wall_lock_from_env(),
    );
    if !allowed {
        info!(key, reason, "custom bind ignored");
        return Ok(false);
    }
    let Some(commands) = profile.binds.custom.get(key) else {
        return Ok(false);
    };
    let scripts = commands.commands();
    if scripts.is_empty() {
        return Ok(false);
    }
    let results = crate::commands::run_custom_bind(&scripts, env_base);
    for result in results {
        if let Err(err) = result {
            tracing::warn!(%err, "custom bind command failed to start");
        }
    }
    Ok(true)
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BindCommands, Binds, ModeSwitch};
    use crate::hyprland::{HyprctlRunner, IpcMode};
    use crate::paths::{Env, Paths};
    use std::collections::BTreeMap;

    struct Noop;

    impl HyprctlRunner for Noop {
        fn run(&self, _args: &[String]) -> Result<String> {
            Ok("[]".to_string())
        }
    }

    fn engine(dir: &std::path::Path) -> Engine {
        let env = Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("default".into()),
        };
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let paths = Paths::discover(None, env).unwrap();
        config::save_profile(&paths, &Profile::template()).unwrap();
        Engine::new(
            paths,
            Profile::template(),
            Hyprland::with_runner(IpcMode::Legacy, Box::new(Noop)),
        )
    }

    fn profile() -> Profile {
        Profile {
            binds: Binds {
                toggle_binds: Some(",HOME".into()),
                mode_switch: BTreeMap::from([
                    ("tall".into(), ",H".into()),
                    ("boat-eye".into(), ",J".into()),
                ]),
                custom: BTreeMap::from([
                    (",F1".into(), BindCommands::One("echo one".into())),
                    (
                        ",F2".into(),
                        BindCommands::Many(vec!["a".into(), "b".into()]),
                    ),
                ]),
                extra: BTreeMap::new(),
            },
            mode_switch: ModeSwitch::default(),
            ..Profile::default()
        }
    }

    #[test]
    fn plans_binds_like_reference() {
        let plans = planned_binds(&profile(), "/opt/hyprmcsr", "default");
        let by_key: BTreeMap<_, _> = plans.into_iter().map(|p| (p.key.clone(), p)).collect();
        assert_eq!(
            by_key[",H"].command,
            "/opt/hyprmcsr -h default toggle_mode tall"
        );
        assert_eq!(by_key[",H"].flags, "ni");
        // Custom binds stay visible to the game (F3+B, gameplay keys).
        assert_eq!(by_key[",F1"].flags, "n");
        assert_eq!(
            by_key[",HOME"].command,
            "/opt/hyprmcsr -h default toggle-binds"
        );
        assert_eq!(
            by_key[",F1"].command,
            "/opt/hyprmcsr -h default custom-bind ',F1'"
        );
    }

    #[test]
    fn custom_commands_accept_string_and_array() {
        let profile = profile();
        assert_eq!(profile.binds.custom[",F1"].commands(), vec!["echo one"]);
        assert_eq!(profile.binds.custom[",F2"].commands(), vec!["a", "b"]);
    }

    #[test]
    fn set_and_remove_binds_update_profile_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = engine(dir.path());
        let mut installed_binds = Vec::new();

        let report = set(
            &mut engine,
            false,
            &mut installed_binds,
            "toggle",
            ",HOME",
            None,
        )
        .unwrap();
        assert_eq!(report.toggle_binds.as_deref(), Some(",HOME"));
        assert_eq!(report.refresh.map(|refresh| refresh.refreshed), Some(false));
        let saved = config::load_profile(&engine.paths).unwrap();
        assert_eq!(saved.binds.toggle_binds.as_deref(), Some(",HOME"));

        let report = set(
            &mut engine,
            false,
            &mut installed_binds,
            "custom",
            ",F1",
            Some(serde_json::json!("echo one")),
        )
        .unwrap();
        assert_eq!(report.custom[",F1"], serde_json::json!("echo one"));

        let report = remove(&mut engine, false, &mut installed_binds, "toggle", None).unwrap();
        assert!(report.toggle_binds.is_none());
    }

    #[test]
    fn planned_binds_skips_specs_rejected_by_the_validation_helper() {
        let mut profile = profile();
        profile.binds.toggle_binds = Some(",,".into());
        profile
            .binds
            .mode_switch
            .insert("broken".into(), "bad hotkey".into());
        profile
            .binds
            .custom
            .insert("not a hotkey!".into(), BindCommands::One("noop".into()));

        let plans = planned_binds(&profile, "/opt/hyprmcsr", "default");
        let keys: Vec<_> = plans.iter().map(|plan| plan.key.as_str()).collect();
        assert!(keys.contains(&",H"), "{keys:?}");
        assert!(keys.contains(&",J"), "{keys:?}");
        assert!(keys.contains(&",F1"), "{keys:?}");
        assert!(keys.contains(&",F2"), "{keys:?}");
        assert!(!keys.contains(&",,"), "{keys:?}");
        assert!(!keys.contains(&"bad hotkey"), "{keys:?}");
        assert!(!keys.contains(&"not a hotkey!"), "{keys:?}");
    }

    #[test]
    fn set_rejects_invalid_bind_specs_without_saving() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = engine(dir.path());
        let mut installed_binds = Vec::new();
        let before = config::load_profile(&engine.paths).unwrap();

        for (kind, key, value) in [
            ("toggle", "bad hotkey", None),
            ("mode", "tall", Some(serde_json::json!("not a hotkey!"))),
            ("custom", ",,", Some(serde_json::json!("echo one"))),
        ] {
            assert!(
                set(&mut engine, false, &mut installed_binds, kind, key, value).is_err(),
                "{kind} bind {key:?} must be rejected"
            );
            let after = config::load_profile(&engine.paths).unwrap();
            assert_eq!(
                serde_json::to_value(&after).unwrap(),
                serde_json::to_value(&before).unwrap(),
                "{kind} rejection must leave the profile unchanged"
            );
        }
    }
}
