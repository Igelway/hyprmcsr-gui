use std::collections::BTreeMap;

use iced::widget::{
    button, canvas, column, container, horizontal_rule, horizontal_space, pick_list, row, text,
    text_editor, text_input, toggler,
};
use iced::{Alignment, Element, Fill, Length, Task};
use serde_json::{json, Value};

use crate::app::{self, Shared};
use crate::client::{self, RpcResult};
use crate::data::{self, MonitorData};
use crate::monitor_editor::{LayoutEditor, MonitorBox};
use crate::settings::{self, Data, Reload};
use crate::style;
use crate::ui::{card, monitor_field, status_dot, t_accent, t_muted, t_ok, t_warn};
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

    fn config_key(self) -> &'static str {
        match self {
            LayoutKind::Start => "startLayout",
            LayoutKind::Restore => "restoreLayout",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EditorOutput {
    pub mode: Option<String>,
    pub position: Option<String>,
    pub scale: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Editor {
    pub kind: LayoutKind,
    pub start: BTreeMap<String, EditorOutput>,
    pub restore: BTreeMap<String, EditorOutput>,
    pub selected: Option<String>,
    pub snap: bool,
    pub advanced: bool,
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
    pub config: Value,
    pub editor: Editor,
    pub json: text_editor::Content,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            data: None,
            config: Value::Null,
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

fn strip_layout(layout: &BTreeMap<String, EditorOutput>) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, entry) in layout {
        let mut output = serde_json::Map::new();
        if let Some(mode) = entry.mode.as_deref().and_then(|v| nonempty(v.to_string())) {
            output.insert("mode".to_string(), json!(mode));
        }
        if let Some(position) = entry
            .position
            .as_deref()
            .and_then(|v| nonempty(v.to_string()))
        {
            output.insert("position".to_string(), json!(position));
        }
        if let Some(scale) = entry.scale.filter(|v| v.is_finite() && *v > 0.0) {
            output.insert("scale".to_string(), json!(scale));
        }
        if output.is_empty() {
            continue;
        }
        out.insert(name.clone(), Value::Object(output));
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
                },
            )
        })
        .collect()
}

