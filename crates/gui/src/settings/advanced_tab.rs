use iced::widget::{button, column, container, row, text, text_editor};
use iced::{Element, Fill, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::notice::{Level, Origin, Place};
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, t_muted, t_warn};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::{Request, ValidateReport};

#[derive(Default)]
pub struct Tab;

#[derive(Debug, Clone)]
pub enum Message {
    AdvancedAction(text_editor::Action),
    AdvancedValidate,
    ValidateDone(Result<ValidateReport, CallError>),
    AdvancedSave,
    AdvancedReload,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(self, Message::AdvancedAction(_) | Message::AdvancedSave)
    }
}

impl Tab {
    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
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
        }
    }

    pub fn view<'a>(&'a self, data: &'a Data, _shared: &Shared) -> Element<'a, Message> {
        let mut content = column![
            text("Full profile JSON").size(17),
            t_muted(
                "All fields including unknown keys. Validated before writing and replaced atomically.",
            )
            .size(12),
        ]
        .spacing(10);

        if !data.warnings.is_empty() {
            let mut warnings = column![t_warn("Warnings").size(13)].spacing(3);
            for warning in &data.warnings {
                warnings = warnings.push(t_warn(warning.clone()).size(11));
            }
            content = content.push(
                container(warnings)
                    .padding(10)
                    .width(Fill)
                    .style(style::banner_lock),
            );
        }

        content = content.push(
            text_editor(&data.advanced_json)
                .on_action(Message::AdvancedAction)
                .height(Length::Fixed(360.0))
                .padding(8),
        );
        content = content.push(
            row![
                button(text("Validate"))
                    .on_press(Message::AdvancedValidate)
                    .style(style::secondary_button),
                button(text("Save JSON"))
                    .on_press(Message::AdvancedSave)
                    .style(style::primary_button),
                button(text("Reload"))
                    .on_press(Message::AdvancedReload)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        );
        card(content)
    }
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
    use hyprmcsr_core::protocol::ValidateReport;
    use serde_json::{Value, json};

    #[test]
    fn typed_validate_report_updates_notice_and_error() {
        let mut tab = Tab;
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
}
