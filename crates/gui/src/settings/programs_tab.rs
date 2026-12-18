use iced::widget::text::Wrapping;
use iced::widget::{button, column, row, space, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Length, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, t_muted, tip};
use hyprmcsr_core::config::Command;
use hyprmcsr_core::protocol::{ProgramsPreviewReport, Request};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramForm {
    pub name: String,
    pub command: String,
    pub remember_pid: bool,
}

impl Default for ProgramForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            remember_pid: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunJarProgram {
    pub name: String,
    pub repository: Option<String>,
    pub enabled: bool,
    pub floating: bool,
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
    RunJarFloat { name: String, floating: bool },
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
                | Message::RunJarFloat { .. }
        )
    }
}

/// Parses a generated `$HYPRMCSR run-jar [--float] <name>` command. Returns the
/// program name and whether its window should float.
fn run_jar_entry(command: &str) -> Option<(String, bool)> {
    let lower = command.to_lowercase();
    if !lower.contains("run-jar") {
        return None;
    }
    if !(command.contains("$HYPRMCSR") || lower.contains("hyprmcsr")) {
        return None;
    }
    let mut after_run_jar = false;
    let mut floating = false;
    for token in command.split_whitespace() {
        if !after_run_jar {
            if token == "run-jar" {
                after_run_jar = true;
            }
            continue;
        }
        if let Some(flag) = token.strip_prefix("--") {
            if flag == "float" {
                floating = true;
            }
            continue;
        }
        let name = token.trim_matches(|c| matches!(c, '"' | '\'' | '&' | ';' | '|'));
        if !name.is_empty() {
            return Some((name.to_string(), floating));
        }
    }
    None
}

fn run_jar_command(name: &str, floating: bool) -> String {
    if floating {
        format!("$HYPRMCSR run-jar --float {name}")
    } else {
        format!("$HYPRMCSR run-jar {name}")
    }
}

impl Tab {
    pub fn has_unsaved_changes(&self) -> bool {
        self.program_form != ProgramForm::default()
    }

    pub fn discard(&mut self) {
        self.program_form = ProgramForm::default();
    }

