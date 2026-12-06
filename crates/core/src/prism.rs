use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use tracing::{info, warn};

use crate::commands::ChildEnv;
use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::paths::{Env, Paths, expand_tilde};
use crate::state::StateSnapshot;

pub const FLATPAK_APP: &str = "org.prismlauncher.PrismLauncher";

#[derive(Debug, Clone)]
pub struct PrismContext {
    pub prefix: PathBuf,
    pub flatpak: bool,
}

impl PrismContext {
    pub fn resolve(profile: &Profile, env: &Env) -> Self {
        let launcher = profile.minecraft.prism_launcher.as_ref();
        let prefix = launcher
            .and_then(|l| l.prism_prefix.as_deref())
            .filter(|p| !p.trim().is_empty())
            .map(|p| expand_tilde(p, env))
            .or_else(|| {
                if launcher.map(|l| l.flatpak()).unwrap_or(false) {
                    env.home.as_ref().map(|home| {
                        home.join(".var/app")
                            .join(FLATPAK_APP)
                            .join("data/PrismLauncher")
                    })
                } else {
                    None
                }
            })
            .or_else(|| {
                profile
                    .minecraft
                    .prism_prefix
                    .as_deref()
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| expand_tilde(p, env))
            })
            .or_else(|| {
                env.home
                    .as_ref()
                    .map(|home| home.join(".local/share/PrismLauncher"))
            })
            .unwrap_or_else(|| PathBuf::from(".local/share/PrismLauncher"));

        Self {
            prefix,
            flatpak: launcher.map(|l| l.flatpak()).unwrap_or(false),
        }
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.prefix.join("instances")
    }

    pub fn instance_dir(&self, id: &str) -> PathBuf {
        self.instances_dir().join(id)
    }

    pub fn instance_config(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join("instance.cfg")
    }

    pub fn minecraft_root(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join("minecraft")
    }

    pub fn launch_argv(&self, instance: &str) -> Vec<String> {
        if self.flatpak {
            vec![
                "flatpak".into(),
                "run".into(),
                FLATPAK_APP.into(),
                "-l".into(),
                instance.into(),
            ]
        } else {
            vec!["prismlauncher".into(), "-l".into(), instance.into()]
        }
    }

    pub fn kill_command(&self) -> Vec<String> {
        if self.flatpak {
            vec!["flatpak".into(), "kill".into(), FLATPAK_APP.into()]
        } else {
            Vec::new()
        }
    }

    pub fn keystore_prefix(&self) -> &Path {
        &self.prefix
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub minecraft_root: String,
    pub has_hermes: bool,
    pub has_instance_cfg: bool,
}

pub fn list_instances(ctx: &PrismContext) -> Vec<InstanceInfo> {
    let Ok(entries) = fs::read_dir(ctx.instances_dir()) else {
        return Vec::new();
    };
    let mut instances: Vec<InstanceInfo> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|entry| entry.file_name().to_str().map(ToOwned::to_owned))
        .filter(|id| !id.is_empty() && !id.starts_with('.'))
        .map(|id| {
            let path = ctx.instance_dir(&id);
            let minecraft_root = path.join("minecraft");
            InstanceInfo {
                has_hermes: crate::state_machine::has_hermes_jar(&minecraft_root),
                has_instance_cfg: path.join("instance.cfg").is_file(),
                name: id.clone(),
                id,
                path: path.display().to_string(),
                minecraft_root: minecraft_root.display().to_string(),
            }
        })
        .collect();
    instances.sort_by(|a, b| a.id.cmp(&b.id));
    instances
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrapperPlan {
    pub enabled: bool,
    pub wrapper_command: Option<String>,
    pub instance_ids: Vec<String>,
    pub deprecated: bool,
}

