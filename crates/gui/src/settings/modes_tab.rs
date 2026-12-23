use std::collections::BTreeMap;

use iced::widget::{button, column, row, space, text, text_editor, text_input};
use iced::{Alignment, Element, Length, Task};

use crate::app::{self, Shared};
use crate::data::Binds;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_danger, t_muted, tip};
use hyprmcsr_core::config::{BindCommands, ModeConfig, ProjectorLayout, Sensitivity};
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

/// The mode row's second line: `virtual output · projector: <widgets>`.
fn mode_extras(mode: &ModeConfig) -> String {
    let mut parts = Vec::new();
    if mode.virtual_output == Some(true) {
        parts.push("virtual output".to_string());
    }
    match &mode.projector {
        Some(setup) if setup.widgets.is_empty() => parts.push("projector: none".to_string()),
        Some(setup) => parts.push(format!("projector: {}", setup.widget_names().join(", "))),
        None => {}
    }
    if let Some(layout) = mode
        .projector_layout
        .filter(|layout| *layout != ProjectorLayout::Auto)
    {
        parts.push(format!("layout: {}", layout.label().to_lowercase()));
    }
    parts.join(" · ")
}

/// One command per line; a single line stays a string, several become the array
/// shape `binds.custom` also accepts. Blank lines are ignored.
fn commands_from_text(text: &str) -> Result<BindCommands, &'static str> {
    let mut commands: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    match commands.len() {
        0 => Err("Please enter at least one command."),
        1 => Ok(BindCommands::One(commands.remove(0))),
        _ => Ok(BindCommands::Many(commands)),
    }
}

fn commands_text(commands: &BindCommands) -> String {
    commands.commands().join("\n")
}

fn custom_summary(commands: &BindCommands) -> String {
    match commands.commands().as_slice() {
        [] => "invalid command value".to_string(),
        [only] => (*only).to_string(),
        many => format!("{} (+{} more)", many[0], many.len() - 1),
    }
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
    pub extras: String,
}

fn mode_details(row: &ModeRow) -> String {
    let size = if row.size.is_empty() {
        "default size"
    } else {
        &row.size
    };
    if row.hotkey.is_empty() {
        format!("{size} · no hotkey")
    } else {
        format!("{size} · {}", row.hotkey)
    }
}

/// Editor state for one entry of `binds.custom`: a Hyprland bind spec plus the
/// commands that run when it is pressed (one per line).
pub struct CustomBindForm {
    pub original: Option<String>,
    pub key: String,
    pub commands: text_editor::Content,
}

impl Default for CustomBindForm {
    fn default() -> Self {
        Self {
            original: None,
            key: String::new(),
            commands: text_editor::Content::new(),
        }
    }
}

#[derive(Default)]
pub struct Tab {
    pub binds: Option<Binds>,
    pub toggle_key: String,
    pub mode_form: ModeForm,
    pub custom_form: CustomBindForm,
    pub mode_error: Option<String>,
    pub custom_error: Option<String>,
    pub toggle_error: Option<String>,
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
    CustomKey(String),
    CustomAction(text_editor::Action),
    CustomEdit(String),
    CustomReset,
    CustomSave,
    RequestDeleteCustomBind(String),
    ConfirmDeleteCustomBind(String),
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
                | Message::CustomKey(_)
                | Message::CustomAction(_)
                | Message::CustomEdit(_)
                | Message::CustomReset
                | Message::CustomSave
                | Message::RequestDeleteCustomBind(_)
                | Message::ConfirmDeleteCustomBind(_)
        )
    }
}

impl Tab {
    pub fn load_binds(&mut self, binds: Binds) {
        self.toggle_key = binds.toggle_binds.clone().unwrap_or_default();
        self.binds = Some(binds);
    }

    /// Whether any of the three Modes editors holds an unsaved draft. An open
    /// editor that still matches the profile is not dirty.
    pub fn has_unsaved_changes(&self, data: &Data) -> bool {
        self.mode_form_dirty(data) || self.custom_form_dirty(data) || self.toggle_key_dirty(data)
    }

