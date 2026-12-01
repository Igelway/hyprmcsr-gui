use iced::widget::{button, column, horizontal_space, row, text, text_input};
use iced::{Alignment, Element, Length, Task};

use crate::app::{self, Shared};
use crate::data::Binds;
use crate::settings::{self, ConfirmAction, Data, Reload};
use crate::style;
use crate::ui::{card, t_muted};
use hyprmcsr_core::config::{ModeConfig, Sensitivity};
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
            Message::ModeEdit(name) => {
                let mode = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.mode_switch.modes.get(&name));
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
                let Some(profile) = data.config.as_mut() else {
                    return shared.fail("Profile is not loaded yet.");
                };
                let original = self.mode_form.original.clone();
                let sensitivity = self.mode_form.sensitivity.trim().to_string();
                let hotkey = self.mode_form.hotkey.trim().to_string();

                if let Some(original) = &original {
                    if original != &name {
                        profile.mode_switch.modes.remove(original);
                        profile.binds.mode_switch.remove(original);
                    }
                }
                let mode = profile
                    .mode_switch
                    .modes
                    .entry(name.clone())
                    .or_insert_with(ModeConfig::default);
                mode.size = (!size.is_empty()).then_some(size);
                mode.sensitivity =
                    (!sensitivity.is_empty()).then(|| parse_sensitivity(&sensitivity));
                if hotkey.is_empty() {
                    profile.binds.mode_switch.remove(&name);
                } else {
                    profile.binds.mode_switch.insert(name, hotkey);
                }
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
                let Some(profile) = data.config.as_mut() else {
                    return Task::none();
                };
                profile.mode_switch.modes.remove(&name);
                profile.binds.mode_switch.remove(&name);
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
