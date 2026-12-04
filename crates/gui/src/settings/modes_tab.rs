use iced::widget::{button, checkbox, column, pick_list, row, space, text, text_input};
use iced::{Alignment, Element, Length, Task};

use crate::app::{self, Shared};
use crate::data::Binds;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, t_muted, tip};
use hyprmcsr_core::config::{ModeConfig, Sensitivity, ViewerConfig};
use hyprmcsr_core::protocol::Request;

fn sensitivity_text(sensitivity: Option<&Sensitivity>) -> String {
    sensitivity
        .map(Sensitivity::as_hypr_value)
        .unwrap_or_default()
}

fn parse_sensitivity(value: &str) -> Sensitivity {
    value
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map(Sensitivity::Number)
        .unwrap_or_else(|| Sensitivity::Text(value.to_string()))
}

/// Builds the viewer block from the form. `Err` carries a message for the
/// settings banner.
fn viewer_from_form(form: &ModeForm) -> Result<Option<ViewerConfig>, &'static str> {
    if !form.viewer_enabled {
        return Ok(None);
    }
    let monitor = form.viewer_monitor.trim();
    let zoom = match (form.viewer_zoom_x.trim(), form.viewer_zoom_y.trim()) {
        ("", "") => None,
        (x, y) => match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(x), Ok(y)) if x >= 1.0 && y >= 1.0 => Some([x, y]),
            _ => return Err("Viewer zoom must be two numbers >= 1."),
        },
    };
    let crop = match (form.viewer_crop_x.trim(), form.viewer_crop_y.trim()) {
        ("", "") => None,
        (x, y) => match (x.parse::<u32>(), y.parse::<u32>()) {
            (Ok(x), Ok(y)) if x > 0 && y > 0 => Some([x, y]),
            _ => return Err("Viewer crop must be two pixel sizes > 0."),
        },
    };
    let fps = match form.viewer_fps.trim() {
        "" => None,
        text => match text.parse::<u32>() {
            Ok(fps) if fps > 0 => Some(fps),
            _ => return Err("Viewer FPS must be a positive number."),
        },
    };
    let size = form.viewer_size.trim();
    if !size.is_empty() && hyprmcsr_core::viewer::parse_window_size(size).is_none() {
        return Err("Viewer size must be WxH (e.g. 960x540), P%xP% or a percentage.");
    }
    let position = match form.viewer_position.trim() {
        "" => None,
        text => match text.replace(['x', 'X'], ",").split_once(',') {
            Some((x, y)) => match (x.trim().parse::<i32>(), y.trim().parse::<i32>()) {
                (Ok(x), Ok(y)) => Some([x, y]),
                _ => return Err("Viewer position must be X,Y in pixels (e.g. 0,0)."),
            },
            None => return Err("Viewer position must be X,Y in pixels (e.g. 0,0)."),
        },
    };
    let overlay = form.viewer_overlay.trim();
    Ok(Some(ViewerConfig {
        monitor: (!monitor.is_empty()).then(|| monitor.to_string()),
        capture: None,
        zoom,
        crop,
        size: (!size.is_empty()).then(|| size.to_string()),
        position,
        overlay: (!overlay.is_empty()).then(|| overlay.to_string()),
        fps,
    }))
}

