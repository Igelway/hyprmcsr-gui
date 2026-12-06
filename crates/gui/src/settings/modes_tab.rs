use std::collections::BTreeMap;

use iced::widget::{
    button, checkbox, column, pick_list, row, space, text, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Task};

use crate::app::{self, Shared};
use crate::data::Binds;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_muted, tip};
use hyprmcsr_core::config::{BindCommands, ModeConfig, Profile, Sensitivity};
use hyprmcsr_core::protocol::Request;

/// Pick-list entry for "this mode shows no projector layout".
const NO_LAYOUT: &str = "No projector layout";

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

/// Applies the form's virtual-output and projector fields to `mode`. `Err`
/// carries a message for the settings banner.
fn apply_mode_form(
    form: &ModeForm,
    default_size: Option<&str>,
    default_virtual: bool,
    mode: &mut ModeConfig,
) -> Result<(), &'static str> {
    let size = form.size.trim();
    let effective = if size.is_empty() {
        default_size.unwrap_or("").trim()
    } else {
        size
    };
    if form.virtual_output {
        if effective == "fullscreen" {
            return Err("A virtual output needs a real pixel size, not fullscreen.");
        }
        if effective.is_empty() {
            return Err("A virtual output needs a size.");
        }
    }
    // The refresh is only shown (and only meaningful) while the checkbox is on;
    // a hidden leftover must neither block the save nor be written.
    let refresh = if form.virtual_output {
        match form.virtual_refresh.trim() {
            "" => None,
            text => match text.parse::<f64>() {
                Ok(rate) if rate.is_finite() && rate > 1.0 => Some(rate),
                _ => return Err("Virtual output refresh must be a number above 1."),
            },
        }
    } else {
        None
    };
    // Keep profiles clean: no key when the mode just uses the default.
    mode.virtual_output = if form.virtual_output == default_virtual {
        None
    } else {
        Some(form.virtual_output)
    };
    mode.virtual_refresh = refresh;
    let layout = form.projector.trim();
    mode.projector = (!layout.is_empty() && layout != NO_LAYOUT).then(|| layout.to_string());
    Ok(())
}

