use iced::widget::{button, column, container, row, text, text_editor};
use iced::{Element, Fill, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::RpcResult;
use crate::settings::{self, Data, Reload};
use crate::style;
use crate::ui::{card, t_muted, t_warn};
use hyprmcsr_core::config::Profile;
use hyprmcsr_core::protocol::Request;

#[derive(Default)]
pub struct Tab;

#[derive(Debug, Clone)]
pub enum Message {
    AdvancedAction(text_editor::Action),
    AdvancedValidate,
    ValidateDone(RpcResult),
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
                    Err(err) => shared.fail(format!("Invalid JSON: {err}")),
                }
            }
            Message::ValidateDone(result) => {
                shared.busy = false;
                match result {
                    Ok(value) => {
                        let valid = value.get("valid").and_then(Value::as_bool).unwrap_or(false);
                        if valid {
                            let warnings = value
                                .get("warnings")
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                })
                                .unwrap_or_default();
                            shared.notice = if warnings.is_empty() {
                                "JSON is valid.".to_string()
                            } else {
                                format!("JSON is valid · {warnings}")
                            };
                            shared.error.clear();
                        } else {
                            let errors = value
                                .get("errors")
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                })
                                .unwrap_or_default();
                            shared.error = format!("Invalid: {errors}");
                        }
                    }
                    Err(err) => shared.error = format!("Validate failed: {err}"),
                }
                Task::none()
            }
            Message::AdvancedSave => match parse_advanced(&data.advanced_json.text()) {
                Ok((value, profile)) => {
                    data.begin_save();
                    data.config = Some(profile);
                    settings::save_config_value(
                        shared,
                        value,
                        "Profile JSON saved.",
                        Reload::Config,
                    )
                }
                Err(err) => shared.fail(format!("Invalid profile JSON: {err}")),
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
    use super::parse_advanced;
    use serde_json::{json, Value};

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