    pub(crate) fn mode_form_dirty(&self, data: &Data) -> bool {
        let Some(original) = self.mode_form.original.as_deref() else {
            return !self.mode_form.name.is_empty()
                || !self.mode_form.size.is_empty()
                || !self.mode_form.sensitivity.is_empty()
                || !self.mode_form.hotkey.is_empty();
        };
        let Some(profile) = data.config.as_ref() else {
            return true;
        };
        let Some(mode) = profile.mode_switch.modes.get(original) else {
            return true;
        };
        let saved_hotkey = self
            .binds
            .as_ref()
            .and_then(|binds| binds.mode_switch.get(original))
            .cloned()
            .unwrap_or_default();
        self.mode_form.name != original
            || self.mode_form.size != mode.size.clone().unwrap_or_default()
            || self.mode_form.sensitivity != sensitivity_text(mode.sensitivity.as_ref())
            || self.mode_form.hotkey != saved_hotkey
    }

    pub(crate) fn custom_form_dirty(&self, data: &Data) -> bool {
        let Some(original) = self.custom_form.original.as_deref() else {
            return !self.custom_form.key.is_empty()
                || !self.custom_form.commands.text().trim().is_empty();
        };
        let Some(profile) = data.config.as_ref() else {
            return true;
        };
        let Some(commands) = profile.binds.custom.get(original) else {
            return true;
        };
        self.custom_form.key != original
            || self.custom_form.commands.text() != commands_text(commands)
    }

    pub(crate) fn toggle_key_dirty(&self, data: &Data) -> bool {
        let saved = self
            .binds
            .as_ref()
            .and_then(|binds| binds.toggle_binds.clone())
            .or_else(|| {
                data.config
                    .as_ref()
                    .and_then(|profile| profile.binds.toggle_binds.clone())
            })
            .unwrap_or_default();
        self.toggle_key.trim() != saved.trim()
    }

