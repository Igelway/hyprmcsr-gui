use iced::widget::{button, column, container, row, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Task};
use regex::Regex;

use crate::app::{self, Shared};
use crate::client;
use crate::docs;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, doc_link, t_danger, t_muted, t_ok, t_warn};
use hyprmcsr_core::config::{Command, Profile};
use hyprmcsr_core::protocol::{
    AudioStatusReport, DependencyCheckReport, LogTailReport, Request, VersionReport,
};

#[derive(Default)]
pub struct Tab {
    pub deps: Option<DependencyCheckReport>,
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
    WorldCleanupEnabled(bool),
    WorldRegex(String),
    WorldKeep(String),
    WorldCleanupSave,
    RequestDeleteWorlds,
    ConfirmDeleteWorlds,
    OpenDocs(&'static str),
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

fn find_world_cleanup(profile: &Profile) -> Option<(String, u64)> {
    let re =
        Regex::new(r#"(?i)delete-old-worlds\s+(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))\s+(\d+)"#)
            .ok()?;
    for command in &profile.on_destroy {
        let command = command.exec();
        if !command.contains("$HYPRMCSR") && !command.to_lowercase().contains("hyprmcsr") {
            continue;
        }
        if let Some(caps) = re.captures(command) {
            let regex = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let keep = caps
                .get(4)
                .and_then(|m| m.as_str().parse::<u64>().ok())
                .unwrap_or(0);
            return Some((regex, keep));
        }
    }
    None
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
        if let Some((regex, keep)) = find_world_cleanup(profile) {
            self.world_cleanup_enabled = true;
            self.world_regex = regex;
            self.world_keep = keep.to_string();
        } else {
            self.world_cleanup_enabled = false;
        }
    }

    pub fn find_world_cleanup(&self, data: &Data) -> Option<(String, u64)> {
        data.config.as_ref().and_then(find_world_cleanup)
    }

    fn world_cleanup_command(&self) -> String {
        let regex = if self.world_regex.trim().is_empty() {
            ".*".to_string()
        } else {
            self.world_regex.trim().to_string()
        };
        let keep = self.world_keep.trim().parse::<u64>().unwrap_or(0);
        let escaped = regex.replace('\\', "\\\\").replace('"', "\\\"");
        format!("$HYPRMCSR delete-old-worlds \"{escaped}\" {keep}")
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
                profile.on_destroy.retain(|command| {
                    let text = command.exec();
                    !(text.contains("delete-old-worlds")
                        && (text.contains("$HYPRMCSR") || text.to_lowercase().contains("hyprmcsr")))
                });
                if self.world_cleanup_enabled {
                    profile
                        .on_destroy
                        .push(Command::Simple(self.world_cleanup_command()));
                }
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
            Message::OpenDocs(url) => {
                let _ = client::open_url(url);
                Task::none()
            }
        }
    }

    pub fn view(&self, data: &Data, shared: &Shared) -> Element<'_, Message> {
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
        let sinks = audio
            .map(|value| value.sinks.join(", "))
            .unwrap_or_default();
        let audio_card = card(
            column![
                text("Audio splitter").size(17),
                row![
                    t_muted("Status:"),
                    if audio_enabled {
                        t_ok("Enabled").size(13)
                    } else {
                        t_muted("Disabled").size(13)
                    },
                ]
                .spacing(6),
                t_muted(if audio_target.is_empty() {
                    "Default sink".to_string()
                } else {
                    format!("Target: {audio_target}")
                })
                .size(11),
                row![
                    text_input("Sink (empty = default)", &self.audio_target)
                        .on_input(Message::AudioTarget),
                    button(text("Enable"))
                        .on_press(Message::AudioEnable)
                        .style(style::secondary_button),
                    button(text("Disable"))
                        .on_press(Message::AudioDisable)
                        .style(style::danger_button),
                ]
                .spacing(8),
                if sinks.is_empty() {
                    t_muted("No sinks detected.").size(11)
                } else {
                    t_muted(format!("Sinks: {sinks}")).size(11)
                },
                doc_link(
                    "Audio splitting guide",
                    Message::OpenDocs(docs::AUDIO_SPLITTING),
                ),
            ]
            .spacing(10),
        );

        let cleanup = self.find_world_cleanup(data);
        let cleanup_status = match &cleanup {
            Some((regex, keep)) => format!("Current: {regex} · keep {keep} newest worlds"),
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
                    button(text("Save cleanup settings"))
                        .on_press(Message::WorldCleanupSave)
                        .style(style::primary_button),
                    button(text("Delete old worlds now"))
                        .on_press(Message::RequestDeleteWorlds)
                        .style(style::danger_button),
                ]
                .spacing(8),
                doc_link("World cleanup guide", Message::OpenDocs(docs::USAGE)),
            ]
            .spacing(10),
        );

        let deps_ok = self.deps.as_ref().map(|deps| deps.ok);
        let mut deps_list = column![].spacing(10);
        if let Some(deps) = &self.deps {
            for (items, label, required) in [
                (&deps.required, "Required", true),
                (&deps.optional, "Optional", false),
            ] {
                if items.is_empty() {
                    continue;
                }
                let mut rows = column![t_muted(label.to_string()).size(11)].spacing(4);
                for item in items {
                    let mark: Element<Message> = if item.found {
                        t_ok("ok").into()
                    } else if required {
                        t_danger("missing").into()
                    } else {
                        t_muted("optional").into()
                    };
                    let mut line = row![
                        mark,
                        text(item.name.clone()).size(13),
                        t_muted(format!("— {}", item.purpose)).size(11),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center);
                    if !item.found {
                        line =
                            line.push(t_muted(format!("install: {}", item.install_hint)).size(11));
                    }
                    rows = rows.push(line);
                }
                deps_list = deps_list.push(rows);
            }
        } else {
            deps_list = deps_list.push(t_muted("Loading dependencies…"));
        }
        let deps_summary: Element<Message> = match deps_ok {
            Some(true) => t_ok("All required dependencies are available.")
                .size(11)
                .into(),
            Some(false) => t_warn("Required dependencies are missing.").size(11).into(),
            None => t_muted("Dependency status unavailable.").size(11).into(),
        };
        let deps_card = card(
            column![
                text("Dependencies").size(17),
                deps_summary,
                deps_list,
                doc_link(
                    "Troubleshooting guide",
                    Message::OpenDocs(docs::TROUBLESHOOTING),
                ),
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
            audio_card,
            cleanup_card,
            deps_card,
            log_card
        ]
        .spacing(14)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::Tab;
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

        tab.load_log(&LogTailReport {
            lines: vec!["first".to_string(), "second".to_string()],
        });
        assert_eq!(tab.log, "first\nsecond");
    }
}