/// The wrapper inner command hyprmcsr manages for this profile, if it manages
/// one: `Some(command)` when it writes the wrapper (the command may be empty,
/// which means no extra wrapper), `None` when it does not manage the wrapper at
/// all and cannot know what the launcher starts. Mirrors [`wrapper_plan`]
/// without needing the repository paths.
pub fn managed_wrapper_inner(profile: &Profile) -> Option<Option<&str>> {
    if profile.minecraft.launcher() == config::LauncherBackend::Mcsr {
        let launcher = profile.minecraft.mcsr_launcher.as_ref();
        if launcher.is_some_and(|l| l.manage_wrapper()) {
            return Some(launcher.and_then(|l| l.wrapper_inner_command()));
        }
        return None;
    }
    let launcher = profile.minecraft.prism_launcher.as_ref();
    let auto = launcher.and_then(|l| l.auto_replace_wrapper_command.as_ref());
    if auto.and_then(|a| a.enabled).unwrap_or(false) {
        return Some(
            auto.and_then(|a| a.inner_command.as_deref())
                .map(str::trim)
                .filter(|command| !command.is_empty()),
        );
    }
    let deprecated = profile.minecraft.prism_wrapper_command.as_ref();
    if deprecated.and_then(|w| w.auto_replace).unwrap_or(false) {
        return Some(
            deprecated
                .and_then(|w| w.inner_command.as_deref())
                .map(str::trim)
                .filter(|command| !command.is_empty()),
        );
    }
    None
}

pub fn wrapper_plan(paths: &Paths, profile: &Profile, binary: &str) -> Result<WrapperPlan> {
    let launcher = profile.minecraft.prism_launcher.as_ref();
    let new_enabled = launcher
        .and_then(|l| l.auto_replace_wrapper_command.as_ref())
        .and_then(|a| a.enabled)
        .unwrap_or(false);

    if new_enabled {
        let inner = launcher
            .and_then(|l| l.auto_replace_wrapper_command.as_ref())
            .and_then(|a| a.inner_command.as_deref())
            .filter(|c| !c.trim().is_empty());
        let ids = resolve_instance_ids(paths, profile)?;
        return Ok(WrapperPlan {
            enabled: true,
            wrapper_command: Some(wrapper_command(binary, &paths.profile, inner)),
            instance_ids: ids,
            deprecated: false,
        });
    }

    let deprecated = profile.minecraft.prism_wrapper_command.as_ref();
    let deprecated_enabled = deprecated.and_then(|w| w.auto_replace).unwrap_or(false);
    if deprecated_enabled {
        let inner = deprecated
            .and_then(|w| w.inner_command.as_deref())
            .filter(|c| !c.trim().is_empty());
        let ids = deprecated
            .and_then(|w| w.prism_minecraft_instance_ids.clone())
            .unwrap_or_default();
        warn!("minecraft.prismWrapperCommand is deprecated");
        return Ok(WrapperPlan {
            enabled: true,
            wrapper_command: Some(wrapper_command(binary, &paths.profile, inner)),
            instance_ids: ids,
            deprecated: true,
        });
    }

    Ok(WrapperPlan {
        enabled: false,
        wrapper_command: None,
        instance_ids: Vec::new(),
        deprecated: false,
    })
}

pub fn wrapper_command(binary: &str, profile: &str, inner: Option<&str>) -> String {
    match inner {
        Some(inner) if !inner.trim().is_empty() => {
            format!("{binary} -h {profile} instance-wrapper {inner}")
        }
        _ => format!("{binary} -h {profile} instance-wrapper"),
    }
}

/// `instanceIdScript` wins over `instanceId`; a script may print several lines.
pub fn resolve_instance_ids(paths: &Paths, profile: &Profile) -> Result<Vec<String>> {
    let Some(launcher) = profile.minecraft.prism_launcher.as_ref() else {
        return Ok(Vec::new());
    };
    if let Some(script) = launcher
        .instance_id_script
        .as_deref()
        .filter(|s| !s.trim().is_empty() && *s != "null")
    {
        let ctx = PrismContext::resolve(profile, &paths.env);
        let mut env = ChildEnv::from_state(paths, &StateSnapshot::default());
        env.insert("PRISM_PREFIX", ctx.prefix.display().to_string());
        let output = capture_shell(script, &env)?;
        return Ok(output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect());
    }
    Ok(launcher
        .instance_id
        .clone()
        .filter(|id| !id.trim().is_empty() && id != "null")
        .into_iter()
        .collect())
}

