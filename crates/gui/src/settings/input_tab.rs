use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Fill, Font, Length, Task};

use crate::app::{self, Shared};
use crate::client::{self, CallError};
use crate::settings::{Data, SettingsTab};
use crate::style;
use crate::ui::{card, t_danger, t_muted, t_ok, t_warn};
use hyprmcsr_core::kanata::{self, DEFAULT_TOGGLE_KEY, Remap, Setup};
use hyprmcsr_core::protocol::{
    KanataApplyReport, KanataCheckReport, KanataDisableReport, KanataExportReport,
    KanataStatusReport, Request,
};

const KANATA_DOCS: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/014-kanata.md";
const CONFIG_DOCS: &str = "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/CONFIG.md";

#[derive(Debug, Clone)]
pub struct RemapRow {
    pub label: String,
    pub source: String,
    pub target: String,
}

pub struct Tab {
    pub status: Option<KanataStatusReport>,
    pub toggle_key: String,
    pub remaps: Vec<RemapRow>,
    pub check: Option<KanataCheckReport>,
    pub export_path: String,
    pub export_status: Option<String>,
    pub message: Option<String>,
    pub confirm_disable: bool,
    initialized: bool,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            status: None,
            toggle_key: DEFAULT_TOGGLE_KEY.to_string(),
            remaps: starter_rows(),
            check: None,
            export_path: String::new(),
            export_status: None,
            message: None,
            confirm_disable: false,
            initialized: false,
        }
    }
}

fn starter_rows() -> Vec<RemapRow> {
    rows([
        ("Caps Lock sends Enter", "caps", "ret"),
        ("Left Meta sends 0", "lmet", "0"),
        ("F10 sends F4", "f10", "f4"),
    ])
}

fn guide_rows() -> Vec<RemapRow> {
    rows([
        ("Caps Lock sends Enter", "caps", "ret"),
        ("Left Meta sends 0", "lmet", "0"),
        ("V sends F3", "v", "f3"),
        ("F10 sends F4", "f10", "f4"),
        ("T sends F16", "t", "f16"),
        ("A sends F15", "a", "f15"),
        ("G sends F18", "g", "f18"),
        ("H sends F17", "h", "f17"),
        ("Arrow Up sends F19", "up", "f19"),
        ("Arrow Left sends F14", "left", "f14"),
        ("Arrow Down sends F23", "down", "f23"),
    ])
}

fn rows<const N: usize>(entries: [(&str, &str, &str); N]) -> Vec<RemapRow> {
    entries
        .into_iter()
        .map(|(label, source, target)| RemapRow {
            label: label.to_string(),
            source: source.to_string(),
            target: target.to_string(),
        })
        .collect()
}

#[derive(Debug, Clone)]
pub enum Message {
    ToggleKey(String),
    PhysicalKey(usize, String),
    TargetKey(usize, String),
    AddRemap,
    RemoveRemap(usize),
    ResetStarter,
    LoadGuideExample,
    ClearRemaps,
    Validate,
    Apply,
    RequestDisable,
    CancelDisable,
    ConfirmDisable,
    ExportPath(String),
    Export,
    OpenDocs(String),
    StatusLoaded {
        profile: String,
        result: Result<KanataStatusReport, CallError>,
    },
    CheckLoaded(Result<KanataCheckReport, CallError>),
    Applied(Result<KanataApplyReport, CallError>),
    Disabled(Result<KanataDisableReport, CallError>),
    Exported(Result<KanataExportReport, CallError>),
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::ToggleKey(_)
                | Message::PhysicalKey(..)
                | Message::TargetKey(..)
                | Message::AddRemap
                | Message::RemoveRemap(_)
                | Message::ResetStarter
                | Message::LoadGuideExample
                | Message::ClearRemaps
                | Message::Validate
                | Message::Apply
                | Message::RequestDisable
                | Message::ConfirmDisable
                | Message::ExportPath(_)
                | Message::Export
        )
    }
}

