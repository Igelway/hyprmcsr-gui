use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::config::{self, Command, Profile};
use crate::deps;
use crate::error::{Error, Result};
use crate::observer::Engine;
use crate::paths::{self, Paths};
use crate::programs;
use crate::session;

pub const MANAGED_MARKER: &str = ";; Managed by hyprmcsr (Settings > Input)";
const PID_NAME: &str = "hyprmcsr-kanata";
const INSTALL_HINT: &str = "Install Kanata from https://github.com/jtroo/kanata (or your distribution's package manager) and make sure `kanata` is on PATH.";
const PERMISSION_HINT: &str = "Kanata needs read access to /dev/input and access to /dev/uinput. Add your user to the input and uinput groups, install the uinput udev rule (KERNEL==\"uinput\", MODE=\"0660\", GROUP=\"uinput\"), and log in again. The daemon has no terminal, so sudo only works with a NOPASSWD rule.";
pub const DEFAULT_TOGGLE_KEY: &str = "f8";

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One guided source-to-output remap. Both values are Kanata key names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remap {
    pub source: String,
    pub target: String,
}

/// One guided remap setup: a default layer and a remap layer joined by a
/// toggle key. Remaps only apply while the remap layer is toggled on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    pub toggle_key: String,
    pub remaps: Vec<Remap>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub available: bool,
    pub config_path: String,
    pub managed: bool,
    pub applied: bool,
    pub config: Option<String>,
    pub setup: Setup,
    pub warnings: Vec<String>,
    pub install_hint: String,
    pub permission_hint: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub available: bool,
    pub valid: bool,
    pub output: String,
    pub install_hint: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub config_path: String,
    pub on_start: String,
    pub on_destroy: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisableReport {
    pub removed: bool,
    pub config_removed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub path: String,
}

pub fn config_path(paths: &Paths) -> PathBuf {
    paths
        .config_root
        .join("kanata")
        .join(format!("{}.kbd", paths.profile))
}

fn relative_config(paths: &Paths) -> String {
    format!("$CONFIG_ROOT/kanata/{}.kbd", paths.profile)
}

fn plan(paths: &Paths) -> Result<programs::ProgramPlan> {
    let command = format!("kanata --cfg \"{}\"", relative_config(paths));
    programs::preview(PID_NAME, &command, true)
}

fn is_managed_start(command: &str, profile: &str) -> bool {
    command.contains(&format!("$CONFIG_ROOT/kanata/{profile}.kbd"))
        && command.contains(&format!("$STATE_DIR/{PID_NAME}.pid"))
}

fn is_managed_destroy(command: &str) -> bool {
    command.contains(&format!("$STATE_DIR/{PID_NAME}.pid"))
}

fn mentions_kanata(command: &str) -> bool {
    let is_kanata = |token: &str| {
        let token = token.trim_matches(['"', '\'']);
        token.eq_ignore_ascii_case("kanata") || token.ends_with("/kanata")
    };
    command.split([';', '&', '|']).any(|segment| {
        let mut words = segment.split_whitespace();
        let Some(first) = words.next() else {
            return false;
        };
        if is_kanata(first) {
            return true;
        }
        if first != "env" {
            return false;
        }
        words
            .map(|word| word.trim_matches(['"', '\'']))
            .find(|word| !word.contains('='))
            .is_some_and(is_kanata)
    })
}

fn remove_managed_commands(profile: &mut Profile, name: &str) {
    profile
        .on_start
        .retain(|command| !is_managed_start(command.exec(), name));
    profile
        .on_destroy
        .retain(|command| !is_managed_destroy(command.exec()));
}

pub fn render(setup: &Setup) -> Result<String> {
    validate_setup(setup)?;
    let toggle = setup.toggle_key.trim();
    let mut config = String::new();
    config.push_str(MANAGED_MARKER);
    config.push('\n');
    config.push_str(
        ";; Edit the remap list in hyprmcsr Settings > Input; changes here are overwritten.\n",
    );
    config.push_str(
        ";; The default layer is active at startup; the toggle key switches to the remap layer.\n",
    );
    config.push_str("(defcfg\n  process-unmapped-keys yes\n)\n\n");
    config.push_str("(defsrc\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.source.trim());
        config.push('\n');
    }
    config.push_str("  ");
    config.push_str(toggle);
    config.push_str("\n)\n\n");
    config.push_str("(deflayer default\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.source.trim());
        config.push('\n');
    }
    config.push_str("  @toggle-on\n)\n\n");
    config.push_str("(deflayer remap\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.target.trim());
        config.push('\n');
    }
    config.push_str("  @toggle-off\n)\n\n");
    config.push_str(
        "(defalias\n  toggle-on (layer-switch remap)\n  toggle-off (layer-switch default)\n)\n",
    );
    Ok(config)
}

