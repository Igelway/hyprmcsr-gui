use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::OnceLock;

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

/// The login environment is resolved once per daemon process and reused for
/// every login-shell command. `None` means the capture failed; those commands
/// keep using `bash -lc` for the rest of the process lifetime.
static LOGIN_ENV: OnceLock<Option<BTreeMap<String, String>>> = OnceLock::new();

/// Variables the daemon manages per command. The login capture must never
/// smuggle them into later hooks, because a hook's own `ChildEnv` values win.
const RESERVED_ENV_KEYS: &[&str] = &[
    "HYPRMCSR_PROFILE",
    "PROFILE",
    "HYPRMCSR",
    "SCRIPT_DIR",
    "STATE_DIR",
    "CONFIG_ROOT",
    "REPOSITORIES_FILE",
    "PROFILE_CONFIG_FILE",
    "WINDOW_ADDRESS",
    "PRISM_INSTANCE_ID",
    "MINECRAFT_ROOT",
    "BINDS_ENABLED",
    "CURRENT_MODE",
    "PREVIOUS_MODE",
    "NEXT_MODE",
    "PRISM_PREFIX",
];

fn parse_login_env(output: &[u8]) -> Option<BTreeMap<String, String>> {
    let text = std::str::from_utf8(output).ok()?;
    if text.is_empty() {
        return None;
    }
    let mut env = BTreeMap::new();
    let mut entries = text.split('\0').peekable();
    while let Some(entry) = entries.next() {
        // `env -0` terminates every entry with a NUL, so the final empty chunk
        // is expected. Any other empty entry means the output is malformed.
        if entry.is_empty() {
            if entries.peek().is_none() {
                break;
            }
            return None;
        }
        let (key, value) = entry.split_once('=')?;
        if key.is_empty() || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        if RESERVED_ENV_KEYS.contains(&key) {
            continue;
        }
        env.insert(key.to_string(), value.to_string());
    }
    (!env.is_empty()).then_some(env)
}

fn capture_login_env_with(bash: &str) -> Option<BTreeMap<String, String>> {
    // A freshly written script can be briefly ETXTBSY while a concurrently
    // forked child still holds the write descriptor it inherited. Retry the
    // transient state instead of treating it as a failed capture.
    let mut attempts = 0;
    let output = loop {
        let spawned = ProcessCommand::new(bash)
            .arg("-lc")
            .arg("env -0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        match spawned {
            Ok(output) => break output,
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 10 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(_) => return None,
        }
    };
    if !output.status.success() {
        return None;
    }
    parse_login_env(&output.stdout)
}

fn login_env() -> Option<&'static BTreeMap<String, String>> {
    LOGIN_ENV
        .get_or_init(|| {
            let captured = capture_login_env_with("bash");
            if captured.is_some() {
                debug!("captured the login shell environment once");
            } else {
                debug!("could not capture the login shell environment; using bash -lc per command");
            }
            captured
        })
        .as_ref()
}

#[derive(Clone, Copy)]
enum LoginShell<'a> {
    /// `bash -c` with no login environment overlay.
    Plain,
    /// `bash -c` with the captured login environment overlaid on the daemon
    /// environment, followed by `ChildEnv`.
    Cached(&'a BTreeMap<String, String>),
    /// Today's `bash -lc` path, used when the capture failed.
    Fallback,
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
    let shell = if !login_shell {
        LoginShell::Plain
    } else {
        match login_env() {
            Some(login_env) => LoginShell::Cached(login_env),
            None => LoginShell::Fallback,
        }
    };
    run_shell_with(script, env, log, mode, shell)
}

