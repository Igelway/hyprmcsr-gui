//! Typed, per-window notices replacing the old global error/notice strings.
//!
//! A notice is bound to the window that triggered it and, optionally, to a
//! concrete place inside that window (a Settings tab or a corner toast).
//! The action key lets a later success of the same action resolve exactly that
//! notice without touching notices from unrelated actions.

use std::time::{Duration, Instant};

use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, text};
use iced::{Alignment, Color, Element, Fill, Length, Theme};

use crate::settings::SettingsTab;
use crate::style;
use crate::ui::{icon_button, tip};

/// Maximum width of a compact notice card.
pub const CARD_MAX_WIDTH: f32 = 340.0;

/// How a notice is shown and how long it lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warning,
    Error,
}

impl Level {
    #[cfg(test)]
    pub fn is_error(self) -> bool {
        matches!(self, Level::Error)
    }

    fn label(self) -> &'static str {
        match self {
            Level::Info => "Info",
            Level::Success => "Saved",
            Level::Warning => "Warning",
            Level::Error => "Error",
        }
    }

    /// Errors stay until dismissed; everything else expires unless pushed as
    /// sticky.
    fn is_sticky(self) -> bool {
        matches!(self, Level::Error)
    }

    fn ttl(self) -> Duration {
        match self {
            Level::Info | Level::Success => Duration::from_secs(5),
            Level::Warning => Duration::from_secs(10),
            Level::Error => Duration::from_secs(0),
        }
    }

    pub fn color(self) -> Color {
        match self {
            Level::Info => style::accent(),
            Level::Success => style::ok(),
            Level::Warning => style::warn(),
            Level::Error => style::danger(),
        }
    }

    fn text_style(self) -> fn(&Theme) -> iced::widget::text::Style {
        match self {
            Level::Info => style::accent_text,
            Level::Success => style::ok_text,
            Level::Warning => style::warn_text,
            Level::Error => style::danger_text,
        }
    }
}

/// The window a notice belongs to. A notice is only ever rendered in its own
/// window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Main,
    Settings,
}

/// Where the notice is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Corner overlay for feedback without a natural inline place.
    Toast,
    /// Above the body of a specific Settings tab.
    SettingsTab(SettingsTab),
    /// Corner overlay of the separate Projector editor window.
    ProjectorEditor,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub id: u64,
    pub level: Level,
    pub origin: Origin,
    pub place: Place,
    /// Identifies the action that produced the notice.
    pub action: String,
    pub title: String,
    /// Raw technical detail (e.g. RPC code/kind/message), hidden until asked for.
    pub detail: Option<String>,
    pub expanded: bool,
    expires_at: Option<Instant>,
}

impl Notice {
    fn is_expired(&self, now: Instant) -> bool {
        self.expires_at.is_some_and(|deadline| now >= deadline)
    }
}

/// Optional retry action carried inline by a notice card.
#[derive(Debug, Clone)]
pub struct NoticeRetry<M> {
    pub message: M,
    pub enabled: bool,
}

/// The notice list held by [`crate::app::Shared`].
#[derive(Debug, Default)]
pub struct Notices {
    next_id: u64,
    items: Vec<Notice>,
}

impl Notices {
    /// Adds a notice, replacing any earlier notice for the same window and
    /// action so repeated failures do not stack.
    pub fn push(
        &mut self,
        level: Level,
        origin: Origin,
        place: Place,
        action: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        let now = Instant::now();
        let action = action.into();
        self.items
            .retain(|notice| !(notice.origin == origin && notice.action == action));
        self.next_id += 1;
        let id = self.next_id;
        let expires_at = (!level.is_sticky()).then(|| now + level.ttl());
        self.items.push(Notice {
            id,
            level,
            origin,
            place,
            action,
            title: title.into(),
            detail,
            expanded: false,
            expires_at,
        });
        id
    }

    /// Adds a notice that stays until explicitly dismissed, even for levels
    /// that normally expire.
    pub fn push_sticky(
        &mut self,
        level: Level,
        origin: Origin,
        place: Place,
        action: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        let id = self.push(level, origin, place, action, title, detail);
        if let Some(notice) = self.items.iter_mut().find(|notice| notice.id == id) {
            notice.expires_at = None;
        }
        id
    }

    /// Drops the notice for one action after that action succeeded.
    pub fn resolve(&mut self, origin: Origin, action: &str) {
        self.items
            .retain(|notice| !(notice.origin == origin && notice.action == action));
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|notice| notice.id != id);
    }

    pub fn toggle_detail(&mut self, id: u64) {
        if let Some(notice) = self.items.iter_mut().find(|notice| notice.id == id) {
            notice.expanded = !notice.expanded;
        }
    }

    pub fn expire(&mut self, now: Instant) {
        self.items.retain(|notice| !notice.is_expired(now));
    }

    #[cfg(test)]
    pub fn items(&self) -> &[Notice] {
        &self.items
    }

    pub fn in_window(&self, origin: Origin) -> impl Iterator<Item = &Notice> {
        self.items
            .iter()
            .filter(move |notice| notice.origin == origin)
    }

    pub fn at(&self, place: Place) -> impl Iterator<Item = &Notice> {
        self.items
            .iter()
            .filter(move |notice| notice.place == place)
    }

    pub fn toasts(&self, origin: Origin) -> impl Iterator<Item = &Notice> {
        self.in_window(origin)
            .filter(|notice| notice.place == Place::Toast)
    }

    /// The newest notice in a window, used by the single-line compact row.
    pub fn latest_in_window(&self, origin: Origin) -> Option<&Notice> {
        self.items
            .iter()
            .rev()
            .find(|notice| notice.origin == origin)
    }
}

