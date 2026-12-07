use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{self, MonitorLayout, Monitors, Profile, validate_monitors};
use crate::error::{Error, Result};
use crate::hyprland::{Hyprland, Monitor};
use crate::observer::Engine;
use crate::protocol::{MonitorData, MonitorInfo, MonitorsSetReport};
use crate::session;
use crate::state::StateStore;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedMonitor {
    pub output: String,
    pub mode: String,
    pub position: String,
    pub scale: f64,
    pub role: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorReport {
    pub enabled: bool,
    pub applied: Vec<AppliedMonitor>,
    pub warnings: Vec<String>,
}

impl MonitorReport {
    fn disabled() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedOutput {
    pub mode: String,
    pub position: String,
    pub scale: f64,
    pub connected: bool,
}

pub type LayoutMap = BTreeMap<String, ResolvedOutput>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layouts {
    pub start: LayoutMap,
    pub restore: LayoutMap,
}

/// Effective start/restore layouts for the visual editor and previews. Only
/// the explicit `startLayout`/`restoreLayout` entries are used; missing values
/// are resolved from the connected monitors.
pub fn effective_layouts(hypr: &Hyprland, profile: &Profile) -> Result<Layouts> {
    let Some(config) = profile.monitors.as_ref() else {
        return Ok(Layouts::default());
    };
    validate_monitors(config)?;
    let monitors = hypr.monitors()?;
    Ok(resolve_layouts(config, &monitors))
}

fn resolve_layouts(config: &Monitors, monitors: &[Monitor]) -> Layouts {
    let resolve = |layout: Option<&MonitorLayout>| {
        explicit(layout)
            .map(|layout| resolve_explicit(layout, monitors))
            .unwrap_or_default()
    };
    Layouts {
        start: resolve(config.start_layout.as_ref()),
        restore: resolve(config.restore_layout.as_ref()),
    }
}

fn explicit(layout: Option<&MonitorLayout>) -> Option<&MonitorLayout> {
    layout.filter(|layout| !layout.is_empty())
}

fn resolve_explicit(layout: &MonitorLayout, monitors: &[Monitor]) -> LayoutMap {
    let mut map = LayoutMap::new();
    for (name, output) in &layout.outputs {
        let current = find(monitors, name);
        let mode = output
            .mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.map(monitor_mode))
            .unwrap_or_else(|| "1920x1080".to_string());
        let position = output
            .position
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.map(|monitor| format_position(monitor.x, monitor.y)))
            .unwrap_or_else(|| "0x0".to_string());
        let scale = output
            .scale
            .filter(|value| value.is_finite() && *value > 0.0)
            .or_else(|| current.map(|monitor| monitor.scale))
            .unwrap_or(1.0);
        map.insert(
            name.clone(),
            ResolvedOutput {
                mode,
                position,
                scale,
                connected: current.is_some(),
            },
        );
    }
    map
}

/// Applies the session monitor layout described by `profile.monitors`.
/// A profile without the key is a no-op, so existing profiles keep their
/// `onStart`/`onDestroy` scripts unchanged.
pub fn apply_start(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
) -> Result<MonitorReport> {
    let Some(config) = profile.monitors.as_ref() else {
        return Ok(MonitorReport::disabled());
    };
    apply_start_with(hypr, store, config)
}

pub fn apply_start_with(
    hypr: &Hyprland,
    _store: &StateStore,
    config: &Monitors,
) -> Result<MonitorReport> {
    validate_monitors(config)?;
    if !config.enabled() {
        return Ok(MonitorReport::disabled());
    }

    let mut report = MonitorReport {
        enabled: true,
        ..MonitorReport::default()
    };
    let Some(layout) = explicit(config.start_layout.as_ref()) else {
        report
            .warnings
            .push("monitors are enabled but no startLayout is configured".to_string());
        return Ok(report);
    };
    let monitors = hypr.monitors()?;
    apply_layout(hypr, layout, &monitors, &mut report)?;
    Ok(report)
}

/// Restores the monitor layout saved by [`apply_start`].
pub fn apply_restore(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
) -> Result<MonitorReport> {
    let Some(config) = profile.monitors.as_ref() else {
        return Ok(MonitorReport::disabled());
    };
    apply_restore_with(hypr, store, config)
}

pub fn apply_restore_with(
    hypr: &Hyprland,
    _store: &StateStore,
    config: &Monitors,
) -> Result<MonitorReport> {
    validate_monitors(config)?;
    if !config.enabled() {
        return Ok(MonitorReport::disabled());
    }

    let mut report = MonitorReport {
        enabled: true,
        ..MonitorReport::default()
    };
    let Some(layout) = explicit(config.restore_layout.as_ref()) else {
        report
            .warnings
            .push("monitors are enabled but no restoreLayout is configured".to_string());
        return Ok(report);
    };
    let monitors = hypr.monitors()?;
    apply_layout(hypr, layout, &monitors, &mut report)?;
    Ok(report)
}

