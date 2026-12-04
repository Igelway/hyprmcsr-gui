use iced::widget::{button, column, row, space, text, text_input, toggler};
use iced::{Alignment, Element, Task};
use regex::Regex;

use crate::app::{self, Shared};
use crate::client::{self, CallError};
use crate::docs;
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, doc_link, t_muted};
use hyprmcsr_core::config::Command;
use hyprmcsr_core::protocol::{ProgramsPreviewReport, Request};

#[derive(Debug, Clone, Default)]
pub struct ProgramForm {
    pub name: String,
    pub command: String,
    pub remember_pid: bool,
}

#[derive(Debug, Clone)]
pub struct RunJarProgram {
    pub name: String,
    pub repository: Option<String>,
    pub enabled: bool,
}

#[derive(Default)]
pub struct Tab {
    pub program_form: ProgramForm,
}

#[derive(Debug, Clone)]
pub enum Message {
    ProgramName(String),
    ProgramCommand(String),
    ProgramRememberPid(bool),
    ProgramAdd,
    ProgramsPreviewed(Result<ProgramsPreviewReport, CallError>),
    ProgramRemove(usize),
    RunJarToggle { name: String, enabled: bool },
    OpenDocs(&'static str),
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::ProgramName(_)
                | Message::ProgramCommand(_)
                | Message::ProgramRememberPid(_)
                | Message::ProgramAdd
                | Message::ProgramRemove(_)
                | Message::RunJarToggle { .. }
        )
    }
}

