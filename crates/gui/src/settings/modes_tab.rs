use iced::widget::{button, column, horizontal_space, row, text, text_input};
use iced::{Alignment, Element, Length, Task};
use serde_json::{json, Value};

use crate::app::{self, Shared};
use crate::data::{self, Binds};
use crate::settings::{self, ConfirmAction, Data, Reload};
use crate::style;
use crate::ui::{card, t_muted};
use hyprmcsr_core::protocol::Request;

#[derive(Debug, Clone, Default)]
pub struct ModeForm {
    pub original: Option<String>,
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
}

#[derive(Debug, Clone)]
pub struct ModeRow {
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
}

#[derive(Default)]
pub struct Tab {
    pub binds: Option<Binds>,
    pub toggle_key: String,
    pub mode_form: ModeForm,
}

#[derive(Debug, Clone)]
pub enum Message {
    ModeName(String),
    ModeSize(String),
    ModeSensitivity(String),
    ModeHotkey(String),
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

    pub fn rows(&self, data: &Data) -> Vec<ModeRow> {
        let mut rows = Vec::new();
        let Some(config) = &data.config else {
            return rows;
        };
        if let Some(modes) = data::get_path(config, "modeSwitch.modes").and_then(Value::as_object) {
            for (name, value) in modes {
                let size = value
                    .get("size")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let sensitivity = match value.get("sensitivity") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Number(number)) => number.to_string(),
                    _ => String::new(),
                };
                let hotkey = self
                    .binds
                    .as_ref()
                    .and_then(|binds| binds.mode_switch.get(name))
                    .cloned()
                    .unwrap_or_default();
                rows.push(ModeRow {
                    name: name.clone(),
                    size,
                    sensitivity,
                    hotkey,
                });
            }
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
            Message::ModeEdit(name) => {
                let value = data
                    .config
                    .as_ref()
                    .and_then(|config| data::get_path(config, "modeSwitch.modes"))
                    .and_then(|modes| modes.get(&name));
                self.mode_form = ModeForm {
                    original: Some(name.clone()),
                    name: name.clone(),
                    size: value
                        .and_then(|value| value.get("size"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    sensitivity: match value.and_then(|value| value.get("sensitivity")) {
                        Some(Value::String(text)) => text.clone(),
                        Some(Value::Number(number)) => number.to_string(),
                        _ => String::new(),
                    },
                    hotkey: self
                        .binds
                        .as_ref()
                        .and_then(|binds| binds.mode_switch.get(&name))
                        .cloned()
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
                    return shared.fail(
                        "Invalid mode name. Use letters, numbers, dots, underscores and hyphens.",
                    );
                }
                let size = self.mode_form.size.trim().to_string();
                if !size.is_empty() && size != "fullscreen" && !settings::valid_size(&size) {
                    return shared.fail("Invalid size. Use WxH (e.g. 350x750) or fullscreen.");
                }
                let Some(mut config) = data.config.clone() else {
                    return shared.fail("Profile is not loaded yet.");
                };
                let original = self.mode_form.original.clone();
                let sensitivity = self.mode_form.sensitivity.trim().to_string();
                let hotkey = self.mode_form.hotkey.trim().to_string();

                if !data::get_path(&config, "modeSwitch.modes").is_some_and(Value::is_object) {
                    data::set_path(&mut config, "modeSwitch.modes", json!({}));
                }
                if !data::get_path(&config, "binds.modeSwitch").is_some_and(Value::is_object) {
                    data::set_path(&mut config, "binds.modeSwitch", json!({}));
                }
                if let Some(original) = &original {
                    if original != &name {
                        data::remove_path(&mut config, &format!("modeSwitch.modes.{original}"));
                        data::remove_path(&mut config, &format!("binds.modeSwitch.{original}"));
                    }
                }
                let mode_path = format!("modeSwitch.modes.{name}");
                let mut mode = data::get_path(&config, &mode_path)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !mode.is_object() {
                    mode = json!({});
                }
                if size.is_empty() {
                    data::remove_path(&mut mode, "size");
                } else {
                    data::set_path(&mut mode, "size", json!(size));
                }
                if sensitivity.is_empty() {
                    data::remove_path(&mut mode, "sensitivity");
                } else if let Ok(number) = sensitivity.parse::<f64>() {
                    data::set_path(&mut mode, "sensitivity", json!(number));
                } else {
                    data::set_path(&mut mode, "sensitivity", json!(sensitivity));
                }
                data::set_path(&mut config, &mode_path, mode);
                if hotkey.is_empty() {
                    data::remove_path(&mut config, &format!("binds.modeSwitch.{name}"));
                } else {
                    data::set_path(
                        &mut config,
                        &format!("binds.modeSwitch.{name}"),
                        json!(hotkey),
                    );
                }
                data.config = Some(config);
                data.sync_advanced();
                self.mode_form = ModeForm::default();
                settings::save_config(shared, &data.config, "Mode saved.", Reload::Config)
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
                let Some(mut config) = data.config.clone() else {
                    return Task::none();
                };
                data::remove_path(&mut config, &format!("modeSwitch.modes.{name}"));
                data::remove_path(&mut config, &format!("binds.modeSwitch.{name}"));
                data.config = Some(config);
                data.sync_advanced();
                if self.mode_form.original.as_deref() == Some(name.as_str()) {
                    self.mode_form = ModeForm::default();
                }
                settings::save_config(shared, &data.config, "Mode removed.", Reload::Config)
            }
            Message::ToggleKey(value) => {
                self.toggle_key = value;
                Task::none()
            }
            Message::ToggleBindSave => {
                let key = self.toggle_key.trim().to_string();
                if key.is_empty() {
                    return shared.fail("Please enter a key combination.");
                }
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::BindsSet {
                        kind: "toggle".to_string(),
                        key,
                        value: None,
                    },
                    |result| settings::done_message("Toggle bind saved.", Reload::Binds, result),
                )
            }
            Message::ToggleBindRemove => {
                shared.busy = true;
                shared.error.clear();
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::BindsRemove {
                        kind: "toggle".to_string(),
                        key: None,
                    },
                    |result| settings::done_message("Toggle bind removed.", Reload::Binds, result),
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
            list = list.push(
                row![
                    meta,
                    horizontal_space(),
                    button(text("Edit"))
                        .on_press(Message::ModeEdit(mode.name.clone()))
                        .style(style::secondary_button),
                    button(text("Delete"))
                        .on_press(Message::RequestDeleteMode(mode.name.clone()))
                        .style(style::danger_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        let modes_card = card(
            column![
                text("Modes").size(17),
                t_muted(
                    "Hotkeys are installed as Hyprland binds. Mode switching happens only via those hotkeys.",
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
                row![
                    button(text(if self.mode_form.original.is_some() {
                        "Save mode"
                    } else {
                        "Add mode"
                    }))
                    .on_press(Message::ModeSave)
                    .style(style::primary_button),
                    button(text("Reset form"))
                        .on_press(Message::ModeReset)
                        .style(style::secondary_button),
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
                    button(text("Save"))
                        .on_press(Message::ToggleBindSave)
                        .style(style::primary_button),
                    button(text("Remove"))
                        .on_press(Message::ToggleBindRemove)
                        .style(style::danger_button),
                ]
                .spacing(8),
            ]
            .spacing(10),
        );

        column![modes_card, form, toggle].spacing(14).into()
    }
}