pub fn get(engine: &Engine) -> Result<MonitorData> {
    let profile = engine.profile();
    let config_value = profile
        .monitors
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|err| Error::Monitor(err.to_string()))?;
    let (monitors, error) = match engine.hypr.monitors() {
        Ok(monitors) => (
            monitors
                .into_iter()
                .map(|monitor| MonitorInfo {
                    mode: monitor_mode(&monitor),
                    id: monitor.id,
                    name: monitor.name,
                    description: monitor.description,
                    x: monitor.x,
                    y: monitor.y,
                    width: monitor.width,
                    height: monitor.height,
                    scale: monitor.scale,
                    refresh_rate: monitor.refresh_rate,
                    disabled: monitor.disabled,
                    focused: monitor.focused,
                    available_modes: monitor.available_modes,
                })
                .collect(),
            None,
        ),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    let layouts = effective_layouts(&engine.hypr, profile).ok();
    Ok(MonitorData {
        config: config_value,
        defaults: serde_json::to_value(Monitors::defaults()).unwrap_or(Value::Null),
        enabled: profile
            .monitors
            .as_ref()
            .is_some_and(|value| value.enabled()),
        monitors,
        layouts,
        error,
    })
}

pub fn set(
    engine: &mut Engine,
    session_running: bool,
    value: Option<Value>,
) -> Result<MonitorsSetReport> {
    session::ensure_idle(session_running, "edit monitors")?;
    let monitors: Option<Monitors> = match value {
        Some(value) if !value.is_null() => Some(
            serde_json::from_value(value)
                .map_err(|err| Error::Invalid(format!("invalid monitors config: {err}")))?,
        ),
        _ => None,
    };
    if let Some(monitors) = &monitors {
        validate_monitors(monitors)?;
    }
    let mut profile = engine.profile().clone();
    profile.monitors = monitors;
    config::save_profile(&engine.paths, &profile)?;
    engine.set_profile(profile);
    Ok(MonitorsSetReport {
        config: engine.profile().monitors.clone(),
    })
}

fn apply_layout(
    hypr: &Hyprland,
    layout: &MonitorLayout,
    monitors: &[Monitor],
    report: &mut MonitorReport,
) -> Result<()> {
    for (name, output) in &layout.outputs {
        let current = find(monitors, name);
        let mode = output
            .mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.map(monitor_mode));
        let position = output
            .position
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.map(|monitor| format_position(monitor.x, monitor.y)));
        let (Some(mode), Some(position)) = (mode, position) else {
            report.warnings.push(format!(
                "layout entry for {name} needs a mode and position (or a connected monitor); skipped"
            ));
            continue;
        };
        let scale = output
            .scale
            .filter(|value| value.is_finite() && *value > 0.0)
            .or_else(|| current.map(|monitor| monitor.scale))
            .unwrap_or(1.0);
        hypr.apply_monitor(name, &mode, &position, scale)?;
        report.applied.push(AppliedMonitor {
            output: name.clone(),
            mode,
            position,
            scale,
            role: "layout",
        });
    }
    Ok(())
}

fn find<'a>(monitors: &'a [Monitor], name: &str) -> Option<&'a Monitor> {
    monitors.iter().find(|monitor| monitor.name == name)
}

