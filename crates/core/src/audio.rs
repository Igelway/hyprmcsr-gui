use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;
use crate::error::{Error, Result};
use crate::paths::Env;

pub const SPLIT_AUDIO_TEMPLATE: &str = r#"context.modules = [
{   name = libpipewire-module-loopback
    args = {
        node.description = "Game Sound Virtual Output"
        #target.delay.sec = 1.5
        capture.props = {
            node.name = "virtual_game"
            media.class = "Audio/Sink"
            audio.position = [ FL FR ]
        }
        playback.props = {
            node.name = "playback.virtual_game"
            audio.position = [ FL FR ]
            target.object = "{{PW_TARGET}}"
            # node.dont-reconnect = true
            # stream.dont-remix = true
            # node.passive = true
        }
    }
},
{   name = libpipewire-module-loopback
    args = {
        node.description = "Discord Sound Virtual Output"
        #target.delay.sec = 1.5
        capture.props = {
            node.name = "virtual_discord"
            media.class = "Audio/Sink"
            audio.position = [ FL FR ]
        }
        playback.props = {
            node.name = "playback.virtual_discord"
            audio.position = [ FL FR ]
            target.object = "{{PW_TARGET}}"
            # node.dont-reconnect = true
            # stream.dont-remix = true
            # node.passive = true
        }
    }
}
]
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStatus {
    pub enabled: bool,
    pub target: Option<String>,
    pub path: String,
    pub sinks: Vec<String>,
    pub default_sink: Option<String>,
    pub pactl_available: bool,
}

pub fn config_path(env: &Env) -> Result<PathBuf> {
    let base = if let Some(config) = &env.config_home {
        config.clone()
    } else {
        env.home
            .as_ref()
            .ok_or_else(|| Error::MissingHome("HOME or XDG_CONFIG_HOME must be set".into()))?
            .join(".config")
    };
    Ok(base.join("pipewire/pipewire.conf.d/split-audio.conf"))
}

pub fn status(env: &Env) -> Result<AudioStatus> {
    let path = config_path(env)?;
    let enabled = path.is_file();
    let target = if enabled {
        fs::read_to_string(&path)
            .ok()
            .and_then(|raw| parse_target(&raw))
    } else {
        None
    };
    let pactl_available = command_exists("pactl");
    Ok(AudioStatus {
        enabled,
        target,
        path: path.display().to_string(),
        sinks: if pactl_available {
            list_sinks().unwrap_or_default()
        } else {
            Vec::new()
        },
        default_sink: if pactl_available {
            default_sink().ok()
        } else {
            None
        },
        pactl_available,
    })
}

pub fn enable(env: &Env, target: Option<&str>) -> Result<AudioStatus> {
    if !command_exists("pactl") {
        return Err(Error::Dependency(
            "pactl (wireplumber/pipewire-pulse)".to_string(),
        ));
    }
    let target = match target.map(str::trim).filter(|t| !t.is_empty()) {
        Some(target) => target.to_string(),
        None => default_sink()?,
    };
    if target.is_empty() {
        return Err(Error::Audio(
            "could not determine the default sink".to_string(),
        ));
    }
    if target.contains('\n') || target.contains('\r') {
        return Err(Error::Audio("sink name contains a newline".to_string()));
    }
    let path = config_path(env)?;
    let rendered = SPLIT_AUDIO_TEMPLATE.replace("{{PW_TARGET}}", &target);
    atomic_write(&path, rendered.as_bytes())?;
    status(env)
}

pub fn disable(env: &Env) -> Result<AudioStatus> {
    let path = config_path(env)?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => return Err(Error::Write { path, source }),
    }
    status(env)
}

pub fn list_sinks() -> Result<Vec<String>> {
    let output = Command::new("pactl")
        .args(["list", "sinks", "short"])
        .output()
        .map_err(|err| Error::Audio(format!("cannot run pactl: {err}")))?;
    if !output.status.success() {
        return Err(Error::Audio(format!(
            "pactl list sinks failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1).map(ToOwned::to_owned))
        .collect())
}

pub fn default_sink() -> Result<String> {
    let output = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .map_err(|err| Error::Audio(format!("cannot run pactl: {err}")))?;
    if !output.status.success() {
        return Err(Error::Audio(format!(
            "pactl get-default-sink failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinkInput {
    pub index: i64,
    pub node_name: String,
    pub media_role: String,
}

pub fn list_sink_inputs() -> Result<Vec<SinkInput>> {
    let output = Command::new("pactl")
        .args(["-f", "json", "list", "sink-inputs"])
        .output()
        .map_err(|err| Error::Audio(format!("cannot run pactl: {err}")))?;
    if !output.status.success() {
        return Err(Error::Audio(format!(
            "pactl list sink-inputs failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| Error::Audio(format!("cannot parse pactl JSON: {err}")))?;
    let Some(items) = value.as_array() else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(|item| {
            let index = item.get("index").and_then(|v| v.as_i64())?;
            let properties = item.get("properties");
            let node_name = properties
                .and_then(|p| p.get("node.name"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let media_role = properties
                .and_then(|p| p.get("media.role"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(SinkInput {
                index,
                node_name,
                media_role,
            })
        })
        .collect())
}

pub fn sink_input_indices() -> Vec<i64> {
    list_sink_inputs()
        .map(|inputs| inputs.into_iter().map(|i| i.index).collect())
        .unwrap_or_default()
}

pub fn move_sink_input(index: &str, target: &str) -> Result<()> {
    let status = Command::new("pactl")
        .args(["move-sink-input", index, target])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| Error::Audio(format!("cannot run pactl: {err}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Audio(format!(
            "pactl move-sink-input {index} {target} failed"
        )))
    }
}

pub fn restart(env: &Env) -> Result<()> {
    let mut command = Command::new("systemctl");
    command.args(["--user", "restart", "pipewire", "pipewire-pulse"]);
    let _ = env;
    let status = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| Error::Audio(format!("cannot run systemctl: {err}")))?;
    let _ = Command::new("systemctl")
        .args(["--user", "restart", "wireplumber"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if status.success() {
        Ok(())
    } else {
        Err(Error::Audio(
            "systemctl --user restart pipewire failed".to_string(),
        ))
    }
}

fn parse_target(raw: &str) -> Option<String> {
    raw.lines().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("target.object = \"")
            .and_then(|rest| rest.strip_suffix('"'))
            .map(ToOwned::to_owned)
    })
}

pub fn command_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(name);
        fs::metadata(candidate)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &std::path::Path) -> Env {
        Env {
            config_home: Some(dir.join("config")),
            home: Some(dir.join("home")),
            ..Env::default()
        }
    }

    #[test]
    fn template_substitution() {
        let rendered = SPLIT_AUDIO_TEMPLATE.replace("{{PW_TARGET}}", "alsa_output.x");
        assert_eq!(
            rendered
                .matches("target.object = \"alsa_output.x\"")
                .count(),
            2
        );
        assert!(!rendered.contains("{{PW_TARGET}}"));
    }

    #[test]
    fn enable_and_disable_with_target() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let status = enable(&env, Some("alsa_output.test")).unwrap();
        assert!(status.enabled);
        assert_eq!(status.target.as_deref(), Some("alsa_output.test"));
        let status = disable(&env).unwrap();
        assert!(!status.enabled);
    }
}