pub fn validate_setup(setup: &Setup) -> Result<()> {
    validate_remaps(&setup.remaps)?;
    let toggle = setup.toggle_key.trim();
    if toggle.is_empty() {
        return Err(Error::Config("choose a toggle key".to_string()));
    }
    if !is_key_token(toggle) {
        return Err(Error::Config(format!(
            "invalid Kanata toggle key {toggle:?}; use a default key name such as f8"
        )));
    }
    if setup
        .remaps
        .iter()
        .any(|remap| remap.source.trim().eq_ignore_ascii_case(toggle))
    {
        return Err(Error::Config(format!(
            "the toggle key {toggle:?} is also used as a remap trigger; choose another key"
        )));
    }
    Ok(())
}

fn validate_remaps(remaps: &[Remap]) -> Result<()> {
    if remaps.is_empty() {
        return Err(Error::Config(
            "add at least one remap action before applying".to_string(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for remap in remaps {
        let source = remap.source.trim();
        let target = remap.target.trim();
        if source.is_empty() {
            return Err(Error::Config(
                "each remap needs a physical (trigger) key".to_string(),
            ));
        }
        if target.is_empty() {
            return Err(Error::Config("each remap needs a key to send".to_string()));
        }
        if !is_key_token(source) || !is_key_token(target) {
            return Err(Error::Config(format!(
                "invalid Kanata key name in {source:?} → {target:?}; use default Kanata key names such as caps, ret, f3 or S-1"
            )));
        }
        if !seen.insert(source.to_ascii_lowercase()) {
            return Err(Error::Config(format!(
                "the trigger key {source:?} is used more than once"
            )));
        }
    }
    Ok(())
}

fn is_key_token(value: &str) -> bool {
    let normalized = value.trim();
    !normalized.is_empty()
        && !normalized.contains(";;")
        && !normalized.starts_with("#|")
        && normalized.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '-' | '_' | '.' | '+' | ',' | '/' | '\\' | '[' | ']' | '=' | '\'' | ';' | '#'
                )
        })
}

/// Parses the managed default/remap layers generated by [`render`].
pub fn parse_setup(config: &str) -> Option<Setup> {
    let sources = block_tokens(config, "defsrc", 0)?;
    block_tokens(config, "deflayer default", 0)?;
    let remap_tokens = block_tokens(config, "deflayer remap", 0)?;
    let toggle_key = sources.last()?.clone();
    let source_keys = &sources[..sources.len() - 1];
    let target_keys = remap_tokens.get(..remap_tokens.len().checked_sub(1)?)?;
    if source_keys.len() != target_keys.len() {
        return None;
    }
    Some(Setup {
        toggle_key,
        remaps: source_keys
            .iter()
            .cloned()
            .zip(target_keys.iter().cloned())
            .map(|(source, target)| Remap { source, target })
            .collect(),
    })
}

fn block_tokens(config: &str, header: &str, skip: usize) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut inside = false;
    for line in config.lines() {
        let trimmed = line.trim();
        if !inside {
            let Some(rest) = trimmed.strip_prefix(&format!("({header}")) else {
                continue;
            };
            inside = true;
            if rest.trim() == ")" {
                return Some(tokens);
            }
            for token in rest.split_whitespace().skip(skip) {
                if token == ")" {
                    return Some(tokens);
                }
                tokens.push(token.to_string());
            }
            continue;
        }
        if trimmed == ")" {
            return Some(tokens);
        }
        if trimmed.starts_with(";;") || trimmed.is_empty() {
            continue;
        }
        for token in trimmed.split_whitespace() {
            if token == ")" {
                return Some(tokens);
            }
            tokens.push(token.to_string());
        }
    }
    None
}

pub fn check(setup: &Setup) -> CheckReport {
    match render(setup) {
        Ok(config) => check_config(&config),
        Err(err) => CheckReport {
            available: deps::find_command("kanata").is_some(),
            valid: false,
            output: err.to_string(),
            install_hint: INSTALL_HINT.to_string(),
        },
    }
}

