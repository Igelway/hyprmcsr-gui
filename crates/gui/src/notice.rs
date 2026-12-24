//! Typed, per-window notices replacing the old global error/notice strings.
//!
//! A notice is bound to the window that triggered it and, optionally, to a
//! concrete place inside that window (a Settings tab or a corner toast).
//! The action key lets a later success of the same action resolve exactly that
//! notice without touching notices from unrelated actions.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, mouse_area, opaque, row, text};
use iced::{Alignment, Color, Element, Fill, Length, Padding, Theme};

use crate::icons::Icon;
use crate::settings::SettingsTab;
use crate::style;
use crate::ui::{icon_action_sized, icon_button, tip};

/// Maximum width of a compact notice card.
pub const CARD_MAX_WIDTH: f32 = 340.0;

/// Maximum number of toast cards rendered in one overlay. When more are
/// pending, errors and sticky notices rank first, then the newest notices;
/// hidden notices stay in [`Notices`] until they expire or are resolved.
pub const MAX_VISIBLE_TOASTS: usize = 4;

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
            Level::Success => "Success",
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

/// A UI region whose hover pauses notice countdowns. Hovering any scope freezes
/// every toast stack; deadlines only shift when the last hovered scope ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HoverScope {
    Main,
    Settings,
    ProjectorEditor,
}

impl HoverScope {
    fn matches(self, notice: &Notice) -> bool {
        match self {
            HoverScope::Main => notice.origin == Origin::Main && notice.place == Place::Toast,
            HoverScope::Settings => {
                notice.origin == Origin::Settings && notice.place == Place::Toast
            }
            HoverScope::ProjectorEditor => {
                notice.origin == Origin::Settings && notice.place == Place::ProjectorEditor
            }
        }
    }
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
    /// Sticky notices have no deadline and stay until dismissed or resolved.
    pub fn is_sticky(&self) -> bool {
        self.expires_at.is_none()
    }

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
    /// Toast stacks currently hovered. Deadlines stay frozen while this is
    /// non-empty.
    hovered: BTreeSet<HoverScope>,
    /// Instant the current multi-scope pause began; deadlines stay frozen while
    /// `hovered` is non-empty and are shifted by the total pause duration only
    /// once the last scope resumes.
    paused_since: Option<Instant>,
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
        // Errors stay sticky; warnings with details expose disclosure/copy or
        // remediation information and must not auto-expire either.
        let sticky = level.is_sticky() || (level == Level::Warning && detail.is_some());
        // A notice pushed during a pause starts its countdown from the pause
        // start, so shifting deadlines on resume gives it the full TTL.
        let base = self.paused_since.unwrap_or(now);
        let expires_at = (!sticky).then(|| base + level.ttl());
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

    /// Drops every notice that belongs to one window, for example when that
    /// window is closed.
    pub fn clear_origin(&mut self, origin: Origin) {
        self.items.retain(|notice| notice.origin != origin);
    }

    /// Drops every notice bound to one place, for example a Settings tab that
    /// is being reloaded.
    pub fn clear_place(&mut self, place: Place) {
        self.items.retain(|notice| notice.place != place);
    }

