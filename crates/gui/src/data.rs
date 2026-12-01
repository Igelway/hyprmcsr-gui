#![allow(dead_code)]

use serde_json::Value;

pub use hyprmcsr_core::monitors::ResolvedOutput;
pub use hyprmcsr_core::protocol::{
    Binds, InstanceEntry, Instances, JarsInfo, MonitorData, MonitorInfo, ProfileDetail,
    ProfileEntry, Profiles, Status,
};

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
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