    /// Reset the editors to the saved profile without writing anything.
    pub fn discard(&mut self, data: &Data) {
        self.mode_form = ModeForm::default();
        self.custom_form = CustomBindForm::default();
        self.toggle_key = self
            .binds
            .as_ref()
            .and_then(|binds| binds.toggle_binds.clone())
            .or_else(|| {
                data.config
                    .as_ref()
                    .and_then(|profile| profile.binds.toggle_binds.clone())
            })
            .unwrap_or_default();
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
                extras: mode_extras(mode),
            });
        }
        rows.sort_by_key(|row| row.name.to_lowercase());
        rows
    }

    /// Custom binds from the last `binds.list` report, sorted by key.
    fn custom_rows(&self) -> Vec<(String, BindCommands)> {
        self.binds
            .as_ref()
            .and_then(|binds| {
                serde_json::from_value::<BTreeMap<String, BindCommands>>(binds.custom.clone()).ok()
            })
            .map(|custom| custom.into_iter().collect())
            .unwrap_or_default()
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
                self.mode_error = None;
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
                self.mode_error = None;
                Task::none()
            }
            Message::ModeReset => {
                self.mode_form = ModeForm::default();
                self.mode_error = None;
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
                let hotkey = self.mode_form.hotkey.trim().to_string();
                if !hotkey.is_empty() {
                    if let Err(err) = hyprmcsr_core::config::validate_bind_spec(&hotkey) {
                        self.mode_error = Some(format!("Invalid hotkey: {err}"));
                        return Task::none();
                    }
                }
                self.mode_error = None;
                let Some(profile) = data.config.as_ref() else {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.save",
                        "Profile is not loaded yet.",
                    );
                };
                let original = self.mode_form.original.clone();
                let sensitivity = self.mode_form.sensitivity.trim().to_string();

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
                // Size and sensitivity are the only fields this form owns. The
                // projector selection, layout and virtual output stay exactly as
                // they were, even when a mode is renamed.
                mode.size = (!size.is_empty()).then_some(size);
                mode.sensitivity =
                    (!sensitivity.is_empty()).then(|| parse_sensitivity(&sensitivity));
                profile.mode_switch.modes.insert(name.clone(), mode);
                if hotkey.is_empty() {
                    profile.binds.mode_switch.remove(&name);
                } else {
                    profile.binds.mode_switch.insert(name, hotkey);
                }
                data.sync_advanced();
                self.mode_form = ModeForm::default();
                self.mode_error = None;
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
                self.toggle_error = None;
                Task::none()
            }
            Message::ToggleBindSave => {
                let key = self.toggle_key.trim().to_string();
                if key.is_empty() {
                    self.toggle_error = Some("Please enter a key combination.".to_string());
                    return Task::none();
                }
                if let Err(err) = hyprmcsr_core::config::validate_bind_spec(&key) {
                    self.toggle_error = Some(format!("Invalid hotkey: {err}"));
                    return Task::none();
                }
                self.toggle_error = None;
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
                self.toggle_error = None;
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
            Message::CustomKey(value) => {
                self.custom_form.key = value;
                self.custom_error = None;
                Task::none()
            }
            Message::CustomAction(action) => {
                self.custom_form.commands.perform(action);
                self.custom_error = None;
                Task::none()
            }
            Message::CustomEdit(key) => {
                let Some(commands) = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.binds.custom.get(&key))
                else {
                    return Task::none();
                };
                self.custom_form = CustomBindForm {
                    original: Some(key.clone()),
                    key,
                    commands: text_editor::Content::with_text(&commands_text(commands)),
                };
                self.custom_error = None;
                Task::none()
            }
            Message::CustomReset => {
                self.custom_form = CustomBindForm::default();
                self.custom_error = None;
                Task::none()
            }
            Message::CustomSave => {
                let key = self.custom_form.key.trim().to_string();
                if let Err(err) = hyprmcsr_core::config::validate_bind_spec(&key) {
                    self.custom_error = Some(format!("Invalid hotkey: {err}"));
                    return Task::none();
                }
                self.custom_error = None;
                let commands = match commands_from_text(&self.custom_form.commands.text()) {
                    Ok(commands) => commands,
                    Err(message) => {
                        self.custom_error = Some(message.to_string());
                        return Task::none();
                    }
                };
                let Some(profile) = data.config.as_ref() else {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.custom-bind",
                        "Profile is not loaded yet.",
                    );
                };
                let original = self.custom_form.original.clone();
                if original.as_deref() != Some(key.as_str())
                    && profile.binds.custom.contains_key(&key)
                {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.custom-bind",
                        format!("A custom bind for “{key}” already exists."),
                    );
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                if let Some(original) = original.filter(|original| original != &key) {
                    profile.binds.custom.remove(&original);
                }
                profile.binds.custom.insert(key, commands);
                data.sync_advanced();
                self.custom_form = CustomBindForm::default();
                self.custom_error = None;
                settings::save_config(
                    shared,
                    &data.config,
                    "Custom bind saved.",
                    "modes.custom-bind",
                    SettingsTab::Modes,
                    Reload::Config,
                )
            }
            Message::RequestDeleteCustomBind(key) => {
                data.confirm = Some((
                    format!("Delete custom bind “{key}”?"),
                    ConfirmAction::CustomBind(key),
                ));
                Task::none()
            }
            Message::ConfirmDeleteCustomBind(key) => {
                data.confirm = None;
                if data.config.is_none() {
                    return Task::none();
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                profile.binds.custom.remove(&key);
                data.sync_advanced();
                if self.custom_form.original.as_deref() == Some(key.as_str()) {
                    self.custom_form = CustomBindForm::default();
                }
                settings::save_config(
                    shared,
                    &data.config,
                    "Custom bind removed.",
                    "modes.custom-bind",
                    SettingsTab::Modes,
                    Reload::Config,
                )
            }
        }
    }

    pub fn view(&self, data: &Data, _shared: &Shared) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        let rows = self.rows(data);
        if rows.is_empty() {
            list = list.push(t_muted(
                "No modes configured yet. Add one below; its hotkey switches to it during a session.",
            ));
        }
        for mode in rows {
            let mut meta = column![
                text(mode.name.clone()).size(15),
                t_muted(mode_details(&mode)).size(12)
            ]
            .spacing(1);
            if !mode.sensitivity.is_empty() {
                meta = meta.push(t_muted(format!("sensitivity {}", mode.sensitivity)).size(11));
            }
            if !mode.extras.is_empty() {
                meta = meta.push(t_muted(mode.extras.clone()).size(11));
            }
            list = list.push(
                row![
                    meta,
                    space::horizontal(),
                    edit_button(
                        "Load this mode into the form for editing.",
                        Message::ModeEdit(mode.name.clone()),
                    ),
                    delete_button(
                        "Remove this mode and its hotkey after confirmation.",
                        Message::RequestDeleteMode(mode.name.clone()),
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

        let mut mode_fields = column![
            row![
                column![
                    t_muted("Name"),
                    text_input("e.g. tall", &self.mode_form.name).on_input(Message::ModeName)
                ]
                .spacing(4)
                .width(Length::Fill),
                column![
                    t_muted("Size"),
                    text_input("350x750 or fullscreen", &self.mode_form.size)
                        .on_input(Message::ModeSize)
                ]
                .spacing(4)
                .width(Length::Fill),
                column![
                    t_muted("Sensitivity"),
                    text_input("optional, e.g. -0.9", &self.mode_form.sensitivity)
                        .on_input(Message::ModeSensitivity)
                ]
                .spacing(4)
                .width(Length::Fill),
                column![
                    t_muted("Hotkey"),
                    text_input("e.g. ,H", &self.mode_form.hotkey).on_input(Message::ModeHotkey)
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(10),
            t_muted(
                "Enter hotkeys in Hyprland syntax; there is no key capture in the native window.",
            )
            .size(11),
            t_muted(
                "Projector widgets, layout and the virtual output are configured per mode \
                 on the Projector tab; saving this form leaves them untouched.",
            )
            .size(11),
        ]
        .spacing(12);
        if let Some(error) = &self.mode_error {
            mode_fields = mode_fields.push(t_danger(error.clone()).size(12));
        }
        let form = card(
            column![
                text(form_title).size(17),
                mode_fields,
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
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(12),
        );

        let mut toggle_fields = column![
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
                delete_button("Remove the binds-toggle hotkey.", Message::ToggleBindRemove,),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(12);
        if let Some(error) = &self.toggle_error {
            toggle_fields = toggle_fields.push(t_danger(error.clone()).size(12));
        }
        let toggle = card(toggle_fields);

        let mut custom_list = column![].spacing(6);
        let custom_rows = self.custom_rows();
        if custom_rows.is_empty() {
            custom_list = custom_list.push(t_muted("No custom binds yet."));
        }
        for (key, commands) in custom_rows {
            custom_list = custom_list.push(
                row![
                    column![
                        text(key.clone()).size(15),
                        t_muted(custom_summary(&commands)).size(11),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    edit_button(
                        "Load this custom bind into the form for editing.",
                        Message::CustomEdit(key.clone()),
                    ),
                    delete_button(
                        "Remove this custom bind after confirmation.",
                        Message::RequestDeleteCustomBind(key.clone()),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        let custom_binds = card(
            column![
                text("Custom binds").size(17),
                t_muted(
                    "Your own hotkeys for scripts and OBS actions. They are independent of the \
                     modes; the binds-toggle hotkey mutes them too."
                )
                .size(12),
                custom_list,
            ]
            .spacing(12),
        );

        let custom_title = match &self.custom_form.original {
            Some(key) => format!("Edit custom bind “{key}”"),
            None => "Add custom bind".to_string(),
        };

        let mut custom_fields = column![
            column![
                t_muted("Hotkey"),
                text_input("e.g. ,F1", &self.custom_form.key)
                    .on_input(Message::CustomKey)
                    .width(Length::Fixed(220.0)),
            ]
            .spacing(4),
            column![
                t_muted("Commands (one per line, run in parallel)"),
                text_editor(&self.custom_form.commands)
                    .on_action(Message::CustomAction)
                    .height(Length::Fixed(96.0))
                    .padding(8),
            ]
            .spacing(4),
            t_muted(
                "Each line runs through bash -c. Custom binds only work while a session is \
                 running with binds enabled."
            )
            .size(11),
        ]
        .spacing(12);
        if let Some(error) = &self.custom_error {
            custom_fields = custom_fields.push(t_danger(error.clone()).size(12));
        }
        let custom_form_card = card(
            column![
                text(custom_title).size(17),
                custom_fields,
                row![
                    tip(
                        button(text(if self.custom_form.original.is_some() {
                            "Save bind"
                        } else {
                            "Add bind"
                        }))
                        .on_press(Message::CustomSave)
                        .style(style::primary_button),
                        "Save this hotkey and its commands to the profile.",
                    ),
                    tip(
                        button(text("Reset form"))
                            .on_press(Message::CustomReset)
                            .style(style::secondary_button),
                        "Clear the form without changing saved binds.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(12),
        );

        column![modes_card, form, custom_binds, custom_form_card, toggle]
            .spacing(14)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::{
        Command, ModeConfig, ModeProjector, ModeSwitch, Profile, ProjectorAnchor, ProjectorWidget,
        Sensitivity,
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
            extra: BTreeMap::from([("fov".to_string(), json!(90))]),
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
        assert_eq!(mode.virtual_output, None);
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

    #[test]
    fn saving_the_form_preserves_the_virtual_output() {
        let mode = ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            ..Default::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("boat", mode)], &[("boat", ",H")])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "boat", &mut data, &mut shared);
        let _ = tab.update(Message::ModeSize("400x800".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let mode = &data.config.as_ref().expect("profile").mode_switch.modes["boat"];
        assert_eq!(mode.size.as_deref(), Some("400x800"));
        assert_eq!(mode.virtual_output, Some(true));
        assert_eq!(mode_extras(mode), "virtual output");
    }

    #[test]
    fn saving_the_form_preserves_the_projector_selection() {
        let mode = ModeConfig {
            size: Some("350x750".into()),
            projector: Some(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "game".into(),
                        ..ProjectorWidget::default()
                    },
                    ProjectorWidget {
                        name: "eyeZoom".into(),
                        ..ProjectorWidget::default()
                    },
                ],
                ..ModeProjector::default()
            }),
            projector_layout: Some(ProjectorLayout::LeftRight),
            ..Default::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("tall", mode)], &[("tall", ",H")])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "tall", &mut data, &mut shared);
        let _ = tab.update(Message::ModeSize("400x800".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let mode = &data.config.as_ref().expect("profile").mode_switch.modes["tall"];
        assert_eq!(mode.size.as_deref(), Some("400x800"));
        assert_eq!(
            mode.projector.as_ref().map(ModeProjector::widget_names),
            Some(vec!["game".to_string(), "eyeZoom".to_string()])
        );
        assert_eq!(mode.projector_layout, Some(ProjectorLayout::LeftRight));
        assert_eq!(
            mode_extras(mode),
            "projector: game, eyeZoom · layout: left and right"
        );
    }

    #[test]
    fn renaming_a_mode_preserves_its_projector_selection() {
        let mode = ModeConfig {
            size: Some("350x750".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "pie".into(),
                    ..ProjectorWidget::default()
                }],
                ..ModeProjector::default()
            }),
            projector_layout: Some(ProjectorLayout::AboveBelow),
            ..Default::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("tall", mode)], &[("tall", ",H")])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "tall", &mut data, &mut shared);
        let _ = tab.update(Message::ModeName("wide".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let mode = &data.config.as_ref().expect("profile").mode_switch.modes["wide"];
        assert_eq!(
            mode.projector.as_ref().map(ModeProjector::widget_names),
            Some(vec!["pie".to_string()])
        );
        assert_eq!(mode.projector_layout, Some(ProjectorLayout::AboveBelow));
    }

    #[test]
    fn renaming_a_mode_preserves_the_full_per_mode_projector_setup() {
        let setup = ModeProjector {
            widgets: vec![
                ProjectorWidget {
                    name: "game".into(),
                    anchor: Some(ProjectorAnchor::Center),
                    offset: Some([10, 20]),
                    ..ProjectorWidget::default()
                },
                ProjectorWidget {
                    name: "pie".into(),
                    src: Some([54, 15984, 319, 169]),
                    zoom: Some([1, 2]),
                    ..ProjectorWidget::default()
                },
            ],
            background: Some("/home/player/bg.png".into()),
            custom: Vec::new(),
            flow: None,
            extra: BTreeMap::from([("future".into(), json!(1))]),
        };
        let mode = ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector: Some(setup.clone()),
            projector_layout: Some(ProjectorLayout::LeftRight),
            ..Default::default()
        };
        let mut data = Data {
            config: Some(profile_with_modes(&[("boat", mode)], &[("boat", ",H")])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "boat", &mut data, &mut shared);
        let _ = tab.update(Message::ModeName("wide".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSize("400x800".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let mode = &data.config.as_ref().expect("profile").mode_switch.modes["wide"];
        assert_eq!(mode.size.as_deref(), Some("400x800"));
        assert_eq!(mode.projector, Some(setup));
        assert_eq!(mode.projector_layout, Some(ProjectorLayout::LeftRight));
        assert_eq!(mode.virtual_output, Some(true));
        assert!(mode_extras(mode).contains("projector: game, pie"));
    }

    fn custom_form(key: &str, commands: &str) -> CustomBindForm {
        CustomBindForm {
            original: None,
            key: key.to_string(),
            commands: text_editor::Content::with_text(commands),
        }
    }

    fn data_with_custom_bind(key: &str, commands: &[&str]) -> Data {
        let mut profile = Profile::default();
        let commands = commands
            .iter()
            .map(|command| command.to_string())
            .collect::<Vec<_>>();
        let bind = if commands.len() == 1 {
            BindCommands::One(commands[0].clone())
        } else {
            BindCommands::Many(commands)
        };
        profile.binds.custom.insert(key.to_string(), bind);
        Data {
            config: Some(profile),
            ..Data::default()
        }
    }

    #[test]
    fn custom_commands_parse_one_command_per_line() {
        assert_eq!(
            commands_from_text("echo one\n").unwrap().commands(),
            vec!["echo one"]
        );
        let many = commands_from_text("  a  \n\n b \n").unwrap();
        assert_eq!(many.commands(), vec!["a", "b"]);
        assert!(commands_from_text(" \n\t\n").is_err());
    }

    #[test]
    fn custom_bind_save_writes_string_or_list() {
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab {
            custom_form: custom_form(",F1", "echo one"),
            ..Tab::default()
        };

        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy, "a successful save starts config.replace");
        assert!(
            tab.custom_form.key.is_empty(),
            "the form resets after a save"
        );
        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.binds.custom[",F1"].commands(), vec!["echo one"]);

        tab.custom_form = custom_form(",F2", "a\nb");
        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.binds.custom[",F2"].commands(), vec!["a", "b"]);
    }

    #[test]
    fn custom_bind_duplicate_key_is_refused_without_mutation() {
        let mut data = data_with_custom_bind(",F1", &["old"]);
        let before = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        let mut shared = Shared::default();
        let mut tab = Tab {
            custom_form: custom_form(",F1", "new"),
            ..Tab::default()
        };

        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);

        assert!(
            shared.error_text().contains("already exists"),
            "{}",
            shared.error_text()
        );
        assert!(!shared.busy, "no config.replace is started");
        let after = serde_json::to_value(data.config.as_ref().expect("profile"))
            .expect("serialize profile");
        assert_eq!(after, before);
    }

    #[test]
    fn custom_bind_edit_and_rename_moves_the_entry() {
        let mut data = data_with_custom_bind(",F1", &["a", "b"]);
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::CustomEdit(",F1".to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.custom_form.original.as_deref(), Some(",F1"));
        assert_eq!(tab.custom_form.key, ",F1");
        assert_eq!(tab.custom_form.commands.text(), "a\nb");

        let _ = tab.update(
            Message::CustomKey(",F2".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy);
        let profile = data.config.as_ref().expect("profile");
        assert!(!profile.binds.custom.contains_key(",F1"));
        assert_eq!(profile.binds.custom[",F2"].commands(), vec!["a", "b"]);
    }

    #[test]
    fn custom_bind_delete_needs_confirmation() {
        let mut data = data_with_custom_bind(",F1", &["x"]);
        let mut shared = Shared::default();
        let mut tab = Tab {
            custom_form: CustomBindForm {
                original: Some(",F1".to_string()),
                ..custom_form(",F1", "x")
            },
            ..Tab::default()
        };

        let _ = tab.update(
            Message::RequestDeleteCustomBind(",F1".to_string()),
            &mut data,
            &mut shared,
        );
        match data.confirm.as_ref().map(|(_, action)| action) {
            Some(ConfirmAction::CustomBind(key)) => assert_eq!(key, ",F1"),
            _ => panic!("expected a custom-bind confirmation"),
        }
        assert!(
            data.config
                .as_ref()
                .is_some_and(|profile| profile.binds.custom.contains_key(",F1")),
            "the bind is still there before confirmation"
        );

        let _ = tab.update(
            Message::ConfirmDeleteCustomBind(",F1".to_string()),
            &mut data,
            &mut shared,
        );

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy);
        assert!(data.confirm.is_none());
        assert!(
            tab.custom_form.original.is_none(),
            "the deleted form resets"
        );
        let profile = data.config.as_ref().expect("profile");
        assert!(!profile.binds.custom.contains_key(",F1"));
    }

    #[test]
    fn invalid_mode_hotkey_is_rejected_inline_without_mutation() {
        for invalid in ["not a hotkey!", "bad hotkey", ",,"] {
            let mut data = Data {
                config: Some(profile_with_modes(&[], &[])),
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
            let _ = tab.update(
                Message::ModeSize("350x750".to_string()),
                &mut data,
                &mut shared,
            );
            let _ = tab.update(
                Message::ModeHotkey(invalid.to_string()),
                &mut data,
                &mut shared,
            );
            let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

            assert!(!shared.busy, "{invalid:?} must not start a save");
            assert!(
                shared.error_text().is_empty(),
                "the error stays inline: {}",
                shared.error_text()
            );
            assert!(
                tab.mode_error
                    .as_deref()
                    .is_some_and(|error| error.contains("Invalid hotkey")),
                "{invalid:?} needs an inline error: {:?}",
                tab.mode_error
            );
            assert_eq!(tab.mode_form.name, "tall", "form name is kept");
            assert_eq!(tab.mode_form.size, "350x750", "form size is kept");
            assert_eq!(
                tab.mode_form.hotkey, invalid,
                "the invalid hotkey stays in the form"
            );
            let after = serde_json::to_value(data.config.as_ref().expect("profile"))
                .expect("serialize profile");
            assert_eq!(after, before, "{invalid:?} must not mutate the profile");

            let _ = tab.update(
                Message::ModeHotkey(",H".to_string()),
                &mut data,
                &mut shared,
            );
            assert!(tab.mode_error.is_none(), "editing clears the inline error");
        }
    }

    #[test]
    fn invalid_custom_bind_key_is_rejected_inline_without_mutation() {
        let mut data = data_with_custom_bind(",F1", &["echo old"]);
        let before =
            serde_json::to_value(data.config.as_ref().expect("profile")).expect("serialize");
        let mut shared = Shared::default();
        let mut tab = Tab {
            custom_form: custom_form("bad hotkey", "echo new"),
            ..Tab::default()
        };

        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);

        assert!(!shared.busy, "a bad key must not start a save");
        assert!(
            shared.error_text().is_empty(),
            "the error stays inline: {}",
            shared.error_text()
        );
        assert!(
            tab.custom_error
                .as_deref()
                .is_some_and(|error| error.contains("Invalid hotkey")),
            "{:?}",
            tab.custom_error
        );
        assert_eq!(tab.custom_form.key, "bad hotkey", "the key stays");
        assert_eq!(
            tab.custom_form.commands.text(),
            "echo new",
            "the commands stay"
        );
        let after =
            serde_json::to_value(data.config.as_ref().expect("profile")).expect("serialize");
        assert_eq!(after, before, "the profile stays unchanged");

        let _ = tab.update(
            Message::CustomKey(",F2".to_string()),
            &mut data,
            &mut shared,
        );
        assert!(
            tab.custom_error.is_none(),
            "editing clears the inline error"
        );
    }

    #[test]
    fn empty_mode_hotkey_saves_without_bind_and_shows_no_hotkey() {
        let mut data = Data {
            config: Some(profile_with_modes(&[], &[])),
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
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(shared.busy, "saving the mode starts config.replace");
        assert!(tab.mode_error.is_none());
        let profile = data.config.as_ref().expect("profile");
        assert!(profile.mode_switch.modes.contains_key("tall"));
        assert!(
            !profile.binds.mode_switch.contains_key("tall"),
            "an empty hotkey stores no bind"
        );
        let row = tab
            .rows(&data)
            .into_iter()
            .find(|row| row.name == "tall")
            .expect("tall row");
        assert!(row.hotkey.is_empty());
        assert_eq!(mode_details(&row), "350x750 · no hotkey");
    }

    #[test]
    fn invalid_toggle_bind_is_rejected_inline_without_rpc() {
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::ToggleKey("not a hotkey!".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ToggleBindSave, &mut data, &mut shared);

        assert!(!shared.busy, "a bad toggle key must not start RPC");
        assert!(
            tab.toggle_error
                .as_deref()
                .is_some_and(|error| error.contains("Invalid hotkey")),
            "{:?}",
            tab.toggle_error
        );
        assert_eq!(tab.toggle_key, "not a hotkey!", "the key stays in the form");

        let _ = tab.update(Message::ToggleKey(String::new()), &mut data, &mut shared);
        let _ = tab.update(Message::ToggleBindSave, &mut data, &mut shared);
        assert!(!shared.busy);
        assert_eq!(
            tab.toggle_error.as_deref(),
            Some("Please enter a key combination.")
        );
    }
}
