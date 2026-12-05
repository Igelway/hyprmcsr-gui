use std::fs::{self, File, OpenOptions};
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::warn;

use crate::config::{self, McsrLauncher, Profile};
use crate::error::{Error, Result};
use crate::paths::{Env, Paths, expand_tilde};

/// The folder that contains `launcher/`. MCSR resolves `BASE_PATH` relative to
/// the process working directory, so this is also the launch cwd.
#[derive(Debug, Clone)]
pub struct McsrContext {
    pub base_dir: PathBuf,
}

impl McsrContext {
    pub fn resolve(profile: &Profile, env: &Env) -> Self {
        let base_dir = profile
            .minecraft
            .mcsr_launcher
            .as_ref()
            .and_then(|launcher| launcher.base_dir())
            .map(|path| expand_tilde(path, env))
            .unwrap_or_default();
        Self { base_dir }
    }

    pub fn launcher_dir(&self) -> PathBuf {
        self.base_dir.join("launcher")
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.launcher_dir().join("instances")
    }

    pub fn instance_dir(&self, id: &str) -> PathBuf {
        self.instances_dir().join(id)
    }

    pub fn instance_file(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join("instance.json")
    }
}

/// True when `path` looks like an MCSR Launcher base directory: it contains
/// `launcher/` and at least one launcher-specific artifact. Callers still show
/// the detected path; this only avoids matching an unrelated `launcher` folder.
pub fn is_base_dir(path: &Path) -> bool {
    let launcher = path.join("launcher");
    if !launcher.is_dir() {
        return false;
    }
    path.join("MCSRLauncher.jar").is_file()
        || path.join("start-mcsrlauncher.sh").is_file()
        || launcher.join("options.json").is_file()
        || launcher.join("instances").is_dir()
}

/// Best-effort detection of the folder that contains `launcher/`. Only the
/// current working directory (and its parent) plus common install locations
/// are checked. The caller must present the result, never use it silently.
pub fn detect_base_dir(env: &Env) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    if let Some(home) = &env.home {
        for name in [
            "MCSRLauncher",
            "Programme/MCSRLauncher",
            "Programs/MCSRLauncher",
            "Applications/MCSRLauncher",
            ".local/share/MCSRLauncher",
            "mcsrlauncher",
            "mcsr",
        ] {
            candidates.push(home.join(name));
        }
    }
    candidates.into_iter().find(|path| is_base_dir(path))
}

/// Best-effort detection of the launch entry point. A start script that
/// forwards its arguments wins because it carries the Linux JavaFX flags; then
/// the launcher jar; then any start script (which cannot receive `--launch`
/// unless it forwards `"$@"`).
pub fn detect_launcher(base_dir: &Path) -> Option<String> {
    let jar = base_dir.join("MCSRLauncher.jar");
    let script = base_dir.join("start-mcsrlauncher.sh");
    if script.is_file() {
        let forwards_args = fs::read_to_string(&script)
            .map(|text| text.contains("$@") || text.contains("${@}"))
            .unwrap_or(false);
        if forwards_args {
            return Some(script.display().to_string());
        }
    }
    if jar.is_file() {
        return Some(jar.display().to_string());
    }
    script.is_file().then(|| script.display().to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub minecraft_root: String,
    pub has_hermes: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInstance {
    #[serde(default, alias = "name")]
    id: String,
    #[serde(default)]
    display_name: String,
}

pub fn list_instances(ctx: &McsrContext) -> Vec<InstanceInfo> {
    let Ok(entries) = fs::read_dir(ctx.instances_dir()) else {
        return Vec::new();
    };
    let mut instances: Vec<InstanceInfo> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|entry| {
            let folder = entry.file_name();
            let folder = folder.to_str()?;
            if folder.is_empty() || folder.starts_with('.') {
                return None;
            }
            let dir = entry.path();
            let raw = match fs::read_to_string(dir.join("instance.json")) {
                Ok(raw) => raw,
                Err(_) => return None,
            };
            let parsed: RawInstance = match serde_json::from_str(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warn!(instance = folder, %err, "skipping broken MCSR instance.json");
                    return None;
                }
            };
            let id = if parsed.id.trim().is_empty() {
                folder.to_string()
            } else {
                parsed.id.trim().to_string()
            };
            let name = if parsed.display_name.trim().is_empty() {
                id.clone()
            } else {
                parsed.display_name.trim().to_string()
            };
            let root = instance_minecraft_root(&dir);
            Some(InstanceInfo {
                has_hermes: crate::state_machine::has_hermes_jar(&root),
                id,
                name,
                path: dir.display().to_string(),
                minecraft_root: root.display().to_string(),
            })
        })
        .collect();
    instances.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    instances
}