fn capture_shell(script: &str, env: &ChildEnv) -> Result<String> {
    let mut command = Command::new("bash");
    command.arg("-lc").arg(script);
    for (key, value) in env_envs(env) {
        command.env(key, value);
    }
    command.stdin(Stdio::null());
    let output = command
        .output()
        .map_err(|err| Error::Command(format!("cannot execute instanceIdScript: {err}")))?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "instanceIdScript failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn env_envs(env: &ChildEnv) -> Vec<(String, String)> {
    env.keys()
        .filter_map(|key| {
            env.get(key)
                .map(|value| (key.to_string(), value.to_string()))
        })
        .collect()
}

pub fn current_wrapper(instance_cfg: &Path) -> Result<Option<String>> {
    let raw = fs::read_to_string(instance_cfg).map_err(|source| Error::Read {
        path: instance_cfg.to_path_buf(),
        source,
    })?;
    Ok(raw
        .lines()
        .find_map(|line| line.strip_prefix("WrapperCommand="))
        .map(ToOwned::to_owned))
}

pub fn plan_needs_update(ctx: &PrismContext, plan: &WrapperPlan) -> Result<bool> {
    let Some(wanted) = plan.wrapper_command.as_deref() else {
        return Ok(false);
    };
    for id in &plan.instance_ids {
        let path = ctx.instance_config(id);
        if !path.is_file() {
            continue;
        }
        if current_wrapper(&path)?.as_deref() != Some(wanted) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug, Clone, Copy)]
enum FieldMode {
    Override,
    EnsureInit,
}

#[derive(Debug, Clone)]
struct TargetField {
    name: &'static str,
    mode: FieldMode,
    value: String,
}

pub fn update_instance_cfg(instance_cfg: &Path, wrapper: &str) -> Result<bool> {
    let raw = fs::read_to_string(instance_cfg).map_err(|source| Error::Read {
        path: instance_cfg.to_path_buf(),
        source,
    })?;
    let Some(updated) = rewrite_general(&raw, wrapper) else {
        return Ok(false);
    };
    config::atomic_write(instance_cfg, updated.as_bytes())?;
    Ok(true)
}

/// Idempotently ensures the [General] fields used by
/// `instance_cfg_util.sh`. `None` means the file has no [General] section.
fn rewrite_general(raw: &str, wrapper: &str) -> Option<String> {
    let trailing_newline = raw.ends_with('\n');
    let lines: Vec<&str> = raw.lines().collect();
    let general_index = lines
        .iter()
        .position(|line| line.starts_with("[General]"))?;

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 5);
    out.extend(lines[..general_index].iter().map(|s| s.to_string()));

    let targets = [
        TargetField {
            name: "OverrideCommands",
            mode: FieldMode::Override,
            value: "true".to_string(),
        },
        TargetField {
            name: "PostExitCommand",
            mode: FieldMode::EnsureInit,
            value: String::new(),
        },
        TargetField {
            name: "PreLaunchCommand",
            mode: FieldMode::EnsureInit,
            value: String::new(),
        },
        TargetField {
            name: "UseCustomCommands",
            mode: FieldMode::Override,
            value: "true".to_string(),
        },
        TargetField {
            name: "WrapperCommand",
            mode: FieldMode::Override,
            value: wrapper.to_string(),
        },
    ];
    let mut emitted = [false; 5];
    let mut seen_target = [false; 5];

    let mut index = general_index;
    let mut in_section = false;
    while index < lines.len() {
        let line = lines[index];
        if index == general_index {
            out.push(line.to_string());
            in_section = true;
            index += 1;
            continue;
        }
        if line.starts_with('[') {
            if in_section {
                emit_remaining(&mut out, &targets, &mut emitted);
            }
            in_section = false;
            out.push(line.to_string());
            index += 1;
            continue;
        }
        if !in_section {
            out.push(line.to_string());
            index += 1;
            continue;
        }
        let Some((key, _)) = line.split_once('=') else {
            out.push(line.to_string());
            index += 1;
            continue;
        };
        let key = key.trim();
        while next_target(&targets, &emitted) < Some(key) {
            let Some(pos) = next_target_pos(&targets, &emitted) else {
                break;
            };
            out.push(render_target(&targets[pos]));
            emitted[pos] = true;
            seen_target[pos] = true;
        }
        let target_pos = targets.iter().position(|t| t.name == key);
        match target_pos {
            Some(pos) => {
                if seen_target[pos] {
                    // Drop duplicate target lines, like the awk reference.
                    index += 1;
                    continue;
                }
                let replacement = match targets[pos].mode {
                    FieldMode::Override => Some(render_target(&targets[pos])),
                    FieldMode::EnsureInit => None,
                };
                out.push(replacement.unwrap_or_else(|| line.to_string()));
                emitted[pos] = true;
                seen_target[pos] = true;
            }
            None => out.push(line.to_string()),
        }
        index += 1;
    }
    if in_section {
        emit_remaining(&mut out, &targets, &mut emitted);
    }

    let mut result = out.join("\n");
    if trailing_newline {
        result.push('\n');
    }
    Some(result)
}

