use iced::widget::{button, column, row, rule, space, text, text_input};
use iced::{Alignment, Element, Length, Task};
use regex::Regex;

use crate::app::{self, Shared};
use crate::client;
use crate::settings::{self, ConfirmAction, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_muted, tip};
use hyprmcsr_core::protocol::Request;

#[derive(Debug, Clone, Default)]
pub struct RepoForm {
    pub original: Option<String>,
    pub name: String,
    pub slug: String,
}

#[derive(Default)]
pub struct Tab {
    pub repo_form: RepoForm,
}

#[derive(Debug, Clone)]
pub enum Message {
    RepoName(String),
    RepoSlug(String),
    RepoSave,
    RepoEdit(String),
    RepoReset,
    RequestDeleteRepo(String),
    ConfirmDeleteRepo(String),
    OpenRepo(String),
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::RepoName(_)
                | Message::RepoSlug(_)
                | Message::RepoSave
                | Message::RepoEdit(_)
                | Message::RepoReset
                | Message::RequestDeleteRepo(_)
                | Message::ConfirmDeleteRepo(_)
        )
    }
}

impl Tab {
    pub fn has_unsaved_changes(&self, shared: &Shared) -> bool {
        match &self.repo_form.original {
            Some(original) => {
                let saved = shared
                    .jars
                    .as_ref()
                    .and_then(|jars| jars.repositories.get(original));
                match saved {
                    Some(slug) => self.repo_form.name != *original || self.repo_form.slug != *slug,
                    None => true,
                }
            }
            None => {
                !self.repo_form.name.trim().is_empty() || !self.repo_form.slug.trim().is_empty()
            }
        }
    }

    pub fn discard(&mut self) {
        self.repo_form = RepoForm::default();
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::RepoName(value) => {
                self.repo_form.name = value;
                Task::none()
            }
            Message::RepoSlug(value) => {
                self.repo_form.slug = value;
                Task::none()
            }
            Message::RepoSave => {
                let name = self.repo_form.name.trim().to_string();
                let slug = self.repo_form.slug.trim().to_string();
                if !settings::valid_name(&name) {
                    return shared.fail_settings(
                        SettingsTab::Tools,
                        "tools.repo",
                        "Invalid repository name.",
                    );
                }
                let slug_ok = Regex::new(r"^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$")
                    .map(|re| re.is_match(&slug))
                    .unwrap_or(false);
                if !slug_ok {
                    return shared.fail_settings(
                        SettingsTab::Tools,
                        "tools.repo",
                        "Invalid GitHub repository. Expected owner/repo.",
                    );
                }
                shared.busy = true;
                let original = self.repo_form.original.clone();
                let label = if original.is_some() {
                    format!("Repository “{name}” updated.")
                } else {
                    format!("Repository “{name}” added.")
                };
                let task = match original {
                    Some(original) => app::rpc_task(
                        Some(shared.profile.clone()),
                        Request::RepositoriesUpdate {
                            name: original,
                            repository: slug,
                            new_name: Some(name),
                        },
                        move |result| {
                            settings::done_message(
                                label.clone(),
                                "tools.repo",
                                SettingsTab::Tools,
                                Reload::Jars,
                                result,
                            )
                        },
                    ),
                    None => app::rpc_task(
                        Some(shared.profile.clone()),
                        Request::RepositoriesAdd {
                            name,
                            repository: slug,
                        },
                        move |result| {
                            settings::done_message(
                                label.clone(),
                                "tools.repo",
                                SettingsTab::Tools,
                                Reload::Jars,
                                result,
                            )
                        },
                    ),
                };
                self.repo_form = RepoForm::default();
                task
            }
            Message::RepoEdit(name) => {
                let slug = shared
                    .jars
                    .as_ref()
                    .and_then(|jars| jars.repositories.get(&name))
                    .cloned()
                    .unwrap_or_default();
                self.repo_form = RepoForm {
                    original: Some(name.clone()),
                    name,
                    slug,
                };
                Task::none()
            }
            Message::RepoReset => {
                self.repo_form = RepoForm::default();
                Task::none()
            }
            Message::RequestDeleteRepo(name) => {
                data.confirm = Some((
                    format!("Delete repository “{name}”?"),
                    ConfirmAction::Repo(name),
                ));
                Task::none()
            }
            Message::ConfirmDeleteRepo(name) => {
                data.confirm = None;
                shared.busy = true;
                let label = format!("Repository “{name}” removed.");
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::RepositoriesRemove { name },
                    move |result| {
                        settings::done_message(
                            label.clone(),
                            "tools.repo",
                            SettingsTab::Tools,
                            Reload::Jars,
                            result,
                        )
                    },
                )
            }
            Message::OpenRepo(slug) => {
                if let Err(err) = client::open_url(&format!("https://github.com/{slug}")) {
                    return shared.fail_settings(SettingsTab::Tools, "tools.open-repo", err);
                }
                Task::none()
            }
        }
    }

    pub fn view(&self, _data: &Data, shared: &Shared) -> Element<'_, Message> {
        let mut repos = column![].spacing(6);
        let repositories = shared
            .jars
            .as_ref()
            .map(|jars| jars.repositories.clone())
            .unwrap_or_default();
        if repositories.is_empty() {
            repos = repos.push(t_muted("No repositories configured yet."));
        }
        for (name, slug) in repositories {
            repos = repos.push(
                row![
                    column![text(name.clone()).size(14), t_muted(slug.clone()).size(11)].spacing(1),
                    space::horizontal(),
                    tip(
                        button(text("Open"))
                            .on_press(Message::OpenRepo(slug.clone()))
                            .style(style::secondary_button),
                        "Open this repository on GitHub.",
                    ),
                    edit_button(
                        "Load this repository into the form for editing.",
                        Message::RepoEdit(name.clone()),
                    ),
                    delete_button(
                        "Remove this repository after confirmation.",
                        Message::RequestDeleteRepo(name.clone()),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        let form_title = match &self.repo_form.original {
            Some(name) => format!("Edit repository “{name}”"),
            None => "Add repository".to_string(),
        };
        let repos_card = card(
            column![
                text("Repositories").size(17),
                t_muted("Used by run-jar programs.").size(12),
                repos,
                rule::horizontal(1),
                text(form_title).size(15),
                row![
                    column![
                        t_muted("Name"),
                        text_input("e.g. Ninjabrain-Bot", &self.repo_form.name)
                            .on_input(Message::RepoName)
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    column![
                        t_muted("GitHub repository"),
                        text_input("owner/repo", &self.repo_form.slug).on_input(Message::RepoSlug)
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                ]
                .spacing(12),
                row![
                    tip(
                        button(text(if self.repo_form.original.is_some() {
                            "Save changes"
                        } else {
                            "Add repository"
                        }))
                        .on_press(Message::RepoSave)
                        .style(style::primary_button),
                        "Save the repository name and GitHub slug.",
                    ),
                    tip(
                        button(text("Reset"))
                            .on_press(Message::RepoReset)
                            .style(style::secondary_button),
                        "Clear the form without changing saved repositories.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(12),
        );

        let mut jars = column![].spacing(4);
        let installed = shared
            .jars
            .as_ref()
            .map(|jars| jars.installed.clone())
            .unwrap_or_default();
        if installed.is_empty() {
            jars = jars.push(t_muted(
                "No JARs found. They appear after a tool has run once.",
            ));
        }
        for jar in installed {
            jars = jars.push(t_muted(jar).size(12));
        }
        let jars_card = card(column![text("Installed JARs").size(17), jars].spacing(12));

        column![repos_card, jars_card].spacing(14).into()
    }
}
