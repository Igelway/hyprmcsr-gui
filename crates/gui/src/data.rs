#![allow(dead_code)]

use serde_json::Value;

pub use hyprmcsr_core::monitors::ResolvedOutput;
pub use hyprmcsr_core::protocol::{
    Binds, InstanceEntry, Instances, JarsInfo, MonitorData, MonitorInfo, ProfileDetail,
    ProfileEntry, Profiles, Status,
};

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

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Renders an `onStart`/`onDestroy` entry, which is either a string or an
/// object with an `exec` field.
pub fn command_text(entry: &Value) -> String {
    if let Some(text) = entry.as_str() {
        return text.to_string();
    }
    if let Some(text) = entry.get("exec").and_then(Value::as_str) {
        return text.to_string();
    }
    entry.to_string()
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