/// Text copied to the clipboard for a notice: the title plus details.
pub fn copy_payload(notice: &Notice) -> String {
    match &notice.detail {
        Some(detail) => format!("{}\n{detail}", notice.title),
        None => notice.title.clone(),
    }
}

/// Renders one notice as a compact card with a coloured left accent, dismiss
/// action, optional detail disclosure, copy action and optional retry.
pub fn view<'a, M, D, T, C>(
    notice: &'a Notice,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
) -> Element<'a, M>
where
    M: Clone + 'a,
    D: Fn(u64) -> M + 'a,
    T: Fn(u64) -> M + 'a,
    C: Fn(String) -> M + 'a,
{
    view_with_retry(notice, None, on_dismiss, on_toggle, on_copy)
}

/// Compact notice card with an optional inline retry action.
pub fn view_with_retry<'a, M, D, T, C>(
    notice: &'a Notice,
    retry: Option<NoticeRetry<M>>,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
) -> Element<'a, M>
where
    M: Clone + 'a,
    D: Fn(u64) -> M + 'a,
    T: Fn(u64) -> M + 'a,
    C: Fn(String) -> M + 'a,
{
    let mut body = column![
        row![
            text(notice.level.label())
                .size(10.5)
                .style(notice.level.text_style()),
            text(notice.title.clone())
                .size(12)
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph),
            icon_button(
                "×",
                "Dismiss notice",
                on_dismiss(notice.id),
                style::secondary_button,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Start),
    ]
    .spacing(6)
    .width(Fill);

    if notice.expanded {
        if let Some(detail) = &notice.detail {
            body = body.push(
                text(detail.clone())
                    .size(10)
                    .style(style::muted_text)
                    .width(Fill)
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
    }

    let has_copy = notice.detail.is_some() || notice.level == Level::Error;
    let has_controls = notice.detail.is_some() || has_copy || retry.is_some();
    if has_controls {
        let mut controls = row![].spacing(6).align_y(Alignment::Center);
        if notice.detail.is_some() {
            let (glyph, label) = if notice.expanded {
                ("▾", "Hide details")
            } else {
                ("▸", "Show details")
            };
            controls = controls.push(icon_button(
                glyph,
                label,
                on_toggle(notice.id),
                style::tab_button,
            ));
        }
        if has_copy {
            controls = controls.push(small_button("Copy", Some(on_copy(copy_payload(notice)))));
        }
        if let Some(retry) = retry {
            let enabled = retry.enabled;
            let retry_button = small_button("Retry", enabled.then_some(retry.message));
            controls = controls.push(tip(retry_button, "Retry the last failed action."));
        }
        body = body.push(controls);
    }

    let accent = container(text(""))
        .width(4)
        .height(Fill)
        .style(style::stripe(notice.level.color()));
    let card = row![accent, body]
        .spacing(10)
        .width(Fill)
        .align_y(Alignment::Start);
    container(card)
        .padding(10)
        .width(Fill)
        .max_width(CARD_MAX_WIDTH)
        .style(style::notice_card)
        .into()
}

fn small_button<'a, M: Clone + 'a>(label: &'static str, on_press: Option<M>) -> Element<'a, M> {
    let button = button(text(label).size(10.5))
        .padding([3, 6])
        .style(style::secondary_button);
    match on_press {
        Some(message) => button.on_press(message).into(),
        None => button.into(),
    }
}

/// Builds the corner overlay for a window's toast notices. Returns `None` when
/// there is nothing to show so callers can skip the [`iced::widget::Stack`].
pub fn overlay<'a, M, D, T, C>(
    notices: impl IntoIterator<Item = &'a Notice>,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
) -> Option<Element<'a, M>>
where
    M: Clone + 'a,
    D: Fn(u64) -> M + Clone + 'a,
    T: Fn(u64) -> M + Clone + 'a,
    C: Fn(String) -> M + Clone + 'a,
{
    overlay_cards(notices.into_iter().map(|notice| {
        view(
            notice,
            on_dismiss.clone(),
            on_toggle.clone(),
            on_copy.clone(),
        )
    }))
}

/// Builds the corner overlay with a retry resolver for notices that offer one.
pub fn overlay_with_retry<'a, M, R, D, T, C>(
    notices: impl IntoIterator<Item = &'a Notice>,
    retry: R,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
) -> Option<Element<'a, M>>
where
    M: Clone + 'a,
    R: Fn(&Notice) -> Option<NoticeRetry<M>> + Clone + 'a,
    D: Fn(u64) -> M + Clone + 'a,
    T: Fn(u64) -> M + Clone + 'a,
    C: Fn(String) -> M + Clone + 'a,
{
    overlay_cards(notices.into_iter().map(|notice| {
        view_with_retry(
            notice,
            retry(notice),
            on_dismiss.clone(),
            on_toggle.clone(),
            on_copy.clone(),
        )
    }))
}

fn overlay_cards<'a, M: 'a>(
    cards: impl IntoIterator<Item = Element<'a, M>>,
) -> Option<Element<'a, M>> {
    let mut stack: Column<'a, M> = column![].spacing(8).width(Length::Fixed(CARD_MAX_WIDTH));
    let mut any = false;
    for card in cards {
        any = true;
        stack = stack.push(card);
    }
    any.then(|| {
        container(stack)
            .padding(16)
            .width(Fill)
            .height(Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .into()
    })
}

#[cfg(test)]
mod tests {
    use super::{Level, Notices, Origin, Place};
    use std::time::{Duration, Instant};

    fn push(notices: &mut Notices, level: Level, origin: Origin, action: &str) {
        notices.push(level, origin, Place::Toast, action, action, None);
    }

    #[test]
    fn info_and_success_expire_but_errors_stay() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Info, Origin::Main, "info");
        push(&mut notices, Level::Success, Origin::Main, "success");
        push(&mut notices, Level::Error, Origin::Main, "error");

        notices.expire(Instant::now() + Duration::from_secs(3600));

        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["error"]);
    }

    #[test]
    fn sticky_notice_survives_expiry() {
        let mut notices = Notices::default();
        notices.push_sticky(
            Level::Info,
            Origin::Main,
            Place::Toast,
            "update.check",
            "Update available",
            None,
        );

        notices.expire(Instant::now() + Duration::from_secs(3600));

        assert_eq!(notices.items().len(), 1);
        assert_eq!(notices.items()[0].action, "update.check");
    }

    #[test]
    fn dismiss_removes_only_the_selected_notice() {
        let mut notices = Notices::default();
        let first = notices.push(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "first",
            "first",
            None,
        );
        notices.push(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "second",
            "second",
            None,
        );

        notices.dismiss(first);

        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["second"]);
    }

    #[test]
    fn latest_in_window_prefers_newest_and_dismiss_reveals_previous() {
        let mut notices = Notices::default();
        notices.push(
            Level::Info,
            Origin::Main,
            Place::Toast,
            "older",
            "older",
            None,
        );
        let newest = notices.push(
            Level::Info,
            Origin::Main,
            Place::Toast,
            "newer",
            "newer",
            None,
        );

        assert_eq!(
            notices
                .latest_in_window(Origin::Main)
                .map(|n| n.action.as_str()),
            Some("newer")
        );

        notices.dismiss(newest);
        assert_eq!(
            notices
                .latest_in_window(Origin::Main)
                .map(|n| n.action.as_str()),
            Some("older")
        );
    }

    #[test]
    fn notices_are_filtered_by_window() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Error, Origin::Main, "main");
        push(&mut notices, Level::Error, Origin::Settings, "settings");

        let main: Vec<_> = notices.in_window(Origin::Main).collect();
        let settings: Vec<_> = notices.in_window(Origin::Settings).collect();

        assert_eq!(main.len(), 1);
        assert_eq!(main[0].action, "main");
        assert_eq!(settings.len(), 1);
        assert_eq!(settings[0].action, "settings");
    }

    #[test]
    fn same_action_success_resolves_only_its_notice() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Error, Origin::Main, "session.start");
        push(&mut notices, Level::Error, Origin::Main, "jars.run");

        notices.resolve(Origin::Main, "session.start");

        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["jars.run"]);
    }

    #[test]
    fn unrelated_action_does_not_clear_a_notice() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Error, Origin::Settings, "modes.save");

        notices.resolve(Origin::Settings, "programs.add");

        assert_eq!(notices.items().len(), 1);
    }

    #[test]
    fn pushing_the_same_action_replaces_instead_of_stacking() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Error, Origin::Main, "status");
        push(&mut notices, Level::Error, Origin::Main, "status");

        assert_eq!(notices.items().len(), 1);
    }

    #[test]
    fn tab_place_filters_to_the_originating_tab() {
        let mut notices = Notices::default();
        notices.push(
            Level::Error,
            Origin::Settings,
            Place::SettingsTab(crate::settings::SettingsTab::Modes),
            "modes.save",
            "failed",
            None,
        );
        notices.push(
            Level::Error,
            Origin::Settings,
            Place::SettingsTab(crate::settings::SettingsTab::Profile),
            "profiles.save",
            "failed",
            None,
        );

        let modes: Vec<_> = notices
            .at(Place::SettingsTab(crate::settings::SettingsTab::Modes))
            .collect();
        assert_eq!(modes.len(), 1);
        assert_eq!(modes[0].action, "modes.save");
    }
}