pub fn check_config(config: &str) -> CheckReport {
    let Some(kanata) = deps::find_command("kanata") else {
        return CheckReport {
            available: false,
            valid: false,
            output: "kanata was not found on PATH.".to_string(),
            install_hint: INSTALL_HINT.to_string(),
        };
    };
    let temp = temp_config_path();
    if let Err(err) = fs::write(&temp, config) {
        return CheckReport {
            available: true,
            valid: false,
            output: format!("cannot write a temporary config for validation: {err}"),
            install_hint: INSTALL_HINT.to_string(),
        };
    }
    let output = ProcessCommand::new(&kanata)
        .arg("--check")
        .arg("--cfg")
        .arg(&temp)
        .stdin(Stdio::null())
        .output();
    let _ = fs::remove_file(&temp);
    match output {
        Ok(output) => {
            let mut text = String::new();
            text.push_str(&String::from_utf8_lossy(&output.stdout));
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            let text = text.trim().to_string();
            let valid = output.status.success();
            CheckReport {
                available: true,
                valid,
                output: if text.is_empty() {
                    if valid {
                        "Kanata accepts this configuration.".to_string()
                    } else {
                        format!("Kanata rejected the configuration ({})", output.status)
                    }
                } else {
                    text
                },
                install_hint: INSTALL_HINT.to_string(),
            }
        }
        Err(err) => CheckReport {
            available: true,
            valid: false,
            output: format!("cannot run {}: {err}", kanata.display()),
            install_hint: INSTALL_HINT.to_string(),
        },
    }
}

fn temp_config_path() -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("hyprmcsr-kanata-{}-{seq}.kbd", std::process::id()))
}

pub fn status(paths: &Paths, profile: &Profile) -> StatusReport {
    let path = config_path(paths);
    let mut warnings = Vec::new();
    let (config, managed, setup) = match fs::read_to_string(&path) {
        Ok(text) => {
            let managed = text.contains(MANAGED_MARKER);
            if !managed {
                warnings.push(format!(
                    "{} exists but is not managed by hyprmcsr; applying will refuse to overwrite it.",
                    path.display()
                ));
            }
            let setup = if managed {
                parse_setup(&text).unwrap_or_default()
            } else {
                Setup::default()
            };
            (Some(text), managed, setup)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (None, false, Setup::default()),
        Err(err) => {
            warnings.push(format!("could not read {}: {err}", path.display()));
            (None, false, Setup::default())
        }
    };
    let applied = profile
        .on_start
        .iter()
        .any(|command| is_managed_start(command.exec(), &paths.profile))
        && profile
            .on_destroy
            .iter()
            .any(|command| is_managed_destroy(command.exec()));
    if applied && !managed {
        warnings.push(
            "Kanata start/stop commands are present but the config file is not managed."
                .to_string(),
        );
    }
    StatusReport {
        available: deps::find_command("kanata").is_some(),
        config_path: path.display().to_string(),
        managed,
        applied,
        config,
        setup,
        warnings,
        install_hint: INSTALL_HINT.to_string(),
        permission_hint: PERMISSION_HINT.to_string(),
    }
}

pub fn apply(engine: &mut Engine, session_running: bool, setup: &Setup) -> Result<ApplyReport> {
    session::ensure_idle(session_running, "edit the profile")?;
    let config = render(setup)?;

    let paths = engine.paths.clone();
    let path = config_path(&paths);
    let previous = match fs::read_to_string(&path) {
        Ok(text) if text.contains(MANAGED_MARKER) => Some(text),
        Ok(_) => {
            return Err(Error::Config(format!(
                "refusing to overwrite the unmanaged Kanata config at {}",
                path.display()
            )));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(Error::Read {
                path: path.clone(),
                source: err,
            });
        }
    };

    let check = check_config(&config);
    if !check.available {
        return Err(Error::Dependency(format!(
            "{} {}",
            check.output, check.install_hint
        )));
    }
    if !check.valid {
        return Err(Error::Config(check.output));
    }

    let plan = plan(&paths)?;
    let mut profile = engine.profile().clone();
    if let Some(existing) = profile.on_start.iter().find(|command| {
        !is_managed_start(command.exec(), &paths.profile) && mentions_kanata(command.exec())
    }) {
        return Err(Error::Config(format!(
            "the profile already starts Kanata in onStart ({}); remove that entry before using the guided setup",
            existing.exec()
        )));
    }
    remove_managed_commands(&mut profile, &paths.profile);
    profile
        .on_start
        .push(Command::Simple(plan.on_start.clone()));
    if let Some(command) = &plan.on_destroy {
        profile.on_destroy.push(Command::Simple(command.clone()));
    }

    config::atomic_write(&path, config.as_bytes())?;
    if let Err(err) = config::save_profile(&paths, &profile) {
        restore_config(&path, previous.as_deref());
        return Err(err);
    }
    engine.set_profile(profile);

    Ok(ApplyReport {
        config_path: path.display().to_string(),
        on_start: plan.on_start,
        on_destroy: plan.on_destroy.unwrap_or_default(),
    })
}

pub fn disable(engine: &mut Engine, session_running: bool) -> Result<DisableReport> {
    session::ensure_idle(session_running, "edit the profile")?;
    let paths = engine.paths.clone();
    let path = config_path(&paths);
    let mut profile = engine.profile().clone();
    let before = profile.on_start.len() + profile.on_destroy.len();
    remove_managed_commands(&mut profile, &paths.profile);
    let removed = before != profile.on_start.len() + profile.on_destroy.len();
    if removed {
        config::save_profile(&paths, &profile)?;
        engine.set_profile(profile);
    }

    let config_removed = match fs::read_to_string(&path) {
        Ok(text) if text.contains(MANAGED_MARKER) => {
            fs::remove_file(&path).map_err(|source| Error::Write {
                path: path.clone(),
                source,
            })?;
            true
        }
        Ok(_) => false,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            return Err(Error::Read {
                path: path.clone(),
                source: err,
            });
        }
    };

    Ok(DisableReport {
        removed,
        config_removed,
    })
}

