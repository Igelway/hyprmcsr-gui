use std::collections::BTreeMap;

use iced::widget::text::Wrapping;
use iced::widget::{
    button, canvas, column, container, pick_list, row, rule, space, text, text_editor, text_input,
    toggler, tooltip,
};
use iced::{Alignment, Element, Fill, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::data::{self, MonitorData};
use crate::monitor_editor::{LayoutEditor, MonitorBox};
use crate::settings::{self, Data, Reload, SettingsTab, json_editor};
use crate::style;
use crate::ui::{card, monitor_field, status_dot, t_accent, t_danger, t_muted, t_warn, tip};
use hyprmcsr_core::config::{
    MonitorLayout, MonitorOutput, Monitors, parse_monitor_coordinate, parse_monitor_mode,
    parse_monitor_scale, validate_monitors,
};
use hyprmcsr_core::protocol::Request;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutKind {
    #[default]
    Start,
    Restore,
}

impl LayoutKind {
    pub fn label(self) -> &'static str {
        match self {
            LayoutKind::Start => "Session layout",
            LayoutKind::Restore => "Restore layout",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GameMonitorChoice {
    NotSet,
    Monitor(String),
}

impl std::fmt::Display for GameMonitorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GameMonitorChoice::NotSet => f.write_str("Not set"),
            GameMonitorChoice::Monitor(name) => f.write_str(name),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EditorOutput {
    pub mode: Option<String>,
    pub position: Option<String>,
    pub scale: Option<f64>,
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct Editor {
    pub kind: LayoutKind,
    pub start: BTreeMap<String, EditorOutput>,
    pub restore: BTreeMap<String, EditorOutput>,
    pub selected: Option<String>,
    pub snap: bool,
    pub advanced: bool,
    pub expanded: bool,
    pub message: String,
    pub input_mode: String,
    pub input_x: String,
    pub input_y: String,
    pub input_scale: String,
    pub input_mode_error: Option<String>,
    pub input_x_error: Option<String>,
    pub input_y_error: Option<String>,
    pub input_scale_error: Option<String>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            kind: LayoutKind::Start,
            start: BTreeMap::new(),
            restore: BTreeMap::new(),
            selected: None,
            snap: true,
            advanced: false,
            expanded: false,
            message: String::new(),
            input_mode: String::new(),
            input_x: String::new(),
            input_y: String::new(),
            input_scale: "1".to_string(),
            input_mode_error: None,
            input_x_error: None,
            input_y_error: None,
            input_scale_error: None,
        }
    }
}

pub struct Tab {
    pub data: Option<MonitorData>,
    pub config: Monitors,
    pub editor: Editor,
    pub json: text_editor::Content,
    /// The config as last loaded/saved, used for dirty detection and Discard.
    baseline: Option<Value>,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            data: None,
            config: Monitors::defaults(),
            editor: Editor::default(),
            json: text_editor::Content::new(),
            baseline: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    MonitorEnabled(bool),
    GameMonitor(String),
    MonitorModeSet {
        kind: LayoutKind,
        name: String,
        mode: String,
    },
    MonitorAdvancedToggle,
    MonitorEditorExpand,
    MonitorEditorKind(LayoutKind),
    MonitorSelect(String),
    MonitorCanvasDrag {
        name: String,
        position: String,
    },
    MonitorModeInput(String),
    MonitorModePick(String),
    MonitorXInput(String),
    MonitorYInput(String),
    MonitorScaleInput(String),
    MonitorSnap(bool),
    MonitorUseCurrent,
    MonitorResetLayout,
    MonitorJsonAction(text_editor::Action),
    MonitorJsonApply,
    MonitorsSave,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::MonitorEnabled(_)
                | Message::GameMonitor(_)
                | Message::MonitorModeSet { .. }
                | Message::MonitorCanvasDrag { .. }
                | Message::MonitorModeInput(_)
                | Message::MonitorModePick(_)
                | Message::MonitorXInput(_)
                | Message::MonitorYInput(_)
                | Message::MonitorScaleInput(_)
                | Message::MonitorUseCurrent
                | Message::MonitorResetLayout
                | Message::MonitorJsonAction(_)
                | Message::MonitorJsonApply
                | Message::MonitorsSave
        )
    }
}

const NARROW_HEADER_WIDTH: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderLayout {
    Inline,
    Stacked,
}

fn header_layout(window_width: f32) -> HeaderLayout {
    if window_width > 0.0 && window_width < NARROW_HEADER_WIDTH {
        HeaderLayout::Stacked
    } else {
        HeaderLayout::Inline
    }
}

fn nonempty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn monitor_field_with_error<'a>(
    label: &str,
    control: impl Into<Element<'a, Message>>,
    error: Option<&str>,
) -> Element<'a, Message> {
    let mut field = column![monitor_field(label, control)]
        .spacing(4)
        .width(Fill);
    if let Some(error) = error {
        field = field.push(t_danger(error.to_string()).size(11));
    }
    field.into()
}

fn parse_position(value: &str) -> (f64, f64) {
    let mut parts = value.split(['x', ',']);
    let x = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok());
    let y = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok());
    (x.unwrap_or(0.0), y.unwrap_or(0.0))
}

fn parse_mode_size(value: &str) -> Option<(f64, f64)> {
    let size = value.split('@').next()?;
    let (width, height) = size.split_once('x')?;
    let width = width.trim().parse::<f64>().ok()?;
    let height = height.trim().parse::<f64>().ok()?;
    (width > 0.0 && height > 0.0).then_some((width, height))
}

fn stripped_layout(layout: &BTreeMap<String, EditorOutput>) -> BTreeMap<String, MonitorOutput> {
    let mut out = BTreeMap::new();
    for (name, entry) in layout {
        let output = MonitorOutput {
            mode: entry.mode.as_deref().and_then(|v| nonempty(v.to_string())),
            position: entry
                .position
                .as_deref()
                .and_then(|v| nonempty(v.to_string())),
            scale: entry.scale.filter(|v| v.is_finite() && *v > 0.0),
            extra: entry.extra.clone(),
        };
        if output.mode.is_none()
            && output.position.is_none()
            && output.scale.is_none()
            && output.extra.is_empty()
        {
            continue;
        }
        out.insert(name.clone(), output);
    }
    out
}

