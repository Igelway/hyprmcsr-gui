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

/// Session-scoped file that remembers where the secondary monitor was before
/// the MCSR layout was applied.
pub const RESTORE_STATE: &str = "monitors_restore";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecondaryRestore {
    name: String,
    y: f64,
}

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

/// Effective start/restore layouts for the visual editor and previews.
/// Explicit `startLayout`/`restoreLayout` entries win; otherwise the legacy
/// primary/secondary fields are resolved against the connected monitors.
pub fn effective_layouts(
    hypr: &Hyprland,
    store: &StateStore,
    profile: &Profile,
) -> Result<Layouts> {
    let Some(config) = profile.monitors.as_ref() else {
        return Ok(Layouts::default());
    };
    validate_monitors(config)?;
    let monitors = hypr.monitors()?;
    let saved = read_secondary(store)?;
    Ok(resolve_layouts(config, &monitors, saved.as_ref()))
}

fn resolve_layouts(
    config: &Monitors,
    monitors: &[Monitor],
    saved: Option<&SecondaryRestore>,
) -> Layouts {
    let start = explicit(config.start_layout.as_ref())
        .map(|layout| resolve_explicit(layout, monitors))
        .unwrap_or_else(|| derive_start(config, monitors));
    let restore = explicit(config.restore_layout.as_ref())
        .map(|layout| resolve_explicit(layout, monitors))
        .unwrap_or_else(|| derive_restore(config, monitors, saved));
    Layouts { start, restore }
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

fn derive_start(config: &Monitors, monitors: &[Monitor]) -> LayoutMap {
    let mut map = LayoutMap::new();
    let mode = config.primary_start_mode().to_string();
    let position = config.primary_position().to_string();
    let scale = config.scale();
    let primary_current = find(monitors, config.primary());
    map.insert(
        config.primary().to_string(),
        ResolvedOutput {
            mode: mode.clone(),
            position: position.clone(),
            scale,
            connected: primary_current.is_some(),
        },
    );
    if !config.align_secondary() {
        return map;
    }
    let (x, y) = parse_position(&position).unwrap_or((0.0, 0.0));
    let width = mode_size(&mode)
        .map(|(width, _)| width / scale)
        .or_else(|| primary_current.map(|monitor| monitor.logical_size().0))
        .unwrap_or(1920.0);
    let secondary_current = monitors
        .iter()
        .find(|monitor| monitor.name == config.secondary() && !monitor.disabled);
    map.insert(
        config.secondary().to_string(),
        ResolvedOutput {
            mode: secondary_current
                .map(monitor_mode)
                .unwrap_or_else(|| "1920x1080".to_string()),
            position: format_position(x + width, y),
            scale: 1.0,
            connected: secondary_current.is_some(),
        },
    );
    map
}

fn derive_restore(
    config: &Monitors,
    monitors: &[Monitor],
    saved: Option<&SecondaryRestore>,
) -> LayoutMap {
    let mut map = LayoutMap::new();
    let mode = config.primary_restore_mode().to_string();
    let position = config.primary_position().to_string();
    let scale = config.scale();
    let primary_current = find(monitors, config.primary());
    map.insert(
        config.primary().to_string(),
        ResolvedOutput {
            mode: mode.clone(),
            position: position.clone(),
            scale,
            connected: primary_current.is_some(),
        },
    );
    if !config.align_secondary() {
        return map;
    }
    let (x, y) = parse_position(&position).unwrap_or((0.0, 0.0));
    let width = mode_size(&mode)
        .map(|(width, _)| width / scale)
        .or_else(|| primary_current.map(|monitor| monitor.logical_size().0))
        .unwrap_or(1920.0);
    let secondary_current = monitors
        .iter()
        .find(|monitor| monitor.name == config.secondary() && !monitor.disabled);
    let secondary_y = saved
        .filter(|saved| saved.name == config.secondary())
        .map(|saved| saved.y)
        .or_else(|| secondary_current.map(|monitor| monitor.y))
        .unwrap_or(y);
    map.insert(
        config.secondary().to_string(),
        ResolvedOutput {
            mode: secondary_current
                .map(monitor_mode)
                .unwrap_or_else(|| "1920x1080".to_string()),
            position: format_position(x + width, secondary_y),
            scale: 1.0,
            connected: secondary_current.is_some(),
        },
    );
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
    store: &StateStore,
    config: &Monitors,
) -> Result<MonitorReport> {
    validate_monitors(config)?;
    if !config.enabled() {
        return Ok(MonitorReport::disabled());
    }

    let before = hypr.monitors()?;
    if explicit(config.restore_layout.as_ref()).is_none() {
        remember_secondary(store, &before, config)?;
    }

    let mut report = MonitorReport {
        enabled: true,
        ..MonitorReport::default()
    };
    if let Some(layout) = explicit(config.start_layout.as_ref()) {
        apply_layout(hypr, layout, config, &before, &mut report)?;
        return Ok(report);
    }
    apply_primary(hypr, config, &mut report, config.primary_start_mode())?;

    if !config.align_secondary() {
        return Ok(report);
    }
    let after = hypr.monitors()?;
    apply_secondary(hypr, &after, config, None, true, &mut report)?;
    Ok(report)
}

/// Restores the monitor layout saved by [`apply_start`]. This mirrors
/// `mcsr-monitors.sh destroy`: the primary returns to its normal mode and the
/// secondary returns to its remembered vertical position.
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
    store: &StateStore,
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
    if let Some(layout) = explicit(config.restore_layout.as_ref()) {
        let _ = store.remove(RESTORE_STATE);
        let monitors = hypr.monitors()?;
        apply_layout(hypr, layout, config, &monitors, &mut report)?;
        return Ok(report);
    }
    apply_primary(hypr, config, &mut report, config.primary_restore_mode())?;

    if !config.align_secondary() {
        return Ok(report);
    }
    let saved = take_secondary(store, config)?;
    let after = hypr.monitors()?;
    apply_secondary(
        hypr,
        &after,
        config,
        saved.map(|saved| saved.y),
        false,
        &mut report,
    )?;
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
    let saved = saved_secondary(&engine.store)?;
    let layouts = effective_layouts(&engine.hypr, &engine.store, profile).ok();
    Ok(MonitorData {
        config: config_value,
        defaults: serde_json::to_value(Monitors::defaults()).unwrap_or(Value::Null),
        enabled: profile
            .monitors
            .as_ref()
            .is_some_and(|value| value.enabled()),
        monitors,
        layouts,
        saved: saved.unwrap_or(Value::Null),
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

fn read_secondary(store: &StateStore) -> Result<Option<SecondaryRestore>> {
    let Some(raw) = store.read(RESTORE_STATE)? else {
        return Ok(None);
    };
    serde_json::from_str::<SecondaryRestore>(&raw)
        .map(Some)
        .map_err(|err| Error::Monitor(format!("invalid saved monitor state: {err}")))
}

pub fn saved_secondary(store: &StateStore) -> Result<Option<serde_json::Value>> {
    let Some(saved) = read_secondary(store)? else {
        return Ok(None);
    };
    serde_json::to_value(saved)
        .map(Some)
        .map_err(|err| Error::Monitor(format!("cannot encode monitor state: {err}")))
}

fn remember_secondary(store: &StateStore, monitors: &[Monitor], config: &Monitors) -> Result<()> {
    if !config.restore_secondary() || store.read(RESTORE_STATE)?.is_some() {
        return Ok(());
    }
    let Some(secondary) = monitors
        .iter()
        .find(|monitor| monitor.name == config.secondary() && !monitor.disabled)
    else {
        return Ok(());
    };
    let saved = SecondaryRestore {
        name: secondary.name.clone(),
        y: secondary.y,
    };
    let raw = serde_json::to_string(&saved)
        .map_err(|err| Error::Monitor(format!("cannot encode monitor state: {err}")))?;
    store.write(RESTORE_STATE, &raw)
}

fn take_secondary(store: &StateStore, config: &Monitors) -> Result<Option<SecondaryRestore>> {
    let Some(saved) = read_secondary(store)? else {
        return Ok(None);
    };
    let _ = store.remove(RESTORE_STATE);
    if !config.restore_secondary() || saved.name != config.secondary() {
        return Ok(None);
    }
    Ok(Some(saved))
}

fn apply_layout(
    hypr: &Hyprland,
    layout: &MonitorLayout,
    config: &Monitors,
    monitors: &[Monitor],
    report: &mut MonitorReport,
) -> Result<()> {
    let mut entries: Vec<_> = layout.outputs.iter().collect();
    entries.sort_by_key(|(name, _)| {
        if name.as_str() == config.primary() {
            0
        } else if name.as_str() == config.secondary() {
            1
        } else {
            2
        }
    });
    for (name, output) in entries {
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
        let role = if name.as_str() == config.primary() {
            "primary"
        } else if name.as_str() == config.secondary() {
            "secondary"
        } else {
            "layout"
        };
        report.applied.push(AppliedMonitor {
            output: name.clone(),
            mode,
            position,
            scale,
            role,
        });
    }
    Ok(())
}

fn apply_primary(
    hypr: &Hyprland,
    config: &Monitors,
    report: &mut MonitorReport,
    mode: &str,
) -> Result<()> {
    hypr.apply_monitor(
        config.primary(),
        mode,
        config.primary_position(),
        config.scale(),
    )?;
    report.applied.push(AppliedMonitor {
        output: config.primary().to_string(),
        mode: mode.to_string(),
        position: config.primary_position().to_string(),
        scale: config.scale(),
        role: "primary",
    });
    Ok(())
}

fn apply_secondary(
    hypr: &Hyprland,
    monitors: &[Monitor],
    config: &Monitors,
    saved_y: Option<f64>,
    align_to_primary: bool,
    report: &mut MonitorReport,
) -> Result<()> {
    let Some(primary) = find(monitors, config.primary()) else {
        report.warnings.push(format!(
            "monitor {} not found; secondary was left unchanged",
            config.primary()
        ));
        return Ok(());
    };
    let Some(secondary) = monitors
        .iter()
        .find(|monitor| monitor.name == config.secondary() && !monitor.disabled)
    else {
        report.warnings.push(format!(
            "monitor {} is not connected or disabled; secondary was left unchanged",
            config.secondary()
        ));
        return Ok(());
    };

    let (primary_width, _) = primary.logical_size();
    let x = (primary.x + primary_width).round() as i64;
    let y = saved_y
        .unwrap_or_else(|| {
            if align_to_primary && config.align_secondary() {
                primary.y
            } else {
                secondary.y
            }
        })
        .round() as i64;
    let position = format!("{x}x{y}");
    let mode = monitor_mode(secondary);
    hypr.apply_monitor(&secondary.name, &mode, &position, 1.0)?;
    report.applied.push(AppliedMonitor {
        output: secondary.name.clone(),
        mode,
        position,
        scale: 1.0,
        role: "secondary",
    });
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

fn parse_position(value: &str) -> Option<(f64, f64)> {
    let (x, y) = value.split_once('x')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn mode_size(value: &str) -> Option<(f64, f64)> {
    let size = value.split_once('@').map(|(size, _)| size).unwrap_or(value);
    let (width, height) = size.split_once('x')?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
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

    const AFTER_START: &str = r#"[
        {"id":0,"name":"DP-1","x":2560,"y":0,"width":1920,"height":1080,"scale":1.0,"refreshRate":144.0,"disabled":false},
        {"id":1,"name":"HDMI-A-1","x":5120,"y":246,"width":1920,"height":1080,"scale":1.0,"refreshRate":60.0,"disabled":false}
    ]"#;

    const AFTER_RESTORE: &str = r#"[
        {"id":0,"name":"DP-1","x":2560,"y":0,"width":2560,"height":1440,"scale":1.0,"refreshRate":143.9,"disabled":false},
        {"id":1,"name":"HDMI-A-1","x":5120,"y":0,"width":1920,"height":1080,"scale":1.0,"refreshRate":60.0,"disabled":false}
    ]"#;

    fn config() -> Monitors {
        Monitors {
            enabled: Some(true),
            ..Monitors::defaults()
        }
    }

    #[test]
    fn start_switches_primary_and_aligns_secondary() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        let (fake, calls) = FakeHypr::new(vec![BEFORE, AFTER_START]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));

        let report = apply_start_with(&hypr, &store, &config()).unwrap();
        assert_eq!(report.applied.len(), 2);
        assert_eq!(report.applied[0].output, "DP-1");
        assert_eq!(report.applied[0].mode, "1920x1080@144");
        assert_eq!(report.applied[1].output, "HDMI-A-1");
        assert_eq!(report.applied[1].position, "4480x0");

        let calls = calls.lock().unwrap().clone();
        assert!(calls.iter().any(|call| call.contains("1920x1080@144")));
        assert!(calls.iter().any(|call| call.contains("4480x0")));
        assert!(saved_secondary(&store).unwrap().is_some());
    }

    #[test]
    fn restore_uses_saved_secondary_position() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store
            .write(RESTORE_STATE, r#"{"name":"HDMI-A-1","y":246.0}"#)
            .unwrap();
        let (fake, calls) = FakeHypr::new(vec![AFTER_RESTORE]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));

        let report = apply_restore_with(&hypr, &store, &config()).unwrap();
        assert_eq!(report.applied[1].position, "5120x246");
        assert!(saved_secondary(&store).unwrap().is_none());
        let calls = calls.lock().unwrap().clone();
        assert!(calls.iter().any(|call| call.contains("2560x1440@144")));
        assert!(calls.iter().any(|call| call.contains("5120x246")));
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
        assert!(saved_secondary(&store).unwrap().is_none());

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
        // The per-monitor model must not depend on the legacy selection.
        config.primary = None;
        config.primary_start_mode = None;
        config.primary_restore_mode = None;
        config.primary_position = None;
        config.secondary = None;
        config.align_secondary = None;
        config.restore_secondary = None;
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
    fn effective_layouts_derive_legacy_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store
            .write(RESTORE_STATE, r#"{"name":"HDMI-A-1","y":246.0}"#)
            .unwrap();
        let (fake, _) = FakeHypr::new(vec![BEFORE]);
        let hypr = Hyprland::with_runner(IpcMode::Lua, Box::new(fake));
        let layouts = effective_layouts(
            &hypr,
            &store,
            &Profile {
                monitors: Some(config()),
                ..Profile::default()
            },
        )
        .unwrap();
        assert_eq!(layouts.start["DP-1"].mode, "1920x1080@144");
        assert_eq!(layouts.start["HDMI-A-1"].position, "4480x0");
        assert_eq!(layouts.restore["DP-1"].mode, "2560x1440@144");
        assert_eq!(layouts.restore["HDMI-A-1"].position, "5120x246");
    }

    #[test]
    fn mode_formatting_matches_script() {
        let monitor = Monitor {
            id: "0".into(),
            name: "HDMI-A-1".into(),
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
