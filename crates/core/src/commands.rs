use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};

use tracing::{debug, warn};

use crate::config::Command;
use crate::error::{Error, Result};
use crate::paths::Paths;
use crate::state::StateSnapshot;

#[derive(Debug, Clone, Default)]
pub struct ChildEnv {
    values: BTreeMap<String, String>,
}

impl ChildEnv {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.values.insert(key.into(), value.into());
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }

    pub fn from_state(paths: &Paths, snapshot: &StateSnapshot) -> Self {
        let mut env = ChildEnv::new();
        let exe = crate::exe::current_exe()
            .and_then(|p| p.to_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| "hyprmcsr".to_string());
        let script_dir = PathBuf::from(&exe)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        env.insert("HYPRMCSR_PROFILE", &paths.profile)
            .insert("PROFILE", &paths.profile)
            .insert("HYPRMCSR", exe)
            .insert("SCRIPT_DIR", script_dir)
            .insert("STATE_DIR", paths.state_dir.display().to_string())
            .insert("CONFIG_ROOT", paths.config_root.display().to_string())
            .insert(
                "REPOSITORIES_FILE",
                paths.repositories_file.display().to_string(),
            )
            .insert(
                "PROFILE_CONFIG_FILE",
                paths.profile_file.display().to_string(),
            );
        if let Some(value) = &snapshot.window_address {
            env.insert("WINDOW_ADDRESS", value);
        }
        if let Some(value) = &snapshot.prism_instance_id {
            env.insert("PRISM_INSTANCE_ID", value);
        }
        if let Some(value) = &snapshot.minecraft_root {
            env.insert("MINECRAFT_ROOT", value);
        }
        env.insert(
            "BINDS_ENABLED",
            if snapshot.binds_enabled { "1" } else { "0" },
        );
        if let Some(value) = &snapshot.current_mode {
            env.insert("CURRENT_MODE", value);
            env.insert("PREVIOUS_MODE", value);
        }
        env
    }

    pub fn merged_with(&self, extra: &ChildEnv) -> ChildEnv {
        let mut merged = self.clone();
        for (key, value) in &extra.values {
            merged.values.insert(key.clone(), value.clone());
        }
        merged
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Detached,
    Wait,
}

#[derive(Debug, Clone)]
pub struct CommandOutcome {
    pub executed: bool,
    pub success: bool,
    pub status: Option<i32>,
}

impl CommandOutcome {
    fn skipped() -> Self {
        Self {
            executed: false,
            success: true,
            status: None,
        }
    }
}

fn uses_sudo(script: &str) -> bool {
    script
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .any(|token| token == "sudo")
}

/// Returns an actionable explanation when `script` invokes `sudo`.
///
/// The daemon has no controlling terminal, so sudo can never prompt for a
/// password here. Passwordless (`NOPASSWD`) rules work; anything else fails.
pub fn sudo_hint(script: &str) -> Option<String> {
    uses_sudo(script).then(|| {
        format!(
            "{script:?} uses sudo, but the daemon runs without a terminal and cannot ask for a \
             sudo password; configure a NOPASSWD sudoers rule for this command, or run it \
             outside the daemon"
        )
    })
}

pub fn condition_true(condition: &str, env: &ChildEnv) -> bool {
    let mut command = ProcessCommand::new("bash");
    command.arg("-c").arg(condition);
    apply_env(&mut command, env);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(command.status(), Ok(status) if status.success())
}

pub fn run_one(
    command: &Command,
    env: &ChildEnv,
    log: Option<&Path>,
    mode: RunMode,
) -> Result<CommandOutcome> {
    if let Some(condition) = command.condition() {
        if !condition_true(condition, env) {
            return Ok(CommandOutcome::skipped());
        }
    }
    run_shell(command.exec(), env, log, mode, true)
}

pub fn run_shell(
    script: &str,
    env: &ChildEnv,
    log: Option<&Path>,
    mode: RunMode,
    login_shell: bool,
) -> Result<CommandOutcome> {
    let mut command = ProcessCommand::new("bash");
    command
        .arg(if login_shell { "-lc" } else { "-c" })
        .arg(script);
    apply_env(&mut command, env);
    command.stdin(Stdio::null());
    match mode {
        RunMode::Detached => {
            detach(&mut command);
            match log {
                Some(path) => {
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent).map_err(|source| Error::Write {
                            path: parent.to_path_buf(),
                            source,
                        })?;
                    }
                    let stdout = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .map_err(|source| Error::Write {
                            path: path.to_path_buf(),
                            source,
                        })?;
                    let stderr = stdout.try_clone().map_err(|source| Error::Write {
                        path: path.to_path_buf(),
                        source,
                    })?;
                    command.stdout(stdout).stderr(stderr);
                }
                None => {
                    command.stdout(Stdio::null()).stderr(Stdio::null());
                }
            }
            debug!(script, "spawning detached command");
            if let Some(hint) = sudo_hint(script) {
                warn!(script, "{hint}");
            }
            let mut child = command
                .spawn()
                .map_err(|err| Error::Command(format!("cannot spawn {script:?}: {err}")))?;
            // Detached from the terminal, but still our child: reap it so a
            // long-running daemon does not accumulate zombies.
            let _ = std::thread::Builder::new()
                .name("hyprmcsr-reaper".to_string())
                .spawn(move || {
                    let _ = child.wait();
                });
            Ok(CommandOutcome {
                executed: true,
                success: true,
                status: None,
            })
        }
        RunMode::Wait => {
            if let Some(path) = log {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|source| Error::Write {
                        path: parent.to_path_buf(),
                        source,
                    })?;
                }
                let stdout = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map_err(|source| Error::Write {
                        path: path.to_path_buf(),
                        source,
                    })?;
                let stderr = stdout.try_clone().map_err(|source| Error::Write {
                    path: path.to_path_buf(),
                    source,
                })?;
                command.stdout(stdout).stderr(stderr);
                let status = command
                    .status()
                    .map_err(|err| Error::Command(format!("cannot run {script:?}: {err}")))?;
                if !status.success() {
                    warn!(script, status = status.code(), "command failed");
                    if let Some(hint) = sudo_hint(script) {
                        return Err(Error::Command(hint));
                    }
                }
                return Ok(CommandOutcome {
                    executed: true,
                    success: status.success(),
                    status: status.code(),
                });
            }
            let output = command
                .output()
                .map_err(|err| Error::Command(format!("cannot run {script:?}: {err}")))?;
            if !output.status.success() {
                let stderr_text = String::from_utf8_lossy(&output.stderr);
                warn!(
                    script,
                    status = output.status.code(),
                    stderr = %stderr_text.trim(),
                    "command failed"
                );
                if let Some(hint) = sudo_hint(script) {
                    return Err(Error::Command(hint));
                }
            }
            Ok(CommandOutcome {
                executed: true,
                success: output.status.success(),
                status: output.status.code(),
            })
        }
    }
}

