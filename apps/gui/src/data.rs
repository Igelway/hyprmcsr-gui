#![allow(dead_code)]

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Profiles {
    #[serde(default)]
    pub profiles: Vec<ProfileEntry>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub valid: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub session: SessionInfo,
    #[serde(default)]
    pub live_state: LiveState,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub available_modes: Vec<String>,
    #[serde(default)]
    pub binds_enabled: bool,
    #[serde(default)]
    pub window: WindowInfo,
    #[serde(default)]
    pub minecraft_root: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub observer: ObserverInfo,
}

impl Status {
    pub fn running(&self) -> bool {
        self.session.status == "running"
    }

    pub fn session_label(&self) -> &str {
        match self.session.status.as_str() {
            "" | "stopped" => "Stopped",
            "starting" => "Starting",
            "running" => "Running",
            "stopping" => "Stopping",
            other => other,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub started_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveState {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub world: Option<String>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub pause: Option<bool>,
}

impl LiveState {
    pub fn source_label(&self) -> &str {
        match self.source.as_deref() {
            Some("wall") => "Wall",
            Some("in-world") | Some("inworld") => "In world",
            Some("loading") => "Loading",
            Some("menu") => "Menu",
            Some("none") | None | Some("") => "Unknown",
            Some(other) => other,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub exists: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserverInfo {
    #[serde(default)]
    pub observing: bool,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDetail {
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instances {
    #[serde(default)]
    pub launcher: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub flatpak: bool,
    #[serde(default)]
    pub instances: Vec<InstanceEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub has_hermes: bool,
}

impl InstanceEntry {
    pub fn label(&self) -> String {
        if self.name.is_empty() || self.name == self.id {
            self.id.clone()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binds {
    #[serde(default)]
    pub toggle_binds: Option<String>,
    #[serde(default)]
    pub mode_switch: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub custom: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JarsInfo {
    #[serde(default)]
    pub repositories: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub installed: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub scale: f64,
    #[serde(default)]
    pub refresh_rate: f64,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub available_modes: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedOutput {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub scale: f64,
    #[serde(default)]
    pub connected: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Layouts {
    pub start: std::collections::BTreeMap<String, ResolvedOutput>,
    pub restore: std::collections::BTreeMap<String, ResolvedOutput>,
}

/// Response of `monitors.get`: the stored config, its defaults, the detected
/// monitors and the effective start/restore layouts.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorData {
    #[serde(default)]
    pub config: Option<Value>,
    #[serde(default)]
    pub defaults: Value,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub layouts: Option<Layouts>,
    #[serde(default)]
    pub saved: Value,
    #[serde(default)]
    pub error: Option<String>,
}

/// Reads `a.b.c` from a JSON object.
pub fn get_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

pub fn get_str(root: &Value, path: &str) -> String {
    get_path(root, path)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub fn get_bool(root: &Value, path: &str, fallback: bool) -> bool {
    get_path(root, path)
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

/// Writes `a.b.c`, creating intermediate objects.
pub fn set_path(root: &mut Value, path: &str, value: Value) {
    if !root.is_object() {
        *root = Value::Object(serde_json::Map::new());
    }
    let parts: Vec<&str> = path.split('.').collect();
    let mut current = root;
    for part in &parts[..parts.len() - 1] {
        if !current.get(*part).is_some_and(Value::is_object) {
            if let Some(map) = current.as_object_mut() {
                map.insert((*part).to_string(), Value::Object(serde_json::Map::new()));
            }
        }
        current = current.get_mut(*part).expect("inserted object");
    }
    if let Some(map) = current.as_object_mut() {
        map.insert(parts[parts.len() - 1].to_string(), value);
    }
}

pub fn remove_path(root: &mut Value, path: &str) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut current = root;
    for part in &parts[..parts.len() - 1] {
        let Some(next) = current.get_mut(*part) else {
            return;
        };
        current = next;
    }
    if let Some(map) = current.as_object_mut() {
        map.remove(parts[parts.len() - 1]);
    }
}

/// Ensures the nested objects the GUI edits exist in a config value.
pub fn ensure_profile_shape(config: &mut Value) {
    for path in [
        "minecraft",
        "minecraft.prismLauncher",
        "minecraft.mcsrLauncher",
        "minecraft.observeState",
        "minecraft.prismLauncher.autoReplaceWrapperCommand",
    ] {
        if !get_path(config, path).is_some_and(Value::is_object) {
            set_path(config, path, Value::Object(serde_json::Map::new()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MonitorData;

    #[test]
    fn decodes_monitors_get_with_float_geometry() {
        // Mirrors `monitors.get`: Hyprland reports geometry as floats and the
        // output id as a string.
        let value = serde_json::json!({
            "config": null,
            "defaults": { "enabled": false },
            "enabled": true,
            "monitors": [{
                "id": "0",
                "name": "DP-2",
                "x": 0.0,
                "y": 0.0,
                "width": 2560.0,
                "height": 1440.0,
                "scale": 1.0,
                "refreshRate": 144.006,
                "disabled": false,
                "focused": true,
                "mode": "2560x1440@144.006",
                "availableModes": ["2560x1440@144.01"]
            }],
            "layouts": {
                "start": {
                    "DP-2": {
                        "mode": "2560x1440@144",
                        "position": "0x0",
                        "scale": 1.0,
                        "connected": true
                    }
                },
                "restore": {}
            },
            "saved": null,
            "error": null
        });

        let data: MonitorData = serde_json::from_value(value).expect("decode monitors.get");

        assert_eq!(data.monitors.len(), 1);
        assert_eq!(data.monitors[0].width, 2560.0);
        assert_eq!(data.monitors[0].height, 1440.0);
        assert_eq!(data.monitors[0].refresh_rate, 144.006);
        assert!(data.monitors[0].focused);
        assert_eq!(
            data.layouts
                .as_ref()
                .and_then(|layouts| layouts.start.get("DP-2"))
                .map(|output| output.position.as_str()),
            Some("0x0")
        );
    }
}
