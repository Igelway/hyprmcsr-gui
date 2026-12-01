use iced::widget::{button, column, horizontal_space, row, text, text_input, toggler};
use iced::{Alignment, Element, Task};
use regex::Regex;
use serde_json::{json, Value};

use crate::app::{self, Shared};
use crate::client::RpcResult;
use crate::data;
use crate::settings::{self, Data, Reload};
use crate::style;
use crate::ui::{card, t_muted, t_ok};
use hyprmcsr_core::protocol::Request;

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
    ProgramsPreviewed(RpcResult),
    ProgramRemove(usize),
    RunJarToggle { name: String, enabled: bool },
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
        if let Some(config) = &data.config {
            if let Some(entries) = config.get("onStart").and_then(Value::as_array) {
                for entry in entries {
                    if let Some(name) = run_jar_name(&data::command_text(entry)) {
                        configured.insert(name.to_lowercase(), name);
                    }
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
        let Some(config) = &data.config else {
            return Vec::new();
        };
        config
            .get("onStart")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| match entry {
                        Value::String(text) => Some((index, text.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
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
                    return shared.fail("Please enter a command.");
                }
                shared.busy = true;
                shared.error.clear();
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
                Ok(value) => {
                    let Some(mut config) = data.config.clone() else {
                        return shared.fail("Profile is not loaded yet.");
                    };
                    if !config.get("onStart").is_some_and(Value::is_array) {
                        data::set_path(&mut config, "onStart", json!([]));
                    }
                    if !config.get("onDestroy").is_some_and(Value::is_array) {
                        data::set_path(&mut config, "onDestroy", json!([]));
                    }
                    if let Some(plan) = value.get("onStart") {
                        if let Some(entries) =
                            config.get_mut("onStart").and_then(Value::as_array_mut)
                        {
                            entries.push(plan.clone());
                        }
                    }
                    if let Some(plan) = value.get("onDestroy").filter(|entry| !entry.is_null()) {
                        if let Some(entries) =
                            config.get_mut("onDestroy").and_then(Value::as_array_mut)
                        {
                            entries.push(plan.clone());
                        }
                    }
                    data.config = Some(config);
                    data.sync_advanced();
                    self.program_form = ProgramForm {
                        remember_pid: true,
                        ..ProgramForm::default()
                    };
                    settings::save_config(shared, &data.config, "Program added.", Reload::Config)
                }
                Err(err) => shared.fail(format!("Add program failed: {err}")),
            },
            Message::ProgramRemove(index) => {
                let Some(mut config) = data.config.clone() else {
                    return Task::none();
                };
                let mut removed_pid = None;
                if let Some(entries) = config.get_mut("onStart").and_then(Value::as_array_mut) {
                    if index < entries.len() {
                        let removed = entries.remove(index);
                        let re = Regex::new(r"\$STATE_DIR/([A-Za-z0-9._-]+)\.pid").ok();
                        removed_pid = removed
                            .as_str()
                            .and_then(|text| re.and_then(|re| re.captures(text)))
                            .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()));
                    }
                }
                if let Some(pid) = removed_pid {
                    if let Some(entries) = config.get_mut("onDestroy").and_then(Value::as_array_mut)
                    {
                        entries.retain(|entry| {
                            !data::command_text(entry).contains(&format!("{pid}.pid"))
                        });
                    }
                }
                data.config = Some(config);
                data.sync_advanced();
                settings::save_config(shared, &data.config, "Program removed.", Reload::Config)
            }
            Message::RunJarToggle { name, enabled } => {
                let Some(mut config) = data.config.clone() else {
                    return Task::none();
                };
                if !config.get("onStart").is_some_and(Value::is_array) {
                    data::set_path(&mut config, "onStart", json!([]));
                }
                if let Some(entries) = config.get_mut("onStart").and_then(Value::as_array_mut) {
                    let key = name.to_lowercase();
                    entries.retain(|entry| match run_jar_name(&data::command_text(entry)) {
                        Some(existing) => existing.to_lowercase() != key,
                        None => true,
                    });
                    if enabled {
                        entries.push(json!(format!("$HYPRMCSR run-jar {name}")));
                    }
                }
                data.config = Some(config);
                data.sync_advanced();
                let label = if enabled {
                    "run-jar program enabled."
                } else {
                    "run-jar program disabled."
                };
                settings::save_config(shared, &data.config, label, Reload::Config)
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
            let state = if program.enabled {
                "Enabled"
            } else {
                "Disabled"
            };
            let label: Element<Message> = if program.enabled {
                t_ok(state).size(12).into()
            } else {
                t_muted(state).size(12).into()
            };
            runjars = runjars.push(
                row![
                    column![text(program.name.clone()).size(15), t_muted(meta).size(11)].spacing(1),
                    horizontal_space(),
                    label,
                    button(text(if program.enabled { "Disable" } else { "Enable" }))
                        .on_press(Message::RunJarToggle {
                            name: program.name.clone(),
                            enabled: !program.enabled,
                        })
                        .style(style::secondary_button),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }

        let runjar_card = card(
            column![
                text("run-jar programs").size(17),
                t_muted(
                    "Programs from repositories.json started with $HYPRMCSR run-jar. Toggling writes to onStart.",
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
                    t_muted(command).size(12),
                    horizontal_space(),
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