    /// Drops every notice bound to a Settings tab.
    pub fn clear_tab_notices(&mut self) {
        self.items
            .retain(|notice| !matches!(notice.place, Place::SettingsTab(_)));
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|notice| notice.id != id);
    }

    pub fn toggle_detail(&mut self, id: u64) {
        if let Some(notice) = self.items.iter_mut().find(|notice| notice.id == id) {
            notice.expanded = !notice.expanded;
        }
    }

    /// Opens a notice's details, e.g. when its compact toast is clicked.
    pub fn expand_notice(&mut self, id: u64) {
        if let Some(notice) = self.items.iter_mut().find(|notice| notice.id == id) {
            notice.expanded = true;
        }
    }

    pub fn expire(&mut self, now: Instant) {
        self.prune_stale_hover_scopes(now);
        if self.paused_since.is_some() {
            return;
        }
        self.items.retain(|notice| !notice.is_expired(now));
    }

    /// Freezes countdowns while the user hovers a toast stack. Multiple scopes
    /// can be hovered at once; the pause starts with the first and ends only
    /// when the last one leaves.
    pub fn pause(&mut self, scope: HoverScope, now: Instant) {
        if self.hovered.contains(&scope) {
            return;
        }
        let starting = self.paused_since.is_none();
        if starting {
            self.expire(now);
        }
        self.hovered.insert(scope);
        if starting {
            self.paused_since = Some(now);
        }
    }

    /// Ends one hover scope; deadlines shift only when the last hovered scope
    /// ends so moving between stacks cannot resume prematurely.
    pub fn resume(&mut self, scope: HoverScope, now: Instant) {
        if !self.hovered.remove(&scope) {
            return;
        }
        if self.hovered.is_empty() {
            self.resume_pause(now);
        }
    }

    /// Restarts frozen countdowns with their remaining time intact.
    fn resume_pause(&mut self, now: Instant) {
        let Some(since) = self.paused_since.take() else {
            return;
        };
        let elapsed = now.saturating_duration_since(since);
        for notice in &mut self.items {
            if let Some(deadline) = &mut notice.expires_at {
                *deadline += elapsed;
            }
        }
    }

    /// Removes hover scopes whose toast stack no longer has a matching notice,
    /// so a region that unmounted under the pointer cannot keep deadlines
    /// paused forever.
    fn prune_stale_hover_scopes(&mut self, now: Instant) {
        if self.hovered.is_empty() {
            return;
        }
        let stale: Vec<HoverScope> = self
            .hovered
            .iter()
            .copied()
            .filter(|scope| !self.items.iter().any(|notice| scope.matches(notice)))
            .collect();
        for scope in stale {
            self.hovered.remove(&scope);
        }
        if self.hovered.is_empty() {
            self.resume_pause(now);
        }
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
                .size(12)
                .style(notice.level.text_style()),
            text(notice.title.clone())
                .size(12)
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph),
            icon_action_sized(
                Icon::Close,
                "Dismiss notice",
                Some(on_dismiss(notice.id)),
                style::secondary_button,
                28.0,
                28.0,
                13.0,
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
            let (icon, label) = if notice.expanded {
                (Icon::ChevronDown, "Hide details")
            } else {
                (Icon::ChevronRight, "Show details")
            };
            controls = controls.push(icon_button(
                icon,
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

    let card = container(body)
        .padding(10)
        .width(Fill)
        .style(style::notice_card_inset);
    container(card)
        .padding(Padding {
            left: 4.0,
            ..Padding::ZERO
        })
        .width(Fill)
        .max_width(CARD_MAX_WIDTH)
        .style(style::notice_card_frame(notice.level.color()))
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
/// At most [`MAX_VISIBLE_TOASTS`] cards are shown; pass `on_hover` to pause
/// countdowns while the stack is hovered.
pub fn overlay<'a, M, D, T, C, H>(
    notices: impl IntoIterator<Item = &'a Notice>,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
    on_hover: H,
) -> Option<Element<'a, M>>
where
    M: Clone + 'a,
    D: Fn(u64) -> M + Clone + 'a,
    T: Fn(u64) -> M + Clone + 'a,
    C: Fn(String) -> M + Clone + 'a,
    H: Fn(bool) -> M + Clone + 'a,
{
    overlay_cards(
        select_visible(notices).into_iter().map(|notice| {
            view(
                notice,
                on_dismiss.clone(),
                on_toggle.clone(),
                on_copy.clone(),
            )
        }),
        on_hover,
    )
}

/// Builds the corner overlay with a retry resolver for notices that offer one.
pub fn overlay_with_retry<'a, M, R, D, T, C, H>(
    notices: impl IntoIterator<Item = &'a Notice>,
    retry: R,
    on_dismiss: D,
    on_toggle: T,
    on_copy: C,
    on_hover: H,
) -> Option<Element<'a, M>>
where
    M: Clone + 'a,
    R: Fn(&Notice) -> Option<NoticeRetry<M>> + Clone + 'a,
    D: Fn(u64) -> M + Clone + 'a,
    T: Fn(u64) -> M + Clone + 'a,
    C: Fn(String) -> M + Clone + 'a,
    H: Fn(bool) -> M + Clone + 'a,
{
    overlay_cards(
        select_visible(notices).into_iter().map(|notice| {
            view_with_retry(
                notice,
                retry(notice),
                on_dismiss.clone(),
                on_toggle.clone(),
                on_copy.clone(),
            )
        }),
        on_hover,
    )
}

/// Bounds a toast stack to [`MAX_VISIBLE_TOASTS`], keeping errors first then
/// sticky notices, and filling the rest with the newest notices. The selected
/// subset is returned in original (oldest-to-newest) order.
fn select_visible<'a>(notices: impl IntoIterator<Item = &'a Notice>) -> Vec<&'a Notice> {
    let notices: Vec<&Notice> = notices.into_iter().collect();
    if notices.len() <= MAX_VISIBLE_TOASTS {
        return notices;
    }
    let mut ranked: Vec<usize> = (0..notices.len()).collect();
    ranked.sort_by_key(|&index| {
        let notice = notices[index];
        (
            std::cmp::Reverse((notice.level == Level::Error, notice.is_sticky(), notice.id)),
            index,
        )
    });
    ranked.truncate(MAX_VISIBLE_TOASTS);
    ranked.sort_unstable();
    ranked.into_iter().map(|index| notices[index]).collect()
}