pub fn run_commands(
    commands: &[Command],
    env: &ChildEnv,
    log_dir: Option<&Path>,
    log_prefix: Option<&str>,
    mode: RunMode,
) -> Vec<Result<CommandOutcome>> {
    let mut results = Vec::with_capacity(commands.len());
    for (index, command) in commands.iter().enumerate() {
        let log = log_dir.map(|dir| {
            let prefix = log_prefix.unwrap_or("command");
            dir.join(format!("{prefix}{index}.log"))
        });
        results.push(run_one(command, env, log.as_deref(), mode));
    }
    results
}

pub fn run_custom_bind(commands: &[&str], env: &ChildEnv) -> Vec<Result<CommandOutcome>> {
    commands
        .iter()
        .map(|script| run_shell(script, env, None, RunMode::Detached, false))
        .collect()
}

#[derive(Debug, Clone)]
pub struct SpawnedProgram {
    pub pid: u32,
}

/// Spawns a program, optionally detached (setsid) and with a log file. The
/// child is not waited for. Used for PrismLauncher autolaunch and the wrapper
/// monitor helper, which must survive the exec of the actual JVM process.
pub fn spawn_detached(
    program: &str,
    args: &[String],
    env: &ChildEnv,
    cwd: Option<&Path>,
    log: Option<&Path>,
    detached: bool,
) -> Result<SpawnedProgram> {
    let mut command = ProcessCommand::new(program);
    command.args(args);
    apply_env(&mut command, env);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command.stdin(Stdio::null());
    if detached {
        detach(&mut command);
    }
    match log {
        Some(path) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|source| Error::Write {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
            let stdout = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|source| Error::Write {
                    path: path.to_path_buf(),
                    source,
                })?;
            let stderr = stdout.try_clone().map_err(|source| Error::Write {
                path: path.to_path_buf(),
                source,
            })?;
            command.stdout(stdout).stderr(stderr);
        }
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let mut child = command
        .spawn()
        .map_err(|err| Error::Command(format!("cannot spawn {program}: {err}")))?;
    let pid = child.id();
    let _ = std::thread::Builder::new()
        .name("hyprmcsr-reaper".to_string())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(SpawnedProgram { pid })
}

fn apply_env(command: &mut ProcessCommand, env: &ChildEnv) {
    for (key, value) in &env.values {
        command.env(key, value);
    }
}

fn detach(command: &mut ProcessCommand) {
    // SAFETY: setsid is async-signal-safe and has no preconditions. The closure
    // runs after fork before exec and performs no allocation.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConditionalCommand;

    fn env() -> ChildEnv {
        let mut env = ChildEnv::new();
        env.insert("FOO", "bar");
        env
    }

    #[test]
    fn sudo_hint_only_matches_real_sudo_invocations() {
        assert!(sudo_hint("sudo true").is_some());
        assert!(sudo_hint("env FOO=1 sudo -n true").is_some());
        assert!(sudo_hint("input-remapper-control sudo reload").is_some());
        assert!(sudo_hint("notsudo true").is_none());
        assert!(sudo_hint("echo sudoers").is_none());
    }

    #[test]
    fn conditions() {
        assert!(condition_true("true", &env()));
        assert!(!condition_true("false", &env()));
        assert!(condition_true("[ \"$FOO\" = \"bar\" ]", &env()));
    }

    #[test]
    fn conditional_command_skips_and_runs() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        let command = Command::Conditional(ConditionalCommand {
            condition: Some("false".to_string()),
            exec: format!("touch {}", marker.display()),
            extra: Default::default(),
        });
        let outcome = run_one(&command, &env(), None, RunMode::Wait).unwrap();
        assert!(!outcome.executed);
        assert!(!marker.exists());

        let command = Command::Conditional(ConditionalCommand {
            condition: Some("[ \"$FOO\" = \"bar\" ]".to_string()),
            exec: format!("touch {}", marker.display()),
            extra: Default::default(),
        });
        let outcome = run_one(&command, &env(), None, RunMode::Wait).unwrap();
        assert!(outcome.executed);
        assert!(marker.exists());
    }

    #[test]
    fn detaches_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        let outcome = run_shell(
            &format!("sleep 0.2; touch {}", marker.display()),
            &env(),
            None,
            RunMode::Detached,
            true,
        )
        .unwrap();
        assert!(outcome.executed);
        assert!(!marker.exists());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            marker.exists(),
            "detached command did not create the marker"
        );
    }
}