/// The mode row's second line: `virtual output · projector: <layout>`.
fn mode_extras(mode: &ModeConfig) -> String {
    let mut parts = Vec::new();
    if mode.virtual_output == Some(true) {
        parts.push("virtual output".to_string());
    }
    if let Some(layout) = mode
        .projector
        .as_deref()
        .map(str::trim)
        .filter(|layout| !layout.is_empty())
    {
        parts.push(format!("projector: {layout}"));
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
    /// Move the game to a headless output exactly the mode size.
    pub virtual_output: bool,
    /// Refresh rate of that headless output; empty = the game monitor's.
    pub virtual_refresh: String,
    /// Projector layout name; empty = no projector in this mode.
    pub projector: String,
}

#[derive(Debug, Clone)]
pub struct ModeRow {
    pub name: String,
    pub size: String,
    pub sensitivity: String,
    pub hotkey: String,
    pub extras: String,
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
}

#[derive(Debug, Clone)]
pub enum Message {
    ModeName(String),
    ModeSize(String),
    ModeSensitivity(String),
    ModeHotkey(String),
    ModeVirtualOutput(bool),
    ModeVirtualRefresh(String),
    ModeProjectorLayout(String),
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
                | Message::ModeVirtualOutput(_)
                | Message::ModeVirtualRefresh(_)
                | Message::ModeProjectorLayout(_)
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

    /// Pick-list entries: the profile's layouts plus "none" and the stored
    /// value, which may no longer exist.
    fn projector_options(&self, profile: Option<&Profile>) -> Vec<String> {
        let mut options: Vec<String> = profile
            .and_then(|profile| profile.projector.as_ref())
            .map(|projector| projector.layouts.keys().cloned().collect())
            .unwrap_or_default();
        options.push(NO_LAYOUT.to_string());
        let current = self.mode_form.projector.trim();
        if !current.is_empty() && !options.iter().any(|option| option == current) {
            options.push(current.to_string());
        }
        options
    }

    fn projector_selection(&self) -> String {
        let current = self.mode_form.projector.trim();
        if current.is_empty() {
            NO_LAYOUT.to_string()
        } else {
            current.to_string()
        }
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
                Task::none()
            }
            Message::ModeVirtualOutput(on) => {
                self.mode_form.virtual_output = on;
                Task::none()
            }
            Message::ModeVirtualRefresh(value) => {
                self.mode_form.virtual_refresh = value;
                Task::none()
            }
            Message::ModeProjectorLayout(value) => {
                self.mode_form.projector = if value == NO_LAYOUT {
                    String::new()
                } else {
                    value
                };
                Task::none()
            }
            Message::ModeEdit(name) => {
                let mode = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.mode_switch.modes.get(&name));
                let default_virtual = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.mode_switch.default.virtual_output)
                    .unwrap_or(false);
                let virtual_output = mode
                    .and_then(|mode| mode.virtual_output)
                    .unwrap_or(default_virtual);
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
                    virtual_output,
                    virtual_refresh: mode
                        .and_then(|mode| mode.virtual_refresh)
                        .map(|rate| rate.to_string())
                        .unwrap_or_default(),
                    projector: mode
                        .and_then(|mode| mode.projector.clone())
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
                let default_size = profile.mode_switch.default.size.clone();
                let default_virtual = profile.mode_switch.default.virtual_output.unwrap_or(false);
                if let Err(message) = apply_mode_form(
                    &self.mode_form,
                    default_size.as_deref(),
                    default_virtual,
                    &mut mode,
                ) {
                    return shared.fail_settings(SettingsTab::Modes, "modes.save", message);
                }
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
            Message::CustomKey(value) => {
                self.custom_form.key = value;
                Task::none()
            }
            Message::CustomAction(action) => {
                self.custom_form.commands.perform(action);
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
                Task::none()
            }
            Message::CustomReset => {
                self.custom_form = CustomBindForm::default();
                Task::none()
            }
            Message::CustomSave => {
                let key = self.custom_form.key.trim().to_string();
                if let Err(err) = hyprmcsr_core::config::validate_bind_spec(&key) {
                    return shared.fail_settings(
                        SettingsTab::Modes,
                        "modes.custom-bind",
                        format!("Invalid hotkey: {err}"),
                    );
                }
                let commands = match commands_from_text(&self.custom_form.commands.text()) {
                    Ok(commands) => commands,
                    Err(message) => {
                        return shared.fail_settings(
                            SettingsTab::Modes,
                            "modes.custom-bind",
                            message,
                        );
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

        let mut extras = column![
            checkbox(self.mode_form.virtual_output)
                .label("Run on a virtual output")
                .on_toggle(Message::ModeVirtualOutput)
        ]
        .spacing(8);
        if self.mode_form.virtual_output {
            extras = extras.push(
                column![
                    t_muted("Virtual output refresh"),
                    text_input(
                        "optional, default = the game monitor's",
                        &self.mode_form.virtual_refresh
                    )
                    .on_input(Message::ModeVirtualRefresh)
                    .width(Length::Fixed(260.0)),
                ]
                .spacing(4),
            );
        }
        extras = extras.push(
            t_muted(
                "On: the game moves to a headless output exactly the mode size, so the projector \
                 can show the whole window (F3 HUD above and below). Needs a pixel size, not \
                 fullscreen. Off: the game stays on its monitor.",
            )
            .size(11),
        );

        let layouts_available = data
            .config
            .as_ref()
            .and_then(|profile| profile.projector.as_ref())
            .is_some_and(|projector| !projector.layouts.is_empty());
        let projector_fields: Element<'_, Message> = if layouts_available {
            column![
                t_muted("Projector layout"),
                pick_list(
                    self.projector_options(data.config.as_ref()),
                    Some(self.projector_selection()),
                    Message::ModeProjectorLayout,
                ),
            ]
            .spacing(4)
            .into()
        } else {
            t_muted(
                "No projector layouts in this profile yet. Define them in the profile JSON \
                 (Advanced tab).",
            )
            .size(11)
            .into()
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
                extras,
                projector_fields,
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
                    delete_button("Remove the binds-toggle hotkey.", Message::ToggleBindRemove,),
                ]
                .spacing(8),
            ]
            .spacing(10),
        );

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
                    tip(
                        button(text("Edit"))
                            .on_press(Message::CustomEdit(key.clone()))
                            .style(style::secondary_button),
                        "Load this custom bind into the form for editing.",
                    ),
                    tip(
                        button(text("Delete"))
                            .on_press(Message::RequestDeleteCustomBind(key.clone()))
                            .style(style::danger_button),
                        "Remove this custom bind after confirmation.",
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

        let custom_form_card = card(
            column![
                text(custom_title).size(17),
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
                .spacing(8),
            ]
            .spacing(10),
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
        Command, ModeConfig, ModeSwitch, Profile, ProjectorConfig, Sensitivity,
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

    fn form() -> ModeForm {
        ModeForm {
            name: "boat".into(),
            size: "384x16384".into(),
            virtual_output: true,
            virtual_refresh: "144".into(),
            projector: "boat-eye".into(),
            ..Default::default()
        }
    }

    fn profile_with_layouts(modes: &[(&str, ModeConfig)]) -> Profile {
        let mut profile = profile_with_modes(modes, &[]);
        profile.projector = Some(ProjectorConfig {
            layouts: BTreeMap::from([("boat-eye".to_string(), Vec::new())]),
            ..Default::default()
        });
        profile
    }

    #[test]
    fn the_form_applies_virtual_output_and_projector() {
        let mut mode = ModeConfig::default();
        apply_mode_form(&form(), None, false, &mut mode).unwrap();
        assert_eq!(mode.virtual_output, Some(true));
        assert_eq!(mode.virtual_refresh, Some(144.0));
        assert_eq!(mode.projector.as_deref(), Some("boat-eye"));
    }

    #[test]
    fn the_default_virtual_output_is_not_repeated() {
        let mut mode = ModeConfig::default();
        apply_mode_form(&ModeForm::default(), None, false, &mut mode).unwrap();
        assert_eq!(mode.virtual_output, None);
        // A mode that turns off a default virtual output is explicit.
        apply_mode_form(&ModeForm::default(), None, true, &mut mode).unwrap();
        assert_eq!(mode.virtual_output, Some(false));
    }

    #[test]
    fn virtual_output_needs_a_pixel_size() {
        let bad = ModeForm {
            virtual_output: true,
            ..Default::default()
        };
        let mut mode = ModeConfig::default();
        let err = apply_mode_form(&bad, Some("fullscreen"), false, &mut mode).unwrap_err();
        assert!(err.contains("fullscreen"), "{err}");
        let err = apply_mode_form(&bad, None, false, &mut mode).unwrap_err();
        assert!(err.contains("size"), "{err}");
        // A pixel size from the default is enough.
        apply_mode_form(&bad, Some("350x750"), false, &mut mode).unwrap();
        assert_eq!(mode.virtual_output, Some(true));
    }

    #[test]
    fn a_hidden_refresh_is_ignored() {
        let mut mode = ModeConfig::default();
        let off = ModeForm {
            virtual_output: false,
            virtual_refresh: "not a number".into(),
            ..Default::default()
        };
        apply_mode_form(&off, None, false, &mut mode).unwrap();
        assert_eq!(mode.virtual_refresh, None);
        // While the checkbox is on, it is validated.
        let bad = ModeForm {
            size: "384x16384".into(),
            virtual_output: true,
            virtual_refresh: "0".into(),
            ..Default::default()
        };
        assert!(apply_mode_form(&bad, None, false, &mut mode).is_err());
    }

    #[test]
    fn no_layout_removes_the_projector_field() {
        let mut mode = ModeConfig {
            projector: Some("old".into()),
            ..Default::default()
        };
        apply_mode_form(&ModeForm::default(), None, false, &mut mode).unwrap();
        assert_eq!(mode.projector, None);
    }

    #[test]
    fn the_projector_pick_list_offers_the_layouts_and_none() {
        let mut tab = Tab::default();
        let profile = profile_with_layouts(&[]);
        assert_eq!(
            tab.projector_options(Some(&profile)),
            vec!["boat-eye".to_string(), NO_LAYOUT.to_string()]
        );
        assert_eq!(tab.projector_selection(), NO_LAYOUT);
        tab.mode_form.projector = "missing".into();
        assert_eq!(
            tab.projector_options(Some(&profile)),
            vec![
                "boat-eye".to_string(),
                NO_LAYOUT.to_string(),
                "missing".to_string()
            ]
        );
        assert_eq!(tab.projector_selection(), "missing");
    }

    #[test]
    fn a_mode_round_trips_the_projector_fields() {
        let mode = ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            virtual_refresh: Some(144.0),
            projector: Some("boat-eye".into()),
            ..Default::default()
        };
        let mut data = Data {
            config: Some(profile_with_layouts(&[("boat", mode)])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        begin_edit(&mut tab, "boat", &mut data, &mut shared);
        assert!(tab.mode_form.virtual_output);
        assert_eq!(tab.mode_form.virtual_refresh, "144");
        assert_eq!(tab.mode_form.projector, "boat-eye");

        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let profile = data.config.as_ref().expect("profile");
        let mode = profile.mode_switch.modes.get("boat").expect("mode");
        assert_eq!(mode.virtual_output, Some(true));
        assert_eq!(mode.virtual_refresh, Some(144.0));
        assert_eq!(mode.projector.as_deref(), Some("boat-eye"));
        assert_eq!(mode_extras(mode), "virtual output · projector: boat-eye");
    }

    #[test]
    fn saving_a_fullscreen_virtual_mode_is_refused() {
        let mut data = Data {
            config: Some(profile_with_layouts(&[])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();
        let _ = tab.update(Message::ModeName("boat".into()), &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeSize("fullscreen".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeVirtualOutput(true), &mut data, &mut shared);
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);
        assert!(
            shared.error_text().contains("virtual output"),
            "{}",
            shared.error_text()
        );
        assert!(
            !data
                .config
                .as_ref()
                .unwrap()
                .mode_switch
                .modes
                .contains_key("boat")
        );
    }

    #[test]
    fn selecting_no_layout_clears_the_field() {
        let mut data = Data {
            config: Some(profile_with_layouts(&[(
                "boat",
                ModeConfig {
                    size: Some("384x16384".into()),
                    projector: Some("boat-eye".into()),
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();
        begin_edit(&mut tab, "boat", &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeProjectorLayout(NO_LAYOUT.to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_form.projector, "");
        let _ = tab.update(Message::ModeSave, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].projector,
            None
        );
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
}