fn run_shell_with(
    script: &str,
    env: &ChildEnv,
    log: Option<&Path>,
    mode: RunMode,
    shell: LoginShell<'_>,
) -> Result<CommandOutcome> {
    let mut command = ProcessCommand::new("bash");
    let captured = match shell {
        LoginShell::Plain => {
            command.arg("-c").arg(script);
            None
        }
        LoginShell::Cached(login_env) => {
            command.arg("-c").arg(script);
            Some(login_env)
        }
        LoginShell::Fallback => {
            command.arg("-lc").arg(script);
            None
        }
    };
    if let Some(login_env) = captured {
        for (key, value) in login_env {
            command.env(key, value);
        }
    }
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

    fn fake_bash(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join("bash");
        std::fs::write(&path, body).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    #[test]
    fn parses_env0_output() {
        let parsed = parse_login_env(
            b"PATH=/usr/bin\0EMPTY=\0WITH_EQUALS=a=b=c\0MULTILINE=line one\nline two\0",
        )
        .unwrap();
        assert_eq!(parsed.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(parsed.get("EMPTY").map(String::as_str), Some(""));
        assert_eq!(parsed.get("WITH_EQUALS").map(String::as_str), Some("a=b=c"));
        assert_eq!(
            parsed.get("MULTILINE").map(String::as_str),
            Some("line one\nline two")
        );

        let without_trailing_nul = parse_login_env(b"PATH=/usr/bin").unwrap();
        assert_eq!(
            without_trailing_nul.get("PATH").map(String::as_str),
            Some("/usr/bin")
        );
    }

    #[test]
    fn rejects_malformed_env0_output() {
        assert!(parse_login_env(b"").is_none());
        assert!(parse_login_env(b"NO_EQUALS\0").is_none());
        assert!(parse_login_env(b"GOOD=1\0BAD\0").is_none());
        assert!(parse_login_env(b"=value\0").is_none());
        assert!(parse_login_env(b"BAD KEY=value\0").is_none());
        assert!(parse_login_env(b"GOOD=1\0\0").is_none());
    }

    #[test]
    fn drops_per_command_variables_from_the_login_capture() {
        let parsed = parse_login_env(
            b"PATH=/usr/bin\0WINDOW_ADDRESS=0x1\0PREVIOUS_MODE=tall\0NEXT_MODE=boat-eye\0CURRENT_MODE=tall\0PROFILE=default\0STATE_DIR=/run\0",
        )
        .unwrap();
        assert_eq!(parsed.get("PATH").map(String::as_str), Some("/usr/bin"));
        for key in [
            "WINDOW_ADDRESS",
            "PREVIOUS_MODE",
            "NEXT_MODE",
            "CURRENT_MODE",
            "PROFILE",
            "STATE_DIR",
        ] {
            assert!(!parsed.contains_key(key), "{key} leaked into the login env");
        }
    }

    #[test]
    fn captures_login_env_with_bash() {
        let dir = tempfile::tempdir().unwrap();
        let bash = fake_bash(
            dir.path(),
            "#!/bin/sh\nprintf 'PATH=/login/bin\\000FROM_LOGIN=yes\\000'\n",
        );
        let captured = capture_login_env_with(bash.to_str().unwrap()).unwrap();
        assert_eq!(captured.get("PATH").map(String::as_str), Some("/login/bin"));
        assert_eq!(captured.get("FROM_LOGIN").map(String::as_str), Some("yes"));
    }

    #[test]
    fn rejects_profile_stdout_noise() {
        let dir = tempfile::tempdir().unwrap();
        let bash = fake_bash(
            dir.path(),
            "#!/bin/sh\nprintf 'Welcome to the shell\\nPATH=/bin\\000HOME=/home\\000'\n",
        );
        assert!(capture_login_env_with(bash.to_str().unwrap()).is_none());
    }

    #[test]
    fn rejects_a_failed_capture() {
        let dir = tempfile::tempdir().unwrap();
        let bash = fake_bash(dir.path(), "#!/bin/sh\nexit 1\n");
        assert!(capture_login_env_with(bash.to_str().unwrap()).is_none());
    }

    #[test]
    fn login_env_is_overlaid_by_child_env() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("env.out");
        let mut captured = BTreeMap::new();
        captured.insert("FROM_LOGIN".to_string(), "login".to_string());
        captured.insert("OVERRIDE".to_string(), "login".to_string());

        let mut child = ChildEnv::new();
        child
            .insert("FROM_CHILD", "child")
            .insert("OVERRIDE", "child");

        let script = format!(
            "printf '%s|%s|%s' \"$FROM_LOGIN\" \"$FROM_CHILD\" \"$OVERRIDE\" > '{}'",
            out.display()
        );
        let outcome = run_shell_with(
            &script,
            &child,
            None,
            RunMode::Wait,
            LoginShell::Cached(&captured),
        )
        .unwrap();
        assert!(outcome.success);
        assert_eq!(std::fs::read_to_string(out).unwrap(), "login|child|child");
    }

    #[test]
    fn login_shell_falls_back_when_capture_fails() {
        let dir = tempfile::tempdir().unwrap();
        let bash = fake_bash(
            dir.path(),
            "#!/bin/sh\nif [ \"$1\" = \"-lc\" ] && [ \"$2\" = \"env -0\" ]; then\n  exit 1\nfi\nif [ \"$1\" = \"-lc\" ]; then\n  exec /bin/sh -c \"$2\"\nfi\nexit 2\n",
        );
        assert!(capture_login_env_with(bash.to_str().unwrap()).is_none());

        let marker = dir.path().join("marker");
        let mut child = ChildEnv::new();
        child.insert("PATH", format!("{}:/usr/bin:/bin", dir.path().display()));
        let outcome = run_shell_with(
            &format!("touch '{}'", marker.display()),
            &child,
            None,
            RunMode::Wait,
            LoginShell::Fallback,
        )
        .unwrap();
        assert!(outcome.success);
        assert!(marker.exists());
    }
}
