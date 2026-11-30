use std::time::SystemTime;

use tracing::info;

use crate::commands::{run_commands, ChildEnv, RunMode};
use crate::config::Profile;
use crate::error::Result;
use crate::hyprland::Hyprland;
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
        plans.push(BindPlan {
            key: key.to_string(),
            command: format!("{binary} -h {profile_name} toggle-binds"),
            flags: String::new(),
        });
    }
    for key in profile.binds.custom.keys() {
        plans.push(BindPlan {
            key: key.clone(),
            command: format!(
                "{binary} -h {profile_name} custom-bind {}",
                shell_single_quote(key)
            ),
            flags: String::new(),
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
    use std::collections::BTreeMap;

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
}