fn viewer_summary(viewer: Option<&ViewerConfig>) -> String {
    let Some(viewer) = viewer else {
        return String::new();
    };
    let mut parts = Vec::new();
    if let Some(monitor) = viewer.monitor.as_deref().filter(|m| !m.is_empty()) {
        parts.push(format!("on {monitor}"));
    }
    if let Some([x, y]) = viewer.zoom {
        parts.push(format!("zoom {x}x{y}"));
    }
    if let Some([w, h]) = viewer.crop {
        parts.push(format!("shows {w}x{h} px"));
    }
    if let Some(size) = viewer.size.as_deref().filter(|s| !s.is_empty()) {
        parts.push(format!("{size} big"));
    }
    if let Some([x, y]) = viewer.position.filter(|_| viewer.size.is_some()) {
        if x != 0 || y != 0 {
            parts.push(format!("at {x},{y}"));
        }
    }
    if let Some(capture) = viewer.capture.as_deref().filter(|c| !c.is_empty()) {
        parts.push(format!("captures {capture}"));
    }
    if parts.is_empty() {
        "viewer".to_string()
    } else {
        format!("viewer {}", parts.join(", "))
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModeForm {
    pub original: Option<String>,
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
    pub viewer_enabled: bool,
    pub viewer_monitor: String,
    pub viewer_zoom_x: String,
    pub viewer_zoom_y: String,
    pub viewer_crop_x: String,
    pub viewer_crop_y: String,
    pub viewer_size: String,
    pub viewer_position: String,
    pub viewer_overlay: String,
    pub viewer_fps: String,
}

#[derive(Debug, Clone)]
pub struct ModeRow {
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
    pub viewer: String,
}

#[derive(Default)]
pub struct Tab {
    pub binds: Option<Binds>,
    pub toggle_key: String,
    pub mode_form: ModeForm,
    pub monitors: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    ModeName(String),
    ModeSize(String),
    ModeSensitivity(String),
    ModeHotkey(String),
    ViewerToggle(bool),
    ViewerMonitor(String),
    ViewerZoomX(String),
    ViewerZoomY(String),
    ViewerCropX(String),
    ViewerCropY(String),
    ViewerSize(String),
    ViewerPosition(String),
    ViewerOverlay(String),
    ViewerFps(String),
    ModeEdit(String),
    ModeReset,
    ModeSave,
    RequestDeleteMode(String),
    ConfirmDeleteMode(String),
    ToggleKey(String),
    ToggleBindSave,
    ToggleBindRemove,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::ModeName(_)
                | Message::ModeSize(_)
                | Message::ModeSensitivity(_)
                | Message::ModeHotkey(_)
                | Message::ViewerToggle(_)
                | Message::ViewerMonitor(_)
                | Message::ViewerZoomX(_)
                | Message::ViewerZoomY(_)
                | Message::ViewerCropX(_)
                | Message::ViewerCropY(_)
                | Message::ViewerSize(_)
                | Message::ViewerPosition(_)
                | Message::ViewerOverlay(_)
                | Message::ViewerFps(_)
                | Message::ModeEdit(_)
                | Message::ModeReset
                | Message::ModeSave
                | Message::RequestDeleteMode(_)
                | Message::ConfirmDeleteMode(_)
                | Message::ToggleKey(_)
                | Message::ToggleBindSave
                | Message::ToggleBindRemove
        )
    }
}

impl Tab {
    pub fn load_binds(&mut self, binds: Binds) {
        self.toggle_key = binds.toggle_binds.clone().unwrap_or_default();
        self.binds = Some(binds);
    }

    pub fn load_monitors(&mut self, monitors: Vec<String>) {
        self.monitors = monitors
            .into_iter()
            .filter(|name| !name.is_empty())
            .collect();
    }

    /// Monitor pick-list entries: the connected outputs plus the stored value,
    /// which may not be connected. (The Monitors tab no longer knows a
    /// "primary"/"secondary" role, so the viewer target is picked by name.)
    fn monitor_options(&self, current: &str) -> Vec<String> {
        let mut options = self.monitors.clone();
        let current = current.trim();
        if !current.is_empty() && !options.iter().any(|name| name == current) {
            options.push(current.to_string());
        }
        options
    }