pub fn load_task(profile: &str) -> Task<app::Message> {
    let requested = profile.to_string();
    app::rpc_task(
        Some(requested.clone()),
        Request::KanataStatus {},
        move |result| {
            settings_message(Message::StatusLoaded {
                profile: requested.clone(),
                result,
            })
        },
    )
}

fn settings_message(message: Message) -> app::Message {
    app::Message::Settings(super::Message::InputTab(message))
}

impl Tab {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn setup(&self) -> Setup {
        Setup {
            toggle_key: self.toggle_key.trim().to_string(),
            remaps: self
                .remaps
                .iter()
                .map(|row| Remap {
                    source: row.source.trim().to_string(),
                    target: row.target.trim().to_string(),
                })
                .collect(),
        }
    }

    fn edited(&mut self) {
        self.check = None;
        self.export_status = None;
        self.message = None;
        self.confirm_disable = false;
    }

    pub fn update(
        &mut self,
        message: Message,
        _data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::ToggleKey(value) => {
                self.toggle_key = value;
                self.edited();
                Task::none()
            }
            Message::PhysicalKey(index, value) => {
                if let Some(row) = self.remaps.get_mut(index) {
                    row.source = value;
                    self.edited();
                }
                Task::none()
            }
            Message::TargetKey(index, value) => {
                if let Some(row) = self.remaps.get_mut(index) {
                    row.target = value;
                    self.edited();
                }
                Task::none()
            }
            Message::AddRemap => {
                self.remaps.push(RemapRow {
                    label: "Custom remap".to_string(),
                    source: String::new(),
                    target: String::new(),
                });
                self.edited();
                Task::none()
            }
            Message::RemoveRemap(index) => {
                if index < self.remaps.len() {
                    self.remaps.remove(index);
                    self.edited();
                }
                Task::none()
            }
            Message::ResetStarter => {
                self.remaps = starter_rows();
                self.edited();
                Task::none()
            }
            Message::LoadGuideExample => {
                self.remaps = guide_rows();
                self.edited();
                Task::none()
            }
            Message::ClearRemaps => {
                self.remaps.clear();
                self.edited();
                Task::none()
            }
            Message::Validate => {
                let setup = self.setup();
                if let Err(err) = kanata::validate_setup(&setup) {
                    self.check = None;
                    self.message = Some(err.to_string());
                    return Task::none();
                }
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataValidate { setup },
                    |result| settings_message(Message::CheckLoaded(result)),
                )
            }
            Message::Apply => {
                let setup = self.setup();
                if let Err(err) = kanata::validate_setup(&setup) {
                    self.check = None;
                    self.message = Some(err.to_string());
                    return Task::none();
                }
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataApply { setup },
                    |result| settings_message(Message::Applied(result)),
                )
            }
            Message::RequestDisable => {
                self.confirm_disable = true;
                self.message = None;
                Task::none()
            }
            Message::CancelDisable => {
                self.confirm_disable = false;
                Task::none()
            }
            Message::ConfirmDisable => {
                self.confirm_disable = false;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataDisable {},
                    |result| settings_message(Message::Disabled(result)),
                )
            }
            Message::ExportPath(value) => {
                self.export_path = value;
                self.export_status = None;
                Task::none()
            }
            Message::Export => {
                let setup = self.setup();
                let path = if self.export_path.trim().is_empty() {
                    format!("~/hyprmcsr-{}.kbd", shared.profile)
                } else {
                    self.export_path.trim().to_string()
                };
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataExport {
                        path: path.clone(),
                        setup,
                    },
                    |result| settings_message(Message::Exported(result)),
                )
            }
            Message::OpenDocs(url) => {
                let _ = client::open_url(&url);
                Task::none()
            }
            Message::StatusLoaded { profile, result } => {
                if profile != shared.profile {
                    return Task::none();
                }
                match result {
                    Ok(status) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.status");
                        if !self.initialized {
                            if !status.setup.toggle_key.is_empty() {
                                self.toggle_key = status.setup.toggle_key.clone();
                            }
                            if !status.setup.remaps.is_empty() {
                                self.remaps = status
                                    .setup
                                    .remaps
                                    .iter()
                                    .enumerate()
                                    .map(|(index, remap)| RemapRow {
                                        label: format!("Remap {}", index + 1),
                                        source: remap.source.clone(),
                                        target: remap.target.clone(),
                                    })
                                    .collect();
                            }
                            self.initialized = true;
                        }
                        self.status = Some(status);
                    }
                    Err(err) => {
                        return shared.fail_settings_with(
                            SettingsTab::Input,
                            "input.status",
                            "Could not read the Kanata setup.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::CheckLoaded(result) => {
                shared.busy = false;
                match result {
                    Ok(check) => {
                        self.check = Some(check);
                        self.message = None;
                    }
                    Err(err) => {
                        self.check = None;
                        self.message = Some(err.summary());
                        return shared.fail_settings_with(
                            SettingsTab::Input,
                            "input.validate",
                            "Could not validate the Kanata config.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::Applied(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.apply");
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::SettingsTab(SettingsTab::Input),
                            "input.apply",
                            format!("Kanata setup applied: {}", report.config_path),
                            None,
                        );
                        self.message = None;
                        self.check = None;
                        Task::batch([
                            crate::settings::config_task(&shared.profile),
                            load_task(&shared.profile),
                        ])
                    }
                    Err(err) => {
                        self.message = Some(err.summary());
                        shared.fail_settings_with(
                            SettingsTab::Input,
                            "input.apply",
                            "Could not apply the Kanata setup.",
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::Disabled(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.disable");
                        let detail = match (report.removed, report.config_removed) {
                            (true, true) => {
                                "Removed the start/stop commands and the generated config."
                            }
                            (true, false) => "Removed the start/stop commands.",
                            (false, true) => "Removed the generated config.",
                            (false, false) => "Nothing was managed by hyprmcsr.",
                        };
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::SettingsTab(SettingsTab::Input),
                            "input.disable",
                            detail,
                            None,
                        );
                        self.message = None;
                        self.check = None;
                        self.initialized = false;
                        Task::batch([
                            crate::settings::config_task(&shared.profile),
                            load_task(&shared.profile),
                        ])
                    }
                    Err(err) => {
                        self.message = Some(err.summary());
                        shared.fail_settings_with(
                            SettingsTab::Input,
                            "input.disable",
                            "Could not remove the Kanata setup.",
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::Exported(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.export");
                        self.export_path = report.path.clone();
                        self.export_status = Some(format!("Saved a copy to {}", report.path));
                        self.message = None;
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::SettingsTab(SettingsTab::Input),
                            "input.export",
                            format!("Kanata config exported to {}", report.path),
                            None,
                        );
                    }
                    Err(err) => {
                        self.export_status = None;
                        self.message = Some(err.summary());
                        return shared.fail_settings_with(
                            SettingsTab::Input,
                            "input.export",
                            "Could not export the Kanata config.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
        }
    }

    pub fn view(&self, _data: &Data, shared: &Shared) -> Element<'_, Message> {
        let status = self.status.as_ref();
        let available = status.map(|status| status.available).unwrap_or(false);
        let applied = status.map(|status| status.applied).unwrap_or(false);
        let config_path = status
            .map(|status| status.config_path.clone())
            .unwrap_or_else(|| "loading…".to_string());
        let install_hint = status
            .map(|status| status.install_hint.clone())
            .unwrap_or_default();
        let permission_hint = status
            .map(|status| status.permission_hint.clone())
            .unwrap_or_default();
        let warnings = status
            .map(|status| status.warnings.clone())
            .unwrap_or_default();

        let availability: Element<Message> = if available {
            t_ok("Kanata found on PATH.").size(13).into()
        } else {
            t_warn("Kanata is not installed or not on PATH.")
                .size(13)
                .into()
        };
        let setup_state: Element<Message> = if applied {
            t_ok("Managed by hyprmcsr: starts and stops with the session.")
                .size(12)
                .into()
        } else {
            t_muted("Not applied yet; Kanata is not started by this profile.")
                .size(12)
                .into()
        };

        let mut intro = column![
            text("Input remapping with Kanata").size(20),
            t_muted(
                "Kanata remaps keys before Minecraft sees them. This screen writes a per-profile \
                 Kanata config and starts it with the session. It does not modify your global \
                 ~/.config/kanata/kanata.kbd.",
            )
            .size(12),
            row![availability, space::horizontal(), setup_state].spacing(10),
            t_muted(format!("Config file: {config_path}")).size(11),
        ]
        .spacing(8);
        if !available {
            intro = intro.push(t_warn(install_hint).size(12));
        }
        intro = intro.push(t_muted(permission_hint).size(11));
        for warning in warnings {
            intro = intro.push(t_warn(warning).size(12));
        }
        intro = intro.push(
            row![
                button(text("Open Kanata guide"))
                    .on_press(Message::OpenDocs(KANATA_DOCS.to_string()))
                    .style(style::secondary_button),
                button(text("Open configuration reference"))
                    .on_press(Message::OpenDocs(CONFIG_DOCS.to_string()))
                    .style(style::secondary_button),
            ]
            .spacing(8),
        );
        let intro_card = card(intro);

        let mut rows = column![].spacing(10);
        for (index, remap) in self.remaps.iter().enumerate() {
            rows = rows.push(
                row![
                    column![
                        text(remap.label.clone()).size(14),
                        row![
                            column![
                                t_muted("Physical (trigger) key"),
                                text_input("e.g. caps", &remap.source)
                                    .on_input(move |value| Message::PhysicalKey(index, value)),
                            ]
                            .spacing(4)
                            .width(Fill),
                            column![
                                t_muted("Key to send"),
                                text_input("e.g. ret", &remap.target)
                                    .on_input(move |value| Message::TargetKey(index, value)),
                            ]
                            .spacing(4)
                            .width(Fill),
                        ]
                        .spacing(10),
                    ]
                    .spacing(6)
                    .width(Fill),
                    button(text("Remove"))
                        .on_press(Message::RemoveRemap(index))
                        .style(style::danger_button),
                ]
                .spacing(10)
                .align_y(Alignment::End),
            );
        }
        if self.remaps.is_empty() {
            rows = rows.push(t_muted("No remaps yet. Add one or load the starter list."));
        }
        let list_card = card(
            column![
                text("Remap list").size(17),
                t_muted(
                    "The default layer is active at startup. Press the toggle key to switch to \
                     the remap layer and back; remaps apply only while the remap layer is on. \
                     The starter list is low-risk, and every default stays visible and editable.",
                )
                .size(12),
                row![
                    column![
                        t_muted("Toggle key (always present)"),
                        text_input("e.g. f8", &self.toggle_key).on_input(Message::ToggleKey),
                    ]
                    .spacing(4)
                    .width(Length::Fixed(220.0)),
                    t_muted(
                        "This key is always part of the generated config and must differ from \
                         every trigger key.",
                    )
                    .size(11),
                ]
                .spacing(12)
                .align_y(Alignment::End),
                rows,
                row![
                    button(text("Add remap"))
                        .on_press(Message::AddRemap)
                        .style(style::secondary_button),
                    button(text("Reset low-risk starter list"))
                        .on_press(Message::ResetStarter)
                        .style(style::secondary_button),
                ]
                .spacing(8),
                row![
                    button(text("Load full guide example"))
                        .on_press(Message::LoadGuideExample)
                        .style(style::secondary_button),
                    button(text("Clear list"))
                        .on_press(Message::ClearRemaps)
                        .style(style::danger_button),
                ]
                .spacing(8),
                t_muted(
                    "Use Kanata key names such as caps, ret, spc, lsft, f3, up, left, S-1 or C-c. \
                     See the Kanata guide for the full list.",
                )
                .size(11),
            ]
            .spacing(12),
        );

        let setup = self.setup();
        let preview = kanata::render(&setup);
        let mut preview_card = column![text("Generated config preview").size(17)].spacing(10);
        match preview {
            Ok(config) => {
                preview_card = preview_card.push(
                    container(
                        scrollable(text(config).font(Font::MONOSPACE).size(11).width(Fill))
                            .height(Length::Fixed(240.0)),
                    )
                    .padding(10)
                    .width(Fill)
                    .style(style::inset),
                );
            }
            Err(err) => {
                preview_card = preview_card.push(t_danger(err.to_string()).size(12));
            }
        }
        if let Some(check) = &self.check {
            let (style_fn, label): (fn(&iced::Theme) -> iced::widget::container::Style, String) =
                if check.valid {
                    (style::banner_notice, check.output.clone())
                } else {
                    (style::banner_error, check.output.clone())
                };
            preview_card = preview_card.push(
                container(text(label).size(11))
                    .padding(10)
                    .width(Fill)
                    .style(style_fn),
            );
        }
        if let Some(message) = &self.message {
            preview_card = preview_card.push(t_danger(message.clone()).size(12));
        }
        preview_card = preview_card.push(
            row![
                button(text("Validate config"))
                    .on_press(Message::Validate)
                    .style(style::secondary_button),
                button(text("Apply to this profile"))
                    .on_press(Message::Apply)
                    .style(style::primary_button),
                button(text("Disable and remove"))
                    .on_press(Message::RequestDisable)
                    .style(style::danger_button),
            ]
            .spacing(8),
        );
        if self.confirm_disable {
            preview_card = preview_card.push(
                container(
                    column![
                        t_warn(
                            "Remove the Kanata start/stop commands and delete the generated config? \
                             Other onStart/onDestroy commands are kept.",
                        )
                        .size(12),
                        row![
                            button(text("Confirm disable and remove"))
                                .on_press(Message::ConfirmDisable)
                                .style(style::danger_button),
                            button(text("Cancel"))
                                .on_press(Message::CancelDisable)
                                .style(style::secondary_button),
                        ]
                        .spacing(8),
                    ]
                    .spacing(8),
                )
                .padding(10)
                .width(Fill)
                .style(style::banner_lock),
            );
        }
        let preview_card = card(preview_card);

        let export_default = format!("~/hyprmcsr-{}.kbd", shared.profile);
        let mut export_card = column![
            text("Export").size(17),
            t_muted(
                "Save a copy of the generated config. Export refuses to overwrite an existing file.",
            )
            .size(12),
            row![
                text_input(&export_default, &self.export_path)
                    .on_input(Message::ExportPath)
                    .width(Fill),
                button(text("Export a copy"))
                    .on_press(Message::Export)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        ]
        .spacing(10);
        if let Some(status) = &self.export_status {
            export_card = export_card.push(t_ok(status.clone()).size(12));
        }
        let export_card = card(export_card);

        column![intro_card, list_card, preview_card, export_card]
            .spacing(14)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Tab};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::kanata::Setup;
    use hyprmcsr_core::protocol::KanataStatusReport;

    fn status_with(setup: Setup) -> KanataStatusReport {
        KanataStatusReport {
            available: true,
            setup,
            ..KanataStatusReport::default()
        }
    }

    #[test]
    fn first_status_load_uses_managed_remaps() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Ok(status_with(Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "esc".to_string(),
                    }],
                })),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.toggle_key, "f8");
        assert_eq!(tab.remaps.len(), 1);
        assert_eq!(tab.remaps[0].source, "caps");
        assert_eq!(tab.remaps[0].target, "esc");
    }

    #[test]
    fn reset_restores_the_visible_starter_list() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        assert!(tab.remaps.is_empty());
        let _ = tab.update(Message::ResetStarter, &mut data, &mut shared);
        assert!(tab.remaps.iter().any(|row| row.source == "caps"));
    }

    #[test]
    fn validation_failure_is_shown_inline() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        let _ = tab.update(Message::Validate, &mut data, &mut shared);
        assert!(tab.message.is_some());
        assert!(tab.check.is_none());
    }
}