/// Mirrors `BasicInstance.getGamePath()`: a legacy `.minecraft` folder wins
/// unless the modern `minecraft` folder also exists.
pub fn instance_minecraft_root(instance_dir: &Path) -> PathBuf {
    let legacy = instance_dir.join(".minecraft");
    let modern = instance_dir.join("minecraft");
    if legacy.exists() && !modern.exists() {
        legacy
    } else {
        modern
    }
}

pub fn minecraft_root(profile: &Profile, env: &Env) -> Option<PathBuf> {
    let ctx = McsrContext::resolve(profile, env);
    if ctx.base_dir.as_os_str().is_empty() {
        return None;
    }
    let id = profile.minecraft.mcsr_launcher.as_ref()?.instance_id()?;
    Some(instance_minecraft_root(&ctx.instance_dir(id)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub instance_id: String,
}

pub fn launch_plan(profile: &Profile, env: &Env) -> Result<LaunchPlan> {
    let launcher = require_launcher(profile)?;
    let base_dir = launcher
        .base_dir()
        .ok_or_else(|| Error::Config("minecraft.mcsrLauncher.baseDir is not set".to_string()))?;
    let instance_id = launcher
        .instance_id()
        .ok_or_else(|| Error::Config("minecraft.mcsrLauncher.instanceId is not set".to_string()))?;
    let command = launcher
        .launcher()
        .ok_or_else(|| Error::Config("minecraft.mcsrLauncher.launcher is not set".to_string()))?;

    let (program, mut args) = launcher_argv(command);
    args.push("--launch".to_string());
    args.push(instance_id.to_string());
    Ok(LaunchPlan {
        program,
        args,
        cwd: expand_tilde(base_dir, env),
        instance_id: instance_id.to_string(),
    })
}

fn launcher_argv(command: &str) -> (String, Vec<String>) {
    if !command.chars().any(char::is_whitespace) && command.ends_with(".jar") {
        return (
            "java".to_string(),
            vec!["-jar".to_string(), command.to_string()],
        );
    }
    let mut parts = command.split_whitespace();
    let program = parts.next().unwrap_or("java").to_string();
    (program, parts.map(ToOwned::to_owned).collect())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrapperOutcome {
    pub updated: usize,
    pub warning: Option<String>,
}

const WRAPPER_SIDECAR: &str = ".hyprmcsr-wrapper.json";

pub fn configure_wrapper(paths: &Paths, profile: &Profile, binary: &str) -> Result<WrapperOutcome> {
    let Some(launcher) = profile.minecraft.mcsr_launcher.as_ref() else {
        return Ok(WrapperOutcome::default());
    };
    if !launcher.manage_wrapper() {
        return Ok(WrapperOutcome::default());
    }
    let Some(id) = launcher.instance_id() else {
        return Ok(WrapperOutcome::default());
    };
    let ctx = McsrContext::resolve(profile, &paths.env);
    let instance_file = ctx.instance_file(id);
    if !instance_file.is_file() {
        return Err(Error::Config(format!(
            "MCSR instance {id:?} not found at {}",
            instance_file.display()
        )));
    }

    let wrapper =
        crate::prism::wrapper_command(binary, &paths.profile, launcher.wrapper_inner_command());
    let mut root = config::load_raw(&instance_file)?;
    let current = option_str(&root, "wrapperCommand");
    let workarounds = option_bool(&root, "useLauncherWorkarounds");
    let shadow_warning = shadowed_workarounds(&ctx);
    if current == Some(wrapper.as_str()) && workarounds == Some(false) {
        return Ok(WrapperOutcome {
            updated: 0,
            warning: shadow_warning,
        });
    }
    if launcher_running(&ctx, launcher) {
        let running = "MCSR Launcher is running; the wrapper command was not updated";
        return Ok(WrapperOutcome {
            updated: 0,
            warning: Some(match shadow_warning {
                Some(shadow) => format!("{running}; {shadow}"),
                None => running.to_string(),
            }),
        });
    }

    let sidecar = ctx.instance_dir(id).join(WRAPPER_SIDECAR);
    if !sidecar.is_file() {
        let saved = json!({
            "wrapperCommand": option_value(&root, "wrapperCommand"),
            "useLauncherWorkarounds": option_value(&root, "useLauncherWorkarounds"),
        });
        write_json(&sidecar, &saved)?;
    }

    let options = options_mut(&mut root)?;
    options.insert("wrapperCommand".to_string(), json!(wrapper));
    options.insert("useLauncherWorkarounds".to_string(), json!(false));
    write_json(&instance_file, &root)?;
    Ok(WrapperOutcome {
        updated: 1,
        warning: shadow_warning,
    })
}

/// Reverts a wrapper written by [`configure_wrapper`] when it is still the
/// current value. Returns `true` when the instance was restored.
pub fn restore_wrapper(paths: &Paths, profile: &Profile, binary: &str) -> Result<bool> {
    let Some(launcher) = profile.minecraft.mcsr_launcher.as_ref() else {
        return Ok(false);
    };
    let Some(id) = launcher.instance_id() else {
        return Ok(false);
    };
    let ctx = McsrContext::resolve(profile, &paths.env);
    let sidecar = ctx.instance_dir(id).join(WRAPPER_SIDECAR);
    if !sidecar.is_file() {
        return Ok(false);
    }
    if launcher_running(&ctx, launcher) {
        return Err(Error::Config(
            "MCSR Launcher is running; stop it before restoring the wrapper".to_string(),
        ));
    }
    let instance_file = ctx.instance_file(id);
    let mut root = config::load_raw(&instance_file)?;
    let wrapper =
        crate::prism::wrapper_command(binary, &paths.profile, launcher.wrapper_inner_command());
    if option_str(&root, "wrapperCommand") != Some(wrapper.as_str()) {
        // Keep the backup: the current value may have been written by a
        // different hyprmcsr binary, and overwriting it would lose the data.
        return Ok(false);
    }

    let saved = config::load_raw(&sidecar)?;
    let options = options_mut(&mut root)?;
    restore_field(options, &saved, "wrapperCommand");
    restore_field(options, &saved, "useLauncherWorkarounds");
    write_json(&instance_file, &root)?;
    let _ = fs::remove_file(&sidecar);
    Ok(true)
}

fn restore_field(options: &mut Map<String, Value>, saved: &Value, key: &str) {
    match saved.get(key) {
        Some(value) if !value.is_null() => {
            options.insert(key.to_string(), value.clone());
        }
        _ => {
            options.remove(key);
        }
    }
}

fn require_launcher(profile: &Profile) -> Result<&McsrLauncher> {
    profile
        .minecraft
        .mcsr_launcher
        .as_ref()
        .ok_or_else(|| Error::Config("minecraft.mcsrLauncher is not configured".to_string()))
}

fn option_value(root: &Value, key: &str) -> Value {
    root.get("options")
        .and_then(|options| options.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

fn option_str<'a>(root: &'a Value, key: &str) -> Option<&'a str> {
    root.get("options")
        .and_then(|options| options.get(key))
        .and_then(Value::as_str)
}

fn option_bool(root: &Value, key: &str) -> Option<bool> {
    root.get("options")
        .and_then(|options| options.get(key))
        .and_then(Value::as_bool)
}

fn options_mut(root: &mut Value) -> Result<&mut Map<String, Value>> {
    let object = root
        .as_object_mut()
        .ok_or_else(|| Error::Config("instance.json is not a JSON object".to_string()))?;
    if !object.contains_key("options") {
        object.insert("options".to_string(), Value::Object(Map::new()));
    }
    match object.get_mut("options") {
        Some(Value::Object(options)) => Ok(options),
        _ => Err(Error::Config(
            "instance.json options is not a JSON object".to_string(),
        )),
    }
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|err| Error::Config(format!("cannot serialize {}: {err}", path.display())))?;
    bytes.push(b'\n');
    config::atomic_write(path, &bytes)
}

/// The wrapper sets `useLauncherWorkarounds=false`, which makes the MCSR
/// Launcher use the instance's workaround values instead of the global ones.
/// Return a warning when global workarounds other than the wrapper would be
/// shadowed; only a warning, because the instance keeps its own values.
fn shadowed_workarounds(ctx: &McsrContext) -> Option<String> {
    let raw = fs::read_to_string(ctx.launcher_dir().join("options.json")).ok()?;
    let options: Value = serde_json::from_str(&raw).ok()?;
    let mut names = Vec::new();
    for key in ["customGLFWPath", "preLaunchCommand", "postExitCommand"] {
        if options
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            names.push(key);
        }
    }
    for key in [
        "useSystemGLFW",
        "enableFeralGamemode",
        "enableMangoHud",
        "useDiscreteGpu",
        "useZink",
        "disableGlThreadedOpt",
        "enableEnvironmentVariables",
    ] {
        if options.get(key).and_then(Value::as_bool).unwrap_or(false) {
            names.push(key);
        }
    }
    if options
        .get("environmentVariables")
        .and_then(Value::as_object)
        .is_some_and(|values| !values.is_empty())
    {
        names.push("environmentVariables");
    }
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "manageWrapper sets useLauncherWorkarounds=false, so the global MCSR workarounds also stop applying to this instance ({})",
        names.join(", ")
    ))
}