pub fn monitor_mode(monitor: &Monitor) -> String {
    let width = monitor.width.round() as i64;
    let height = monitor.height.round() as i64;
    if monitor.refresh_rate > 0.0 {
        format!("{width}x{height}@{}", format_number(monitor.refresh_rate))
    } else {
        format!("{width}x{height}")
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        let text = format!("{value:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn format_position(x: f64, y: f64) -> String {
    format!("{}x{}", x.round() as i64, y.round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hyprland::{HyprctlRunner, IpcMode};
    use std::sync::{Arc, Mutex};

    struct FakeHypr {
        calls: Arc<Mutex<Vec<String>>>,
        responses: Mutex<Vec<String>>,
    }

    impl FakeHypr {
        fn new(responses: Vec<&str>) -> (Self, Arc<Mutex<Vec<String>>>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    calls: Arc::clone(&calls),
                    responses: Mutex::new(responses.into_iter().map(ToOwned::to_owned).collect()),
                },
                calls,
            )
        }
    }

    impl HyprctlRunner for FakeHypr {
        fn run(&self, args: &[String]) -> Result<String> {
            self.calls.lock().unwrap().push(args.join(" "));
            if args.first().map(String::as_str) == Some("monitors") {
                let mut responses = self.responses.lock().unwrap();
                if responses.is_empty() {
                    return Ok("[]".to_string());
                }
                return Ok(responses.remove(0));
            }
            Ok(String::new())
        }
    }

    const BEFORE: &str = r#"[
        {"id":0,"name":"DP-1","x":2560,"y":0,"width":2560,"height":1440,"scale":1.0,"refreshRate":143.9,"disabled":false},
        {"id":1,"name":"HDMI-A-1","x":5120,"y":246,"width":1920,"height":1080,"scale":1.0,"refreshRate":60.0,"disabled":false}
    ]"#;

    fn config() -> Monitors {
        Monitors {
            enabled: Some(true),
            ..Monitors::defaults()
        }
    }

    #[test]
    fn enabled_without_a_layout_warns_and_applies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let (fake, calls) = FakeHypr::new(vec![]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));

        let report = apply_start_with(&hypr, &store, &config()).unwrap();
        assert!(report.enabled);
        assert!(report.applied.is_empty());
        assert!(!report.warnings.is_empty());
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn disabled_or_missing_config_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let (fake, calls) = FakeHypr::new(vec![]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));
        let mut disabled = config();
        disabled.enabled = Some(false);
        let report = apply_start_with(&hypr, &store, &disabled).unwrap();
        assert!(!report.enabled);
        assert!(calls.lock().unwrap().is_empty());
        assert!(
            apply_start(&hypr, &store, &Profile::default())
                .unwrap()
                .applied
                .is_empty()
        );
    }

    fn explicit_config() -> Monitors {
        let mut start = MonitorLayout::default();
        start.outputs.insert(
            "DP-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1920x1080@144".to_string()),
                position: Some("2560x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        start.outputs.insert(
            "HDMI-A-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1920x1080@60".to_string()),
                position: Some("4480x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        let mut restore = MonitorLayout::default();
        restore.outputs.insert(
            "DP-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("2560x1440@144".to_string()),
                position: Some("2560x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        restore.outputs.insert(
            "HDMI-A-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1920x1080@60".to_string()),
                position: Some("5120x246".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        Monitors {
            enabled: Some(true),
            start_layout: Some(start),
            restore_layout: Some(restore),
            ..Monitors::defaults()
        }
    }

    #[test]
    fn explicit_layouts_are_applied_for_start_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let (fake, calls) = FakeHypr::new(vec![BEFORE, BEFORE]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));
        let config = explicit_config();

        let started = apply_start_with(&hypr, &store, &config).unwrap();
        assert_eq!(started.applied[1].position, "4480x0");

        let restored = apply_restore_with(&hypr, &store, &config).unwrap();
        assert_eq!(restored.applied[1].position, "5120x246");
        let calls = calls.lock().unwrap().clone();
        assert!(calls.iter().any(|call| call.contains("1920x1080@60")));
        assert!(calls.iter().any(|call| call.contains("5120x246")));
    }

    fn per_monitor_config() -> Monitors {
        let mut start = MonitorLayout::default();
        start.outputs.insert(
            "DP-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1280x720@120".to_string()),
                position: Some("0x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        start.outputs.insert(
            "HDMI-A-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1920x1080@60".to_string()),
                position: Some("1280x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        let mut restore = MonitorLayout::default();
        restore.outputs.insert(
            "DP-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("2560x1440@144".to_string()),
                position: Some("0x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );
        restore.outputs.insert(
            "HDMI-A-1".to_string(),
            crate::config::MonitorOutput {
                mode: Some("1920x1080@60".to_string()),
                position: Some("2560x0".to_string()),
                scale: Some(1.0),
                ..Default::default()
            },
        );

        let mut config = Monitors::defaults();
        config.enabled = Some(true);
        config.start_layout = Some(start);
        config.restore_layout = Some(restore);
        config
    }

    #[test]
    fn per_monitor_layouts_apply_without_legacy_selection() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let (fake, calls) = FakeHypr::new(vec![BEFORE, BEFORE]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));
        let config = per_monitor_config();

        let started = apply_start_with(&hypr, &store, &config).unwrap();
        assert_eq!(started.applied.len(), 2);
        assert!(
            started
                .applied
                .iter()
                .any(|entry| entry.output == "DP-1" && entry.mode == "1280x720@120")
        );
        assert!(started.applied.iter().any(|entry| {
            entry.output == "HDMI-A-1" && entry.mode == "1920x1080@60" && entry.position == "1280x0"
        }));

        let restored = apply_restore_with(&hypr, &store, &config).unwrap();
        assert_eq!(restored.applied.len(), 2);
        assert!(
            restored
                .applied
                .iter()
                .any(|entry| entry.output == "DP-1" && entry.mode == "2560x1440@144")
        );
        assert!(
            restored
                .applied
                .iter()
                .any(|entry| { entry.output == "HDMI-A-1" && entry.position == "2560x0" })
        );

        let calls = calls.lock().unwrap().clone();
        assert!(calls.iter().any(|call| call.contains("1280x720@120")));
        assert!(calls.iter().any(|call| call.contains("2560x0")));
    }

    #[test]
    fn mode_formatting_matches_script() {
        let monitor = Monitor {
            id: "0".into(),
            name: "HDMI-A-1".into(),
            description: String::new(),
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
            refresh_rate: 59.951,
            disabled: false,
            focused: false,
            available_modes: vec!["1920x1080@60".to_string()],
        };
        assert_eq!(monitor_mode(&monitor), "1920x1080@59.951");
    }
}
