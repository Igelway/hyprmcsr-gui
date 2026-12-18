use iced::widget::{button, column, container, row, rule, text, text_editor, text_input};
use iced::{Alignment, Element, Fill, Font, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::notice::{Level, Origin, Place};
use crate::settings::{self, Data, Reload, SettingsTab, json_editor};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_muted, t_warn, tip};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::{Request, ValidateReport};

#[derive(Default)]
pub struct Tab {
    pub expanded: bool,
    pub new_on_destroy: String,
    pub editing_on_destroy: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Message {
    AdvancedAction(text_editor::Action),
    AdvancedValidate,
    ValidateDone(Result<ValidateReport, CallError>),
    AdvancedSave,
    AdvancedReload,
    AdvancedExpand,
    OnDestroyInput(String),
    OnDestroyAdd,
    OnDestroyEdit(usize),
    OnDestroyCancel,
    OnDestroyRemove(usize),
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::AdvancedAction(_)
                | Message::AdvancedSave
                | Message::OnDestroyAdd
                | Message::OnDestroyEdit(_)
                | Message::OnDestroyRemove(_)
        )
    }
}

impl Tab {
    pub fn reset(&mut self) {
        self.editing_on_destroy = None;
        self.new_on_destroy.clear();
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::AdvancedExpand => {
                self.expanded = !self.expanded;
                Task::none()
            }
            Message::AdvancedAction(action) => {
                data.advanced_json.perform(action);
                Task::none()
            }
            Message::AdvancedValidate => {
                match serde_json::from_str::<Value>(&data.advanced_json.text()) {
                    Ok(value) => {
                        shared.busy = true;
                        app::rpc_task(
                            Some(shared.profile.clone()),
                            Request::ConfigValidateValue { value },
                            |result| {
                                app::Message::Settings(super::Message::AdvancedTab(
                                    Message::ValidateDone(result),
                                ))
                            },
                        )
                    }
                    Err(err) => shared.fail_settings(
                        SettingsTab::Advanced,
                        "advanced.validate",
                        format!("Invalid JSON: {err}"),
                    ),
                }
            }
            Message::ValidateDone(result) => {
                shared.busy = false;
                shared.resolve(Origin::Settings, "advanced.validate");
                match result {
                    Ok(report) if report.valid => {
                        let warnings = report.warnings.join(" · ");
                        shared.notify(
                            if warnings.is_empty() {
                                Level::Success
                            } else {
                                Level::Warning
                            },
                            Origin::Settings,
                            Place::SettingsTab(SettingsTab::Advanced),
                            "advanced.validate",
                            if warnings.is_empty() {
                                "JSON is valid.".to_string()
                            } else {
                                format!("JSON is valid · {warnings}")
                            },
                            None,
                        );
                        Task::none()
                    }
                    Ok(report) => shared.fail_settings(
                        SettingsTab::Advanced,
                        "advanced.validate",
                        format!("Invalid: {}", report.errors.join(" · ")),
                    ),
                    Err(err) => shared.fail_settings_with(
                        SettingsTab::Advanced,
                        "advanced.validate",
                        "Validate failed.",
                        Some(err.details()),
                    ),
                }
            }
            Message::AdvancedSave => match parse_advanced(&data.advanced_json.text()) {
                Ok((value, profile)) => {
                    data.begin_save();
                    data.config = Some(profile);
                    settings::save_config_value(
                        shared,
                        value,
                        "Profile JSON saved.",
                        "advanced.save",
                        SettingsTab::Advanced,
                        Reload::Config,
                    )
                }
                Err(err) => shared.fail_settings(
                    SettingsTab::Advanced,
                    "advanced.save",
                    format!("Invalid profile JSON: {err}"),
                ),
            },
            Message::AdvancedReload => {
                data.sync_advanced();
                settings::config_task(&shared.profile)
            }
            Message::OnDestroyInput(value) => {
                self.new_on_destroy = value;
                Task::none()
            }
            Message::OnDestroyAdd => {
                let command = self.new_on_destroy.trim().to_string();
                if command.is_empty() {
                    return Task::none();
                }
                let editing = self.editing_on_destroy;
                let editing_valid = editing.is_none_or(|index| {
                    data.config
                        .as_ref()
                        .is_some_and(|profile| index < profile.on_destroy.len())
                });
                if !editing_valid {
                    self.editing_on_destroy = None;
                    self.new_on_destroy.clear();
                    return Task::none();
                }
                data.begin_save();
                let Some(profile) = data.config.as_mut() else {
                    data.clear_save();
                    return Task::none();
                };
                let (label, action) = match editing {
                    Some(index) => {
                        match &mut profile.on_destroy[index] {
                            hyprmcsr_core::config::Command::Simple(text) => *text = command,
                            hyprmcsr_core::config::Command::Conditional(existing) => {
                                existing.exec = command;
                            }
                        }
                        ("Session-end command updated.", "advanced.on-destroy-edit")
                    }
                    None => {
                        profile
                            .on_destroy
                            .push(hyprmcsr_core::config::Command::Simple(command));
                        ("Session-end command added.", "advanced.on-destroy-add")
                    }
                };
                self.editing_on_destroy = None;
                self.new_on_destroy.clear();
                save_on_destroy(data, shared, label, action)
            }
            Message::OnDestroyEdit(index) => {
                let command = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.on_destroy.get(index))
                    .map(|command| command.exec().to_string());
                let Some(command) = command else {
                    return Task::none();
                };
                self.editing_on_destroy = Some(index);
                self.new_on_destroy = command;
                Task::none()
            }
            Message::OnDestroyCancel => {
                self.editing_on_destroy = None;
                self.new_on_destroy.clear();
                Task::none()
            }
            Message::OnDestroyRemove(index) => {
                let valid = data
                    .config
                    .as_ref()
                    .map(|profile| index < profile.on_destroy.len())
                    .unwrap_or(false);
                if !valid {
                    return Task::none();
                }
                data.begin_save();
                if let Some(profile) = data.config.as_mut() {
                    profile.on_destroy.remove(index);
                }
                match self.editing_on_destroy {
                    Some(editing) if editing == index => {
                        self.editing_on_destroy = None;
                        self.new_on_destroy.clear();
                    }
                    Some(editing) if editing > index => {
                        self.editing_on_destroy = Some(editing - 1);
                    }
                    _ => {}
                }
                save_on_destroy(
                    data,
                    shared,
                    "Session-end command removed.",
                    "advanced.on-destroy-remove",
                )
            }
        }
    }

    pub fn view<'a>(&'a self, data: &'a Data, _shared: &Shared) -> Element<'a, Message> {
        let hint =
            "All fields including unknown keys. Validated before writing and replaced atomically.";
        let actions = row![
            tip(
                button(text("Validate"))
                    .on_press(Message::AdvancedValidate)
                    .style(style::secondary_button),
                "Validate the JSON against the profile schema without saving.",
            ),
            tip(
                button(text("Save JSON"))
                    .on_press(Message::AdvancedSave)
                    .style(style::primary_button),
                "Validate and write the full profile JSON.",
            ),
            tip(
                button(text("Reload"))
                    .on_press(Message::AdvancedReload)
                    .style(style::secondary_button),
                "Discard editor changes and reload the profile from disk.",
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let warnings = warnings_banner(&data.warnings);

        if self.expanded {
            return column![
                json_editor::expanded(
                    "Full profile JSON",
                    "Expanded editor. Validated before writing and replaced atomically.",
                    &data.advanced_json,
                    Message::AdvancedAction,
                    warnings,
                    actions.into(),
                    Message::AdvancedExpand,
                ),
                self.on_destroy_card(data),
            ]
            .spacing(14)
            .into();
        }

        let mut content = column![
            row![
                column![text("Full profile JSON").size(17), t_muted(hint).size(12),]
                    .spacing(3)
                    .width(Fill),
                json_editor::expand_button(Message::AdvancedExpand),
            ]
            .spacing(12)
            .width(Fill)
            .align_y(Alignment::Center),
        ]
        .spacing(10);

        if let Some(warnings) = warnings {
            content = content.push(warnings);
        }

        content = content.push(
            text_editor(&data.advanced_json)
                .on_action(Message::AdvancedAction)
                .height(Length::Fixed(360.0))
                .padding(8),
        );
        content = content.push(actions);
        column![card(content), self.on_destroy_card(data)]
            .spacing(14)
            .into()
    }

    /// Structured editor for the profile's `onDestroy` list, kept at the very
    /// bottom of the Advanced tab. Programs and Kanata also append managed
    /// stop commands here, so the list shows every entry.
    fn on_destroy_card<'a>(&self, data: &'a Data) -> Element<'a, Message> {
        let commands = data
            .config
            .as_ref()
            .map(|profile| profile.on_destroy.as_slice())
            .unwrap_or(&[]);
        let mut list = column![].spacing(6);
        if commands.is_empty() {
            list = list.push(t_muted("No commands run when the session ends yet.").size(11));
        }
        for (index, command) in commands.iter().enumerate() {
            list = list.push(
                row![
                    text(command.exec().to_string())
                        .font(Font::MONOSPACE)
                        .size(11)
                        .width(Fill),
                    edit_button(
                        "Load this command into the input for editing.",
                        Message::OnDestroyEdit(index),
                    ),
                    delete_button(
                        "Remove this command from onDestroy.",
                        Message::OnDestroyRemove(index)
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        card(
            column![
                text("Session end commands (onDestroy)").size(17),
                t_muted(
                    "Run when the session stops. Programs and Kanata add managed stop commands \
                     here as well.",
                )
                .size(12),
                list,
                rule::horizontal(1),
                row![
                    text_input("Command to run when the session ends", &self.new_on_destroy)
                        .on_input(Message::OnDestroyInput)
                        .width(Fill),
                    tip(
                        button(text(if self.editing_on_destroy.is_some() {
                            "Update"
                        } else {
                            "Add"
                        }))
                        .on_press(Message::OnDestroyAdd)
                        .style(style::primary_button),
                        if self.editing_on_destroy.is_some() {
                            "Replace the selected command in the profile's onDestroy list."
                        } else {
                            "Append a command to the profile's onDestroy list."
                        },
                    ),
                    if self.editing_on_destroy.is_some() {
                        tip(
                            button(text("Cancel"))
                                .on_press(Message::OnDestroyCancel)
                                .style(style::secondary_button),
                            "Stop editing and clear the input.",
                        )
                    } else {
                        button(text("Cancel")).style(style::secondary_button).into()
                    },
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(12),
        )
    }
}

fn save_on_destroy(
    data: &mut Data,
    shared: &mut Shared,
    label: &str,
    action: &str,
) -> Task<app::Message> {
    let Some(profile) = data.config.as_ref() else {
        return Task::none();
    };
    let Ok(value) = serde_json::to_value(profile) else {
        return Task::none();
    };
    settings::save_config_value(
        shared,
        value,
        label,
        action,
        SettingsTab::Advanced,
        Reload::Config,
    )
}

fn warnings_banner<'a>(warnings: &'a [String]) -> Option<Element<'a, Message>> {
    if warnings.is_empty() {
        return None;
    }
    let mut content = column![t_warn("Warnings").size(13)].spacing(3);
    for warning in warnings {
        content = content.push(t_warn(warning.clone()).size(11));
    }
    Some(
        container(content)
            .padding(10)
            .width(Fill)
            .style(style::banner_lock)
            .into(),
    )
}

/// Parses the editor once into the raw JSON that is written and a typed
/// `Profile` used for the in-memory GUI state. The raw value is what gets sent,
/// so `null` values and empty arrays the typed profile cannot represent survive.
fn parse_advanced(text: &str) -> Result<(Value, Profile), serde_json::Error> {
    let value = serde_json::from_str::<Value>(text)?;
    let profile = serde_json::from_value::<Profile>(value.clone())?;
    Ok((value, profile))
}

#[cfg(test)]
mod tests {
    use super::{Message, Tab, parse_advanced};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::Profile;
    use hyprmcsr_core::protocol::ValidateReport;
    use iced::widget::text_editor;
    use serde_json::{Value, json};

    #[test]
    fn typed_validate_report_updates_notice_and_error() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::ValidateDone(Ok(ValidateReport {
                valid: true,
                warnings: vec!["careful".to_string()],
                errors: Vec::new(),
            })),
            &mut data,
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(
            shared.notice_text().contains("careful"),
            "{}",
            shared.notice_text()
        );

        let _ = tab.update(
            Message::ValidateDone(Ok(ValidateReport {
                valid: false,
                warnings: Vec::new(),
                errors: vec!["broken".to_string()],
            })),
            &mut data,
            &mut shared,
        );
        assert!(
            shared.error_text().contains("broken"),
            "{}",
            shared.error_text()
        );
    }

    #[test]
    fn expanded_editor_preserves_unsaved_content() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        data.advanced_json = text_editor::Content::with_text(r#"{"downloadRoot": "/tmp/unsaved"}"#);
        let unsaved = data.advanced_json.text();

        let _ = tab.update(Message::AdvancedExpand, &mut data, &mut shared);
        assert!(tab.expanded);
        assert_eq!(data.advanced_json.text(), unsaved);

        let _ = tab.update(Message::AdvancedExpand, &mut data, &mut shared);
        assert!(!tab.expanded);
        assert_eq!(data.advanced_json.text(), unsaved);
    }

    #[test]
    fn advanced_payload_keeps_nulls_and_empty_arrays() {
        let text = r#"{
            "downloadRoot": "/tmp/x",
            "onStart": [],
            "monitors": null
        }"#;

        let (value, profile) = parse_advanced(text).expect("decode profile");

        assert_eq!(value["downloadRoot"], json!("/tmp/x"));
        assert_eq!(value["onStart"], json!([]));
        assert_eq!(value["monitors"], Value::Null);
        assert_eq!(profile.download_root.as_deref(), Some("/tmp/x"));
    }

    #[test]
    fn advanced_payload_rejects_non_profile_json() {
        assert!(parse_advanced(r#"{"onStart": "not-a-list"}"#).is_err());
    }

    #[test]
    fn adds_and_removes_on_destroy_commands() {
        let mut tab = Tab::default();
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::OnDestroyInput("echo bye".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OnDestroyAdd, &mut data, &mut shared);

        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.on_destroy.len(), 1);
        assert_eq!(profile.on_destroy[0].exec(), "echo bye");
        assert!(tab.new_on_destroy.is_empty());

        let _ = tab.update(Message::OnDestroyRemove(0), &mut data, &mut shared);
        assert!(data.config.as_ref().expect("profile").on_destroy.is_empty());
    }

    #[test]
    fn edits_an_on_destroy_command() {
        let mut tab = Tab::default();
        let profile: Profile = serde_json::from_value(json!({
            "onDestroy": ["echo old"]
        }))
        .expect("profile");
        let mut data = Data {
            config: Some(profile),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::OnDestroyEdit(0), &mut data, &mut shared);
        assert_eq!(tab.editing_on_destroy, Some(0));
        assert_eq!(tab.new_on_destroy, "echo old");

        let _ = tab.update(
            Message::OnDestroyInput("echo new".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OnDestroyAdd, &mut data, &mut shared);

        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.on_destroy.len(), 1);
        assert_eq!(profile.on_destroy[0].exec(), "echo new");
        assert_eq!(tab.editing_on_destroy, None);
        assert!(tab.new_on_destroy.is_empty());
    }

    #[test]
    fn editing_a_conditional_command_preserves_its_condition() {
        let mut tab = Tab::default();
        let profile: Profile = serde_json::from_value(json!({
            "onDestroy": [{"if": "test -f marker", "exec": "old"}]
        }))
        .expect("profile");
        let mut data = Data {
            config: Some(profile),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::OnDestroyEdit(0), &mut data, &mut shared);
        let _ = tab.update(
            Message::OnDestroyInput("new".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OnDestroyAdd, &mut data, &mut shared);

        let command = &data.config.as_ref().expect("profile").on_destroy[0];
        assert_eq!(command.exec(), "new");
        assert_eq!(command.condition(), Some("test -f marker"));
    }

    #[test]
    fn cancelling_an_edit_leaves_the_command_unchanged() {
        let mut tab = Tab::default();
        let profile: Profile = serde_json::from_value(json!({
            "onDestroy": ["keep me"]
        }))
        .expect("profile");
        let mut data = Data {
            config: Some(profile),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::OnDestroyEdit(0), &mut data, &mut shared);
        let _ = tab.update(
            Message::OnDestroyInput("discard me".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OnDestroyCancel, &mut data, &mut shared);

        assert_eq!(tab.editing_on_destroy, None);
        assert!(tab.new_on_destroy.is_empty());
        assert_eq!(
            data.config.as_ref().expect("profile").on_destroy[0].exec(),
            "keep me"
        );
    }

    #[test]
    fn removing_an_earlier_command_keeps_the_edit_index_valid() {
        let mut tab = Tab::default();
        let profile: Profile = serde_json::from_value(json!({
            "onDestroy": ["a", "b", "c"]
        }))
        .expect("profile");
        let mut data = Data {
            config: Some(profile),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::OnDestroyEdit(2), &mut data, &mut shared);
        let _ = tab.update(Message::OnDestroyRemove(0), &mut data, &mut shared);
        assert_eq!(tab.editing_on_destroy, Some(1));
        assert_eq!(tab.new_on_destroy, "c");

        let _ = tab.update(
            Message::OnDestroyInput("updated c".to_string()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OnDestroyAdd, &mut data, &mut shared);

        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.on_destroy.len(), 2);
        assert_eq!(profile.on_destroy[0].exec(), "b");
        assert_eq!(profile.on_destroy[1].exec(), "updated c");
    }
}