fn launcher_running(ctx: &McsrContext, launcher: &McsrLauncher) -> bool {
    match marker_running(&ctx.launcher_dir()) {
        Some(running) => running,
        None => pgrep_running(launcher),
    }
}

/// Reads the launcher's authoritative running markers. `_app.lock` is a POSIX
/// (fcntl) record lock in the Java launcher; a lock we can take means the
/// launcher is not running. `_app.port` is only consulted when the lock file
/// is absent or unreadable.
fn marker_running(launcher_dir: &Path) -> Option<bool> {
    let lock = launcher_dir.join("_app.lock");
    if lock.is_file() {
        match lock_held(&lock) {
            Some(true) => return Some(true),
            Some(false) => return Some(false),
            None => {}
        }
    }
    let port = launcher_dir.join("_app.port");
    if port.is_file() {
        return port_reachable(&port);
    }
    None
}

fn lock_held(path: &Path) -> Option<bool> {
    let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
    Some(fcntl_lock_held(&file) || flock_lock_held(&file))
}

/// Java's `FileChannel.tryLock()` uses an fcntl record lock on Linux, which
/// `flock` (and therefore fs2's default API) does not observe.
fn fcntl_lock_held(file: &File) -> bool {
    let mut lock = libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };
    // SAFETY: F_SETLK operates on this valid fd and the initialized flock.
    let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &mut lock) };
    if result == -1 {
        let code = io::Error::last_os_error().raw_os_error();
        return code == Some(libc::EACCES) || code == Some(libc::EAGAIN);
    }
    lock.l_type = libc::F_UNLCK as libc::c_short;
    // SAFETY: release the compatible lock we just acquired on the same fd.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &mut lock) };
    false
}