fn outputs_from_config(config: &Value, key: &str) -> BTreeMap<String, EditorOutput> {
    let mut out = BTreeMap::new();
    let Some(outputs) = config
        .get(key)
        .and_then(|value| value.get("outputs"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (name, value) in outputs {
        out.insert(
            name.clone(),
            EditorOutput {
                mode: value
                    .get("mode")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                position: value
                    .get("position")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                scale: value.get("scale").and_then(Value::as_f64),
            },
        );
    }
    out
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
        let mut config = data.defaults.clone();
        if let (Some(base), Some(overrides)) = (
            config.as_object_mut(),
            data.config.as_ref().and_then(Value::as_object),
        ) {
            for (key, value) in overrides {
                base.insert(key.clone(), value.clone());
            }
        }

        // Minecraft opens on the focused monitor, so make the session monitor
        // follow it instead of a stale default.
        let connected: Vec<&data::MonitorInfo> =
            data.monitors.iter().filter(|m| !m.disabled).collect();
        let active = data
            .monitors
            .iter()
            .find(|m| !m.disabled && m.focused)
            .or_else(|| connected.first().copied());
        let configured_primary = config
            .get("primary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let primary_connected = connected.iter().any(|m| m.name == configured_primary);
        let single = connected.len() == 1;
        let mut hint = String::new();
        if let Some(active) = active {
            if !saved || !primary_connected {
                data::set_path(&mut config, "primary", json!(active.name));
                data::set_path(
                    &mut config,
                    "primaryPosition",
                    json!(format!(
                        "{}x{}",
                        active.x.round() as i64,
                        active.y.round() as i64
                    )),
                );
                data::set_path(&mut config, "scale", json!(active.scale));
                if !saved {
                    data::set_path(&mut config, "primaryStartMode", json!(active.mode.clone()));
                    data::set_path(
                        &mut config,
                        "primaryRestoreMode",
                        json!(active.mode.clone()),
                    );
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
                    Some(other) => data::set_path(&mut config, "secondary", json!(other.name)),
                    None => {
                        data::set_path(&mut config, "secondary", json!("none"));
                        data::set_path(&mut config, "alignSecondary", json!(false));
                        data::set_path(&mut config, "restoreSecondary", json!(false));
                    }
                }
            }

            if single {
                let secondary = config
                    .get("secondary")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if secondary == active.name {
                    data::set_path(&mut config, "secondary", json!("none"));
                }
                data::set_path(&mut config, "alignSecondary", json!(false));
                data::set_path(&mut config, "restoreSecondary", json!(false));
            }
        }

        self.config = config;
        self.sync_monitor_json();
        self.editor.form_scale = format!(
            "{}",
            self.config
                .get("scale")
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
        );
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
        self.json = text_editor::Content::with_text(&data::pretty(&self.config));
    }

    fn sync_monitor_layouts(&mut self) {
        if !self.config.is_object() {
            self.config = json!({});
        }
        for kind in [LayoutKind::Start, LayoutKind::Restore] {
            let key = kind.config_key();
            let stripped = {
                let map = self.editor_map(kind);
                strip_layout(map)
            };
            if stripped.is_empty() {
                data::remove_path(&mut self.config, key);
            } else {
                data::set_path(&mut self.config, key, json!({ "outputs": stripped }));
            }
        }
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
        if !self.config.is_object() {
            return shared.fail("Monitor configuration is not loaded.");
        }
        let config = self.config.clone();
        shared.busy = true;
        shared.error.clear();
        app::rpc_task(
            Some(shared.profile.clone()),
            Request::MonitorsSet {
                config: if config.is_null() { None } else { Some(config) },
            },
            move |result| settings::done_message(label, Reload::Monitors, result),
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
                if !self.config.is_object() {
                    self.config = json!({});
                }
                data::set_path(&mut self.config, "enabled", json!(value));
                self.sync_monitor_json();
                let config = self.config.clone();
                shared.busy = true;
                shared.error.clear();
                let label = if value {
                    "Monitors enabled for sessions.".to_string()
                } else {
                    "Monitors disabled for sessions.".to_string()
                };
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::MonitorsSet {
                        config: if config.is_null() { None } else { Some(config) },
                    },
                    move |result| settings::done_message(label.clone(), Reload::Monitors, result),
                )
            }
            Message::MonitorSetText { field, value } => {
                if !self.config.is_object() {
                    self.config = json!({});
                }
                data::set_path(&mut self.config, &field, json!(value));
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorSetBool { field, value } => {
                if !self.config.is_object() {
                    self.config = json!({});
                }
                data::set_path(&mut self.config, &field, json!(value));
                self.sync_monitor_json();
                Task::none()
            }
            Message::MonitorScaleText(value) => {
                self.editor.form_scale = value.clone();
                if let Ok(scale) = value.trim().parse::<f64>() {
                    if scale.is_finite() && scale > 0.0 {
                        if !self.config.is_object() {
                            self.config = json!({});
                        }
                        data::set_path(&mut self.config, "scale", json!(scale));
                        self.sync_monitor_json();
                    }
                }
                Task::none()
            }
            Message::MonitorAdvancedToggle => {
                self.editor.advanced = !self.editor.advanced;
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
                    return shared.fail("No monitors detected to capture.");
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
                            },
                        )
                    })
                    .collect();
                if outputs.is_empty() {
                    return shared.fail("No monitors detected to capture.");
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
                data::remove_path(&mut self.config, "startLayout");
                data::remove_path(&mut self.config, "restoreLayout");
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
                match serde_json::from_str::<Value>(&self.json.text()) {
                    Ok(value) if value.is_object() => {
                        self.config = value;
                        self.editor.start = outputs_from_config(&self.config, "startLayout");
                        self.editor.restore = outputs_from_config(&self.config, "restoreLayout");
                        self.editor.message =
                            "JSON applied in the editor. Save to write it to the profile."
                                .to_string();
                        self.refresh_selected_inputs();
                    }
                    _ => {
                        self.editor.message = "Invalid JSON: expected an object.".to_string();
                    }
                }
                Task::none()
            }
            Message::MonitorsSave => {
                self.save_monitors_task("Monitor configuration saved.", shared)
            }
            Message::MonitorsApply => {
                if !self.config.is_object() {
                    return shared.fail("Monitor configuration is not loaded.");
                }
                let config = self.config.clone();
                let profile = shared.profile.clone();
                shared.busy = true;
                shared.error.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || -> RpcResult {
                            client::call::<Value>(
                                Some(profile.as_str()),
                                Request::MonitorsSet {
                                    config: if config.is_null() { None } else { Some(config) },
                                },
                            )?;
                            client::call::<Value>(Some(profile.as_str()), Request::MonitorsApply {})
                        })
                        .await
                        .unwrap_or_else(|err| Err(format!("worker failed: {err}")))
                    },
                    |result| {
                        settings::done_message("Monitor layout applied.", Reload::Monitors, result)
                    },
                )
            }
            Message::MonitorsRestore => {
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::MonitorsRestore {},
                    |result| {
                        settings::done_message("Monitor layout restored.", Reload::Monitors, result)
                    },
                )
            }
        }
    }

    pub fn view(&self, _data: &Data, _shared: &Shared) -> Element<'_, Message> {
        let data_ref = self.data.as_ref();
        let enabled = self
            .config
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let error = data_ref
            .and_then(|data| data.error.clone())
            .filter(|error| !error.is_empty());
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

        let header = card(
            row![
                column![
                    text("Monitors").size(18),
                    t_muted(
                        "Optional session monitor setup: Minecraft opens on the focused monitor, \
                         so the session applies its MCSR mode there and restores it on exit."
                    )
                    .size(12),
                ]
                .spacing(3),
                horizontal_space(),
                toggler(enabled)
                    .label("Apply for sessions")
                    .on_toggle(Message::MonitorEnabled),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );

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
            line = line.push(horizontal_space());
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
        let primary = data::get_str(&self.config, "primary");
        let secondary = data::get_str(&self.config, "secondary");
        let primary_options = add_current(names.clone(), &primary);
        let secondary_options = add_current(names, &secondary);
        let primary_start_mode = data::get_str(&self.config, "primaryStartMode");
        let primary_restore_mode = data::get_str(&self.config, "primaryRestoreMode");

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
                        ),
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
                        ),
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
                    .placeholder("Choose a detected mode"),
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

        let align_secondary = data::get_bool(&self.config, "alignSecondary", true);
        let restore_secondary = data::get_bool(&self.config, "restoreSecondary", true);
        let primary_position = data::get_str(&self.config, "primaryPosition");
        let form_scale = self.editor.form_scale.clone();
        let advanced_toggle = button(text(if self.editor.advanced {
            "Hide advanced options"
        } else {
            "Advanced options"
        }))
        .on_press(Message::MonitorAdvancedToggle)
        .style(style::tab_button);
        let mut advanced_card = column![row![
            advanced_toggle,
            horizontal_space(),
            t_muted("Position, scale, alignment and raw JSON").size(11),
        ]
        .align_y(Alignment::Center),]
        .spacing(10);
        if self.editor.advanced {
            let mut advanced_fields = column![row![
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
            .width(Fill),]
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
                .push(horizontal_rule(1))
                .push(t_muted("Raw configuration (JSON)").size(12))
                .push(
                    text_editor(&self.json)
                        .on_action(Message::MonitorJsonAction)
                        .height(Length::Fixed(180.0))
                        .padding(8),
                )
                .push(
                    row![button(text("Apply JSON"))
                        .on_press(Message::MonitorJsonApply)
                        .style(style::secondary_button)]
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
                    horizontal_space(),
                    segmented,
                ]
                .align_y(Alignment::Center),
                canvas(editor).width(Fill).height(Length::Fixed(300.0)),
                row![
                    toggler(self.editor.snap)
                        .label("Snap to grid and monitor edges")
                        .on_toggle(Message::MonitorSnap),
                    horizontal_space(),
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
                                    .placeholder("Choose a mode"),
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