fn outputs_from_layouts(
    layout: &BTreeMap<String, data::ResolvedOutput>,
) -> BTreeMap<String, EditorOutput> {
    layout
        .iter()
        .map(|(name, output)| {
            (
                name.clone(),
                EditorOutput {
                    mode: nonempty(output.mode.clone()),
                    position: nonempty(output.position.clone()),
                    scale: Some(output.scale),
                    extra: BTreeMap::new(),
                },
            )
        })
        .collect()
}

fn outputs_from_config_layout(layout: Option<&MonitorLayout>) -> BTreeMap<String, EditorOutput> {
    layout
        .map(|layout| {
            layout
                .outputs
                .iter()
                .map(|(name, output)| {
                    (
                        name.clone(),
                        EditorOutput {
                            mode: output.mode.clone(),
                            position: output.position.clone(),
                            scale: output.scale,
                            extra: output.extra.clone(),
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Explicit per-monitor layouts win, including their preserved unknown fields.
/// Otherwise the layouts the daemon already resolved for the editor are used.
fn editor_layout(
    config_layout: Option<&MonitorLayout>,
    effective: &BTreeMap<String, data::ResolvedOutput>,
) -> BTreeMap<String, EditorOutput> {
    if config_layout.is_some_and(|layout| !layout.is_empty()) {
        outputs_from_config_layout(config_layout)
    } else {
        outputs_from_layouts(effective)
    }
}

fn current_outputs(monitors: &[data::MonitorInfo]) -> BTreeMap<String, EditorOutput> {
    monitors
        .iter()
        .filter(|monitor| !monitor.disabled)
        .map(|monitor| {
            (
                monitor.name.clone(),
                EditorOutput {
                    mode: nonempty(monitor.mode.clone()),
                    position: Some(format!(
                        "{}x{}",
                        monitor.x.round() as i64,
                        monitor.y.round() as i64
                    )),
                    scale: Some(monitor.scale),
                    extra: BTreeMap::new(),
                },
            )
        })
        .collect()
}

/// Every connected monitor gets an explicit entry, so a session sets all of
/// them and Minecraft finds the right mode whichever one is focused at launch.
fn ensure_connected(layout: &mut BTreeMap<String, EditorOutput>, monitors: &[data::MonitorInfo]) {
    for monitor in monitors.iter().filter(|monitor| !monitor.disabled) {
        layout
            .entry(monitor.name.clone())
            .or_insert_with(|| EditorOutput {
                mode: nonempty(monitor.mode.clone()),
                position: Some(format!(
                    "{}x{}",
                    monitor.x.round() as i64,
                    monitor.y.round() as i64
                )),
                scale: Some(monitor.scale),
                extra: BTreeMap::new(),
            });
    }
}

pub fn load_task(profile: &str) -> Task<app::Message> {
    app::rpc_task(
        Some(profile.to_string()),
        Request::MonitorsGet {},
        |result| app::Message::Settings(super::Message::MonitorsLoaded(result)),
    )
}

impl Tab {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let Some(baseline) = &self.baseline else {
            return false;
        };
        serde_json::to_value(&self.config).ok().as_ref() != Some(baseline)
    }

    /// Restore the editor to the config captured at the last load/save.
    pub fn discard(&mut self) {
        let Some(baseline) = self.baseline.clone() else {
            return;
        };
        let Ok(config) = serde_json::from_value::<Monitors>(baseline) else {
            return;
        };
        self.config = config;
        self.editor.start = outputs_from_config_layout(self.config.start_layout.as_ref());
        self.editor.restore = outputs_from_config_layout(self.config.restore_layout.as_ref());
        if let Some(data) = self.data.as_ref() {
            ensure_connected(&mut self.editor.start, &data.monitors);
            ensure_connected(&mut self.editor.restore, &data.monitors);
        }
        self.editor.message.clear();
        self.sync_monitor_json();
        self.refresh_selected_inputs();
    }

    pub fn load(&mut self, data: MonitorData) {
        let saved = data.config.is_some();
        // Merge the saved override onto the defaults at the transport boundary,
        // then keep the tab state typed as `Monitors`.
        let mut merged = data.defaults.clone();
        if let (Some(base), Some(overrides)) = (
            merged.as_object_mut(),
            data.config.as_ref().and_then(Value::as_object),
        ) {
            for (key, value) in overrides {
                base.insert(key.clone(), value.clone());
            }
        }
        let mut config: Monitors =
            serde_json::from_value(merged).unwrap_or_else(|_| Monitors::defaults());

        if saved {
            let layouts = data.layouts.clone().unwrap_or_default();
            self.editor.start = editor_layout(config.start_layout.as_ref(), &layouts.start);
            self.editor.restore = editor_layout(config.restore_layout.as_ref(), &layouts.restore);
        } else {
            // A fresh profile starts from what the monitors currently use.
            config.start_layout = None;
            config.restore_layout = None;
            self.editor.start = current_outputs(&data.monitors);
            self.editor.restore = self.editor.start.clone();
        }
        ensure_connected(&mut self.editor.start, &data.monitors);
        ensure_connected(&mut self.editor.restore, &data.monitors);

        self.config = config;
        self.sync_monitor_layouts();
        self.baseline = serde_json::to_value(&self.config).ok();
        self.editor.message = data
            .error
            .clone()
            .filter(|error| !error.is_empty())
            .unwrap_or_default();
        self.data = Some(data);
        let selection_valid = self
            .editor
            .selected
            .as_ref()
            .map(|selected| {
                self.monitor_boxes()
                    .iter()
                    .any(|entry| &entry.name == selected)
            })
            .unwrap_or(true);
        if !selection_valid {
            self.editor.selected = None;
        }
        self.refresh_selected_inputs();
    }

    fn editor_map(&self, kind: LayoutKind) -> &BTreeMap<String, EditorOutput> {
        match kind {
            LayoutKind::Start => &self.editor.start,
            LayoutKind::Restore => &self.editor.restore,
        }
    }

    fn sync_monitor_json(&mut self) {
        let value = serde_json::to_value(&self.config).unwrap_or_default();
        self.json = text_editor::Content::with_text(&data::pretty(&value));
    }

    fn sync_monitor_layouts(&mut self) {
        let start = stripped_layout(&self.editor.start);
        let restore = stripped_layout(&self.editor.restore);
        let start_extra = self
            .config
            .start_layout
            .as_ref()
            .map(|layout| layout.extra.clone())
            .unwrap_or_default();
        let restore_extra = self
            .config
            .restore_layout
            .as_ref()
            .map(|layout| layout.extra.clone())
            .unwrap_or_default();
        self.config.start_layout = if start.is_empty() {
            None
        } else {
            Some(MonitorLayout {
                outputs: start,
                extra: start_extra,
            })
        };
        self.config.restore_layout = if restore.is_empty() {
            None
        } else {
            Some(MonitorLayout {
                outputs: restore,
                extra: restore_extra,
            })
        };
        self.sync_monitor_json();
    }

    /// Effective monitor boxes for the current editor state: explicit layout
    /// entries first, then every detected monitor at its current position.
    pub fn monitor_boxes(&self) -> Vec<MonitorBox> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let explicit = self.editor_map(self.editor.kind);
        let mut names: Vec<String> = explicit.keys().cloned().collect();
        for monitor in &data.monitors {
            if !names.iter().any(|name| name == &monitor.name) {
                names.push(monitor.name.clone());
            }
        }

        names
            .into_iter()
            .map(|name| {
                let monitor = data.monitors.iter().find(|entry| entry.name == name);
                let entry = explicit.get(&name);
                let mode = entry
                    .and_then(|value| value.mode.as_deref())
                    .and_then(|value| nonempty(value.to_string()))
                    .or_else(|| monitor.and_then(|entry| nonempty(entry.mode.clone())))
                    .unwrap_or_else(|| "1920x1080".to_string());
                let scale = entry
                    .and_then(|value| value.scale)
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .or_else(|| {
                        monitor
                            .map(|entry| entry.scale)
                            .filter(|value| value.is_finite() && *value > 0.0)
                    })
                    .unwrap_or(1.0);
                let position = entry
                    .and_then(|value| value.position.as_deref())
                    .and_then(|value| nonempty(value.to_string()))
                    .or_else(|| {
                        monitor.map(|entry| {
                            format!("{}x{}", entry.x.round() as i64, entry.y.round() as i64)
                        })
                    })
                    .unwrap_or_else(|| "0x0".to_string());
                let (x, y) = parse_position(&position);
                let (width, height) = parse_mode_size(&mode)
                    .or_else(|| monitor.map(|entry| (entry.width, entry.height)))
                    .unwrap_or((1920.0, 1080.0));
                let mut modes = monitor
                    .map(|entry| entry.available_modes.clone())
                    .unwrap_or_default();
                if !modes.iter().any(|value| value == &mode) {
                    modes.push(mode.clone());
                }
                MonitorBox {
                    name,
                    x,
                    y,
                    width: (width / scale).max(1.0),
                    height: (height / scale).max(1.0),
                    mode,
                    scale,
                    connected: monitor.map(|entry| !entry.disabled).unwrap_or(false),
                    in_layout: entry.is_some(),
                    modes,
                }
            })
            .collect()
    }

    pub fn selected_monitor_box(&self) -> Option<MonitorBox> {
        let selected = self.editor.selected.as_deref()?;
        self.monitor_boxes()
            .into_iter()
            .find(|entry| entry.name == selected)
    }

    fn refresh_selected_inputs(&mut self) {
        self.editor.input_mode_error = None;
        self.editor.input_x_error = None;
        self.editor.input_y_error = None;
        self.editor.input_scale_error = None;
        match self.selected_monitor_box() {
            Some(monitor) => {
                self.editor.input_mode = monitor.mode;
                self.editor.input_x = format!("{}", monitor.x.round() as i64);
                self.editor.input_y = format!("{}", monitor.y.round() as i64);
                self.editor.input_scale = format!("{}", monitor.scale);
            }
            None => {
                self.editor.input_mode.clear();
                self.editor.input_x.clear();
                self.editor.input_y.clear();
                self.editor.input_scale = "1".to_string();
            }
        }
    }

    fn apply_position_inputs(&mut self) {
        let x = parse_monitor_coordinate(&self.editor.input_x);
        let y = parse_monitor_coordinate(&self.editor.input_y);
        self.editor.input_x_error = x.as_ref().err().map(ToString::to_string);
        self.editor.input_y_error = y.as_ref().err().map(ToString::to_string);
        if let (Ok(x), Ok(y)) = (x, y) {
            self.edit_selected_output(|output| {
                output.position = Some(format!("{x}x{y}"));
            });
        }
    }

    fn apply_mode_input(&mut self, value: String) {
        self.editor.input_mode = value.clone();
        match parse_monitor_mode(&value) {
            Ok(mode) => {
                self.editor.input_mode_error = None;
                self.edit_selected_output(|output| {
                    output.mode = Some(mode);
                });
            }
            Err(err) => self.editor.input_mode_error = Some(err.to_string()),
        }
    }

    fn edit_selected_output(&mut self, patch: impl FnOnce(&mut EditorOutput)) {
        let Some(name) = self.editor.selected.clone() else {
            return;
        };
        let map = match self.editor.kind {
            LayoutKind::Start => &mut self.editor.start,
            LayoutKind::Restore => &mut self.editor.restore,
        };
        patch(map.entry(name).or_default());
        self.sync_monitor_layouts();
    }

    fn set_layout_output(&mut self, name: &str, patch: impl FnOnce(&mut EditorOutput)) {
        let map = match self.editor.kind {
            LayoutKind::Start => &mut self.editor.start,
            LayoutKind::Restore => &mut self.editor.restore,
        };
        patch(map.entry(name.to_string()).or_default());
        self.sync_monitor_layouts();
    }

    fn save_monitors_task(
        &mut self,
        label: &'static str,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        if self.data.is_none() {
            return shared.fail_settings(
                SettingsTab::Monitors,
                "monitors.save",
                "Monitor configuration is not loaded.",
            );
        }
        let config = serde_json::to_value(&self.config).ok();
        shared.busy = true;
        app::rpc_task(
            Some(shared.profile.clone()),
            Request::MonitorsSet { config },
            move |result| {
                settings::done_message(
                    label,
                    "monitors.save",
                    SettingsTab::Monitors,
                    Reload::Monitors,
                    result,
                )
            },
        )
    }

    pub fn update(
        &mut self,
        message: Message,
        _data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::Refresh => Task::done(app::Message::Refresh),
            Message::MonitorEnabled(value) => {
                if self.data.is_none() {
                    return shared.fail_settings(
                        SettingsTab::Monitors,
                        "monitors.toggle",
                        "Monitor configuration is not loaded.",
                    );
                }
                self.config.enabled = Some(value);
                // Persist the per-monitor layout captured in the editor.
                self.sync_monitor_layouts();
                let config = serde_json::to_value(&self.config).ok();
                shared.busy = true;
                let label = if value {
                    "Monitors enabled for sessions.".to_string()
                } else {
                    "Monitors disabled for sessions.".to_string()
                };
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::MonitorsSet { config },
                    move |result| {
                        settings::done_message(
                            label.clone(),
                            "monitors.toggle",
                            SettingsTab::Monitors,
                            Reload::Monitors,
                            result,
                        )
                    },
                )
            }
            Message::GameMonitor(name) => {
                if self.data.is_none() {
                    return shared.fail_settings(
                        SettingsTab::Monitors,
                        "monitors.game-monitor",
                        "Monitor configuration is not loaded.",
                    );
                }
                self.config.game_monitor = Some(name).filter(|value| !value.trim().is_empty());
                self.sync_monitor_layouts();
                let config = serde_json::to_value(&self.config).ok();
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::MonitorsSet { config },
                    move |result| {
                        settings::done_message(
                            "Game monitor saved.",
                            "monitors.game-monitor",
                            SettingsTab::Monitors,
                            Reload::Monitors,
                            result,
                        )
                    },
                )
            }
            Message::MonitorModeSet { kind, name, mode } => {
                match parse_monitor_mode(&mode) {
                    Ok(mode) => {
                        let map = match kind {
                            LayoutKind::Start => &mut self.editor.start,
                            LayoutKind::Restore => &mut self.editor.restore,
                        };
                        map.entry(name).or_default().mode = Some(mode);
                        self.sync_monitor_layouts();
                    }
                    Err(err) => self.editor.message = err.to_string(),
                }
                Task::none()
            }
            Message::MonitorAdvancedToggle => {
                self.editor.advanced = !self.editor.advanced;
                if !self.editor.advanced {
                    self.editor.expanded = false;
                }
                Task::none()
            }
            Message::MonitorEditorExpand => {
                self.editor.expanded = !self.editor.expanded;
                Task::none()
            }
            Message::MonitorEditorKind(kind) => {
                self.editor.kind = kind;
                let selection_valid = self
                    .editor
                    .selected
                    .as_ref()
                    .map(|selected| {
                        self.monitor_boxes()
                            .iter()
                            .any(|entry| &entry.name == selected)
                    })
                    .unwrap_or(true);
                if !selection_valid {
                    self.editor.selected = None;
                }
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorSelect(name) => {
                self.editor.selected = Some(name);
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorCanvasDrag { name, position } => {
                self.set_layout_output(&name, |output| {
                    output.position = Some(position);
                });
                self.editor.selected = Some(name);
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorModeInput(value) => {
                self.apply_mode_input(value);
                Task::none()
            }
            Message::MonitorModePick(value) => {
                self.apply_mode_input(value);
                Task::none()
            }
            Message::MonitorXInput(value) => {
                self.editor.input_x = value;
                self.apply_position_inputs();
                Task::none()
            }
            Message::MonitorYInput(value) => {
                self.editor.input_y = value;
                self.apply_position_inputs();
                Task::none()
            }
            Message::MonitorScaleInput(value) => {
                self.editor.input_scale = value.clone();
                match parse_monitor_scale(&value) {
                    Ok(scale) => {
                        self.editor.input_scale_error = None;
                        self.edit_selected_output(|output| output.scale = Some(scale));
                    }
                    Err(err) => self.editor.input_scale_error = Some(err.to_string()),
                }
                Task::none()
            }
            Message::MonitorSnap(value) => {
                self.editor.snap = value;
                Task::none()
            }
            Message::MonitorUseCurrent => {
                let Some(monitor_data) = self.data.as_ref() else {
                    return shared.fail_settings(
                        SettingsTab::Monitors,
                        "monitors.capture",
                        "No monitors detected to capture.",
                    );
                };
                let outputs = current_outputs(&monitor_data.monitors);
                if outputs.is_empty() {
                    return shared.fail_settings(
                        SettingsTab::Monitors,
                        "monitors.capture",
                        "No monitors detected to capture.",
                    );
                }
                self.editor.selected = outputs.keys().next().cloned();
                match self.editor.kind {
                    LayoutKind::Start => self.editor.start = outputs,
                    LayoutKind::Restore => self.editor.restore = outputs,
                }
                self.editor.message =
                    "Captured the current monitor positions. Save to use them.".to_string();
                self.sync_monitor_layouts();
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorResetLayout => {
                match self.editor.kind {
                    LayoutKind::Start => {
                        self.editor.start.clear();
                        self.config.start_layout = None;
                    }
                    LayoutKind::Restore => {
                        self.editor.restore.clear();
                        self.config.restore_layout = None;
                    }
                }
                self.sync_monitor_json();
                self.refresh_selected_inputs();
                self.editor.message = format!(
                    "{} reset in the editor. Save to write the automatic layout.",
                    self.editor.kind.label()
                );
                Task::none()
            }
            Message::MonitorJsonAction(action) => {
                self.json.perform(action);
                Task::none()
            }
            Message::MonitorJsonApply => {
                match serde_json::from_str::<Monitors>(&self.json.text())
                    .map_err(|err| err.to_string())
                    .and_then(|config| {
                        validate_monitors(&config).map_err(|err| err.to_string())?;
                        Ok(config)
                    }) {
                    Ok(config) => {
                        self.config = config;
                        self.editor.start =
                            outputs_from_config_layout(self.config.start_layout.as_ref());
                        self.editor.restore =
                            outputs_from_config_layout(self.config.restore_layout.as_ref());
                        self.editor.message =
                            "JSON applied in the editor. Save to write it to the profile."
                                .to_string();
                        self.refresh_selected_inputs();
                    }
                    Err(err) => {
                        self.editor.message = format!("Invalid monitor JSON: {err}");
                    }
                }
                Task::none()
            }
            Message::MonitorsSave => {
                self.save_monitors_task("Monitor configuration saved.", shared)
            }
        }
    }

    pub fn view(&self, _data: &Data, shared: &Shared) -> Element<'_, Message> {
        let data_ref = self.data.as_ref();
        let enabled = self.config.enabled.unwrap_or(false);
        let error = data_ref
            .and_then(|data| data.error.clone())
            .filter(|error| !error.is_empty());

        if self.editor.advanced && self.editor.expanded {
            let mut details = column![].spacing(8);
            let mut has_details = false;
            if let Some(error) = &error {
                details = details.push(
                    container(text(error.clone()).size(12))
                        .padding(12)
                        .width(Fill)
                        .style(style::banner_error),
                );
                has_details = true;
            }
            if !self.editor.message.is_empty() {
                details = details.push(t_accent(self.editor.message.clone()).size(12));
                has_details = true;
            }
            let banner: Option<Element<'_, Message>> = has_details.then(|| details.into());
            let actions = row![
                button(text("Apply JSON"))
                    .on_press(Message::MonitorJsonApply)
                    .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            return json_editor::expanded(
                "Raw monitor configuration (JSON)",
                "Expanded editor. Apply JSON updates the editor; close it to save the monitors.",
                &self.json,
                Message::MonitorJsonAction,
                banner,
                actions.into(),
                Message::MonitorEditorExpand,
            );
        }

        let monitors = data_ref
            .map(|data| data.monitors.clone())
            .unwrap_or_default();

        let description = column![
            text("Monitors").size(17),
            t_muted(
                "Session mode applies when a session starts; restore mode when it ends. Each \
                 monitor is configured independently, so Minecraft uses the right mode even if \
                 it launches after the session starts."
            )
            .size(12)
            .wrapping(Wrapping::Word),
        ]
        .spacing(3)
        .width(Fill);

        let toggle = toggler(enabled)
            .label("Apply for sessions")
            .on_toggle(Message::MonitorEnabled);

        let header_body: Element<'_, Message> = match header_layout(shared.settings_width) {
            HeaderLayout::Inline => row![description, toggle]
                .spacing(12)
                .align_y(Alignment::Center)
                .width(Fill)
                .into(),
            HeaderLayout::Stacked => column![description, toggle].spacing(8).width(Fill).into(),
        };

        let game_monitor = self.config.game_monitor().map(str::to_owned);
        let mut game_options = vec![GameMonitorChoice::NotSet];
        for monitor in monitors.iter().filter(|monitor| !monitor.disabled) {
            game_options.push(GameMonitorChoice::Monitor(monitor.name.clone()));
        }
        if let Some(current) = &game_monitor {
            if !monitors.iter().any(|monitor| &monitor.name == current) {
                game_options.push(GameMonitorChoice::Monitor(current.clone()));
            }
        }
        let game_selected = game_monitor
            .map(GameMonitorChoice::Monitor)
            .unwrap_or(GameMonitorChoice::NotSet);
        let game_picker = column![
            t_muted("Game monitor").size(12),
            t_muted("Where Minecraft should run; other outputs are configured by name below.")
                .size(11),
            pick_list(game_options, Some(game_selected), |choice| {
                Message::GameMonitor(match choice {
                    GameMonitorChoice::NotSet => String::new(),
                    GameMonitorChoice::Monitor(name) => name,
                })
            })
            .style(style::dropdown)
            .menu_style(style::dropdown_menu),
        ]
        .spacing(4);

        let header = card(column![header_body, game_picker].spacing(10).width(Fill));

        let mut monitor_list = column![].spacing(12);
        if monitors.is_empty() {
            monitor_list = monitor_list
                .push(t_muted("No monitors detected. Start Hyprland, then press Reload.").size(12));
        }
        for (index, monitor) in monitors.iter().enumerate() {
            if index > 0 {
                monitor_list = monitor_list.push(rule::horizontal(1));
            }
            let connected = !monitor.disabled;
            let session_mode = self
                .editor
                .start
                .get(&monitor.name)
                .and_then(|output| output.mode.clone())
                .filter(|mode| !mode.trim().is_empty())
                .unwrap_or_else(|| monitor.mode.clone());
            let restore_mode = self
                .editor
                .restore
                .get(&monitor.name)
                .and_then(|output| output.mode.clone())
                .filter(|mode| !mode.trim().is_empty())
                .unwrap_or_else(|| monitor.mode.clone());
            let session_options = add_current(monitor.available_modes.clone(), &session_mode);
            let restore_options = add_current(monitor.available_modes.clone(), &restore_mode);
            let session_selected = (!session_mode.is_empty()).then_some(session_mode);
            let restore_selected = (!restore_mode.is_empty()).then_some(restore_mode);

            let name_label: Element<'_, Message> = if monitor.description.trim().is_empty() {
                text(monitor.name.clone()).size(14).into()
            } else {
                tooltip(
                    text(monitor.name.clone()).size(14),
                    text(monitor.description.clone()).size(11),
                    tooltip::Position::Bottom,
                )
                .gap(4)
                .style(style::tooltip)
                .into()
            };

            let mut info = row![
                status_dot(if connected {
                    style::ok()
                } else {
                    style::muted()
                }),
                name_label,
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if monitor.focused {
                info = info.push(t_accent("active").size(11));
            }
            if !connected {
                info = info.push(t_muted("disconnected").size(11));
            }
            info = info.push(
                t_muted(format!(
                    "{}×{} · scale {} · {} Hz",
                    monitor.width.round() as i64,
                    monitor.height.round() as i64,
                    monitor.scale,
                    monitor.refresh_rate
                ))
                .size(11),
            );

            let session_name = monitor.name.clone();
            let restore_name = monitor.name.clone();
            let modes = row![
                monitor_field(
                    "Session mode",
                    pick_list(session_options, session_selected, move |mode| {
                        Message::MonitorModeSet {
                            kind: LayoutKind::Start,
                            name: session_name.clone(),
                            mode,
                        }
                    })
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ),
                monitor_field(
                    "Restore mode",
                    pick_list(restore_options, restore_selected, move |mode| {
                        Message::MonitorModeSet {
                            kind: LayoutKind::Restore,
                            name: restore_name.clone(),
                            mode,
                        }
                    })
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ),
            ]
            .spacing(12)
            .width(Fill);

            monitor_list = monitor_list.push(column![info, modes].spacing(8));
        }

        let modes_card = card(
            column![
                text("Per-monitor modes").size(17),
                t_muted(
                    "Modes include resolution and refresh rate; use the advanced editor for \
                     position and scale."
                )
                .size(12)
                .wrapping(Wrapping::Word),
                monitor_list,
            ]
            .spacing(12),
        );

        let advanced_toggle = button(text(if self.editor.advanced {
            "Hide advanced options"
        } else {
            "Advanced options"
        }))
        .on_press(Message::MonitorAdvancedToggle)
        .style(style::tab_button);
        let mut advanced_card =
            column![row![advanced_toggle, space::horizontal()].align_y(Alignment::Center)]
                .spacing(10);
        if self.editor.advanced {
            let mut segmented = row![].spacing(4);
            for kind in [LayoutKind::Start, LayoutKind::Restore] {
                let active = self.editor.kind == kind;
                segmented = segmented.push(
                    button(text(kind.label()))
                        .padding(8)
                        .on_press(Message::MonitorEditorKind(kind))
                        .style(if active {
                            style::tab_active
                        } else {
                            style::tab_button
                        }),
                );
            }

            let editor = LayoutEditor {
                boxes: self.monitor_boxes(),
                selected: self.editor.selected.clone(),
                snap: self.editor.snap,
            };
            let available_width = (shared.settings_width - 96.0).max(360.0);
            let canvas_height = editor.height_for_width(available_width);

            let layout_editor = column![
                row![
                    column![
                        text("Advanced layout editor").size(14),
                        t_muted(
                            "Drag monitors to set positions. Changes stay in the editor until \
                             you save."
                        )
                        .size(12),
                    ]
                    .spacing(3),
                    space::horizontal(),
                    segmented,
                ]
                .align_y(Alignment::Center),
                canvas(editor)
                    .width(Fill)
                    .height(Length::Fixed(canvas_height)),
                row![
                    toggler(self.editor.snap)
                        .label("Snap to grid and monitor edges")
                        .on_toggle(Message::MonitorSnap),
                    space::horizontal(),
                    tip(
                        button(text("Use current positions"))
                            .on_press(Message::MonitorUseCurrent)
                            .style(style::secondary_button),
                        "Fill the editor with the currently connected monitor positions.",
                    ),
                    tip(
                        button(text("Reset to automatic"))
                            .on_press(Message::MonitorResetLayout)
                            .style(style::secondary_button),
                        "Clear only the selected layout tab and fall back to automatic \
                         placement for it; the other layout stays unchanged.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10);

            let selected_panel: Element<'_, Message> = match self.selected_monitor_box() {
                Some(monitor) => {
                    let mode = self.editor.input_mode.clone();
                    let detected = monitor.mode.clone();
                    let modes = monitor.modes.clone();
                    let x = self.editor.input_x.clone();
                    let y = self.editor.input_y.clone();
                    let scale = self.editor.input_scale.clone();
                    let mode_error = self.editor.input_mode_error.clone();
                    let x_error = self.editor.input_x_error.clone();
                    let y_error = self.editor.input_y_error.clone();
                    let scale_error = self.editor.input_scale_error.clone();
                    let status: Element<Message> = if monitor.connected {
                        t_muted("connected").size(11).into()
                    } else {
                        t_warn("not connected").size(11).into()
                    };
                    let source: Element<Message> = if monitor.in_layout {
                        t_accent("in this layout").size(11).into()
                    } else {
                        t_muted("uses current position").size(11).into()
                    };
                    card(
                        column![
                            row![
                                text(format!("Selected: {}", monitor.name)).size(14),
                                status,
                                source,
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                            row![
                                monitor_field_with_error(
                                    "Mode",
                                    text_input("1920x1080@144", &mode)
                                        .on_input(Message::MonitorModeInput),
                                    mode_error.as_deref(),
                                ),
                                monitor_field(
                                    "Detected",
                                    pick_list(modes, Some(detected), Message::MonitorModePick)
                                        .placeholder("Choose a mode")
                                        .style(style::dropdown)
                                        .menu_style(style::dropdown_menu),
                                ),
                            ]
                            .spacing(12)
                            .width(Fill),
                            row![
                                monitor_field_with_error(
                                    "Position X",
                                    text_input("0", &x).on_input(Message::MonitorXInput),
                                    x_error.as_deref(),
                                ),
                                monitor_field_with_error(
                                    "Position Y",
                                    text_input("0", &y).on_input(Message::MonitorYInput),
                                    y_error.as_deref(),
                                ),
                                monitor_field_with_error(
                                    "Scale",
                                    text_input("1.0", &scale).on_input(Message::MonitorScaleInput),
                                    scale_error.as_deref(),
                                ),
                            ]
                            .spacing(12)
                            .width(Fill),
                        ]
                        .spacing(10),
                    )
                }
                None => card(t_muted("Select a monitor to edit position and scale.").size(12)),
            };

            let advanced_fields = column![
                layout_editor,
                selected_panel,
                rule::horizontal(1),
                row![
                    t_muted("Raw configuration (JSON)").size(12),
                    space::horizontal(),
                    json_editor::expand_button(Message::MonitorEditorExpand),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text_editor(&self.json)
                    .on_action(Message::MonitorJsonAction)
                    .height(Length::Fixed(180.0))
                    .padding(8),
                row![tip(
                    button(text("Apply JSON"))
                        .on_press(Message::MonitorJsonApply)
                        .style(style::secondary_button),
                    "Apply the edited monitor JSON to the form.",
                )]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10);
            advanced_card = advanced_card.push(advanced_fields);
        }
        let advanced_card = card(advanced_card);

        let status_line: Element<'_, Message> = if self.editor.message.is_empty() {
            t_muted("Save writes; Reload re-reads.").size(11).into()
        } else {
            t_accent(self.editor.message.clone()).size(12).into()
        };
        let actions = card(
            column![
                row![
                    tip(
                        button(text("Save"))
                            .on_press(Message::MonitorsSave)
                            .style(style::primary_button),
                        "Write the monitor layout to the profile.",
                    ),
                    tip(
                        button(text("Reload"))
                            .on_press(Message::Refresh)
                            .style(style::secondary_button),
                        "Discard unsaved monitor edits and re-read the profile.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                status_line,
            ]
            .spacing(12),
        );

        let mut stack = column![header].spacing(14);
        if let Some(error) = error {
            stack = stack.push(
                container(text(error).size(12))
                    .padding(12)
                    .width(Fill)
                    .style(style::banner_error),
            );
        }
        stack = stack.push(modes_card);
        stack = stack.push(advanced_card);
        stack = stack.push(actions);
        stack.into()
    }
}

fn add_current(mut options: Vec<String>, current: &str) -> Vec<String> {
    if !current.is_empty() && !options.iter().any(|option| option == current) {
        options.push(current.to_string());
    }
    options
}

#[cfg(test)]
mod tests {
    use super::{HeaderLayout, LayoutKind, Message, Tab, header_layout};
    use crate::app::Shared;
    use crate::data::{MonitorData, MonitorInfo};
    use crate::settings::Data;
    use hyprmcsr_core::config::Monitors;
    use iced::widget::text_editor;

    fn tab_with_selected_monitor() -> Tab {
        let mut tab = Tab::default();
        tab.load(MonitorData {
            config: None,
            defaults: serde_json::to_value(Monitors::defaults()).expect("defaults"),
            enabled: true,
            monitors: vec![MonitorInfo {
                id: "0".to_string(),
                name: "DP-1".to_string(),
                x: 2.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
                scale: 1.0,
                refresh_rate: 144.0,
                mode: "1920x1080@144".to_string(),
                available_modes: vec!["1920x1080@144".to_string(), "2560x1440@144".to_string()],
                ..MonitorInfo::default()
            }],
            ..MonitorData::default()
        });
        tab.editor.kind = LayoutKind::Start;
        tab.editor.selected = Some("DP-1".to_string());
        tab.refresh_selected_inputs();
        tab
    }

    fn tab_with_both_modes() -> Tab {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::MonitorModeSet {
                kind: LayoutKind::Start,
                name: "DP-1".to_string(),
                mode: "1920x1080@144".to_string(),
            },
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::MonitorModeSet {
                kind: LayoutKind::Restore,
                name: "DP-1".to_string(),
                mode: "2560x1440@144".to_string(),
            },
            &mut data,
            &mut shared,
        );
        tab
    }

    #[test]
    fn header_stacks_only_below_the_breakpoint() {
        assert_eq!(header_layout(0.0), HeaderLayout::Inline);
        for width in [320.0, 400.0, 479.0] {
            assert_eq!(
                header_layout(width),
                HeaderLayout::Stacked,
                "width {width} must stack the description above the toggle"
            );
        }
        assert_eq!(header_layout(480.0), HeaderLayout::Inline);
        assert_eq!(header_layout(980.0), HeaderLayout::Inline);
    }

    #[test]
    fn hiding_advanced_options_closes_the_expanded_editor() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.editor.advanced = true;

        let _ = tab.update(Message::MonitorEditorExpand, &mut data, &mut shared);
        assert!(tab.editor.expanded);

        let _ = tab.update(Message::MonitorAdvancedToggle, &mut data, &mut shared);
        assert!(!tab.editor.advanced);
        assert!(!tab.editor.expanded);
    }

    #[test]
    fn monitor_toggle_is_refused_before_config_loads() {
        let mut tab = Tab::default();
        let before = tab.config.enabled;
        let mut data = Data::default();
        let mut shared = Shared::default();

        let _ = tab.update(Message::MonitorEnabled(true), &mut data, &mut shared);

        assert_eq!(tab.config.enabled, before);
        assert_eq!(
            shared.error_text(),
            "Monitor configuration is not loaded.",
            "{}",
            shared.error_text()
        );
        assert!(!shared.busy);
    }

    #[test]
    fn game_monitor_selection_is_stored_and_cleared() {
        let mut tab = Tab {
            data: Some(MonitorData::default()),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();

        let _ = tab.update(Message::GameMonitor("DP-2".into()), &mut data, &mut shared);
        assert_eq!(tab.config.game_monitor.as_deref(), Some("DP-2"));

        let _ = tab.update(Message::GameMonitor(String::new()), &mut data, &mut shared);
        assert_eq!(tab.config.game_monitor, None);
    }

    #[test]
    fn monitor_json_apply_reports_the_typed_error() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.json = text_editor::Content::with_text(r#"{"gameMonitor": 1}"#);

        let _ = tab.update(Message::MonitorJsonApply, &mut data, &mut shared);

        assert!(
            tab.editor.message.contains("Invalid monitor JSON"),
            "{}",
            tab.editor.message
        );
        assert!(
            tab.editor.message.contains("invalid type"),
            "{}",
            tab.editor.message
        );
    }

    #[test]
    fn invalid_mode_input_does_not_mutate_the_draft() {
        let mut tab = tab_with_selected_monitor();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let before = tab.config.start_layout.clone().expect("start layout");

        let _ = tab.update(
            Message::MonitorModeInput("bogus".to_string()),
            &mut data,
            &mut shared,
        );

        assert_eq!(tab.config.start_layout, Some(before));
        assert_eq!(tab.editor.input_mode, "bogus");
        assert!(
            tab.editor.input_mode_error.is_some(),
            "invalid mode needs an inline error"
        );
        assert_eq!(
            tab.selected_monitor_box().expect("box").mode,
            "1920x1080@144",
            "the detected picker must keep the draft mode"
        );
    }

    #[test]
    fn invalid_position_and_scale_inputs_do_not_mutate_the_draft() {
        let mut tab = tab_with_selected_monitor();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::MonitorCanvasDrag {
                name: "DP-1".to_string(),
                position: "100x50".to_string(),
            },
            &mut data,
            &mut shared,
        );
        let before = tab.config.start_layout.clone().expect("start layout");

        let _ = tab.update(
            Message::MonitorXInput("abc".to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.config.start_layout, Some(before.clone()));
        assert_eq!(tab.editor.input_x, "abc");
        assert!(
            tab.editor.input_x_error.is_some(),
            "invalid X needs an inline error"
        );
        assert_eq!(tab.editor.input_y_error, None);
        let boxed = tab.selected_monitor_box().expect("box");
        assert_eq!((boxed.x, boxed.y), (100.0, 50.0));

        let _ = tab.update(
            Message::MonitorYInput("2abc".to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.config.start_layout, Some(before));
        assert!(tab.editor.input_y_error.is_some());

        let _ = tab.update(
            Message::MonitorScaleInput("abc".to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.input_scale, "abc");
        assert!(
            tab.editor.input_scale_error.is_some(),
            "invalid scale needs an inline error"
        );
        let boxed = tab.selected_monitor_box().expect("box");
        assert_eq!(boxed.scale, 1.0);
        assert_eq!(boxed.mode, "1920x1080@144");
    }

    #[test]
    fn valid_position_scale_and_mode_inputs_update_the_draft() {
        let mut tab = tab_with_selected_monitor();
        let mut data = Data::default();
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::MonitorModeInput("2560x1440@144".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::MonitorXInput("1280".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::MonitorYInput("720".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::MonitorScaleInput("1.25".to_string()),
            &mut data,
            &mut shared,
        );

        assert_eq!(tab.editor.input_mode_error, None);
        assert_eq!(tab.editor.input_x_error, None);
        assert_eq!(tab.editor.input_y_error, None);
        assert_eq!(tab.editor.input_scale_error, None);
        let start = tab.config.start_layout.clone().expect("start layout");
        let output = &start.outputs["DP-1"];
        assert_eq!(output.mode.as_deref(), Some("2560x1440@144"));
        assert_eq!(output.position.as_deref(), Some("1280x720"));
        assert_eq!(output.scale, Some(1.25));
        let boxed = tab.selected_monitor_box().expect("box");
        assert_eq!(boxed.mode, "2560x1440@144");
        assert_eq!((boxed.x, boxed.y), (1280.0, 720.0));
        assert_eq!(boxed.scale, 1.25);
    }

    #[test]
    fn monitor_json_apply_rejects_invalid_layout_values() {
        let mut tab = tab_with_selected_monitor();
        let before = tab.config.clone();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.json = text_editor::Content::with_text(
            r#"{"startLayout":{"outputs":{"DP-1":{"mode":"bogus"}}}}"#,
        );

        let _ = tab.update(Message::MonitorJsonApply, &mut data, &mut shared);

        assert!(
            tab.editor.message.contains("Invalid monitor JSON"),
            "{}",
            tab.editor.message
        );
        assert_eq!(tab.config, before);
    }

    #[test]
    fn reset_to_automatic_only_clears_the_active_layout() {
        for active in [LayoutKind::Start, LayoutKind::Restore] {
            let mut tab = tab_with_both_modes();
            let mut data = Data::default();
            let mut shared = Shared::default();

            let _ = tab.update(Message::MonitorEditorKind(active), &mut data, &mut shared);
            let _ = tab.update(Message::MonitorResetLayout, &mut data, &mut shared);

            match active {
                LayoutKind::Start => {
                    assert!(tab.config.start_layout.is_none());
                    assert!(tab.editor.start.is_empty());
                    assert_eq!(
                        tab.config.restore_layout.as_ref().expect("restore").outputs["DP-1"]
                            .mode
                            .as_deref(),
                        Some("2560x1440@144")
                    );
                    assert!(tab.editor.restore.contains_key("DP-1"));
                }
                LayoutKind::Restore => {
                    assert!(tab.config.restore_layout.is_none());
                    assert!(tab.editor.restore.is_empty());
                    assert_eq!(
                        tab.config.start_layout.as_ref().expect("start").outputs["DP-1"]
                            .mode
                            .as_deref(),
                        Some("1920x1080@144")
                    );
                    assert!(tab.editor.start.contains_key("DP-1"));
                }
            }
        }
    }

    #[test]
    fn per_monitor_mode_writes_an_explicit_layout() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::MonitorModeSet {
                kind: LayoutKind::Start,
                name: "DP-1".to_string(),
                mode: "1920x1080@144".to_string(),
            },
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::MonitorModeSet {
                kind: LayoutKind::Restore,
                name: "DP-1".to_string(),
                mode: "2560x1440@144".to_string(),
            },
            &mut data,
            &mut shared,
        );

        let start = tab.config.start_layout.expect("start layout");
        let restore = tab.config.restore_layout.expect("restore layout");
        assert_eq!(start.outputs["DP-1"].mode.as_deref(), Some("1920x1080@144"));
        assert_eq!(
            restore.outputs["DP-1"].mode.as_deref(),
            Some("2560x1440@144")
        );
    }
}