fn flock_lock_held(file: &File) -> bool {
    match FileExt::try_lock_exclusive(file) {
        Ok(()) => {
            let _ = FileExt::unlock(file);
            false
        }
        Err(err) => err.kind() == io::ErrorKind::WouldBlock,
    }
}

fn port_reachable(path: &Path) -> Option<bool> {
    let port = fs::read_to_string(path).ok()?.trim().parse::<u16>().ok()?;
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    Some(TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok())
}

fn pgrep_running(launcher: &McsrLauncher) -> bool {
    let Some(command) = launcher.launcher() else {
        return false;
    };
    let Some(name) = command
        .split_whitespace()
        .last()
        .and_then(|path| Path::new(path).file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
    else {
        return false;
    };
    Command::new("pgrep")
        .arg("-f")
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;
    use crate::config::{LauncherBackend, Profile};

    fn env(home: &Path) -> Env {
        Env {
            home: Some(home.to_path_buf()),
            ..Env::default()
        }
    }

    fn paths(base: &Path) -> Paths {
        let env = Env {
            config_home: Some(base.join("cfg")),
            home: Some(base.join("home")),
            runtime_dir: Some(base.join("run")),
            cache_home: Some(base.join("cache")),
            data_home: Some(base.join("data")),
            uid: 1000,
            profile: None,
        };
        fs::create_dir_all(base.join("run")).unwrap();
        Paths::discover(Some("default"), env).unwrap()
    }

    fn profile(base: &Path, launcher: &str) -> Profile {
        let mut profile = Profile::default();
        profile.minecraft.launcher = Some("mcsr".to_string());
        profile.minecraft.mcsr_launcher = Some(McsrLauncher {
            base_dir: Some(base.display().to_string()),
            launcher: Some(launcher.to_string()),
            instance_id: Some("rsg".to_string()),
            auto_launch: Some(true),
            manage_wrapper: Some(true),
            wrapper_inner_command: None,
            ..Default::default()
        });
        profile
    }

    fn write_instance(base: &Path, folder: &str, raw: &str) {
        let dir = base.join("launcher/instances").join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("instance.json"), raw).unwrap();
    }

    #[test]
    fn lists_instances_and_skips_broken_json() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        write_instance(
            base,
            "rsg",
            r#"{
              "id": "rsg",
              "displayName": "Ranked RSG",
              "minecraftVersion": "1.16.1",
              "unknownTop": true,
              "options": {"futureOption": 1}
            }"#,
        );
        write_instance(base, "broken", "{not json");
        fs::create_dir_all(base.join("launcher/instances/rsg/minecraft/hermes")).unwrap();

        let profile = profile(base, "MCSRLauncher.jar");
        let ctx = McsrContext::resolve(&profile, &env(base));
        let instances = list_instances(&ctx);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, "rsg");
        assert_eq!(instances[0].name, "Ranked RSG");
        assert!(instances[0].minecraft_root.ends_with("rsg/minecraft"));
    }

    #[test]
    fn instance_id_falls_back_to_folder_and_name_alias() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        write_instance(
            base,
            "folder-name",
            r#"{"name":"legacy-id","displayName":""}"#,
        );
        let profile = profile(base, "MCSRLauncher.jar");
        let ctx = McsrContext::resolve(&profile, &env(base));
        let instances = list_instances(&ctx);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, "legacy-id");
        assert_eq!(instances[0].name, "legacy-id");
    }

    #[test]
    fn launch_plan_uses_jar_or_command_and_base_dir() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();

        let jar_profile = profile(base, "/opt/mcsr/MCSRLauncher.jar");
        let plan = launch_plan(&jar_profile, &env(base)).unwrap();
        assert_eq!(plan.program, "java");
        assert_eq!(
            plan.args,
            vec![
                "-jar".to_string(),
                "/opt/mcsr/MCSRLauncher.jar".to_string(),
                "--launch".to_string(),
                "rsg".to_string()
            ]
        );
        assert_eq!(plan.cwd, base);
        assert_eq!(plan.instance_id, "rsg");

        let command_profile = profile(base, "java -jar /opt/mcsr/MCSRLauncher.jar");
        let plan = launch_plan(&command_profile, &env(base)).unwrap();
        assert_eq!(plan.program, "java");
        assert_eq!(
            plan.args,
            vec![
                "-jar".to_string(),
                "/opt/mcsr/MCSRLauncher.jar".to_string(),
                "--launch".to_string(),
                "rsg".to_string()
            ]
        );

        let binary_profile = profile(base, "/usr/bin/mcsr-launcher");
        let plan = launch_plan(&binary_profile, &env(base)).unwrap();
        assert_eq!(plan.program, "/usr/bin/mcsr-launcher");
        assert_eq!(plan.args, vec!["--launch".to_string(), "rsg".to_string()]);
    }

    #[test]
    fn base_dir_expands_tilde() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mut profile = Profile::default();
        profile.minecraft.launcher = Some("mcsr".to_string());
        profile.minecraft.mcsr_launcher = Some(McsrLauncher {
            base_dir: Some("~/mcsr".to_string()),
            launcher: Some("MCSRLauncher.jar".to_string()),
            instance_id: Some("rsg".to_string()),
            ..Default::default()
        });
        let ctx = McsrContext::resolve(&profile, &env(home));
        assert_eq!(ctx.base_dir, home.join("mcsr"));
        assert_eq!(ctx.instances_dir(), home.join("mcsr/launcher/instances"));
    }

    #[test]
    fn injects_and_restores_wrapper_preserving_full_schema() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        // Current (0.9.0-beta) BasicInstance/InstanceOptions shape with extra
        // fields at every level, so inject/restore must not drop anything.
        let instance_raw = r#"{
          "id": "rsg",
          "displayName": "Ranked RSG",
          "group": "",
          "minecraftVersion": "1.16.1",
          "lwjglVersion": {"type": "LWJGL3", "version": "3.3.3"},
          "fabricVersion": {
            "loaderVersion": "0.15.11",
            "intermediaryType": "FABRIC",
            "intermediaryVersion": "1.16.1"
          },
          "mcsrRankedType": null,
          "draftoutFormat": null,
          "options": {
            "useLauncherJavaOption": true,
            "useLauncherResolutionOption": true,
            "autoModUpdates": false,
            "clearBeforeLaunch": false,
            "useLauncherWorkarounds": true,
            "enableToolscreen": false,
            "selectToolscreenVersion": "",
            "autoToolscreenUpdates": true,
            "enablePaceMan": false,
            "autoPaceManUpdates": true,
            "customGLFWPath": "",
            "useSystemGLFW": false,
            "wrapperCommand": "original-wrapper",
            "preLaunchCommand": "",
            "postExitCommand": "",
            "enableFeralGamemode": false,
            "enableMangoHud": false,
            "useDiscreteGpu": false,
            "useZink": false,
            "disableGlThreadedOpt": false,
            "enableEnvironmentVariables": false,
            "environmentVariables": {},
            "minMemory": 1024,
            "maxMemory": 4096,
            "javaPath": "/usr/lib/jvm/java-21-openjdk/bin/java",
            "jvmArguments": "",
            "maximumResolution": false,
            "resolutionWidth": 854,
            "resolutionHeight": 480,
            "futureOption": {"keep": true}
          },
          "playTime": 12345,
          "iconKey": "default",
          "futureTop": {"a": [1, 2, 3]}
        }"#;
        write_instance(base, "rsg", instance_raw);
        fs::write(base.join("launcher/_app.lock"), "").unwrap();
        let paths = paths(base);
        let profile = profile(base, "/opt/mcsr/MCSRLauncher.jar");

        let outcome = configure_wrapper(&paths, &profile, "/bin/hyprmcsr").unwrap();
        assert_eq!(outcome.updated, 1);
        let instance_file = base.join("launcher/instances/rsg/instance.json");
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&instance_file).unwrap()).unwrap();
        assert_eq!(
            value["options"]["wrapperCommand"],
            "/bin/hyprmcsr -h default instance-wrapper"
        );
        assert_eq!(value["options"]["useLauncherWorkarounds"], false);
        assert_eq!(value["options"]["futureOption"]["keep"], true);
        assert_eq!(value["options"]["minMemory"], 1024);
        assert_eq!(value["lwjglVersion"]["version"], "3.3.3");
        assert_eq!(value["fabricVersion"]["loaderVersion"], "0.15.11");
        assert_eq!(value["playTime"], 12345);
        assert_eq!(value["iconKey"], "default");
        assert_eq!(value["futureTop"]["a"], serde_json::json!([1, 2, 3]));

        let again = configure_wrapper(&paths, &profile, "/bin/hyprmcsr").unwrap();
        assert_eq!(again.updated, 0, "wrapper injection is idempotent");

        assert!(restore_wrapper(&paths, &profile, "/bin/hyprmcsr").unwrap());
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&instance_file).unwrap()).unwrap();
        assert_eq!(value["options"]["wrapperCommand"], "original-wrapper");
        assert_eq!(value["options"]["useLauncherWorkarounds"], true);
        assert_eq!(value["options"]["futureOption"]["keep"], true);
        assert_eq!(value["playTime"], 12345);
        assert_eq!(value["futureTop"]["a"], serde_json::json!([1, 2, 3]));
        assert!(
            !base
                .join("launcher/instances/rsg")
                .join(WRAPPER_SIDECAR)
                .exists()
        );
    }

    #[test]
    fn detects_base_dir_and_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let base = home.join("Programme/MCSRLauncher");
        fs::create_dir_all(base.join("launcher/instances")).unwrap();
        fs::write(base.join("MCSRLauncher.jar"), b"jar").unwrap();

        assert!(is_base_dir(&base));
        assert_eq!(detect_base_dir(&env(&home)), Some(base.clone()));
        assert_eq!(
            detect_launcher(&base),
            Some(base.join("MCSRLauncher.jar").display().to_string())
        );

        let script = base.join("start-mcsrlauncher.sh");
        fs::write(
            &script,
            "#!/bin/sh\njava -jar \"$(dirname \"$0\")/MCSRLauncher.jar\" \"$@\"\n",
        )
        .unwrap();
        assert_eq!(detect_launcher(&base), Some(script.display().to_string()));
    }

    #[test]
    fn running_markers_use_lock_and_port() {
        let dir = tempfile::tempdir().unwrap();
        let launcher_dir = dir.path().join("launcher");
        fs::create_dir_all(&launcher_dir).unwrap();
        let lock = launcher_dir.join("_app.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(marker_running(&launcher_dir), Some(false));

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock)
            .unwrap();
        fs2::FileExt::try_lock_exclusive(&file).unwrap();
        assert_eq!(marker_running(&launcher_dir), Some(true));
        fs2::FileExt::unlock(&file).unwrap();
        assert_eq!(marker_running(&launcher_dir), Some(false));

        fs::remove_file(&lock).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        fs::write(launcher_dir.join("_app.port"), port.to_string()).unwrap();
        assert_eq!(marker_running(&launcher_dir), Some(true));
    }

    #[test]
    fn wrapper_write_is_skipped_while_launcher_runs() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        write_instance(
            base,
            "rsg",
            r#"{"id":"rsg","displayName":"RSG","options":{"wrapperCommand":"old","useLauncherWorkarounds":true}}"#,
        );
        let lock_path = base.join("launcher/_app.lock");
        fs::write(&lock_path, "").unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        fs2::FileExt::try_lock_exclusive(&lock).unwrap();

        let paths = paths(base);
        let profile = profile(base, "/opt/mcsr/MCSRLauncher.jar");
        let outcome = configure_wrapper(&paths, &profile, "/bin/hyprmcsr").unwrap();
        assert_eq!(outcome.updated, 0);
        assert!(
            outcome
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("Launcher is running"))
        );
        let value: Value = serde_json::from_str(
            &fs::read_to_string(base.join("launcher/instances/rsg/instance.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(value["options"]["wrapperCommand"], "old");

        fs2::FileExt::unlock(&lock).unwrap();
        assert_eq!(
            configure_wrapper(&paths, &profile, "/bin/hyprmcsr")
                .unwrap()
                .updated,
            1
        );
    }

    #[test]
    fn wrapper_warns_when_global_workarounds_are_shadowed() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        write_instance(
            base,
            "rsg",
            r#"{"id":"rsg","displayName":"RSG","options":{"useLauncherWorkarounds":true}}"#,
        );
        fs::write(
            base.join("launcher/options.json"),
            r#"{"enableMangoHud":true,"preLaunchCommand":"echo hi","environmentVariables":{"A":"B"}}"#,
        )
        .unwrap();
        fs::write(base.join("launcher/_app.lock"), "").unwrap();
        let paths = paths(base);
        let profile = profile(base, "/opt/mcsr/MCSRLauncher.jar");

        let warning = configure_wrapper(&paths, &profile, "/bin/hyprmcsr")
            .unwrap()
            .warning
            .expect("shadowed workarounds warning");
        assert!(
            warning.contains("useLauncherWorkarounds=false"),
            "{warning}"
        );
        assert!(warning.contains("enableMangoHud"), "{warning}");
        assert!(warning.contains("preLaunchCommand"), "{warning}");
        assert!(warning.contains("environmentVariables"), "{warning}");
    }

    #[test]
    fn default_launcher_is_prism() {
        assert_eq!(
            Profile::default().minecraft.launcher(),
            LauncherBackend::Prism
        );
    }
}
