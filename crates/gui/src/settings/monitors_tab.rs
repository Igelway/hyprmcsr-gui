use std::collections::BTreeMap;

use iced::widget::text::Wrapping;
use iced::widget::{
    button, canvas, column, container, pick_list, row, rule, space, text, text_editor, text_input,
    toggler,
};
use iced::{Alignment, Element, Fill, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::{self, CallError, Ignored};
use crate::data::{self, MonitorData};
use crate::monitor_editor::{LayoutEditor, MonitorBox};
use crate::settings::{self, Data, Reload, SettingsTab, json_editor};
use crate::style;
use crate::ui::{card, monitor_field, status_dot, t_accent, t_muted, t_ok, t_warn};
use hyprmcsr_core::config::{MonitorLayout, MonitorOutput, Monitors};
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
            LayoutKind::Start => "Start layout",
            LayoutKind::Restore => "Restore layout",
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
    pub form_scale: String,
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
            form_scale: "1".to_string(),
        }
    }
}

pub struct Tab {
    pub data: Option<MonitorData>,
    pub config: Monitors,
    pub editor: Editor,
    pub json: text_editor::Content,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            data: None,
            config: Monitors::defaults(),
            editor: Editor::default(),
            json: text_editor::Content::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    MonitorEnabled(bool),
    MonitorSetText { field: String, value: String },
    MonitorSetBool { field: String, value: bool },
    MonitorScaleText(String),
    MonitorAdvancedToggle,
    MonitorEditorExpand,
    MonitorEditorKind(LayoutKind),
    MonitorSelect(String),
    MonitorCanvasDrag { name: String, position: String },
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
    MonitorsApply,
    MonitorsRestore,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::MonitorEnabled(_)
                | Message::MonitorSetText { .. }
                | Message::MonitorSetBool { .. }
                | Message::MonitorScaleText(_)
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

        // Minecraft opens on the focused monitor, so make the session monitor
        // follow it instead of a stale default.
        let connected: Vec<&data::MonitorInfo> =
            data.monitors.iter().filter(|m| !m.disabled).collect();
        let active = data
            .monitors
            .iter()
            .find(|m| !m.disabled && m.focused)
            .or_else(|| connected.first().copied());
        let configured_primary = config.primary.as_deref().unwrap_or_default().to_string();
        let primary_connected = connected.iter().any(|m| m.name == configured_primary);
        let single = connected.len() == 1;
        let mut hint = String::new();
        if let Some(active) = active {
            if !saved || !primary_connected {
                config.primary = Some(active.name.clone());
                config.primary_position = Some(format!(
                    "{}x{}",
                    active.x.round() as i64,
                    active.y.round() as i64
                ));
                config.scale = Some(active.scale);
                if !saved {
                    config.primary_start_mode = Some(active.mode.clone());
                    config.primary_restore_mode = Some(active.mode.clone());
                }
                hint = if saved {
                    format!(
                        "Configured monitor was not connected; using the active monitor {}.",
                        active.name
                    )
                } else {
                    format!("Using the active monitor {}.", active.name)
                };
            } else if single {
                hint = format!("Only one monitor detected: {}.", active.name);
            }

            if !saved {
                match connected.iter().find(|m| m.name != active.name) {
                    Some(other) => config.secondary = Some(other.name.clone()),
                    None => {
                        config.secondary = Some("none".to_string());
                        config.align_secondary = Some(false);
                        config.restore_secondary = Some(false);
                    }
                }
            }

            if single {
                if config.secondary() == active.name {
                    config.secondary = Some("none".to_string());
                }
                config.align_secondary = Some(false);
                config.restore_secondary = Some(false);
            }
        }