fn overlay_cards<'a, M: Clone + 'a, H>(
    cards: impl IntoIterator<Item = Element<'a, M>>,
    on_hover: H,
) -> Option<Element<'a, M>>
where
    H: Fn(bool) -> M + Clone + 'a,
{
    let mut stack: Column<'a, M> = column![].spacing(8).width(Length::Fixed(CARD_MAX_WIDTH));
    let mut any = false;
    for card in cards {
        any = true;
        stack = stack.push(card);
    }
    any.then(|| {
        let cards = mouse_area(opaque(stack))
            .on_enter(on_hover.clone()(true))
            .on_exit(on_hover(false));
        container(cards)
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
    use super::{HoverScope, Level, MAX_VISIBLE_TOASTS, Notices, Origin, Place, select_visible};
    use std::time::{Duration, Instant};

    fn push(notices: &mut Notices, level: Level, origin: Origin, action: &str) {
        notices.push(level, origin, Place::Toast, action, action, None);
    }

    #[test]
    fn success_uses_a_neutral_label_and_keeps_its_title() {
        let mut notices = Notices::default();
        notices.push(
            Level::Success,
            Origin::Main,
            Place::Toast,
            "session.stop",
            "Session stopped.",
            None,
        );

        assert_eq!(notices.items()[0].level.label(), "Success");
        assert_eq!(notices.items()[0].title, "Session stopped.");
        assert_eq!(Level::Info.label(), "Info");
        assert_eq!(Level::Warning.label(), "Warning");
        assert_eq!(Level::Error.label(), "Error");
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
    fn warnings_with_details_are_sticky_but_plain_warnings_expire() {
        let mut notices = Notices::default();
        notices.push(
            Level::Warning,
            Origin::Main,
            Place::Toast,
            "warn.detail",
            "warn.detail",
            Some("detail".to_string()),
        );
        notices.push(
            Level::Warning,
            Origin::Main,
            Place::Toast,
            "warn.plain",
            "warn.plain",
            None,
        );

        notices.expire(Instant::now() + Duration::from_secs(3600));

        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["warn.detail"]);
        assert!(notices.items()[0].is_sticky());
    }

    #[test]
    fn hover_pause_freezes_each_deadline_and_resume_keeps_remaining_time() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Info, Origin::Main, "info");
        push(&mut notices, Level::Warning, Origin::Main, "warning");

        let paused = Instant::now() + Duration::from_secs(4);
        notices.pause(HoverScope::Main, paused);
        notices.expire(paused + Duration::from_secs(100));
        assert_eq!(notices.items().len(), 2);

        let resumed = paused + Duration::from_secs(30);
        notices.resume(HoverScope::Main, resumed);
        // Deadlines shift to about +35s (info) and +40s (warning).
        notices.expire(resumed + Duration::from_secs(1));
        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["warning"]);

        notices.expire(resumed + Duration::from_secs(6));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn notices_pushed_while_paused_get_their_full_ttl_after_resume() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Info, Origin::Main, "old");
        let paused = Instant::now() + Duration::from_secs(2);
        notices.pause(HoverScope::Main, paused);
        push(&mut notices, Level::Info, Origin::Main, "new");
        let resumed = paused + Duration::from_secs(48);
        notices.resume(HoverScope::Main, resumed);

        notices.expire(resumed + Duration::from_secs(4));
        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["new"]);

        notices.expire(resumed + Duration::from_secs(5));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn expire_clears_a_stale_hover_scope_and_resumes_deadlines() {
        let mut notices = Notices::default();
        let id = notices.push(
            Level::Info,
            Origin::Main,
            Place::Toast,
            "first",
            "first",
            None,
        );
        let paused = Instant::now() + Duration::from_secs(1);
        notices.pause(HoverScope::Main, paused);
        notices.dismiss(id);

        // No matching Main toast remains, so the next tick drops the stale
        // scope and clears the pause.
        notices.expire(paused + Duration::from_secs(5));
        push(&mut notices, Level::Info, Origin::Main, "later");

        notices.expire(Instant::now() + Duration::from_secs(6));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn resolve_then_push_while_hovered_keeps_the_pause_and_full_ttl() {
        let mut notices = Notices::default();
        notices.push(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "session.start",
            "failed",
            None,
        );
        let paused = Instant::now() + Duration::from_secs(2);
        notices.pause(HoverScope::Main, paused);

        // Retry resolves the error and pushes the success notice synchronously
        // while the stack stays hovered.
        notices.resolve(Origin::Main, "session.start");
        push(&mut notices, Level::Success, Origin::Main, "session.start");

        notices.expire(paused + Duration::from_secs(3600));
        assert_eq!(notices.items().len(), 1);

        let resumed = paused + Duration::from_secs(100);
        notices.resume(HoverScope::Main, resumed);
        notices.expire(resumed + Duration::from_secs(4));
        assert_eq!(notices.items().len(), 1);
        notices.expire(resumed + Duration::from_secs(5));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn multiple_hover_scopes_freeze_until_the_last_one_ends() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Info, Origin::Main, "old");
        let p1 = Instant::now() + Duration::from_secs(2);
        notices.pause(HoverScope::Main, p1);
        let p2 = p1 + Duration::from_secs(5);
        notices.pause(HoverScope::Settings, p2);
        push(&mut notices, Level::Info, Origin::Settings, "during.pause");

        let r1 = p2 + Duration::from_secs(10);
        notices.resume(HoverScope::Main, r1);
        notices.expire(r1 + Duration::from_secs(3600));
        assert_eq!(notices.items().len(), 2);

        let r2 = r1 + Duration::from_secs(20);
        notices.resume(HoverScope::Settings, r2);
        // The notice pushed during the pause gets its full 5s TTL measured from
        // the end of the last hovered scope.
        notices.expire(r2 + Duration::from_secs(4));
        let actions: Vec<_> = notices.items().iter().map(|n| n.action.as_str()).collect();
        assert_eq!(actions, vec!["during.pause"]);
        notices.expire(r2 + Duration::from_secs(5));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn hover_scope_only_matches_its_own_toast_stack() {
        let mut notices = Notices::default();
        notices.push(
            Level::Info,
            Origin::Settings,
            Place::SettingsTab(crate::settings::SettingsTab::Modes),
            "tab",
            "tab",
            None,
        );
        let paused = Instant::now() + Duration::from_secs(1);
        notices.pause(HoverScope::Settings, paused);

        // Only a tab notice exists, not a Settings toast, so the stale hover
        // scope is cleared on the next tick.
        notices.expire(paused + Duration::from_secs(2));
        push(&mut notices, Level::Info, Origin::Settings, "toast");
        notices.expire(Instant::now() + Duration::from_secs(6));
        assert!(notices.at(Place::Toast).next().is_none());
        notices.expire(Instant::now() + Duration::from_secs(10));
        assert!(notices.items().is_empty());
    }

    #[test]
    fn visible_toasts_are_bounded_and_prioritize_errors_sticky_and_newest() {
        let mut notices = Notices::default();
        push(&mut notices, Level::Info, Origin::Main, "old.info");
        push(&mut notices, Level::Error, Origin::Main, "error");
        push(&mut notices, Level::Info, Origin::Main, "filler");
        notices.push_sticky(
            Level::Warning,
            Origin::Main,
            Place::Toast,
            "sticky.warning",
            "sticky.warning",
            Some("detail".to_string()),
        );
        push(&mut notices, Level::Success, Origin::Main, "new.1");
        push(&mut notices, Level::Info, Origin::Main, "new.2");
        push(&mut notices, Level::Info, Origin::Main, "new.3");
        push(&mut notices, Level::Info, Origin::Main, "new.4");

        let visible: Vec<_> = select_visible(notices.toasts(Origin::Main))
            .into_iter()
            .map(|notice| notice.action.as_str())
            .collect();
        assert_eq!(visible.len(), MAX_VISIBLE_TOASTS);
        assert_eq!(visible, vec!["error", "sticky.warning", "new.3", "new.4"]);
        // Hidden notices stay queued so errors are never silently dropped.
        assert_eq!(notices.items().len(), 8);

        let short = Notices::default();
        assert!(select_visible(short.toasts(Origin::Main)).is_empty());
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

    #[test]
    fn expanding_a_notice_opens_its_detail_without_toggling_it_closed() {
        let mut notices = Notices::default();
        let id = notices.push(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "session.start",
            "failed",
            Some("details".to_string()),
        );
        notices.expand_notice(id);
        assert!(notices.items()[0].expanded);
        notices.expand_notice(id);
        assert!(notices.items()[0].expanded);
    }
}