fn next_target<'a>(targets: &'a [TargetField], emitted: &[bool]) -> Option<&'a str> {
    targets
        .iter()
        .enumerate()
        .find(|(i, _)| !emitted[*i])
        .map(|(_, target)| target.name)
}

fn next_target_pos(targets: &[TargetField], emitted: &[bool]) -> Option<usize> {
    targets
        .iter()
        .enumerate()
        .find(|(i, _)| !emitted[*i])
        .map(|(i, _)| i)
}

fn emit_remaining(out: &mut Vec<String>, targets: &[TargetField], emitted: &mut [bool]) {
    for (index, target) in targets.iter().enumerate() {
        if !emitted[index] {
            out.push(render_target(target));
            emitted[index] = true;
        }
    }
}

fn render_target(target: &TargetField) -> String {
    format!("{}={}", target.name, target.value)
}

pub fn configure_wrapper(
    paths: &Paths,
    profile: &Profile,
    ctx: &PrismContext,
    hypr: &Hyprland,
    binary: &str,
    close_if_running: bool,
) -> Result<usize> {
    let plan = wrapper_plan(paths, profile, binary)?;
    if !plan.enabled || plan.wrapper_command.is_none() || plan.instance_ids.is_empty() {
        return Ok(0);
    }
    let needs_update = plan_needs_update(ctx, &plan)?;
    if !needs_update {
        info!("wrapper command already configured correctly");
        return Ok(0);
    }
    if prism_running(hypr) {
        if !close_if_running {
            return Err(Error::PrismRunning);
        }
        close_prism(ctx)?;
    }
    let mut updated = 0;
    for id in &plan.instance_ids {
        if id.trim().is_empty() {
            continue;
        }
        let path = ctx.instance_config(id);
        if !path.is_file() {
            continue;
        }
        if update_instance_cfg(&path, plan.wrapper_command.as_deref().unwrap_or_default())? {
            updated += 1;
        }
    }
    Ok(updated)
}

