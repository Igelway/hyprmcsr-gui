use std::fmt;

use iced::widget::{button, column, container, pick_list, row, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Length, Task};

use crate::app::{self, Shared};
use crate::quick_launch::QuickLaunchBar;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, t_danger, t_muted, t_ok, t_warn, tip};
use hyprmcsr_core::config::{
    Profile, WorldCleanup, parse_world_cleanup_keep, world_cleanup_from_form,
};
use hyprmcsr_core::protocol::{AudioStatusReport, LogTailReport, Request, VersionReport};

pub(crate) const DEFAULT_WORLD_REGEX: &str = "^Random Speedrun ";
pub(crate) const DEFAULT_WORLD_KEEP: &str = "50";

#[derive(Debug, Clone, PartialEq, Eq)]
struct SinkOption {
    name: String,
    is_default: bool,
}

impl fmt::Display for SinkOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if self.is_default {
            f.write_str(" (current default)")?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Tab {
    pub audio: Option<AudioStatusReport>,
    pub version: Option<VersionReport>,
    pub log: String,
    pub audio_target: String,
    pub world_regex: String,
    pub world_keep: String,
    pub world_cleanup_enabled: bool,
    pub world_error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    SetFloatWindow(bool),
    SetStopDaemonOnExit(bool),
    SetCompactMainWindow(bool),
    SetQuickLaunchBar(QuickLaunchBar),
    AudioTarget(String),
    AudioEnable,
    AudioDisable,
    WorldCleanupEnabled(bool),
    WorldRegex(String),
    WorldKeep(String),
    WorldCleanupSave,
    RequestDeleteWorlds,
    ConfirmDeleteWorlds,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::WorldCleanupEnabled(_)
                | Message::WorldRegex(_)
                | Message::WorldKeep(_)
                | Message::WorldCleanupSave
                | Message::RequestDeleteWorlds
                | Message::ConfirmDeleteWorlds
        )
    }
}

impl Tab {
    pub fn load_audio(&mut self, status: AudioStatusReport) {
        if let Some(target) = status.target.as_deref() {
            if self.audio_target.is_empty() {
                self.audio_target = target.to_string();
            }
        }
        self.audio = Some(status);
    }

    pub fn load_log(&mut self, report: &LogTailReport) {
        self.log = report.lines.join("\n");
    }

    fn sink_options(&self) -> Vec<SinkOption> {
        let mut options = Vec::new();
        let default_sink = self
            .audio
            .as_ref()
            .and_then(|audio| audio.default_sink.as_deref())
            .map(str::trim)
            .filter(|sink| !sink.is_empty());
        if let Some(audio) = &self.audio {
            for sink in audio.sinks.iter().map(String::as_str).chain(default_sink) {
                let sink = sink.trim();
                if sink.is_empty()
                    || options
                        .iter()
                        .any(|option: &SinkOption| option.name == sink)
                {
                    continue;
                }
                options.push(SinkOption {
                    name: sink.to_string(),
                    is_default: default_sink == Some(sink),
                });
            }
        }
        let current = self.audio_target.trim();
        if !current.is_empty() && !options.iter().any(|option| option.name == current) {
            options.push(SinkOption {
                name: current.to_string(),
                is_default: default_sink == Some(current),
            });
        }
        options
    }

    fn validated_world_cleanup(&mut self) -> Option<WorldCleanup> {
        match world_cleanup_from_form(
            self.world_cleanup_enabled,
            &self.world_regex,
            &self.world_keep,
        ) {
            Ok(cleanup) => {
                self.world_error = None;
                Some(cleanup)
            }
            Err(err) => {
                self.world_error = Some(err.to_string());
                None
            }
        }
    }

    fn world_delete_request(&mut self) -> Option<Request> {
        let cleanup = self.validated_world_cleanup()?;
        Some(Request::WorldsDelete {
            regex: cleanup.regex().to_string(),
            keep: cleanup.keep(),
            minecraft_root: None,
        })
    }