    pub fn rows(&self, data: &Data) -> Vec<ModeRow> {
        let mut rows = Vec::new();
        let Some(profile) = &data.config else {
            return rows;
        };
        for (name, mode) in &profile.mode_switch.modes {
            let hotkey = self
                .binds
                .as_ref()
                .and_then(|binds| binds.mode_switch.get(name))
                .cloned()
                .unwrap_or_default();
            rows.push(ModeRow {
                name: name.clone(),
                size: mode.size.clone().unwrap_or_default(),
                sensitivity: sensitivity_text(mode.sensitivity.as_ref()),
                hotkey,
                viewer: viewer_summary(mode.viewer.as_ref()),
            });
        }
        rows.sort_by_key(|row| row.name.to_lowercase());
        rows
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::ModeName(value) => {
                self.mode_form.name = value;
                Task::none()
            }
            Message::ModeSize(value) => {
                self.mode_form.size = value;
                Task::none()
            }
            Message::ModeSensitivity(value) => {
                self.mode_form.sensitivity = value;
                Task::none()
            }
            Message::ModeHotkey(value) => {
                self.mode_form.hotkey = value;
                Task::none()
            }
            Message::ViewerToggle(enabled) => {
                self.mode_form.viewer_enabled = enabled;
                Task::none()
            }
            Message::ViewerMonitor(value) => {
                self.mode_form.viewer_monitor = value;
                Task::none()
            }
            Message::ViewerZoomX(value) => {
                self.mode_form.viewer_zoom_x = value;
                Task::none()
            }
            Message::ViewerZoomY(value) => {
                self.mode_form.viewer_zoom_y = value;
                Task::none()
            }
            Message::ViewerCropX(value) => {
                self.mode_form.viewer_crop_x = value;
                Task::none()
            }
            Message::ViewerCropY(value) => {
                self.mode_form.viewer_crop_y = value;
                Task::none()
            }
            Message::ViewerSize(value) => {
                self.mode_form.viewer_size = value;
                Task::none()
            }
            Message::ViewerPosition(value) => {
                self.mode_form.viewer_position = value;
                Task::none()
            }
            Message::ViewerOverlay(value) => {
                self.mode_form.viewer_overlay = value;
                Task::none()
            }
            Message::ViewerFps(value) => {
                self.mode_form.viewer_fps = value;
                Task::none()
            }
            Message::ModeEdit(name) => {
                let mode = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.mode_switch.modes.get(&name));
                let viewer = mode.and_then(|mode| mode.viewer.as_ref());
                self.mode_form = ModeForm {
                    original: Some(name.clone()),
                    name: name.clone(),
                    size: mode.and_then(|mode| mode.size.clone()).unwrap_or_default(),
                    sensitivity: sensitivity_text(mode.and_then(|mode| mode.sensitivity.as_ref())),
                    hotkey: self
                        .binds
                        .as_ref()
                        .and_then(|binds| binds.mode_switch.get(&name))
                        .cloned()
                        .unwrap_or_default(),
                    viewer_enabled: viewer.is_some(),
                    viewer_monitor: viewer
                        .and_then(|viewer| viewer.monitor.clone())
                        .unwrap_or_default(),
                    viewer_zoom_x: viewer
                        .and_then(|viewer| viewer.zoom)
                        .map(|zoom| zoom[0].to_string())
                        .unwrap_or_default(),
                    viewer_zoom_y: viewer
                        .and_then(|viewer| viewer.zoom)
                        .map(|zoom| zoom[1].to_string())
                        .unwrap_or_default(),
                    viewer_crop_x: viewer
                        .and_then(|viewer| viewer.crop)
                        .map(|crop| crop[0].to_string())
                        .unwrap_or_default(),
                    viewer_crop_y: viewer
                        .and_then(|viewer| viewer.crop)
                        .map(|crop| crop[1].to_string())
                        .unwrap_or_default(),
                    viewer_size: viewer
                        .and_then(|viewer| viewer.size.clone())
                        .unwrap_or_default(),
                    viewer_position: viewer
                        .and_then(|viewer| viewer.position)
                        .map(|[x, y]| format!("{x},{y}"))
                        .unwrap_or_default(),
                    viewer_overlay: viewer
                        .and_then(|viewer| viewer.overlay.clone())
                        .unwrap_or_default(),
                    viewer_fps: viewer
                        .and_then(|viewer| viewer.fps)
                        .map(|fps| fps.to_string())
                        .unwrap_or_default(),
                };
                Task::none()
            }
            Message::ModeReset => {
                self.mode_form = ModeForm::default();
                Task::none()
            }
            Message::ModeSave => {
                let name = self.mode_form.name.trim().to_string();
                if !settings::valid_name(&name) {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.save",
                        "Invalid mode name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                let size = self.mode_form.size.trim().to_string();
                if !size.is_empty() && size != "fullscreen" && !settings::valid_size(&size) {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.save",
                        "Invalid size. Use WxH (e.g. 350x750) or fullscreen.",
                    );
                }
                let Some(profile) = data.config.as_ref() else {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.save",
                        "Profile is not loaded yet.",
                    );
                };
                let original = self.mode_form.original.clone();
                let sensitivity = self.mode_form.sensitivity.trim().to_string();
                let hotkey = self.mode_form.hotkey.trim().to_string();
                let viewer = match viewer_from_form(&self.mode_form) {
                    Ok(viewer) => viewer,
                    Err(message) => {
                        return shared.fail_settings(SettingsTab::Modes, "modes.save", message);
                    }
                };