pub fn export(paths: &Paths, setup: &Setup, target: &str) -> Result<ExportReport> {
    let config = render(setup)?;
    let check = check_config(&config);
    if check.available && !check.valid {
        return Err(Error::Config(check.output));
    }
    let target = target.trim();
    if target.is_empty() {
        return Err(Error::Config(
            "enter a file path for the exported config".to_string(),
        ));
    }
    let path = paths::expand_tilde(target, &paths.env);
    if path.exists() {
        return Err(Error::Config(format!(
            "refusing to overwrite the existing file {}",
            path.display()
        )));
    }
    config::atomic_write(&path, config.as_bytes())?;
    Ok(ExportReport {
        path: path.display().to_string(),
    })
}

fn restore_config(path: &Path, previous: Option<&str>) {
    match previous {
        Some(text) => {
            let _ = config::atomic_write(path, text.as_bytes());
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Command;

    fn remaps() -> Vec<Remap> {
        vec![
            Remap {
                source: "caps".to_string(),
                target: "ret".to_string(),
            },
            Remap {
                source: "v".to_string(),
                target: "f3".to_string(),
            },
        ]
    }

    fn setup() -> Setup {
        Setup {
            toggle_key: DEFAULT_TOGGLE_KEY.to_string(),
            remaps: remaps(),
        }
    }

    #[test]
    fn render_is_managed_and_round_trips() {
        let config = render(&setup()).expect("render");
        assert!(config.starts_with(MANAGED_MARKER));
        assert!(config.contains("process-unmapped-keys yes"));
        assert!(config.contains("(defsrc"));
        assert!(config.contains("(deflayer default"));
        assert!(config.contains("(deflayer remap"));
        assert!(config.contains("(layer-switch remap)"));
        assert_eq!(parse_setup(&config), Some(setup()));

        let punctuation = Setup {
            toggle_key: "f8".to_string(),
            remaps: vec![Remap {
                source: ";".to_string(),
                target: "'".to_string(),
            }],
        };
        let config = render(&punctuation).expect("render punctuation keys");
        assert_eq!(parse_setup(&config), Some(punctuation));
    }

    #[test]
    fn validation_rejects_empty_duplicate_and_unsafe_keys() {
        let with = |remaps: Vec<Remap>| Setup {
            toggle_key: "f8".to_string(),
            remaps,
        };
        assert!(validate_setup(&with(Vec::new())).is_err());
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: String::new(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![
                Remap {
                    source: "caps".to_string(),
                    target: "ret".to_string(),
                },
                Remap {
                    source: "CAPS".to_string(),
                    target: "esc".to_string(),
                },
            ]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: "ret ) (".to_string(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: "S-1".to_string(),
            }]))
            .is_ok()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "f8".to_string(),
                target: "ret".to_string(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&Setup {
                toggle_key: String::new(),
                remaps: remaps(),
            })
            .is_err()
        );
    }

    #[test]
    fn managed_commands_are_removed_without_touching_user_entries() {
        let mut profile = Profile {
            on_start: vec![
                Command::Simple(
                    "kanata --cfg \"$CONFIG_ROOT/kanata/default.kbd\" & echo $! > \"$STATE_DIR/hyprmcsr-kanata.pid\""
                        .to_string(),
                ),
                Command::Simple("obs".to_string()),
            ],
            on_destroy: vec![
                Command::Simple(
                    "kill \"$(cat \"$STATE_DIR/hyprmcsr-kanata.pid\")\" >/dev/null 2>&1 || true"
                        .to_string(),
                ),
                Command::Simple("echo keep".to_string()),
            ],
            ..Profile::default()
        };
        remove_managed_commands(&mut profile, "default");
        assert_eq!(profile.on_start.len(), 1);
        assert_eq!(profile.on_start[0].exec(), "obs");
        assert_eq!(profile.on_destroy.len(), 1);
        assert_eq!(profile.on_destroy[0].exec(), "echo keep");
    }

    #[test]
    fn plan_uses_the_per_profile_config_and_pid() {
        let dir = tempfile::tempdir().unwrap();
        let env = paths::Env {
            config_home: Some(dir.path().join("cfg")),
            home: Some(dir.path().join("home")),
            runtime_dir: Some(dir.path().join("run")),
            cache_home: None,
            data_home: None,
            uid: 1000,
            profile: Some("ranked".to_string()),
        };
        fs::create_dir_all(dir.path().join("run")).unwrap();
        let paths = Paths::discover(Some("ranked"), env).unwrap();
        let plan = plan(&paths).expect("plan");
        assert!(plan.on_start.contains("$CONFIG_ROOT/kanata/ranked.kbd"));
        assert!(plan.on_start.contains("$STATE_DIR/hyprmcsr-kanata.pid"));
        assert!(
            plan.on_destroy
                .as_deref()
                .unwrap()
                .contains("$STATE_DIR/hyprmcsr-kanata.pid")
        );
    }
    fn test_engine(dir: &std::path::Path) -> Engine {
        let env = paths::Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("default".to_string()),
        };
        fs::create_dir_all(dir.join("run")).unwrap();
        let paths = Paths::discover(Some("default"), env).unwrap();
        Engine::new(
            paths,
            Profile::default(),
            crate::hyprland::Hyprland::process(),
        )
    }

    #[test]
    fn detect_kanata_commands_without_matching_unrelated_words() {
        assert!(mentions_kanata("kanata --cfg x"));
        assert!(mentions_kanata("/usr/bin/kanata --cfg x"));
        assert!(mentions_kanata("env FOO=1 kanata & echo $!"));
        assert!(!mentions_kanata("notkanata --cfg x"));
        assert!(!mentions_kanata("echo kanata"));
    }

    #[test]
    fn apply_refuses_to_overwrite_an_unmanaged_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "user config\n").unwrap();

        let err = apply(&mut engine, false, &setup()).expect_err("unmanaged config is refused");
        assert!(err.to_string().contains("unmanaged"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "user config\n");
    }

    #[test]
    fn disable_removes_only_managed_entries_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let paths = engine.paths.clone();
        let plan = plan(&paths).unwrap();
        let profile = Profile {
            on_start: vec![
                Command::Simple(plan.on_start),
                Command::Simple("obs".to_string()),
            ],
            on_destroy: vec![
                Command::Simple(plan.on_destroy.unwrap()),
                Command::Simple("echo keep".to_string()),
            ],
            ..Profile::default()
        };
        config::save_profile(&paths, &profile).unwrap();
        engine.set_profile(profile);
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, render(&setup()).unwrap()).unwrap();

        let report = disable(&mut engine, false).unwrap();
        assert!(report.removed);
        assert!(report.config_removed);
        assert!(!path.exists());
        let saved = config::load_profile(&paths).unwrap();
        assert_eq!(saved.on_start.len(), 1);
        assert_eq!(saved.on_start[0].exec(), "obs");
        assert_eq!(saved.on_destroy.len(), 1);
        assert_eq!(saved.on_destroy[0].exec(), "echo keep");

        fs::write(&path, "user config\n").unwrap();
        let report = disable(&mut engine, false).unwrap();
        assert!(!report.removed);
        assert!(!report.config_removed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "user config\n");
    }
}