    fn keep_zero_warning(&self) -> Option<&'static str> {
        parse_world_cleanup_keep(&self.world_keep)
            .ok()
            .filter(|keep| *keep == 0)
            .map(|_| "Keep is 0: all matching worlds will be deleted.")
    }

    pub fn sync_world_cleanup(&mut self, config: &Option<Profile>) {
        self.world_error = None;
        let Some(profile) = config else {
            return;
        };
        match profile.effective_world_cleanup() {
            Some(cleanup) => {
                self.world_cleanup_enabled = cleanup.enabled();
                self.world_regex = cleanup.regex().to_string();
                self.world_keep = cleanup.keep().to_string();
            }
            None => {
                self.world_cleanup_enabled = false;
                self.world_regex = DEFAULT_WORLD_REGEX.to_string();
                self.world_keep = DEFAULT_WORLD_KEEP.to_string();
            }
        }
    }

    pub fn has_unsaved_changes(&self, data: &Data) -> bool {
        self.audio_target_dirty() || self.world_cleanup_dirty(data)
    }

    pub fn audio_target_dirty(&self) -> bool {
        let saved = self
            .audio
            .as_ref()
            .and_then(|status| status.target.as_deref())
            .unwrap_or("");
        self.audio_target.trim() != saved.trim()
    }

    pub fn world_cleanup_dirty(&self, data: &Data) -> bool {
        let Some(profile) = data.config.as_ref() else {
            return false;
        };
        let Some(cleanup) = profile.effective_world_cleanup() else {
            if self.world_cleanup_enabled {
                return true;
            }
            // An empty field is still the untouched default for a profile
            // without a cleanup block.
            let regex_default =
                self.world_regex.is_empty() || self.world_regex == DEFAULT_WORLD_REGEX;
            let keep_default = self.world_keep.is_empty() || self.world_keep == DEFAULT_WORLD_KEEP;
            return !regex_default || !keep_default;
        };
        self.world_cleanup_enabled != cleanup.enabled()
            || self.world_regex != cleanup.regex()
            || self.world_keep != cleanup.keep().to_string()
    }

    pub fn discard(&mut self, data: &Data) {
        self.sync_world_cleanup(&data.config);
        self.audio_target = self
            .audio
            .as_ref()
            .and_then(|status| status.target.clone())
            .unwrap_or_default();
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::SetFloatWindow(value) => Task::done(app::Message::SetFloatWindow(value)),
            Message::SetStopDaemonOnExit(value) => {
                Task::done(app::Message::SetStopDaemonOnExit(value))
            }
            Message::SetCompactMainWindow(value) => {
                Task::done(app::Message::SetCompactMainWindow(value))
            }
            Message::SetQuickLaunchBar(state) => Task::done(app::Message::SetQuickLaunchBar(state)),
            Message::AudioTarget(value) => {
                self.audio_target = value;
                Task::none()
            }
            Message::AudioEnable => {
                let target = self.audio_target.trim().to_string();
                let target = if target.is_empty() {
                    None
                } else {
                    Some(target)
                };
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::AudioEnable { target },
                    |result| {
                        settings::done_message(
                            "Audio splitter enabled.",
                            "system.audio",
                            SettingsTab::System,
                            Reload::Audio,
                            result,
                        )
                    },
                )
            }
            Message::AudioDisable => {
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::AudioDisable {},
                    |result| {
                        settings::done_message(
                            "Audio splitter disabled.",
                            "system.audio",
                            SettingsTab::System,
                            Reload::Audio,
                            result,
                        )
                    },
                )
            }
            Message::WorldCleanupEnabled(value) => {
                self.world_cleanup_enabled = value;
                Task::none()
            }
            Message::WorldRegex(value) => {
                self.world_regex = value;
                self.world_error = None;
                Task::none()
            }
            Message::WorldKeep(value) => {
                self.world_keep = value;
                self.world_error = None;
                Task::none()
            }
            Message::WorldCleanupSave => {
                let Some(mut cleanup) = self.validated_world_cleanup() else {
                    return Task::none();
                };
                if data.config.is_none() {
                    return Task::none();
                }
                let extra = data
                    .config
                    .as_ref()
                    .and_then(|profile| profile.world_cleanup.as_ref())
                    .map(|cleanup| cleanup.extra.clone())
                    .unwrap_or_default();
                cleanup.extra = extra;
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                profile.remove_legacy_world_cleanup();
                profile.world_cleanup = Some(cleanup);
                data.sync_advanced();
                settings::save_config(
                    shared,
                    &data.config,
                    "World cleanup settings saved.",
                    "system.world-cleanup",
                    SettingsTab::System,
                    Reload::Config,
                )
            }
            Message::RequestDeleteWorlds => {
                let Some(cleanup) = self.validated_world_cleanup() else {
                    return Task::none();
                };
                let regex = cleanup.regex();
                let keep = cleanup.keep();
                let prompt = if keep == 0 {
                    format!(
                        "Delete old worlds matching “{regex}” now? Keep is 0, so all matching \
                         worlds will be deleted. This cannot be undone."
                    )
                } else {
                    format!(
                        "Delete old worlds matching “{regex}” now, keeping the {keep} newest? \
                         This cannot be undone."
                    )
                };
                data.confirm = Some((prompt, ConfirmAction::Worlds));
                Task::none()
            }
            Message::ConfirmDeleteWorlds => {
                data.confirm = None;
                let Some(request) = self.world_delete_request() else {
                    return Task::none();
                };
                shared.busy = true;
                app::rpc_task(Some(shared.profile.clone()), request, |result| {
                    settings::done_message(
                        "Old worlds deleted.",
                        "system.worlds-delete",
                        SettingsTab::System,
                        Reload::None,
                        result,
                    )
                })
            }
        }
    }

    pub fn view(&self, data: &Data, shared: &Shared) -> Element<'_, Message> {
        let mut bar_choices = row![].spacing(6).align_y(Alignment::Center);
        for state in QuickLaunchBar::ALL {
            let style_fn = if shared.gui.quick_launch_bar == state {
                style::tab_active
            } else {
                style::tab_button
            };
            bar_choices = bar_choices.push(
                button(text(state.label()))
                    .padding(6)
                    .on_press(Message::SetQuickLaunchBar(state))
                    .style(style_fn),
            );
        }
        let main_window_card = card(
            column![
                text("Main window").size(17),
                t_muted("Stored in gui.json for the next start and applied immediately.").size(12),
                toggler(shared.gui.compact_main_window)
                    .label("Compact floating window during a session")
                    .on_toggle(Message::SetCompactMainWindow),
                row![t_muted("Compact quick-launch bar"), bar_choices]
                    .spacing(10)
                    .align_y(Alignment::Center),
                t_muted(
                    "Only the compact running window uses this state and its fitted width. \
                     Hidden shows only the Minecraft tile; change this setting here to \
                     restore the tiles (or stop the session first). The full window always \
                     shows all quick-launch tiles.",
                )
                .size(11),
            ]
            .spacing(10),
        );

        let float_card = card(
            column![
                text("Hyprland window behavior").size(17),
                t_muted("Also applied the next time the GUI starts.").size(12),
                toggler(shared.gui.float_window)
                    .label("Open hyprmcsr windows floating (not tiled)")
                    .on_toggle(Message::SetFloatWindow),
            ]
            .spacing(10),
        );

        let daemon_card = card(
            column![
                text("Daemon lifecycle").size(17),
                t_muted(
                    "If a session is active, closing the window ends it and restores your \
                     Hyprland settings.",
                )
                .size(12),
                toggler(shared.gui.stop_daemon_on_exit)
                    .label("Stop daemon when the GUI closes")
                    .on_toggle(Message::SetStopDaemonOnExit),
            ]
            .spacing(10),
        );

        let audio = self.audio.as_ref();
        let audio_enabled = audio.map(|value| value.enabled).unwrap_or(false);
        let audio_target = audio
            .and_then(|value| value.target.as_deref())
            .unwrap_or("");
        let sink_options = self.sink_options();
        let audio_selection = sink_options
            .iter()
            .find(|option| option.name == self.audio_target.trim())
            .cloned();
        let audio_status = if audio_enabled {
            t_ok("Enabled")
        } else {
            t_muted("Disabled")
        };
        let audio_card = card(
            column![
                text("Audio splitter").size(17),
                row![t_muted("Status:").size(12), audio_status.size(12)]
                    .spacing(6)
                    .align_y(Alignment::Center),
                t_muted(if audio_target.is_empty() {
                    "No sink selected".to_string()
                } else {
                    format!("Target: {audio_target}")
                })
                .size(11),
                row![
                    pick_list(sink_options, audio_selection, |option| {
                        Message::AudioTarget(option.name)
                    })
                    .placeholder("Select a sink")
                    .width(Fill)
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                    tip(
                        button(text("Enable"))
                            .on_press(Message::AudioEnable)
                            .style(style::secondary_button),
                        "Create the virtual audio splitter for the selected sink.",
                    ),
                    tip(
                        button(text("Disable"))
                            .on_press(Message::AudioDisable)
                            .style(style::danger_button),
                        "Remove the virtual audio splitter and restore the default sink.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                if audio.map(|value| value.sinks.is_empty()).unwrap_or(true) {
                    t_muted("No sinks detected.").size(11)
                } else {
                    t_muted("Select the output sink to split audio from.").size(11)
                },
            ]
            .spacing(10),
        );

        let cleanup = data
            .config
            .as_ref()
            .and_then(|profile| profile.effective_world_cleanup())
            .filter(|cleanup| cleanup.enabled());
        let cleanup_status = match &cleanup {
            Some(cleanup) => format!(
                "Current: {} · keep {} newest worlds",
                cleanup.regex(),
                cleanup.keep()
            ),
            None => "Automatic cleanup is off.".to_string(),
        };
        let mut cleanup_form = column![
            text("World cleanup").size(17),
            t_muted("Remove old worlds automatically when a session ends.").size(12),
            toggler(self.world_cleanup_enabled)
                .label("Delete old worlds when the session ends")
                .on_toggle(Message::WorldCleanupEnabled),
            t_muted(cleanup_status).size(11),
            row![
                column![
                    t_muted("World name regex"),
                    text_input("^Random Speedrun ", &self.world_regex)
                        .on_input(Message::WorldRegex)
                ]
                .spacing(4)
                .width(Length::Fill),
                column![
                    t_muted("Keep newest matching worlds"),
                    text_input("50", &self.world_keep).on_input(Message::WorldKeep)
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(12),
            row![
                tip(
                    button(text("Save cleanup settings"))
                        .on_press(Message::WorldCleanupSave)
                        .style(style::primary_button),
                    "Save automatic cleanup and remove the legacy onDestroy entry.",
                ),
                tip(
                    button(text("Delete old worlds now"))
                        .on_press(Message::RequestDeleteWorlds)
                        .style(style::danger_button),
                    "Delete matching worlds immediately after confirmation.",
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(12);
        if let Some(error) = &self.world_error {
            cleanup_form = cleanup_form.push(t_danger(error.clone()).size(12));
        }
        if let Some(warning) = self.keep_zero_warning() {
            cleanup_form = cleanup_form.push(t_warn(warning).size(12));
        }
        let cleanup_card = card(cleanup_form);

        let version = self
            .version
            .as_ref()
            .map(|value| value.version.as_str())
            .unwrap_or("unknown");
        let commit = self
            .version
            .as_ref()
            .and_then(|value| value.commit.as_deref())
            .unwrap_or("no Git commit");
        let log_text = if self.log.is_empty() {
            "No log available.".to_string()
        } else {
            self.log.clone()
        };
        let log_card = card(
            column![
                text("Version & log").size(17),
                text(format!("hyprmcsr {version}")).size(14),
                t_muted(commit.to_string()).size(11),
                container(text(log_text).size(10))
                    .padding(10)
                    .width(Fill)
                    .style(style::inset),
            ]
            .spacing(10),
        );

        column![
            main_window_card,
            float_card,
            daemon_card,
            audio_card,
            cleanup_card,
            log_card
        ]
        .spacing(14)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyprmcsr_core::protocol::{AudioStatusReport, LogTailReport};

    #[test]
    fn typed_audio_and_log_reports_load() {
        let mut tab = Tab::default();
        tab.load_audio(AudioStatusReport {
            enabled: true,
            target: Some("sink".to_string()),
            path: "/tmp/split.conf".to_string(),
            sinks: vec!["sink".to_string()],
            default_sink: None,
            pactl_available: true,
        });
        assert_eq!(tab.audio_target, "sink");
        assert!(tab.audio.as_ref().expect("audio").enabled);
        let options: Vec<String> = tab.sink_options().iter().map(ToString::to_string).collect();
        assert_eq!(options, vec!["sink".to_string()]);

        tab.load_log(&LogTailReport {
            lines: vec!["first".to_string(), "second".to_string()],
        });
        assert_eq!(tab.log, "first\nsecond");
    }

    #[test]
    fn sink_dropdown_keeps_saved_target_even_when_not_detected() {
        let mut tab = Tab::default();
        tab.load_audio(AudioStatusReport {
            enabled: true,
            target: Some("custom-sink".to_string()),
            path: "/tmp/split.conf".to_string(),
            sinks: vec!["sink".to_string(), "sink".to_string(), "".to_string()],
            default_sink: Some("sink".to_string()),
            pactl_available: true,
        });
        let options: Vec<String> = tab.sink_options().iter().map(ToString::to_string).collect();
        assert_eq!(
            options,
            vec![
                "sink (current default)".to_string(),
                "custom-sink".to_string()
            ]
        );
    }

    fn cleanup_tab(regex: &str, keep: &str) -> Tab {
        Tab {
            world_cleanup_enabled: true,
            world_regex: regex.to_string(),
            world_keep: keep.to_string(),
            ..Tab::default()
        }
    }

    #[test]
    fn world_cleanup_save_preserves_regex_spaces() {
        let mut tab = cleanup_tab("^Random Speedrun ", "50");
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::WorldCleanupSave, &mut data, &mut shared);

        assert!(shared.busy, "{}", shared.error_text());
        assert!(tab.world_error.is_none());
        let cleanup = data
            .config
            .as_ref()
            .and_then(|profile| profile.world_cleanup.as_ref())
            .expect("worldCleanup");
        assert_eq!(cleanup.regex(), "^Random Speedrun ");
        assert_eq!(cleanup.keep(), 50);
    }

    #[test]
    fn invalid_world_keep_is_rejected_inline_without_saving() {
        for invalid in ["abc", "-1", "4294967296", "", "   ", "1.5", "+1"] {
            let mut tab = cleanup_tab("^Random Speedrun ", invalid);
            let mut data = Data {
                config: Some(Profile {
                    on_destroy: vec![hyprmcsr_core::config::Command::Simple(
                        "$HYPRMCSR delete-old-worlds \"Old .*\" 50".to_string(),
                    )],
                    ..Profile::default()
                }),
                ..Data::default()
            };
            let mut shared = Shared::default();

            let _ = tab.update(Message::WorldCleanupSave, &mut data, &mut shared);

            assert!(
                !shared.busy,
                "keep {invalid:?} must not start a save: {}",
                shared.error_text()
            );
            assert!(
                tab.world_error.is_some(),
                "keep {invalid:?} needs an inline error"
            );
            let profile = data.config.as_ref().expect("profile");
            assert!(
                profile.world_cleanup.is_none(),
                "keep {invalid:?} must not be saved"
            );
            assert_eq!(
                profile.on_destroy.len(),
                1,
                "legacy cleanup must stay untouched on invalid input"
            );
            assert!(shared.error_text().is_empty());
        }
    }

    #[test]
    fn world_keep_zero_is_saved_with_visible_warning() {
        let mut tab = cleanup_tab("^Random Speedrun ", "0");
        assert_eq!(
            tab.keep_zero_warning(),
            Some("Keep is 0: all matching worlds will be deleted.")
        );
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(Message::WorldCleanupSave, &mut data, &mut shared);

        assert!(shared.busy, "{}", shared.error_text());
        assert!(tab.world_error.is_none());
        let cleanup = data
            .config
            .as_ref()
            .and_then(|profile| profile.world_cleanup.as_ref())
            .expect("worldCleanup");
        assert_eq!(cleanup.keep(), 0);
        assert!(tab.keep_zero_warning().is_some());
        assert!(cleanup_tab("^Run ", "1").keep_zero_warning().is_none());
    }

    #[test]
    fn delete_now_validates_before_opening_confirm_and_keeps_exact_regex() {
        let mut data = Data::default();
        let mut shared = Shared::default();

        let mut invalid_regex = cleanup_tab("[", "50");
        let _ = invalid_regex.update(Message::RequestDeleteWorlds, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        assert!(invalid_regex.world_error.is_some());

        let mut invalid_keep = cleanup_tab("^Run ", "abc");
        let _ = invalid_keep.update(Message::RequestDeleteWorlds, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        assert!(invalid_keep.world_error.is_some());

        let mut zero = cleanup_tab("^Random Speedrun ", "0");
        let _ = zero.update(Message::RequestDeleteWorlds, &mut data, &mut shared);
        let (prompt, _) = data.confirm.as_ref().expect("confirm prompt");
        assert!(prompt.contains("“^Random Speedrun ”"), "{prompt}");
        assert!(
            prompt.contains("all matching worlds will be deleted"),
            "{prompt}"
        );
        assert!(zero.world_error.is_none());

        let mut keeping = cleanup_tab("^Random Speedrun ", "2");
        let _ = keeping.update(Message::RequestDeleteWorlds, &mut data, &mut shared);
        let (prompt, _) = data.confirm.as_ref().expect("confirm prompt");
        assert!(prompt.contains("“^Random Speedrun ”"), "{prompt}");
        assert!(prompt.contains("keeping the 2 newest"), "{prompt}");
        assert!(!prompt.contains("all matching worlds"), "{prompt}");
    }

    #[test]
    fn confirm_delete_validates_and_uses_exact_regex() {
        let mut invalid = cleanup_tab("^Run ", "abc");
        let mut data = Data {
            confirm: Some((
                "Delete old worlds now?".to_string(),
                crate::settings::ConfirmAction::Worlds,
            )),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let _ = invalid.update(Message::ConfirmDeleteWorlds, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        assert!(invalid.world_error.is_some());
        assert!(!shared.busy);

        let mut valid = cleanup_tab("^Random Speedrun ", "0");
        match valid
            .world_delete_request()
            .expect("validated delete request")
        {
            Request::WorldsDelete {
                regex,
                keep,
                minecraft_root,
            } => {
                assert_eq!(regex, "^Random Speedrun ");
                assert_eq!(keep, 0);
                assert!(minecraft_root.is_none());
            }
            other => panic!("unexpected request: {other:?}"),
        }
        let _ = valid.update(Message::ConfirmDeleteWorlds, &mut data, &mut shared);
        assert!(valid.world_error.is_none());
        assert!(shared.busy);
    }
}