fn run_jar_name(command: &str) -> Option<String> {
    let lower = command.to_lowercase();
    if !lower.contains("run-jar") {
        return None;
    }
    if !(command.contains("$HYPRMCSR") || lower.contains("hyprmcsr")) {
        return None;
    }
    let re = Regex::new(r#"(?i)\brun-jar\s+["']?([^\s"';&|]+)"#).ok()?;
    re.captures(command)
        .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
}

impl Tab {
    pub fn run_jar_programs(&self, data: &Data, shared: &Shared) -> Vec<RunJarProgram> {
        let mut rows: Vec<RunJarProgram> = Vec::new();
        let mut configured: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        if let Some(profile) = &data.config {
            for command in &profile.on_start {
                if let Some(name) = run_jar_name(command.exec()) {
                    configured.insert(name.to_lowercase(), name);
                }
            }
        }
        if let Some(jars) = &shared.jars {
            for (name, repository) in &jars.repositories {
                let key = name.to_lowercase();
                rows.push(RunJarProgram {
                    name: name.clone(),
                    repository: Some(repository.clone()),
                    enabled: configured.contains_key(&key),
                });
            }
        }
        for (key, name) in configured {
            if !rows.iter().any(|row| row.name.to_lowercase() == key) {
                rows.push(RunJarProgram {
                    name,
                    repository: None,
                    enabled: true,
                });
            }
        }
        rows.sort_by_key(|row| row.name.to_lowercase());
        rows
    }

    pub fn start_on_start_entries(&self, data: &Data) -> Vec<(usize, String)> {
        let Some(profile) = &data.config else {
            return Vec::new();
        };
        profile
            .on_start
            .iter()
            .enumerate()
            .filter_map(|(index, command)| match command {
                Command::Simple(text) => Some((index, text.clone())),
                Command::Conditional(_) => None,
            })
            .collect()
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::ProgramName(value) => {
                self.program_form.name = value;
                Task::none()
            }
            Message::ProgramCommand(value) => {
                self.program_form.command = value;
                Task::none()
            }
            Message::ProgramRememberPid(value) => {
                self.program_form.remember_pid = value;
                Task::none()
            }
            Message::ProgramAdd => {
                let command = self.program_form.command.trim().to_string();
                if command.is_empty() {
                    return shared.fail_settings(
                        SettingsTab::Programs,
                        "programs.add",
                        "Please enter a command.",
                    );
                }
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::ProgramsPreview {
                        command,
                        name: Some(self.program_form.name.trim().to_string()),
                        remember_pid: Some(self.program_form.remember_pid),
                    },
                    |result| {
                        app::Message::Settings(super::Message::ProgramsTab(
                            Message::ProgramsPreviewed(result),
                        ))
                    },
                )
            }
            Message::ProgramsPreviewed(result) => match result {
                Ok(plan) => {
                    let Some(mut profile) = data.config.clone() else {
                        return shared.fail_settings(
                            SettingsTab::Programs,
                            "programs.add",
                            "Profile is not loaded yet.",
                        );
                    };
                    profile.on_start.push(Command::Simple(plan.on_start));
                    if let Some(command) = plan.on_destroy {
                        profile.on_destroy.push(Command::Simple(command));
                    }
                    data.begin_save();
                    data.config = Some(profile);
                    data.sync_advanced();
                    self.program_form = ProgramForm {
                        remember_pid: true,
                        ..ProgramForm::default()
                    };
                    settings::save_config(
                        shared,
                        &data.config,
                        "Program added.",
                        "programs.add",
                        SettingsTab::Programs,
                        Reload::Config,
                    )
                }
                Err(err) => shared.fail_settings_with(
                    SettingsTab::Programs,
                    "programs.add",
                    "Add program failed.",
                    Some(err.details()),
                ),
            },
            Message::ProgramRemove(index) => {
                let Some(mut profile) = data.config.clone() else {
                    return Task::none();
                };
                hyprmcsr_core::programs::remove(
                    &mut profile.on_start,
                    &mut profile.on_destroy,
                    index,
                );
                data.begin_save();
                data.config = Some(profile);
                data.sync_advanced();
                settings::save_config(
                    shared,
                    &data.config,
                    "Program removed.",
                    "programs.remove",
                    SettingsTab::Programs,
                    Reload::Config,
                )
            }
            Message::RunJarToggle { name, enabled } => {
                let Some(mut profile) = data.config.clone() else {
                    return Task::none();
                };
                let key = name.to_lowercase();
                profile
                    .on_start
                    .retain(|command| match run_jar_name(command.exec()) {
                        Some(existing) => existing.to_lowercase() != key,
                        None => true,
                    });
                if enabled {
                    profile
                        .on_start
                        .push(Command::Simple(format!("$HYPRMCSR run-jar {name}")));
                }
                data.begin_save();
                data.config = Some(profile);
                data.sync_advanced();
                let label = if enabled {
                    "run-jar program enabled."
                } else {
                    "run-jar program disabled."
                };
                settings::save_config(
                    shared,
                    &data.config,
                    label,
                    "programs.run-jar",
                    SettingsTab::Programs,
                    Reload::Config,
                )
            }
            Message::OpenDocs(url) => {
                let _ = client::open_url(url);
                Task::none()
            }
        }
    }

    pub fn view(&self, data: &Data, shared: &Shared) -> Element<'_, Message> {
        let mut runjars = column![].spacing(6);
        let programs = self.run_jar_programs(data, shared);
        if programs.is_empty() {
            runjars = runjars.push(t_muted(
                "No run-jar programs. Add repositories in Tools & Repos.",
            ));
        }
        for program in programs {
            let meta = program
                .repository
                .clone()
                .unwrap_or_else(|| "configured run-jar command".to_string());
            runjars = runjars.push(
                row![
                    column![text(program.name.clone()).size(15), t_muted(meta).size(11)].spacing(1),
                    space::horizontal(),
                    toggler(program.enabled).on_toggle(move |enabled| Message::RunJarToggle {
                        name: program.name.clone(),
                        enabled,
                    }),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }

        let runjar_card = card(
            column![
                text("run-jar programs").size(17),
                t_muted("Started with $HYPRMCSR run-jar; toggling writes to onStart.").size(12),
                doc_link("JAR download guide", Message::OpenDocs(docs::JAR_DOWNLOAD)),
                runjars,
            ]
            .spacing(12),
        );

        let mut entries = column![].spacing(4);
        let on_start = self.start_on_start_entries(data);
        if on_start.is_empty() {
            entries = entries.push(t_muted("No plain onStart commands."));
        }
        for (index, command) in on_start {
            entries = entries.push(
                row![
                    t_muted(command).size(12),
                    space::horizontal(),
                    button(text("Remove"))
                        .on_press(Message::ProgramRemove(index))
                        .style(style::danger_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        let entries_card = card(
            column![
                text("onStart entries").size(17),
                t_muted(
                    "Conditional commands and raw JSON entries are edited in the Advanced tab."
                )
                .size(12),
                entries,
            ]
            .spacing(10),
        );

        let preview_slug = {
            let name = self.program_form.name.trim();
            if name.is_empty() {
                self.program_form
                    .command
                    .split_whitespace()
                    .next()
                    .unwrap_or("program")
                    .to_string()
            } else {
                name.replace(
                    |c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)),
                    "-",
                )
            }
        };
        let add_card = card(
            column![
                text("Add raw program").size(17),
                row![
                    column![
                        t_muted("PID file name"),
                        text_input("e.g. kanata", &self.program_form.name)
                            .on_input(Message::ProgramName)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Command"),
                        text_input(
                            "e.g. kanata --cfg ~/.config/kanata/kanata.kbd",
                            &self.program_form.command
                        )
                        .on_input(Message::ProgramCommand)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                toggler(self.program_form.remember_pid)
                    .label("Remember PID and kill on exit")
                    .on_toggle(Message::ProgramRememberPid),
                t_muted(format!("PID file: $STATE_DIR/{preview_slug}.pid")).size(11),
                button(text("Add program"))
                    .on_press(Message::ProgramAdd)
                    .style(style::primary_button),
            ]
            .spacing(10),
        );

        column![runjar_card, entries_card, add_card]
            .spacing(14)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Tab};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::Profile;
    use hyprmcsr_core::protocol::ProgramsPreviewReport;

    #[test]
    fn typed_preview_plan_appends_generated_commands() {
        let mut tab = Tab::default();
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let plan = ProgramsPreviewReport {
            name: "kanata".to_string(),
            on_start: "kanata & echo $! > \"$STATE_DIR/kanata.pid\"".to_string(),
            on_destroy: Some(
                "kill \"$(cat \"$STATE_DIR/kanata.pid\")\" >/dev/null 2>&1 || true".to_string(),
            ),
        };
        let _ = tab.update(Message::ProgramsPreviewed(Ok(plan)), &mut data, &mut shared);

        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.on_start.len(), 1);
        assert!(profile.on_start[0].exec().starts_with("kanata"));
        assert_eq!(profile.on_destroy.len(), 1);
        assert!(profile.on_destroy[0].exec().starts_with("kill"));
        assert!(shared.busy);
    }

    #[test]
    fn run_jar_toggle_adds_and_removes_on_start_entry() {
        let mut tab = Tab::default();
        let mut data = Data {
            config: Some(Profile::default()),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::RunJarToggle {
                name: "Map-Check".to_string(),
                enabled: true,
            },
            &mut data,
            &mut shared,
        );
        let profile = data.config.as_ref().expect("profile");
        assert_eq!(profile.on_start.len(), 1);
        assert_eq!(profile.on_start[0].exec(), "$HYPRMCSR run-jar Map-Check");

        let _ = tab.update(
            Message::RunJarToggle {
                name: "map-check".to_string(),
                enabled: false,
            },
            &mut data,
            &mut shared,
        );
        let profile = data.config.as_ref().expect("profile");
        assert!(profile.on_start.is_empty());
    }
}