        self.config = config;
        self.sync_monitor_json();
        self.editor.form_scale = format!("{}", self.config.scale());
        let layouts = data.layouts.clone().unwrap_or_default();
        self.editor.start = outputs_from_layouts(&layouts.start);
        self.editor.restore = outputs_from_layouts(&layouts.restore);
        self.editor.message = data
            .error
            .clone()
            .filter(|error| !error.is_empty())
            .unwrap_or_default();
        if self.editor.message.is_empty() && !hint.is_empty() {
            self.editor.message = hint;
        }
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
                self.sync_monitor_json();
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
            Message::MonitorSetText { field, value } => {
                match field.as_str() {
                    "primary" => self.config.primary = Some(value),
                    "secondary" => self.config.secondary = Some(value),
                    "primaryStartMode" => self.config.primary_start_mode = Some(value),
                    "primaryRestoreMode" => self.config.primary_restore_mode = Some(value),
                    "primaryPosition" => self.config.primary_position = Some(value),
                    _ => {}
                }
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorSetBool { field, value } => {
                match field.as_str() {
                    "alignSecondary" => self.config.align_secondary = Some(value),
                    "restoreSecondary" => self.config.restore_secondary = Some(value),
                    _ => {}
                }
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorScaleText(value) => {
                self.editor.form_scale = value.clone();
                if let Ok(scale) = value.trim().parse::<f64>() {
                    if scale.is_finite() && scale > 0.0 {
                        self.config.scale = Some(scale);
                        self.sync_monitor_json();
                    }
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
                self.editor.input_mode = value.clone();
                self.edit_selected_output(|output| {
                    output.mode = nonempty(value);
                });
                Task::none()
            }
            Message::MonitorModePick(value) => {
                self.editor.input_mode = value.clone();
                self.edit_selected_output(|output| {
                    output.mode = nonempty(value);
                });
                Task::none()
            }
            Message::MonitorXInput(value) => {
                self.editor.input_x = value;
                if let (Ok(x), Ok(y)) = (
                    self.editor.input_x.trim().parse::<f64>(),
                    self.editor.input_y.trim().parse::<f64>(),
                ) {
                    self.edit_selected_output(|output| {
                        output.position =
                            Some(format!("{}x{}", x.round() as i64, y.round() as i64));
                    });
                }
                Task::none()
            }
            Message::MonitorYInput(value) => {
                self.editor.input_y = value;
                if let (Ok(x), Ok(y)) = (
                    self.editor.input_x.trim().parse::<f64>(),
                    self.editor.input_y.trim().parse::<f64>(),
                ) {
                    self.edit_selected_output(|output| {
                        output.position =
                            Some(format!("{}x{}", x.round() as i64, y.round() as i64));
                    });
                }
                Task::none()
            }
            Message::MonitorScaleInput(value) => {
                self.editor.input_scale = value.clone();
                if let Ok(scale) = value.trim().parse::<f64>() {
                    if scale.is_finite() && scale > 0.0 {
                        self.edit_selected_output(|output| output.scale = Some(scale));
                    }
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
                let outputs: BTreeMap<String, EditorOutput> = monitor_data
                    .monitors
                    .iter()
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
                    .collect();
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
                    "Captured the current monitor positions. Save or apply to use them."
                        .to_string();
                self.sync_monitor_layouts();
                self.refresh_selected_inputs();
                Task::none()
            }
            Message::MonitorResetLayout => {
                self.editor.start.clear();
                self.editor.restore.clear();
                self.config.start_layout = None;
                self.config.restore_layout = None;
                self.sync_monitor_json();
                self.refresh_selected_inputs();
                self.editor.message =
                    "Layout reset in the editor. Save to write the automatic layout.".to_string();
                Task::none()
            }
            Message::MonitorJsonAction(action) => {
                self.json.perform(action);
                Task::none()
            }
            Message::MonitorJsonApply => {
                match serde_json::from_str::<Monitors>(&self.json.text()) {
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
            Message::MonitorsApply => {
                if self.data.is_none() {
                    return shared.fail_settings(
                        SettingsTab::Monitors,
                        "monitors.apply",
                        "Monitor configuration is not loaded.",
                    );
                }
                let config = serde_json::to_value(&self.config).ok();
                let profile = shared.profile.clone();
                shared.busy = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client::call::<Ignored>(
                                Some(profile.as_str()),
                                Request::MonitorsSet { config },
                            )?;
                            client::call::<Ignored>(
                                Some(profile.as_str()),
                                Request::MonitorsApply {},
                            )
                        })
                        .await
                        .unwrap_or_else(|err| {
                            Err(CallError::message(format!("worker failed: {err}")))
                        })
                    },
                    |result| {
                        settings::done_message(
                            "Monitor layout applied.",
                            "monitors.apply",
                            SettingsTab::Monitors,
                            Reload::Monitors,
                            result,
                        )
                    },
                )
            }
            Message::MonitorsRestore => {
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::MonitorsRestore {},
                    |result| {
                        settings::done_message(
                            "Monitor layout restored.",
                            "monitors.restore",
                            SettingsTab::Monitors,
                            Reload::Monitors,
                            result,
                        )
                    },
                )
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
                        .padding(10)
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
            .spacing(8);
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
        let connected_count = monitors.iter().filter(|monitor| !monitor.disabled).count();
        let single = connected_count == 1;
        let active_name = monitors
            .iter()
            .find(|monitor| !monitor.disabled && monitor.focused)
            .or_else(|| monitors.iter().find(|monitor| !monitor.disabled))
            .map(|monitor| monitor.name.clone())
            .unwrap_or_default();

        let description = column![
            text("Monitors").size(18),
            t_muted(
                "Optional session monitor setup: Minecraft opens on the focused monitor, \
                 so the session applies its MCSR mode there and restores it on exit."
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

        let header = card(header_body);

        let mut detected = column![].spacing(6);
        if monitors.is_empty() {
            detected = detected.push(
                t_muted("No monitors detected. Start Hyprland, then press Refresh.").size(12),
            );
        }
        for monitor in &monitors {
            let connected = !monitor.disabled;
            let mut line = row![
                status_dot(if connected {
                    style::ok()
                } else {
                    style::muted()
                }),
                text(monitor.name.clone()).size(13),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if monitor.focused {
                line = line.push(t_accent("active").size(11));
            }
            if !connected {
                line = line.push(t_muted("disconnected").size(11));
            }
            line = line.push(t_muted(monitor.mode.clone()).size(12));
            line = line.push(space::horizontal());
            line = line.push(
                t_muted(format!(
                    "{}×{} · scale {} · {} Hz",
                    monitor.width.round() as i64,
                    monitor.height.round() as i64,
                    monitor.scale,
                    monitor.refresh_rate
                ))
                .size(11),
            );
            detected = detected.push(line);
        }
        let detected_card = card(column![text("Detected monitors").size(16), detected].spacing(10));

        let names: Vec<String> = monitors
            .iter()
            .map(|monitor| monitor.name.clone())
            .collect();
        let primary = self.config.primary.clone().unwrap_or_default();
        let secondary = self.config.secondary.clone().unwrap_or_default();
        let primary_options = add_current(names.clone(), &primary);
        let secondary_options = add_current(names, &secondary);
        let primary_start_mode = self.config.primary_start_mode.clone().unwrap_or_default();
        let primary_restore_mode = self.config.primary_restore_mode.clone().unwrap_or_default();

        let detected_modes: Vec<String> = monitors
            .iter()
            .find(|monitor| monitor.name == primary)
            .map(|monitor| monitor.available_modes.clone())
            .filter(|modes| !modes.is_empty())
            .unwrap_or_else(|| {
                monitors
                    .iter()
                    .flat_map(|monitor| monitor.available_modes.clone())
                    .collect()
            });

        let session_hint = if single {
            format!(
                "Only one monitor detected ({}). The session uses this monitor automatically; \
                 no secondary layout is needed.",
                if active_name.is_empty() {
                    primary.clone()
                } else {
                    active_name.clone()
                }
            )
        } else {
            "Minecraft opens on the focused monitor. The session monitor receives the start/restore modes."
                .to_string()
        };

        let mut session_fields = column![].spacing(10);
        if single {
            let name = if active_name.is_empty() {
                primary.clone()
            } else {
                active_name.clone()
            };
            session_fields = session_fields.push(
                row![
                    t_muted("Session monitor"),
                    text(name).size(14),
                    t_ok("only monitor").size(11),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        } else {
            session_fields = session_fields.push(
                row![
                    monitor_field(
                        "Session monitor (primary)",
                        pick_list(
                            primary_options,
                            (!primary.is_empty()).then(|| primary.clone()),
                            |value| Message::MonitorSetText {
                                field: "primary".to_string(),
                                value,
                            },
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ),
                    monitor_field(
                        "Second monitor (optional)",
                        pick_list(
                            secondary_options,
                            (!secondary.is_empty()).then(|| secondary.clone()),
                            |value| Message::MonitorSetText {
                                field: "secondary".to_string(),
                                value,
                            },
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ),
                ]
                .spacing(12)
                .width(Fill),
            );
        }
        session_fields = session_fields.push(
            row![
                monitor_field(
                    "Start mode",
                    text_input("1920x1080@144", &primary_start_mode).on_input(|value| {
                        Message::MonitorSetText {
                            field: "primaryStartMode".to_string(),
                            value,
                        }
                    }),
                ),
                monitor_field(
                    "Detected modes",
                    pick_list(detected_modes, Option::<String>::None, |value| {
                        Message::MonitorSetText {
                            field: "primaryStartMode".to_string(),
                            value,
                        }
                    },)
                    .placeholder("Choose a detected mode")
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ),
            ]
            .spacing(12)
            .width(Fill),
        );
        session_fields = session_fields.push(monitor_field(
            "Restore mode",
            text_input("2560x1440@144", &primary_restore_mode).on_input(|value| {
                Message::MonitorSetText {
                    field: "primaryRestoreMode".to_string(),
                    value,
                }
            }),
        ));

        let layout_card = card(
            column![
                text("Session monitor").size(16),
                t_muted(session_hint).size(12),
                session_fields,
            ]
            .spacing(10),
        );

        let align_secondary = self.config.align_secondary.unwrap_or(true);
        let restore_secondary = self.config.restore_secondary.unwrap_or(true);
        let primary_position = self.config.primary_position.clone().unwrap_or_default();
        let form_scale = self.editor.form_scale.clone();
        let advanced_toggle = button(text(if self.editor.advanced {
            "Hide advanced options"
        } else {
            "Advanced options"
        }))
        .on_press(Message::MonitorAdvancedToggle)
        .style(style::tab_button);
        let mut advanced_card = column![
            row![
                advanced_toggle,
                space::horizontal(),
                t_muted("Position, scale, alignment and raw JSON").size(11),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10);
        if self.editor.advanced {
            let mut advanced_fields = column![
                row![
                    monitor_field(
                        "Position",
                        text_input("2560x0", &primary_position).on_input(|value| {
                            Message::MonitorSetText {
                                field: "primaryPosition".to_string(),
                                value,
                            }
                        }),
                    ),
                    monitor_field(
                        "Scale",
                        text_input("1.0", &form_scale).on_input(Message::MonitorScaleText),
                    ),
                ]
                .spacing(12)
                .width(Fill),
            ]
            .spacing(10);
            if !single {
                advanced_fields = advanced_fields
                    .push(
                        toggler(align_secondary)
                            .label("Align the second monitor with the session monitor")
                            .on_toggle(|value| Message::MonitorSetBool {
                                field: "alignSecondary".to_string(),
                                value,
                            }),
                    )
                    .push(
                        toggler(restore_secondary)
                            .label("Restore the second monitor position on exit")
                            .on_toggle(|value| Message::MonitorSetBool {
                                field: "restoreSecondary".to_string(),
                                value,
                            }),
                    );
            }
            advanced_fields = advanced_fields
                .push(rule::horizontal(1))
                .push(
                    row![
                        t_muted("Raw configuration (JSON)").size(12),
                        space::horizontal(),
                        json_editor::expand_button(Message::MonitorEditorExpand),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .push(
                    text_editor(&self.json)
                        .on_action(Message::MonitorJsonAction)
                        .height(Length::Fixed(180.0))
                        .padding(8),
                )
                .push(
                    row![
                        button(text("Apply JSON"))
                            .on_press(Message::MonitorJsonApply)
                            .style(style::secondary_button)
                    ]
                    .spacing(8),
                );
            advanced_card = advanced_card.push(advanced_fields);
        }
        let advanced_card = card(advanced_card);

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

        let editor_card = card(
            column![
                row![
                    column![
                        text("Layout editor").size(16),
                        t_muted(
                            "Drag monitors to arrange the layout. Changes stay in the editor until you save."
                        )
                        .size(12),
                    ]
                    .spacing(3),
                    space::horizontal(),
                    segmented,
                ]
                .align_y(Alignment::Center),
                canvas(editor).width(Fill).height(Length::Fixed(300.0)),
                row![
                    toggler(self.editor.snap)
                        .label("Snap to grid and monitor edges")
                        .on_toggle(Message::MonitorSnap),
                    space::horizontal(),
                    button(text("Use current positions"))
                        .on_press(Message::MonitorUseCurrent)
                        .style(style::secondary_button),
                    button(text("Reset to automatic"))
                        .on_press(Message::MonitorResetLayout)
                        .style(style::secondary_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        );

        let selected_panel: Element<'_, Message> = match self.selected_monitor_box() {
            Some(monitor) => {
                let mode = self.editor.input_mode.clone();
                let modes = monitor.modes.clone();
                let x = self.editor.input_x.clone();
                let y = self.editor.input_y.clone();
                let scale = self.editor.input_scale.clone();
                let status: Element<Message> = if monitor.connected {
                    t_ok("connected").size(11).into()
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
                            monitor_field(
                                "Mode",
                                text_input("1920x1080@144", &mode)
                                    .on_input(Message::MonitorModeInput),
                            ),
                            monitor_field(
                                "Detected",
                                pick_list(modes, Some(mode.clone()), Message::MonitorModePick)
                                    .placeholder("Choose a mode")
                                    .style(style::dropdown)
                                    .menu_style(style::dropdown_menu),
                            ),
                        ]
                        .spacing(12)
                        .width(Fill),
                        row![
                            monitor_field(
                                "Position X",
                                text_input("0", &x).on_input(Message::MonitorXInput),
                            ),
                            monitor_field(
                                "Position Y",
                                text_input("0", &y).on_input(Message::MonitorYInput),
                            ),
                            monitor_field(
                                "Scale",
                                text_input("1.0", &scale).on_input(Message::MonitorScaleInput),
                            ),
                        ]
                        .spacing(12)
                        .width(Fill),
                    ]
                    .spacing(10),
                )
            }
            None => card(
                t_muted("Click a monitor in the canvas to edit its mode, position and scale.")
                    .size(12),
            ),
        };

        let status_line: Element<'_, Message> = if self.editor.message.is_empty() {
            t_muted("Save writes the configuration; Apply tests it on the current session.")
                .size(11)
                .into()
        } else {
            t_accent(self.editor.message.clone()).size(12).into()
        };
        let actions = card(
            column![
                row![
                    button(text("Save"))
                        .on_press(Message::MonitorsSave)
                        .style(style::primary_button),
                    button(text("Apply layout now"))
                        .on_press(Message::MonitorsApply)
                        .style(style::secondary_button),
                    button(text("Restore layout"))
                        .on_press(Message::MonitorsRestore)
                        .style(style::secondary_button),
                    button(text("Reload"))
                        .on_press(Message::Refresh)
                        .style(style::secondary_button),
                ]
                .spacing(8),
                status_line,
            ]
            .spacing(8),
        );

        let mut stack = column![header].spacing(14);
        if let Some(error) = error {
            stack = stack.push(
                container(text(error).size(12))
                    .padding(10)
                    .width(Fill)
                    .style(style::banner_error),
            );
        }
        stack = stack.push(detected_card);
        stack = stack.push(layout_card);
        stack = stack.push(advanced_card);
        if !single {
            stack = stack.push(editor_card);
            stack = stack.push(selected_panel);
        }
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
    use super::{HeaderLayout, Message, Tab, header_layout};
    use crate::app::Shared;
    use crate::settings::Data;
    use iced::widget::text_editor;

    #[test]
    fn header_stacks_only_below_the_breakpoint() {
        assert_eq!(header_layout(0.0), HeaderLayout::Inline);
        assert_eq!(header_layout(479.0), HeaderLayout::Stacked);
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
    fn monitor_json_apply_reports_the_typed_error() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.json = text_editor::Content::with_text(r#"{"scale": "1"}"#);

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
}