    pub fn run_jar_programs(&self, data: &Data, shared: &Shared) -> Vec<RunJarProgram> {
        let mut rows: Vec<RunJarProgram> = Vec::new();
        let mut configured: std::collections::BTreeMap<String, (String, bool)> =
            std::collections::BTreeMap::new();
        if let Some(profile) = &data.config {
            for command in &profile.on_start {
                if let Some((name, floating)) = run_jar_entry(command.exec()) {
                    configured.insert(name.to_lowercase(), (name, floating));
                }
            }
        }
        if let Some(jars) = &shared.jars {
            for (name, repository) in &jars.repositories {
                let key = name.to_lowercase();
                let floating = configured.get(&key).map(|(_, floating)| *floating);
                rows.push(RunJarProgram {
                    name: name.clone(),
                    repository: Some(repository.clone()),
                    enabled: floating.is_some(),
                    floating: floating.unwrap_or(false),
                });
            }
        }
        for (key, (name, floating)) in configured {
            if !rows.iter().any(|row| row.name.to_lowercase() == key) {
                rows.push(RunJarProgram {
                    name,
                    repository: None,
                    enabled: true,
                    floating,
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
                    self.program_form = ProgramForm::default();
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
                    .retain(|command| match run_jar_entry(command.exec()) {
                        Some((existing, _)) => existing.to_lowercase() != key,
                        None => true,
                    });
                if enabled {
                    profile
                        .on_start
                        .push(Command::Simple(run_jar_command(&name, false)));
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
            Message::RunJarFloat { name, floating } => {
                let Some(mut profile) = data.config.clone() else {
                    return Task::none();
                };
                let key = name.to_lowercase();
                let mut changed = false;
                for command in &mut profile.on_start {
                    let Command::Simple(text) = command else {
                        continue;
                    };
                    let Some((existing, _)) = run_jar_entry(text) else {
                        continue;
                    };
                    if existing.to_lowercase() == key {
                        *text = run_jar_command(&existing, floating);
                        changed = true;
                    }
                }
                if !changed {
                    return Task::none();
                }
                data.begin_save();
                data.config = Some(profile);
                data.sync_advanced();
                let label = if floating {
                    "run-jar window will float."
                } else {
                    "run-jar window will not float."
                };
                settings::save_config(
                    shared,
                    &data.config,
                    label,
                    "programs.run-jar-float",
                    SettingsTab::Programs,
                    Reload::Config,
                )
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
            let enable_name = program.name.clone();
            let float_name = program.name.clone();
            let mut controls = row![space::horizontal()]
                .spacing(10)
                .align_y(Alignment::Center);
            if program.enabled {
                controls = controls.push(toggler(program.floating).label("Float").on_toggle(
                    move |floating| Message::RunJarFloat {
                        name: float_name.clone(),
                        floating,
                    },
                ));
            }
            controls = controls.push(toggler(program.enabled).label("Enabled").on_toggle(
                move |enabled| Message::RunJarToggle {
                    name: enable_name.clone(),
                    enabled,
                },
            ));
            runjars = runjars.push(
                row![
                    column![text(program.name.clone()).size(15), t_muted(meta).size(11)].spacing(1),
                    controls,
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }

        let runjar_card = card(
            column![
                text("run-jar programs").size(17),
                t_muted(
                    "Started with $HYPRMCSR run-jar at session start. Float keeps the helper \
                     window floating instead of tiling it."
                )
                .size(12),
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
                    t_muted(command)
                        .size(12)
                        .width(Fill)
                        .wrapping(Wrapping::WordOrGlyph),
                    delete_button(
                        "Remove this onStart command and its generated PID cleanup.",
                        Message::ProgramRemove(index),
                    ),
                ]
                .width(Fill)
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
            .spacing(12),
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
                    .spacing(4)
                    .width(Length::Fill),
                    column![
                        t_muted("Command"),
                        text_input(
                            "e.g. kanata --cfg ~/.config/kanata/kanata.kbd",
                            &self.program_form.command
                        )
                        .on_input(Message::ProgramCommand)
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                ]
                .spacing(12),
                toggler(self.program_form.remember_pid)
                    .label("Remember PID and kill on exit")
                    .on_toggle(Message::ProgramRememberPid),
                t_muted(format!("PID file: $STATE_DIR/{preview_slug}.pid")).size(11),
                tip(
                    button(text("Add program"))
                        .on_press(Message::ProgramAdd)
                        .style(style::primary_button),
                    "Preview and add the command to onStart.",
                ),
            ]
            .spacing(12),
        );

        column![runjar_card, entries_card, add_card]
            .spacing(14)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Tab, run_jar_entry};
    use crate::app::Shared;
    use crate::settings::Data;
    use hyprmcsr_core::config::{Command, Profile};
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

    #[test]
    fn run_jar_entry_reads_optional_float_flag() {
        assert_eq!(
            run_jar_entry("$HYPRMCSR run-jar --float Ninjabrain-Bot"),
            Some(("Ninjabrain-Bot".to_string(), true))
        );
        assert_eq!(
            run_jar_entry("$HYPRMCSR run-jar NinjaLink"),
            Some(("NinjaLink".to_string(), false))
        );
        assert_eq!(run_jar_entry("obs --startreplaybuffer"), None);
    }

    #[test]
    fn run_jar_float_rewrites_the_existing_command() {
        let mut tab = Tab::default();
        let mut data = Data {
            config: Some(Profile {
                on_start: vec![Command::Simple(
                    "$HYPRMCSR run-jar Ninjabrain-Bot".to_string(),
                )],
                ..Profile::default()
            }),
            ..Data::default()
        };
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::RunJarFloat {
                name: "Ninjabrain-Bot".to_string(),
                floating: true,
            },
            &mut data,
            &mut shared,
        );
        let profile = data.config.as_ref().expect("profile");
        assert_eq!(
            profile.on_start[0].exec(),
            "$HYPRMCSR run-jar --float Ninjabrain-Bot"
        );
    }
}
