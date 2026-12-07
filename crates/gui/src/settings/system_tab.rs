use iced::widget::{button, column, container, pick_list, row, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Task};

use crate::app::{self, Shared};
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, t_muted, t_ok, tip};
use hyprmcsr_core::config::{Profile, ProjectorConfig, WorldCleanup};
use hyprmcsr_core::protocol::{
    AudioStatusReport, LogTailReport, MonitorInfo, Request, VersionReport,
};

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
    AudioTarget(String),
    AudioEnable,
    AudioDisable,
    ProjectorMonitor(String),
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
                | Message::ProjectorMonitor(_)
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

    pub fn sync_world_cleanup(&mut self, config: &Option<Profile>) {
        let Some(profile) = config else {
            return;
        };
        let Some(cleanup) = profile.effective_world_cleanup() else {
            self.world_cleanup_enabled = false;
            return;
        };
        self.world_cleanup_enabled = cleanup.enabled();
        self.world_regex = cleanup.regex().to_string();
        self.world_keep = cleanup.keep().to_string();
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
            Message::ProjectorMonitor(value) => {
                if data.config.is_none() {
                    return Task::none();
                }
                let value = value.trim().to_string();
                if value.is_empty() {
                    return Task::none();
                }
                data.begin_save();
                let profile = data.config.as_mut().expect("profile checked above");
                let mut projector = profile.projector.take().unwrap_or_default();
                // `primary` is the default, so keep the profile free of a
                // redundant selector (and drop a block that only held it).
                projector.monitor = if value.eq_ignore_ascii_case("primary") {
                    None
                } else {
                    Some(value)
                };
                profile.projector = if projector == ProjectorConfig::default() {
                    None
                } else {
                    Some(projector)
                };
                data.sync_advanced();
                settings::save_config(
                    shared,
                    &data.config,
                    "Projector monitor saved.",
                    "system.projector-monitor",
                    SettingsTab::System,
                    Reload::Config,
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

    pub fn view(
        &self,
        data: &Data,
        shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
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

        let projector_monitor = data
            .config
            .as_ref()
            .map(|profile| profile.projector_settings().monitor().to_string())
            .unwrap_or_else(|| "primary".to_string());
        let mut projector_outputs = vec!["primary".to_string(), "secondary".to_string()];
        for monitor in monitors
            .iter()
            .filter(|monitor| !monitor.disabled && !monitor.name.is_empty())
        {
            if !projector_outputs.contains(&monitor.name) {
                projector_outputs.push(monitor.name.clone());
            }
        }
        // Keep a currently selected output visible even when it is unplugged.
        if !projector_outputs.contains(&projector_monitor) {
            projector_outputs.push(projector_monitor.clone());
        }
        let projector_card = card(
            column![
                text("Projector").size(17),
                t_muted("Where the projector window appears during a session.").size(12),
                column![
                    t_muted("Monitor"),
                    pick_list(
                        projector_outputs,
                        Some(projector_monitor),
                        Message::ProjectorMonitor,
                    )
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                t_muted(
                    "\"primary\" is the game's physical monitor (or the Monitors tab's primary \
                     output); \"secondary\" prefers the Monitors tab's secondary output. A \
                     monitor name pins one output. Headless outputs are never used."
                )
                .size(11),
            ]
            .spacing(10),
        );

        let audio = self.audio.as_ref();
        let audio_enabled = audio.map(|value| value.enabled).unwrap_or(false);
        let audio_target = audio
            .and_then(|value| value.target.as_deref())
            .unwrap_or("");
        let sinks = audio
            .map(|value| value.sinks.join(", "))
            .unwrap_or_default();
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
                    "Default sink".to_string()
                } else {
                    format!("Target: {audio_target}")
                })
                .size(11),
                row![
                    text_input("Sink (empty = default)", &self.audio_target)
                        .on_input(Message::AudioTarget),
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
                .spacing(8),
                if sinks.is_empty() {
                    t_muted("No sinks detected.").size(11)
                } else {
                    t_muted(format!("Sinks: {sinks}")).size(11)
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
                    .spacing(4),
                    column![
                        t_muted("Keep newest matching worlds"),
                        text_input("50", &self.world_keep).on_input(Message::WorldKeep)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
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
                .spacing(8),
            ]
            .spacing(10),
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
            .spacing(8),
        );

        column![
            float_card,
            daemon_card,
            projector_card,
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
    fn choosing_the_projector_monitor_normalises_primary_and_keeps_other_fields() {
        let projector = ProjectorConfig {
            fps: Some(144),
            ..ProjectorConfig::default()
        };
        let mut data = Data {
            config: Some(Profile {
                projector: Some(projector),
                ..Profile::default()
            }),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::ProjectorMonitor("secondary".into()),
            &mut data,
            &mut shared,
        );
        let projector = data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .expect("projector block");
        assert_eq!(projector.monitor.as_deref(), Some("secondary"));
        assert_eq!(projector.fps, Some(144));

        let _ = tab.update(
            Message::ProjectorMonitor("primary".into()),
            &mut data,
            &mut shared,
        );
        let projector = data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .expect("the fps field keeps the block");
        assert_eq!(projector.monitor, None, "primary is the implicit default");
    }

    #[test]
    fn choosing_the_primary_projector_monitor_drops_an_empty_block() {
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();
        let mut tab = Tab::default();

        let _ = tab.update(
            Message::ProjectorMonitor("secondary".into()),
            &mut data,
            &mut shared,
        );
        assert!(data.config.as_ref().unwrap().projector.is_some());

        let _ = tab.update(
            Message::ProjectorMonitor("primary".into()),
            &mut data,
            &mut shared,
        );
        assert!(data.config.as_ref().unwrap().projector.is_none());
    }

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

        tab.load_log(&LogTailReport {
            lines: vec!["first".to_string(), "second".to_string()],
        });
        assert_eq!(tab.log, "first\nsecond");
    }
}