                let editing_same = original.as_deref() == Some(name.as_str());
                if !editing_same && profile.mode_switch.modes.contains_key(&name) {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.save",
                        format!("A mode named “{name}” already exists."),
                    );
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                let mut mode = match original.as_deref() {
                    Some(original) if original != name.as_str() => {
                        profile.binds.mode_switch.remove(original);
                        profile
                            .mode_switch
                            .modes
                            .remove(original)
                            .unwrap_or_default()
                    }
                    Some(_) => profile.mode_switch.modes.remove(&name).unwrap_or_default(),
                    None => ModeConfig::default(),
                };
                mode.size = (!size.is_empty()).then_some(size);
                mode.sensitivity =
                    (!sensitivity.is_empty()).then(|| parse_sensitivity(&sensitivity));
                // `capture` is a JSON-only override (the viewer captures the game
                // window's monitor); keep it when the mode already had one.
                let previous_capture = mode
                    .viewer
                    .as_ref()
                    .and_then(|viewer| viewer.capture.clone());
                mode.viewer = viewer.map(|mut viewer| {
                    viewer.capture = previous_capture;
                    viewer
                });
                profile.mode_switch.modes.insert(name.clone(), mode);
                if hotkey.is_empty() {
                    profile.binds.mode_switch.remove(&name);
                } else {
                    profile.binds.mode_switch.insert(name, hotkey);
                }
                data.sync_advanced();
                self.mode_form = ModeForm::default();
                settings::save_config(
                    shared,
                    &data.config,
                    "Mode saved.",
                    "modes.save",
                    SettingsTab::Modes,
                    Reload::Config,
                )
            }
            Message::RequestDeleteMode(name) => {
                data.confirm = Some((
                    format!("Delete mode “{name}” and its hotkey?"),
                    ConfirmAction::Mode(name),
                ));
                Task::none()
            }
            Message::ConfirmDeleteMode(name) => {
                data.confirm = None;
                if data.config.is_none() {
                    return Task::none();
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                profile.mode_switch.modes.remove(&name);
                profile.binds.mode_switch.remove(&name);
                data.sync_advanced();
                if self.mode_form.original.as_deref() == Some(name.as_str()) {
                    self.mode_form = ModeForm::default();
                }
                settings::save_config(
                    shared,
                    &data.config,
                    "Mode removed.",
                    "modes.remove",
                    SettingsTab::Modes,
                    Reload::Config,
                )
            }
            Message::ToggleKey(value) => {
                self.toggle_key = value;
                Task::none()
            }
            Message::ToggleBindSave => {
                let key = self.toggle_key.trim().to_string();
                if key.is_empty() {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.toggle-bind",
                        "Please enter a key combination.",
                    );
                }
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::BindsSet {
                        kind: "toggle".to_string(),
                        key,
                        value: None,
                    },
                    |result| {
                        settings::done_message(
                            "Toggle bind saved.",
                            "modes.toggle-bind",
                            SettingsTab::Modes,
                            Reload::Binds,
                            result,
                        )
                    },
                )
            }
            Message::ToggleBindRemove => {
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::BindsRemove {
                        kind: "toggle".to_string(),
                        key: None,
                    },
                    |result| {
                        settings::done_message(
                            "Toggle bind removed.",
                            "modes.toggle-bind",
                            SettingsTab::Modes,
                            Reload::Binds,
                            result,
                        )
                    },
                )
            }
        }
    }

    pub fn view(&self, data: &Data, _shared: &Shared) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        let rows = self.rows(data);
        if rows.is_empty() {
            list = list.push(t_muted("No modes configured yet."));
        }
        for mode in rows {
            let details = if mode.hotkey.is_empty() {
                format!(
                    "{} · no hotkey",
                    if mode.size.is_empty() {
                        "default size"
                    } else {
                        &mode.size
                    }
                )
            } else {
                format!(
                    "{} · {}",
                    if mode.size.is_empty() {
                        "default size"
                    } else {
                        &mode.size
                    },
                    mode.hotkey
                )
            };
            let mut meta =
                column![text(mode.name.clone()).size(15), t_muted(details).size(12)].spacing(1);
            if !mode.sensitivity.is_empty() {
                meta = meta.push(t_muted(format!("sensitivity {}", mode.sensitivity)).size(11));
            }
            if !mode.viewer.is_empty() {
                meta = meta.push(t_muted(mode.viewer.clone()).size(11));
            }
            list = list.push(
                row![
                    meta,
                    space::horizontal(),
                    tip(
                        button(text("Edit"))
                            .on_press(Message::ModeEdit(mode.name.clone()))
                            .style(style::secondary_button),
                        "Load this mode into the form for editing.",
                    ),
                    tip(
                        button(text("Delete"))
                            .on_press(Message::RequestDeleteMode(mode.name.clone()))
                            .style(style::danger_button),
                        "Remove this mode and its hotkey after confirmation.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        let modes_card = card(
            column![
                text("Modes").size(17),
                t_muted(
                    "Hotkeys are installed as Hyprland binds; switching happens only via them."
                )
                .size(12),
                list,
            ]
            .spacing(12),
        );

        let form_title = match &self.mode_form.original {
            Some(name) => format!("Edit mode “{name}”"),
            None => "Add mode".to_string(),
        };

        let mut viewer_fields = column![].spacing(8);
        if self.mode_form.viewer_enabled {
            let monitor = self.mode_form.viewer_monitor.trim().to_string();
            let monitor_selected = (!monitor.is_empty()).then_some(monitor.clone());
            viewer_fields = viewer_fields
                .push(
                    row![
                        column![
                            tip(
                                t_muted("Viewer monitor"),
                                "Hyprland output the viewer window is placed on. Empty opens it as \
                                 a normal window. The captured output is always the monitor the \
                                 game window is centred on.",
                            ),
                            pick_list(
                                self.monitor_options(&monitor),
                                monitor_selected,
                                Message::ViewerMonitor,
                            )
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(4),
                        column![
                            tip(
                                t_muted("Zoom X"),
                                "Magnification of the captured region: the viewer grabs \
                                 window width / zoom X pixels. Ignored when a crop is set.",
                            ),
                            text_input("1", &self.mode_form.viewer_zoom_x)
                                .on_input(Message::ViewerZoomX)
                                .width(Length::Fixed(100.0)),
                        ]
                        .spacing(4),
                        column![
                            tip(
                                t_muted("Zoom Y"),
                                "Vertical magnification: the viewer grabs \
                                 window height / zoom Y pixels.",
                            ),
                            text_input("1", &self.mode_form.viewer_zoom_y)
                                .on_input(Message::ViewerZoomY)
                                .width(Length::Fixed(100.0)),
                        ]
                        .spacing(4),
                        column![
                            tip(
                                t_muted("FPS cap"),
                                "Upper frame-rate limit; frames are damage-driven anyway.",
                            ),
                            text_input("optional", &self.mode_form.viewer_fps)
                                .on_input(Message::ViewerFps)
                                .width(Length::Fixed(120.0)),
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                )
                .push(
                    row![
                        column![
                            tip(
                                t_muted("Crop X"),
                                "Visible area in game pixels (e.g. 60x540 for Boat Eye). The zoom \
                                 then follows from the viewer size, so resizing the window keeps \
                                 the same field of view. Crop wins over zoom.",
                            ),
                            text_input("optional", &self.mode_form.viewer_crop_x)
                                .on_input(Message::ViewerCropX)
                                .width(Length::Fixed(100.0)),
                        ]
                        .spacing(4),
                        column![
                            t_muted("Crop Y"),
                            text_input("optional", &self.mode_form.viewer_crop_y)
                                .on_input(Message::ViewerCropY)
                                .width(Length::Fixed(100.0)),
                        ]
                        .spacing(4),
                        column![
                            tip(
                                t_muted("Viewer size"),
                                "Window size on the monitor: WxH in pixels, P%xP% or one \
                                 percentage. Empty fills the monitor.",
                            ),
                            text_input("100%, 960x540 or 50%x50%", &self.mode_form.viewer_size)
                                .on_input(Message::ViewerSize)
                                .width(Length::Fixed(200.0)),
                        ]
                        .spacing(4),
                        column![
                            tip(
                                t_muted("Viewer position"),
                                "Pixel offset of the window from the monitor's top-left corner, \
                                 e.g. 0,0. Clamped to the monitor.",
                            ),
                            text_input("0,0", &self.mode_form.viewer_position)
                                .on_input(Message::ViewerPosition)
                                .width(Length::Fixed(120.0)),
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                )
                .push(
                    column![
                        tip(
                            t_muted("Overlay"),
                            "Generated measuring ruler by default. A PNG path replaces it \
                             (with alpha), \"none\" turns the overlay off.",
                        ),
                        text_input(
                            "default ruler, a PNG path, or none",
                            &self.mode_form.viewer_overlay
                        )
                        .on_input(Message::ViewerOverlay),
                    ]
                    .spacing(4),
                )
                .push(
                    t_muted(
                        "The viewer starts once at game launch and stays black on its monitor; \
                         entering the mode shows the magnified centre of the game window's monitor.",
                    )
                    .size(11),
                );
        }

        let form = card(
            column![
                text(form_title).size(17),
                row![
                    column![
                        t_muted("Name"),
                        text_input("e.g. tall", &self.mode_form.name).on_input(Message::ModeName)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Size"),
                        text_input("350x750 or fullscreen", &self.mode_form.size)
                            .on_input(Message::ModeSize)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Sensitivity"),
                        text_input("optional, e.g. -0.9", &self.mode_form.sensitivity)
                            .on_input(Message::ModeSensitivity)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Hotkey"),
                        text_input("e.g. ,H", &self.mode_form.hotkey)
                            .on_input(Message::ModeHotkey)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                t_muted(
                    "Enter hotkeys in Hyprland syntax; there is no key capture in the native window.",
                )
                .size(11),
                checkbox(self.mode_form.viewer_enabled)
                    .label("Show a viewer for this mode")
                    .on_toggle(Message::ViewerToggle),
                viewer_fields,
                row![
                    tip(
                        button(text(if self.mode_form.original.is_some() {
                            "Save mode"
                        } else {
                            "Add mode"
                        }))
                        .on_press(Message::ModeSave)
                        .style(style::primary_button),
                        "Save this mode and its hotkey to the profile.",
                    ),
                    tip(
                        button(text("Reset form"))
                            .on_press(Message::ModeReset)
                            .style(style::secondary_button),
                        "Clear the form without changing saved modes.",
                    ),
                ]
                .spacing(8),
            ]
            .spacing(10),
        );

        let toggle = card(
            column![
                text("Binds toggle hotkey").size(17),
                t_muted("One hotkey mutes all hyprmcsr binds during a session.").size(12),
                row![
                    text_input("e.g. ,F9", &self.toggle_key)
                        .on_input(Message::ToggleKey)
                        .width(Length::Fixed(220.0)),
                    tip(
                        button(text("Save"))
                            .on_press(Message::ToggleBindSave)
                            .style(style::primary_button),
                        "Save the bind that mutes all hyprmcsr binds.",
                    ),
                    tip(
                        button(text("Remove"))
                            .on_press(Message::ToggleBindRemove)
                            .style(style::danger_button),
                        "Remove the binds-toggle hotkey.",
                    ),
                ]
                .spacing(8),
            ]
            .spacing(10),
        );

        column![modes_card, form, toggle].spacing(14).into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, ModeForm, Tab, viewer_from_form};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::{
        Command, ModeConfig, ModeSwitch, Profile, Sensitivity, ViewerConfig,
    };
    use serde_json::json;
    use std::collections::BTreeMap;

    fn profile_with_modes(modes: &[(&str, ModeConfig)], hotkeys: &[(&str, &str)]) -> Profile {
        let modes: BTreeMap<String, ModeConfig> = modes
            .iter()
            .map(|(name, mode)| (name.to_string(), mode.clone()))
            .collect();
        let hotkeys: BTreeMap<String, String> = hotkeys
            .iter()
            .map(|(name, hotkey)| (name.to_string(), hotkey.to_string()))
            .collect();
        Profile {
            mode_switch: ModeSwitch {
                modes,
                ..ModeSwitch::default()
            },
            binds: hyprmcsr_core::config::Binds {
                mode_switch: hotkeys,
                ..Default::default()
            },
            ..Profile::default()
        }
    }

    fn load_mode_hotkey(tab: &mut Tab, name: &str, hotkey: &str) {
        let mut binds = crate::data::Binds::default();
        binds
            .mode_switch
            .insert(name.to_string(), hotkey.to_string());
        tab.load_binds(binds);
    }

    fn begin_edit(tab: &mut Tab, name: &str, data: &mut Data, shared: &mut Shared) {
        load_mode_hotkey(tab, name, ",H");
        let _ = tab.update(Message::ModeEdit(name.to_string()), data, shared);
        assert_eq!(tab.mode_form.original.as_deref(), Some(name));
    }

    #[test]
    fn rename_preserves_mode_config_and_moves_hotkey() {
        let mode = ModeConfig {
            size: Some("350x750".to_string()),
            sensitivity: Some(Sensitivity::Text("-0.5".to_string())),
            on_enter: vec![Command::Simple("enter".to_string())],
            on_exit: vec![Command::Simple("exit".to_string())],
            viewer: Some(ViewerConfig {
                monitor: Some("DP-2".to_string()),
                capture: Some("DP-9".to_string()),
                crop: Some([60, 540]),
                size: Some("960x540".to_string()),
                position: Some([10, 20]),
                ..Default::default()
            }),
            extra: BTreeMap::from([("fov".to_string(), json!(90))]),
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("tall", mode)], &[("tall", ",H")])),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "tall", &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeName("wide".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy, "a successful save starts config.replace");
        let profile = data.config.as_ref().expect("profile");
        assert!(!profile.mode_switch.modes.contains_key("tall"));
        let moved = profile
            .mode_switch
            .modes
            .get("wide")
            .expect("renamed mode exists");
        assert_eq!(moved.size.as_deref(), Some("350x750"));
        assert_eq!(
            moved.sensitivity.as_ref().map(Sensitivity::as_hypr_value),
            Some("-0.5".to_string())
        );
        assert_eq!(moved.on_enter.len(), 1);
        assert_eq!(moved.on_enter[0].exec(), "enter");
        assert_eq!(moved.on_exit.len(), 1);
        assert_eq!(moved.on_exit[0].exec(), "exit");
        assert_eq!(moved.extra.get("fov"), Some(&json!(90)));
        let viewer = moved.viewer.as_ref().expect("viewer kept");
        assert_eq!(viewer.monitor.as_deref(), Some("DP-2"));
        assert_eq!(viewer.crop, Some([60, 540]));
        assert_eq!(viewer.size.as_deref(), Some("960x540"));
        assert_eq!(viewer.position, Some([10, 20]));
        // `capture` is JSON-only and survives a GUI edit.
        assert_eq!(viewer.capture.as_deref(), Some("DP-9"));
        assert!(!profile.binds.mode_switch.contains_key("tall"));
        assert_eq!(
            profile.binds.mode_switch.get("wide").map(String::as_str),
            Some(",H")
        );
    }

    #[test]
    fn rename_onto_existing_mode_is_refused_without_mutation() {
        let target = ModeConfig {
            size: Some("1920x420".to_string()),
            on_enter: vec![Command::Simple("target enter".to_string())],
            ..ModeConfig::default()
        };
        let source = ModeConfig {
            size: Some("350x750".to_string()),
            on_exit: vec![Command::Simple("source exit".to_string())],
            ..ModeConfig::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(
                &[("tall", source), ("wide", target)],
                &[("tall", ",H"), ("wide", ",Z")],
            )),
            ..Data::default()
        };
        let before = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "tall", &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeName("wide".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(
            shared.error_text().contains("already exists"),
            "{}",
            shared.error_text()
        );
        assert!(!shared.busy, "no config.replace is started");
        let after = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        assert_eq!(after, before);
        let profile = data.config.as_ref().expect("profile");
        assert_eq!(
            profile.mode_switch.modes["tall"].size.as_deref(),
            Some("350x750")
        );
        assert_eq!(
            profile.mode_switch.modes["wide"].size.as_deref(),
            Some("1920x420")
        );
        assert_eq!(
            profile.mode_switch.modes["wide"].on_enter[0].exec(),
            "target enter"
        );
    }

    #[test]
    fn new_mode_with_existing_name_is_refused() {
        let existing = ModeConfig {
            size: Some("350x750".to_string()),
            ..ModeConfig::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("tall", existing)], &[("tall", ",H")])),
            ..Data::default()
        };
        let before = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::ModeName("tall".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(
            shared.error_text().contains("already exists"),
            "{}",
            shared.error_text()
        );
        assert!(!shared.busy, "no config.replace is started");
        let after = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        assert_eq!(after, before);
        assert_eq!(tab.mode_form.name, "tall", "failed save keeps the form");
    }

    #[test]
    fn new_mode_creates_default_config() {
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::ModeName("tall".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::ModeSize("350x750".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::ModeHotkey(",H".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy);
        let profile = data.config.as_ref().expect("profile");
        let mode = profile
            .mode_switch
            .modes
            .get("tall")
            .expect("new mode exists");
        assert_eq!(mode.size.as_deref(), Some("350x750"));
        assert!(mode.on_enter.is_empty());
        assert!(mode.on_exit.is_empty());
        assert!(mode.extra.is_empty());
        assert_eq!(
            profile.binds.mode_switch.get("tall").map(String::as_str),
            Some(",H")
        );
    }

    #[test]
    fn editing_without_rename_keeps_existing_fields() {
        let mode = ModeConfig {
            size: Some("350x750".to_string()),
            on_enter: vec![Command::Simple("enter".to_string())],
            ..ModeConfig::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("tall", mode)], &[("tall", ",H")])),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "tall", &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeSize("400x800".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let profile = data.config.as_ref().expect("profile");
        let mode = profile.mode_switch.modes.get("tall").expect("mode exists");
        assert_eq!(mode.size.as_deref(), Some("400x800"));
        assert_eq!(mode.on_enter.len(), 1);
        assert_eq!(
            profile.binds.mode_switch.get("tall").map(String::as_str),
            Some(",H")
        );
    }

    fn viewer_form() -> ModeForm {
        ModeForm {
            viewer_enabled: true,
            viewer_monitor: " DP-2 ".to_string(),
            viewer_zoom_x: "32".to_string(),
            viewer_zoom_y: "2".to_string(),
            viewer_crop_x: "60".to_string(),
            viewer_crop_y: "540".to_string(),
            viewer_size: " 960x540 ".to_string(),
            viewer_position: " 100 , 200 ".to_string(),
            viewer_overlay: "~/o.png".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn viewer_form_builds_the_config() {
        let viewer = viewer_from_form(&viewer_form()).unwrap().unwrap();
        assert_eq!(viewer.monitor.as_deref(), Some("DP-2"));
        assert_eq!(viewer.zoom, Some([32.0, 2.0]));
        assert_eq!(viewer.crop, Some([60, 540]));
        assert_eq!(viewer.size.as_deref(), Some("960x540"));
        assert_eq!(viewer.position, Some([100, 200]));
        assert_eq!(viewer.overlay.as_deref(), Some("~/o.png"));
        assert_eq!(viewer.capture, None);

        let disabled = ModeForm {
            viewer_enabled: false,
            ..viewer_form()
        };
        assert!(viewer_from_form(&disabled).unwrap().is_none());
    }

    #[test]
    fn viewer_form_rejects_invalid_values() {
        for bad in [
            |form: &mut ModeForm| form.viewer_zoom_x = "0".to_string(),
            |form: &mut ModeForm| form.viewer_crop_y = "0".to_string(),
            |form: &mut ModeForm| form.viewer_fps = "0".to_string(),
            |form: &mut ModeForm| form.viewer_size = "960x".to_string(),
            |form: &mut ModeForm| form.viewer_position = "100".to_string(),
        ] {
            let mut form = viewer_form();
            bad(&mut form);
            assert!(viewer_from_form(&form).is_err());
        }

        let mut good = viewer_form();
        good.viewer_fps = "144".to_string();
        assert_eq!(viewer_from_form(&good).unwrap().unwrap().fps, Some(144));
    }

    #[test]
    fn monitor_options_keep_an_unknown_output() {
        let mut tab = Tab::default();
        tab.load_monitors(vec!["DP-2".into(), "".into(), "DP-9".into()]);
        assert_eq!(tab.monitor_options("DP-2"), ["DP-2", "DP-9"]);
        assert_eq!(tab.monitor_options("DP-4"), ["DP-2", "DP-9", "DP-4"]);
        assert_eq!(tab.monitor_options("  "), ["DP-2", "DP-9"]);
    }
}