pub fn prism_running(hypr: &Hyprland) -> bool {
    if let Ok(clients) = hypr.clients() {
        if clients.iter().any(|client| {
            client.class.as_deref() == Some(FLATPAK_APP)
                || client
                    .title
                    .as_deref()
                    .map(|title| title.starts_with("Prism Launcher"))
                    .unwrap_or(false)
        }) {
            return true;
        }
    }
    Command::new("pgrep")
        .arg("-x")
        .arg("prismlauncher")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub fn close_prism(ctx: &PrismContext) -> Result<()> {
    if ctx.flatpak {
        let _ = Command::new("flatpak")
            .arg("kill")
            .arg(FLATPAK_APP)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let pids = prism_pids();
    if pids.is_empty() {
        return Ok(());
    }
    for pid in &pids {
        let _ = Command::new("kill")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if pids.iter().all(|pid| !process_alive(*pid)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    for pid in pids {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    Ok(())
}

fn prism_pids() -> Vec<u32> {
    let output = Command::new("pgrep")
        .arg("-x")
        .arg("prismlauncher")
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

fn process_alive(pid: u32) -> bool {
    // SAFETY: kill(pid, 0) only probes existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_priority() {
        let env = Env {
            home: Some(PathBuf::from("/home/u")),
            ..Env::default()
        };
        let mut profile = Profile::default();
        profile.minecraft.prism_prefix = Some("~/old".into());
        assert_eq!(
            PrismContext::resolve(&profile, &env).prefix,
            PathBuf::from("/home/u/old")
        );

        profile.minecraft.prism_launcher = Some(crate::config::PrismLauncher {
            flatpak: Some(true),
            ..Default::default()
        });
        assert_eq!(
            PrismContext::resolve(&profile, &env).prefix,
            PathBuf::from("/home/u/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher")
        );

        profile
            .minecraft
            .prism_launcher
            .as_mut()
            .unwrap()
            .prism_prefix = Some("~/new".into());
        assert_eq!(
            PrismContext::resolve(&profile, &env).prefix,
            PathBuf::from("/home/u/new")
        );
    }

    #[test]
    fn updates_general_section_idempotently() {
        let raw = "[General]\nInstanceType=OneSix\nname=Test\nWrapperCommand=old\n[UI]\nWrapperCommand=untouched\n";
        let once = rewrite_general(raw, "hyprmcsr instance-wrapper").unwrap();
        assert!(once.contains("OverrideCommands=true"));
        assert!(once.contains("PostExitCommand=\n"));
        assert!(once.contains("PreLaunchCommand=\n"));
        assert!(once.contains("UseCustomCommands=true"));
        assert!(once.contains("WrapperCommand=hyprmcsr instance-wrapper"));
        assert!(once.contains("[UI]\nWrapperCommand=untouched"));
        let twice = rewrite_general(&once, "hyprmcsr instance-wrapper").unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn deduplicates_target_fields_like_awk() {
        // The awk reference emits sorted target fields before the first larger
        // key, so a later duplicate (including an ensure-init value) is dropped.
        let raw = "[General]\nWrapperCommand=a\nWrapperCommand=b\nPreLaunchCommand=keep\n";
        let once = rewrite_general(raw, "w").unwrap();
        assert_eq!(once.matches("WrapperCommand=").count(), 1);
        assert!(!once.contains("PreLaunchCommand=keep"));
    }

    #[test]
    fn keeps_existing_ensure_value_when_seen_in_order() {
        let raw = "[General]\nPreLaunchCommand=keep\nWrapperCommand=a\n";
        let once = rewrite_general(raw, "w").unwrap();
        assert!(once.contains("PreLaunchCommand=keep"));
    }

    #[test]
    fn no_general_section_is_untouched() {
        assert!(rewrite_general("[UI]\nX=1\n", "w").is_none());
    }

    #[test]
    fn wrapper_plan_new_and_deprecated() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            config_home: Some(dir.path().join("cfg")),
            home: Some(dir.path().join("home")),
            ..Env::default()
        };
        let paths = Paths::discover(None, env).unwrap();
        let mut profile = Profile::default();
        profile.minecraft.prism_launcher = Some(crate::config::PrismLauncher {
            auto_replace_wrapper_command: Some(crate::config::AutoReplaceWrapper {
                enabled: Some(true),
                inner_command: Some("obs-gamecapture".into()),
                ..Default::default()
            }),
            instance_id: Some("1.16.1".into()),
            ..Default::default()
        });
        let plan = wrapper_plan(&paths, &profile, "/bin/hyprmcsr").unwrap();
        assert!(plan.enabled);
        assert_eq!(plan.instance_ids, vec!["1.16.1"]);
        assert_eq!(
            plan.wrapper_command.as_deref(),
            Some("/bin/hyprmcsr -h default instance-wrapper obs-gamecapture")
        );
        assert!(!plan.deprecated);
    }
}
