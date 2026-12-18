use std::fmt;

use iced::widget::{button, column, container, pick_list, row, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Length, Task};

use crate::app::{self, Shared};
use crate::quick_launch::QuickLaunchBar;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, t_muted, t_ok, tip};
use hyprmcsr_core::config::{Profile, WorldCleanup};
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

    pub fn sync_world_cleanup(&mut self, config: &Option<Profile>) {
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
                Task::none()
            }
            Message::WorldKeep(value) => {
                self.world_keep = value;
                Task::none()
            }
            Message::WorldCleanupSave => {
                if data.config.is_none() {
                    return Task::none();
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                profile.remove_legacy_world_cleanup();
                let regex = if self.world_regex.trim().is_empty() {
                    ".*".to_string()
                } else {
                    self.world_regex.trim().to_string()
                };
                let keep = self.world_keep.trim().parse::<u32>().unwrap_or(0);
                let extra = profile
                    .world_cleanup
                    .as_ref()
                    .map(|cleanup| cleanup.extra.clone())
                    .unwrap_or_default();
                profile.world_cleanup = Some(WorldCleanup {
                    enabled: Some(self.world_cleanup_enabled),
                    regex: Some(regex),
                    keep: Some(keep as i64),
                    extra,
                });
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
                let regex = if self.world_regex.trim().is_empty() {
                    ".*".to_string()
                } else {
                    self.world_regex.trim().to_string()
                };
                data.confirm = Some((
                    format!("Delete old worlds matching “{regex}” now? This cannot be undone."),
                    ConfirmAction::Worlds,
                ));
                Task::none()
            }
            Message::ConfirmDeleteWorlds => {
                data.confirm = None;
                let keep = self.world_keep.trim().parse::<u64>().unwrap_or(0);
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::WorldsDelete {
                        regex: self.world_regex.trim().to_string(),
                        keep: keep as u32,
                        minecraft_root: None,
                    },
                    |result| {
                        settings::done_message(
                            "Old worlds deleted.",
                            "system.worlds-delete",
                            SettingsTab::System,
                            Reload::None,
                            result,
                        )
                    },
                )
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
        let cleanup_card = card(
            column![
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
            .spacing(12),
        );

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
}
