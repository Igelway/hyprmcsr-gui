use std::time::{Duration, Instant};

use iced::{Size, Task, Theme, window};
use serde::de::DeserializeOwned;

use crate::client::{self, CallError, ConfigureGate, GuiSettings};
use crate::data::{self, JarsInfo, ProfileEntry, Status};
use crate::main_screen;
use crate::notice::{Level, Notices, Origin, Place};
use crate::quick_launch::QuickLaunchBar;
use crate::settings::{self, SettingsTab, projector_tab};
use hyprmcsr_core::binary_watch::{self, BinaryWatch};
use hyprmcsr_core::protocol::Request;

pub const APP_ID: &str = "hyprmcsr";

/// State shared by every screen: the selected profile, the daemon connection
/// data and the transient notices.
#[derive(Default)]
pub struct Shared {
    pub gui: GuiSettings,
    pub settings_width: f32,
    pub profiles: Vec<ProfileEntry>,
    /// Whether the initial `profiles.list` response has arrived. Before that,
    /// an empty `profiles` list only means "not loaded yet".
    pub profiles_loaded: bool,
    pub profile: String,
    pub status: Option<Status>,
    pub jars: Option<JarsInfo>,
    pub busy: bool,
    /// Optimistic window while an explicit Minecraft launch is still starting;
    /// cleared by the next status that reports the window (or by a timeout).
    pub minecraft_starting: Option<Instant>,
    pub notices: Notices,
    pub update_checking: bool,
    /// Watches this GUI's own executable so a rebuild on disk is noticed.
    /// Created once at startup; `None` when the binary cannot be stamped.
    pub binary_watch: Option<BinaryWatch>,
    /// Set once the watched binary was replaced; never reset.
    pub gui_outdated: bool,
}

fn projector_place(editor_open: bool) -> Place {
    if editor_open {
        Place::ProjectorEditor
    } else {
        Place::SettingsTab(SettingsTab::Projector)
    }
}

impl Shared {
    pub fn locked(&self) -> bool {
        self.status.as_ref().map(Status::running).unwrap_or(false)
    }

    /// True once the profile list loaded and turned out to be empty. Fresh
    /// installs start here: there is no active profile to call RPCs for.
    pub fn no_profile(&self) -> bool {
        self.profiles_loaded && self.profiles.is_empty()
    }

    /// True when the selected profile is known to exist. Profile-bound RPCs
    /// must not run before this is true.
    pub fn profile_ready(&self) -> bool {
        self.profiles_loaded && self.profiles.iter().any(|entry| entry.name == self.profile)
    }

    pub fn persist_gui(&mut self) {
        self.gui.profile = self.profile.clone();
        self.gui.save();
    }

    pub fn notify(
        &mut self,
        level: Level,
        origin: Origin,
        place: Place,
        action: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        self.notices
            .push(level, origin, place, action, title, detail)
    }

    pub fn notify_sticky(
        &mut self,
        level: Level,
        origin: Origin,
        place: Place,
        action: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        self.notices
            .push_sticky(level, origin, place, action, title, detail)
    }

    pub fn notify_gui_outdated(&mut self) -> u64 {
        self.notify_sticky(
            Level::Info,
            Origin::Main,
            Place::Toast,
            "version.outdated",
            "hyprmcsr was updated on disk",
            Some(
                "Restart this window to use the new build; the daemon restarts itself when no session is running."
                    .to_string(),
            ),
        )
    }

    pub fn resolve(&mut self, origin: Origin, action: &str) {
        self.notices.resolve(origin, action);
    }

    pub fn dismiss(&mut self, id: u64) {
        self.notices.dismiss(id);
    }

    pub fn toggle_detail(&mut self, id: u64) {
        self.notices.toggle_detail(id);
    }

    pub fn fail(
        &mut self,
        origin: Origin,
        place: Place,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.fail_with(origin, place, action, title, None)
    }

    pub fn fail_with(
        &mut self,
        origin: Origin,
        place: Place,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.busy = false;
        self.notify(Level::Error, origin, place, action, title, detail);
        Task::none()
    }

    pub fn fail_settings(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.fail(Origin::Settings, Place::SettingsTab(tab), action, title)
    }

    pub fn fail_settings_with(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.fail_with(
            Origin::Settings,
            Place::SettingsTab(tab),
            action,
            title,
            detail,
        )
    }

    pub fn warn_settings(
        &mut self,
        tab: SettingsTab,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.notify(
            Level::Warning,
            Origin::Settings,
            Place::SettingsTab(tab),
            action,
            title,
            None,
        );
        Task::none()
    }

    pub fn fail_projector(
        &mut self,
        editor_open: bool,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.fail_with(
            Origin::Settings,
            projector_place(editor_open),
            action,
            title,
            None,
        )
    }

    pub fn fail_projector_with(
        &mut self,
        editor_open: bool,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.fail_with(
            Origin::Settings,
            projector_place(editor_open),
            action,
            title,
            detail,
        )
    }

    pub fn warn_projector(
        &mut self,
        editor_open: bool,
        action: &str,
        title: impl Into<String>,
    ) -> Task<Message> {
        self.notify(
            Level::Warning,
            Origin::Settings,
            projector_place(editor_open),
            action,
            title,
            None,
        );
        Task::none()
    }

    pub fn fail_main(
        &mut self,
        place: Place,
        action: &str,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Task<Message> {
        self.fail_with(Origin::Main, place, action, title, detail)
    }

    /// Error text across all notices, for tests and diagnostics.
    #[cfg(test)]
    pub fn error_text(&self) -> String {
        self.notices
            .items()
            .iter()
            .filter(|notice| notice.level.is_error())
            .map(|notice| notice.title.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// Non-error notice text across all notices, for tests and diagnostics.
    #[cfg(test)]
    pub fn notice_text(&self) -> String {
        self.notices
            .items()
            .iter()
            .filter(|notice| !notice.level.is_error())
            .map(|notice| notice.title.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    WindowCloseRequested(window::Id),
    WindowResized(window::Id, Size),
    OpenSettings,
    CloseSettings,
    OpenProjectorEditor,
    CloseProjectorEditor,
    OpenRegionPicker,
    CloseRegionPicker,
    Tick,
    Refresh,
    RefreshInputAfterSession {
        profile: String,
    },
    SwitchProfile(String),

    ProfilesLoaded(Result<data::Profiles, CallError>),
    StatusLoaded(Result<Status, CallError>),
    JarsLoaded(Result<JarsInfo, CallError>),
    SetFloatWindow(bool),
    SetStopDaemonOnExit(bool),
    SetQuickLaunchBar(QuickLaunchBar),
    SetCompactMainWindow(bool),
    QuickLaunchHover(bool),
    AutoCollapseQuickLaunch(u64),
    MainWindowConfigured(u64),
    /// A keyboard event tagged with the window it came from. `listened` is true
    /// when no widget consumed it (so shortcuts may act on it).
    KeyRouting {
        window: window::Id,
        event: iced::keyboard::Event,
        listened: bool,
    },
    CopyToClipboard(String),

    Main(main_screen::Message),
    Settings(settings::Message),
}

#[derive(Default)]
pub struct App {
    pub main_id: Option<window::Id>,
    pub settings_id: Option<window::Id>,
    /// The projector editor is a real top-level window, not a modal overlay.
    pub projector_editor_id: Option<window::Id>,
    /// Last known size of the editor window; the preview computes its canvas
    /// from this so the aspect stays fixed while the window is resized.
    pub projector_editor_size: Size,
    /// The region picker is its own top-level window as well.
    pub region_picker_id: Option<window::Id>,
    pub region_picker_size: Size,
    pub shared: Shared,
    pub main: main_screen::Main,
    pub settings: settings::Settings,
    pub main_window_layout: Option<MainWindowLayout>,
    pub main_window_configure: ConfigureGate,
    pub compact_expand_generation: u64,
    pub compact_launch_hovered: bool,
}

/// How the main window is presented for the current session state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainWindowLayout {
    Stopped,
    Compact {
        bar: QuickLaunchBar,
        profile_chars: usize,
        notice: bool,
    },
    ExpandedRunning,
}

/// Full mockup window: width 900 px; height fits the stopped setup (~400) or
/// the running-expanded layout (~350, no subtitle/footnote).
pub const FULL_MAIN_WIDTH: f32 = 900.0;
pub const FULL_STOPPED_SIZE: Size = Size::new(FULL_MAIN_WIDTH, 400.0);
pub const FULL_RUNNING_SIZE: Size = Size::new(FULL_MAIN_WIDTH, 350.0);
pub const COMPACT_HEIGHT: f32 = 66.0;
/// How long an expanded compact quick-launch bar stays open before folding
/// back to the collapsed state.
pub const COMPACT_LAUNCH_AUTO_COLLAPSE: Duration = Duration::from_secs(5);
/// Compact widths are fitted to the HTML mockup's `width: fit-content`:
/// the baseline is the five-letter mockup profile `teams`; longer or shorter
/// profile names adjust the fitted width.
pub const COMPACT_BINDS_ICON_WIDTH: f32 = 18.0;
pub const COMPACT_BINDS_ICON_PROFILE_GAP: f32 = 8.0;
/// Reserved compact-row width for the binds keyboard icon beside the profile.
pub const COMPACT_BINDS_ICON_RESERVED_WIDTH: f32 =
    COMPACT_BINDS_ICON_PROFILE_GAP + COMPACT_BINDS_ICON_WIDTH;
pub const COMPACT_EXPANDED_BASE_WIDTH: f32 = 605.0;
pub const COMPACT_COLLAPSED_BASE_WIDTH: f32 = 373.0;
pub const COMPACT_HIDDEN_BASE_WIDTH: f32 = 310.0;
/// Extra width while a toast replaces the quick-launch row, so its dismiss
/// button and the expand control keep their full size even in the narrowest
/// compact mode.
pub const COMPACT_NOTICE_EXTRA_WIDTH: f32 = 64.0;

pub fn compact_main_size(bar: QuickLaunchBar, profile_chars: usize) -> Size {
    let profile_extra = profile_chars as f32 - 5.0;
    let width = match bar {
        QuickLaunchBar::Expanded => COMPACT_EXPANDED_BASE_WIDTH + profile_extra * 8.0,
        QuickLaunchBar::Collapsed => COMPACT_COLLAPSED_BASE_WIDTH + profile_extra * 8.0,
        QuickLaunchBar::Hidden => COMPACT_HIDDEN_BASE_WIDTH + profile_extra * 8.0,
    };
    Size::new(
        (width + COMPACT_BINDS_ICON_RESERVED_WIDTH).ceil(),
        COMPACT_HEIGHT,
    )
}

pub fn compact_layout_size(bar: QuickLaunchBar, profile_chars: usize, notice: bool) -> Size {
    let size = compact_main_size(bar, profile_chars);
    if !notice {
        return size;
    }
    Size::new(
        (size.width + COMPACT_NOTICE_EXTRA_WIDTH).ceil(),
        COMPACT_HEIGHT,
    )
}

pub fn main_window_layout(
    running: bool,
    compact: bool,
    bar: QuickLaunchBar,
    profile_chars: usize,
    notice: bool,
) -> MainWindowLayout {
    if !running {
        return MainWindowLayout::Stopped;
    }
    if compact {
        MainWindowLayout::Compact {
            bar,
            profile_chars,
            notice,
        }
    } else {
        MainWindowLayout::ExpandedRunning
    }
}

fn size_pixels(size: Size) -> (u32, u32) {
    (
        size.width.round().max(1.0) as u32,
        size.height.round().max(1.0) as u32,
    )
}

fn main_window_geometry(
    layout: MainWindowLayout,
    float_window: bool,
) -> (bool, Option<(u32, u32)>) {
    match layout {
        MainWindowLayout::Compact {
            bar,
            profile_chars,
            notice,
        } => (
            true,
            Some(size_pixels(compact_layout_size(bar, profile_chars, notice))),
        ),
        MainWindowLayout::ExpandedRunning => (true, Some(size_pixels(FULL_RUNNING_SIZE))),
        MainWindowLayout::Stopped => (float_window, Some(size_pixels(FULL_STOPPED_SIZE))),
    }
}

/// Target size, minimum size and maximum size for a main-window layout. The
/// full window cannot be shrunk below its intended layout height (400 stopped,
/// 350 running-expanded); compact stays fixed at its fitted size.
fn main_window_constraints(layout: MainWindowLayout) -> (Size, Size, Option<Size>) {
    match layout {
        MainWindowLayout::Compact {
            bar,
            profile_chars,
            notice,
        } => {
            let size = compact_layout_size(bar, profile_chars, notice);
            (size, size, Some(size))
        }
        MainWindowLayout::ExpandedRunning => (FULL_RUNNING_SIZE, FULL_RUNNING_SIZE, None),
        MainWindowLayout::Stopped => (FULL_STOPPED_SIZE, FULL_STOPPED_SIZE, None),
    }
}

pub(crate) fn rpc_task<T, M>(
    profile: Option<String>,
    request: Request,
    map: impl Fn(Result<T, CallError>) -> M + Send + 'static,
) -> Task<M>
where
    T: DeserializeOwned + Send + 'static,
    M: Send + 'static,
{
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || client::call(profile.as_deref(), request))
                .await
                .unwrap_or_else(|err| Err(CallError::message(format!("worker failed: {err}"))))
        },
        map,
    )
}

pub(crate) fn profiles_task() -> Task<Message> {
    rpc_task(None, Request::ProfilesList {}, Message::ProfilesLoaded)
}

pub(crate) fn status_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::Status {},
        Message::StatusLoaded,
    )
}

pub(crate) fn jars_task(profile: &str) -> Task<Message> {
    rpc_task(
        Some(profile.to_string()),
        Request::JarsList {},
        Message::JarsLoaded,
    )
}

pub(crate) fn core_tasks(profile: &str) -> Task<Message> {
    status_task(profile)
}

impl App {
    fn open_window_count(&self) -> usize {
        usize::from(self.main_id.is_some())
            + usize::from(self.settings_id.is_some())
            + usize::from(self.projector_editor_id.is_some())
            + usize::from(self.region_picker_id.is_some())
    }

    /// Opens the projector editor window, or focuses it when it is already
    /// open. The editor never opens twice.
    fn open_projector_editor(&mut self) -> Task<Message> {
        if let Some(id) = self.projector_editor_id {
            return window::gain_focus(id);
        }
        let settings = projector_editor_window_settings();
        self.projector_editor_size = settings.size;
        let (id, open) = window::open(settings);
        self.projector_editor_id = Some(id);
        open.map(Message::WindowOpened)
    }

    /// Closes the editor window if it is open. The tab keeps whatever edits it
    /// already holds; callers decide whether a snapshot has to be restored.
    fn close_projector_editor_window(&mut self) -> Task<Message> {
        match self.projector_editor_id.take() {
            Some(id) => window::close(id),
            None => Task::none(),
        }
    }

    /// Opens the region picker window, or focuses it when it is already open.
    fn open_region_picker(&mut self) -> Task<Message> {
        if let Some(id) = self.region_picker_id {
            return window::gain_focus(id);
        }
        let settings = region_picker_window_settings();
        self.region_picker_size = settings.size;
        let (id, open) = window::open(settings);
        self.region_picker_id = Some(id);
        open.map(Message::WindowOpened)
    }

    /// Closes the region picker window if it is open.
    fn close_region_picker_window(&mut self) -> Task<Message> {
        match self.region_picker_id.take() {
            Some(id) => window::close(id),
            None => Task::none(),
        }
    }

    /// Makes the region picker window follow the tab's open state, so a
    /// successful Apply/Esc/Enter closes it and a failed Apply keeps it open.
    fn sync_region_window(&self) -> Task<Message> {
        match (
            self.settings.region_picker_open(),
            self.region_picker_id.is_some(),
        ) {
            (true, false) => Task::done(Message::OpenRegionPicker),
            (false, true) => Task::done(Message::CloseRegionPicker),
            _ => Task::none(),
        }
    }

    /// The Settings window is going away: close the editor and the region
    /// picker too and clear their transient state. Done semantics apply, so
    /// pending edits stay in the tab.
    fn close_settings_and_editor(&mut self) -> Task<Message> {
        self.settings.close_projector_editor();
        Task::batch([
            self.close_projector_editor_window(),
            self.close_region_picker_window(),
        ])
    }

    fn desired_main_window_layout(&self) -> MainWindowLayout {
        main_window_layout(
            self.shared.locked(),
            self.shared.gui.compact_main_window,
            self.shared.gui.quick_launch_bar,
            self.shared.profile.chars().count(),
            self.shared.notices.latest_in_window(Origin::Main).is_some(),
        )
    }

    fn main_window_configure_is_current(&self, generation: u64) -> bool {
        generation == self.main_window_configure.current_generation()
    }

    fn invalidate_compact_auto_collapse(&mut self) {
        self.compact_expand_generation = self.compact_expand_generation.wrapping_add(1);
    }

    fn schedule_compact_auto_collapse(&mut self) -> Task<Message> {
        self.invalidate_compact_auto_collapse();
        let generation = self.compact_expand_generation;
        Task::perform(
            async {
                tokio::time::sleep(COMPACT_LAUNCH_AUTO_COLLAPSE).await;
            },
            move |_| Message::AutoCollapseQuickLaunch(generation),
        )
    }

    fn compact_quick_launch_expanded(&self) -> bool {
        self.shared.locked()
            && self.shared.gui.compact_main_window
            && self.shared.gui.quick_launch_bar == QuickLaunchBar::Expanded
    }

    /// Applies the compact/full presentation to the existing main window.
    /// Wayland clients cannot position themselves, so Hyprland is asked off the
    /// UI thread to resize and move the floating window. The old iced min/max
    /// hints are relaxed first and the new ones are applied only after the IPC
    /// resize+move completes; applying them early makes Hyprland clamp the
    /// window around its centre and produces a visible resize-then-jump.
    fn sync_main_window_layout(&mut self) -> Task<Message> {
        let next = self.desired_main_window_layout();
        if self.main_window_layout == Some(next) {
            return Task::none();
        }
        let was_compact_expanded = matches!(
            self.main_window_layout,
            Some(MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                ..
            })
        );
        let next_compact_expanded = matches!(
            next,
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                ..
            }
        );
        self.main_window_layout = Some(next);
        if !next_compact_expanded {
            self.compact_launch_hovered = false;
        }
        let auto_collapse = if next_compact_expanded && !was_compact_expanded {
            if self.compact_launch_hovered {
                self.invalidate_compact_auto_collapse();
                Task::none()
            } else {
                self.schedule_compact_auto_collapse()
            }
        } else {
            if !next_compact_expanded {
                self.invalidate_compact_auto_collapse();
            }
            Task::none()
        };
        // Request the ticket before any early return so layout tests without
        // a live window still observe the generation bump. A newer request
        // cancels this job and the IPC lock orders overlapping jobs.
        let ticket = self.main_window_configure.request();
        let generation = ticket.generation();
        let Some(id) = self.main_id else {
            return auto_collapse;
        };
        let (floating, hypr_size) = main_window_geometry(next, self.shared.gui.float_window);
        let anchor = client::capture_main_window_anchor();
        // Relax the old iced size hints first. Keeping the previous compact
        // max/min (or applying the new ones early) makes Hyprland clamp the
        // floating window around its centre before the IPC resize+move lands,
        // which shows as a resize followed by a jump. The new constraints are
        // applied in `MainWindowConfigured` after the anchored IPC resize.
        let relaxed = window::set_max_size(id, None).chain(window::set_min_size(id, None));
        let configure = Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                if !ticket.is_current() {
                    return;
                }
                let _ = tokio::task::spawn_blocking(move || {
                    client::configure_main_window(&ticket, floating, hypr_size, anchor);
                })
                .await;
            },
            move |_| Message::MainWindowConfigured(generation),
        );
        Task::batch([relaxed, configure, auto_collapse])
    }

    pub fn new() -> (Self, Task<Message>) {
        let gui = GuiSettings::load();
        let profile = gui.profile.clone();
        // Install (or clear) the rule before the first window maps.
        client::set_float_rule(gui.float_window);
        client::set_main_no_frame_rule(false);
        let (main_id, open) = window::open(main_window_settings());
        let app = Self {
            main_id: Some(main_id),
            shared: Shared {
                gui,
                profile,
                binary_watch: binary_watch::watched_path().and_then(BinaryWatch::new),
                ..Shared::default()
            },
            settings: settings::Settings::new(),
            main_window_layout: Some(MainWindowLayout::Stopped),
            ..Self::default()
        };

        // Load the profile list first: status/jars are profile-bound and must
        // not start a daemon for a synthetic profile that does not exist yet.
        let task = Task::batch([open.map(Message::WindowOpened), profiles_task()]);
        (app, task)
    }

    pub fn title(&self, window: window::Id) -> String {
        if Some(window) == self.projector_editor_id {
            "hyprmcsr — Projector editor".to_string()
        } else if Some(window) == self.region_picker_id {
            "hyprmcsr — Region picker".to_string()
        } else if Some(window) == self.settings_id {
            "hyprmcsr — Settings".to_string()
        } else {
            "hyprmcsr".to_string()
        }
    }

    pub fn theme(&self, _window: window::Id) -> Theme {
        Theme::Dark
    }

    pub fn view(&self, window: window::Id) -> iced::Element<'_, Message> {
        if Some(window) == self.projector_editor_id {
            self.settings
                .projector_editor_view(self.projector_editor_size, &self.shared)
                .map(Message::Settings)
        } else if Some(window) == self.region_picker_id {
            self.settings
                .projector_region_view(self.region_picker_size)
                .map(Message::Settings)
        } else if Some(window) == self.settings_id {
            self.settings.view(&self.shared).map(Message::Settings)
        } else {
            main_screen::view(&self.shared).map(Message::Main)
        }
    }

    pub fn subscription(&self) -> iced::Subscription<Message> {
        iced::Subscription::batch([
            window::close_events().map(Message::WindowClosed),
            window::close_requests().map(Message::WindowCloseRequested),
            window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            iced::event::listen_with(|event, status, window| {
                let iced::Event::Keyboard(keyboard_event) = event else {
                    return None;
                };
                Some(Message::KeyRouting {
                    window,
                    event: keyboard_event,
                    listened: status == iced::event::Status::Ignored,
                })
            }),
        ])
    }

    fn switch_profile(&mut self, name: String) -> Task<Message> {
        self.shared.profile = name;
        self.shared.notices.clear_origin(Origin::Settings);
        self.shared.persist_gui();
        self.settings.reset_for_profile();
        let close_editor = self.close_projector_editor_window();
        if self.settings_id.is_some() {
            Task::batch([
                close_editor,
                core_tasks(&self.shared.profile),
                settings::tasks(&self.shared.profile),
            ])
        } else {
            Task::batch([close_editor, core_tasks(&self.shared.profile)])
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.update_inner(message);
        Task::batch([task, self.sync_main_window_layout()])
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) => {
                let ours = Some(id) == self.main_id
                    || Some(id) == self.settings_id
                    || Some(id) == self.projector_editor_id
                    || Some(id) == self.region_picker_id;
                if ours && self.shared.gui.float_window {
                    let expected = self.open_window_count();
                    std::thread::spawn(move || client::float_current(true, expected));
                }
                Task::none()
            }
            Message::WindowClosed(id) => {
                if Some(id) == self.main_id {
                    if self.shared.gui.stop_daemon_on_exit {
                        client::stop_started_daemons();
                    }
                    // Runtime rules would otherwise survive this process.
                    client::set_float_rule(false);
                    return iced::exit();
                }
                if Some(id) == self.settings_id {
                    self.settings_id = None;
                    self.shared.notices.clear_origin(Origin::Settings);
                    // The editor belongs to Settings; closing Settings closes
                    // it too and keeps the pending edits in the tab.
                    return self.close_settings_and_editor();
                }
                if Some(id) == self.projector_editor_id {
                    self.projector_editor_id = None;
                    // A window-manager close behaves like Done: keep the edits
                    // and drop the snapshot. Cancel is the explicit restore.
                    self.settings.close_projector_editor();
                }
                if Some(id) == self.region_picker_id {
                    self.region_picker_id = None;
                    // A window-manager close behaves like Apply/Done: keep the
                    // applied draft edits and drop the snapshot.
                    self.settings.close_region_picker();
                }
                Task::none()
            }
            Message::WindowCloseRequested(id) => {
                // Only Settings intercepts the window-manager close; every
                // other window keeps iced's default close-on-request.
                if Some(id) == self.settings_id {
                    return self
                        .settings
                        .update(settings::Message::Close, &mut self.shared);
                }
                Task::none()
            }
            Message::WindowResized(id, size) => {
                if Some(id) == self.settings_id {
                    self.shared.settings_width = size.width;
                }
                if Some(id) == self.projector_editor_id {
                    self.projector_editor_size = size;
                }
                if Some(id) == self.region_picker_id {
                    self.region_picker_size = size;
                }
                Task::none()
            }
            Message::OpenSettings => {
                if self.shared.locked() {
                    return self.shared.fail_main(
                        Place::Toast,
                        "session.locked",
                        "Stop the running session before opening settings.",
                        None,
                    );
                }
                if self.settings_id.is_some() {
                    return Task::none();
                }
                self.shared.notices.clear_origin(Origin::Settings);
                let settings = settings_window_settings();
                self.shared.settings_width = settings.size.width;
                if self.shared.gui.float_window {
                    // Ensure the rule exists even if startup IPC failed.
                    client::set_float_rule(true);
                }
                let (id, open) = window::open(settings);
                self.settings_id = Some(id);
                let open = open.map(Message::WindowOpened);
                if self.shared.profile_ready() {
                    Task::batch([open, settings::tasks(&self.shared.profile)])
                } else {
                    Task::batch([open])
                }
            }
            Message::CloseSettings => match self.settings_id {
                Some(id) => window::close(id),
                None => Task::none(),
            },
            Message::OpenProjectorEditor => self.open_projector_editor(),
            Message::CloseProjectorEditor => self.close_projector_editor_window(),
            Message::OpenRegionPicker => self.open_region_picker(),
            Message::CloseRegionPicker => self.close_region_picker_window(),
            Message::Tick => {
                let now = Instant::now();
                self.shared.notices.expire(now);
                if self
                    .shared
                    .minecraft_starting
                    .is_some_and(|deadline| now >= deadline)
                {
                    self.shared.minecraft_starting = None;
                }
                if !self.shared.gui_outdated {
                    let outdated = self
                        .shared
                        .binary_watch
                        .as_mut()
                        .is_some_and(|watch| watch.poll(now));
                    if outdated {
                        self.shared.gui_outdated = true;
                        self.shared.notify_gui_outdated();
                    }
                }
                if self.shared.busy {
                    return Task::none();
                }
                if self.shared.no_profile() {
                    return profiles_task();
                }
                if !self.shared.profile_ready() {
                    return Task::none();
                }
                core_tasks(&self.shared.profile)
            }
            Message::Refresh => {
                self.shared.notices.clear_tab_notices();
                if self.shared.no_profile() || !self.shared.profile_ready() {
                    return profiles_task();
                }
                Task::batch([
                    core_tasks(&self.shared.profile),
                    settings::tasks(&self.shared.profile),
                ])
            }
            Message::RefreshInputAfterSession { profile } => {
                if profile != self.shared.profile || self.shared.no_profile() {
                    return Task::none();
                }
                self.settings
                    .refresh_input_after_session(&self.shared.profile)
            }
            Message::SwitchProfile(name) => self.switch_profile(name),
            Message::ProfilesLoaded(result) => match result {
                Ok(response) => {
                    self.shared.resolve(Origin::Main, "profiles");
                    self.shared.profiles = response.profiles;
                    self.shared.profiles_loaded = true;
                    if !self
                        .shared
                        .profiles
                        .iter()
                        .any(|entry| entry.name == self.shared.profile)
                    {
                        let next = self
                            .shared
                            .profiles
                            .iter()
                            .find(|entry| entry.is_default)
                            .or_else(|| self.shared.profiles.first())
                            .map(|entry| entry.name.clone());
                        if let Some(next) = next {
                            return self.switch_profile(next);
                        }
                    }
                    if self.shared.no_profile() {
                        self.shared.status = None;
                        self.shared.jars = None;
                        self.shared.busy = false;
                        self.settings.reset_for_profile();
                        return Task::none();
                    }
                    let mut tasks = vec![
                        core_tasks(&self.shared.profile),
                        jars_task(&self.shared.profile),
                    ];
                    if self.settings_id.is_some() {
                        tasks.push(settings::tasks(&self.shared.profile));
                    }
                    Task::batch(tasks)
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "profiles",
                    "Could not load profiles.",
                    Some(err.details()),
                ),
            },
            Message::StatusLoaded(result) => {
                if self.shared.no_profile() {
                    return Task::none();
                }
                match result {
                    Ok(status) => {
                        let was_locked = self.shared.locked();
                        self.shared.resolve(Origin::Main, "status");
                        if status.window.exists == Some(true) || !status.running() {
                            self.shared.minecraft_starting = None;
                        }
                        self.shared.status = Some(status);
                        // A new session starts with the compact launcher folded:
                        // tools only open on demand and fold back automatically.
                        if !was_locked
                            && self.shared.locked()
                            && self.shared.gui.compact_main_window
                            && self.shared.gui.quick_launch_bar == QuickLaunchBar::Expanded
                        {
                            self.shared.gui.quick_launch_bar = QuickLaunchBar::Collapsed;
                            self.shared.gui.save();
                        }
                        Task::none()
                    }
                    Err(err) => self.shared.fail_main(
                        Place::Toast,
                        "status",
                        "Daemon unreachable.",
                        Some(err.details()),
                    ),
                }
            }
            Message::JarsLoaded(result) => {
                if self.shared.no_profile() {
                    return Task::none();
                }
                match result {
                    Ok(jars) => {
                        self.shared.resolve(Origin::Main, "jars");
                        self.shared
                            .notices
                            .clear_place(Place::SettingsTab(SettingsTab::Tools));
                        self.shared.jars = Some(jars);
                        Task::none()
                    }
                    Err(err) => self.shared.fail_main(
                        Place::Toast,
                        "jars",
                        "Could not load tools.",
                        Some(err.details()),
                    ),
                }
            }
            Message::SetFloatWindow(value) => {
                self.shared.gui.float_window = value;
                self.shared.gui.save();
                client::set_float_rule(value);
                let expected = self.open_window_count();
                let layout = self.desired_main_window_layout();
                let anchor = client::capture_main_window_anchor();
                let ticket = self.main_window_configure.request();
                std::thread::spawn(move || {
                    let (floating, size) = main_window_geometry(layout, value);
                    client::float_and_configure_main_window(
                        &ticket, value, expected, floating, size, anchor,
                    );
                });
                self.shared.notify(
                    Level::Info,
                    Origin::Settings,
                    Place::Toast,
                    "gui.float",
                    if value {
                        "Hyprland: hyprmcsr windows are switched to floating."
                    } else {
                        "Hyprland: hyprmcsr windows are switched to tiling."
                    },
                    None,
                );
                Task::none()
            }
            Message::SetStopDaemonOnExit(value) => {
                self.shared.gui.stop_daemon_on_exit = value;
                self.shared.gui.save();
                self.shared.notify(
                    Level::Info,
                    Origin::Settings,
                    Place::Toast,
                    "gui.stop-daemon",
                    if value {
                        "The daemon will stop when this window is closed."
                    } else {
                        "The daemon keeps running after this window is closed."
                    },
                    None,
                );
                Task::none()
            }
            Message::SetQuickLaunchBar(state) => {
                self.shared.gui.quick_launch_bar = state;
                self.shared.gui.save();
                Task::none()
            }
            Message::SetCompactMainWindow(value) => {
                self.shared.gui.compact_main_window = value;
                self.shared.gui.save();
                Task::none()
            }
            Message::QuickLaunchHover(hovered) => {
                if self.compact_launch_hovered == hovered {
                    return Task::none();
                }
                self.compact_launch_hovered = hovered;
                if !self.compact_quick_launch_expanded() {
                    return Task::none();
                }
                if hovered {
                    self.invalidate_compact_auto_collapse();
                    Task::none()
                } else {
                    self.schedule_compact_auto_collapse()
                }
            }
            Message::AutoCollapseQuickLaunch(generation) => {
                if generation == self.compact_expand_generation
                    && !self.compact_launch_hovered
                    && self.compact_quick_launch_expanded()
                {
                    self.shared.gui.quick_launch_bar = QuickLaunchBar::Collapsed;
                    self.shared.gui.save();
                    return Task::none();
                }
                Task::none()
            }
            Message::MainWindowConfigured(generation) => {
                if !self.main_window_configure_is_current(generation) {
                    return Task::none();
                }
                let (Some(id), Some(layout)) = (self.main_id, self.main_window_layout) else {
                    return Task::none();
                };
                let (_, min_size, max_size) = main_window_constraints(layout);
                window::set_resizable(id, true)
                    .chain(window::set_max_size(id, max_size))
                    .chain(window::set_min_size(id, Some(min_size)))
            }
            Message::KeyRouting {
                window,
                event,
                listened,
            } => {
                // The region picker owns Esc/Enter and the arrow keys; only
                // act on the arrow keys when no field consumed them.
                if Some(window) == self.region_picker_id {
                    let always = matches!(
                        &event,
                        iced::keyboard::Event::KeyPressed {
                            key: iced::keyboard::Key::Named(
                                iced::keyboard::key::Named::Escape
                                    | iced::keyboard::key::Named::Enter
                            ),
                            ..
                        }
                    );
                    if always || listened {
                        let task = self.settings.update(
                            settings::Message::ProjectorTab(projector_tab::Message::RegionKey(
                                event,
                            )),
                            &mut self.shared,
                        );
                        // Esc/Enter change the tab's open state, so close the
                        // window (or keep it open on a failed Apply) here too.
                        return Task::batch([task, self.sync_region_window()]);
                    }
                    return Task::none();
                }
                // The projector editor owns Esc (cancel a drag) and Shift
                // (swap modifier). Other keys pass through untouched.
                if Some(window) == self.projector_editor_id {
                    let shift = match &event {
                        iced::keyboard::Event::KeyPressed { modifiers, .. }
                        | iced::keyboard::Event::KeyReleased { modifiers, .. } => {
                            Some(modifiers.shift())
                        }
                        iced::keyboard::Event::ModifiersChanged(modifiers) => {
                            Some(modifiers.shift())
                        }
                    };
                    let escape = matches!(
                        &event,
                        iced::keyboard::Event::KeyPressed {
                            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                            ..
                        }
                    );
                    let mut tasks = Vec::new();
                    if let Some(shift) = shift {
                        tasks.push(self.settings.update(
                            settings::Message::ProjectorTab(projector_tab::Message::FlowModifiers(
                                shift,
                            )),
                            &mut self.shared,
                        ));
                    }
                    if escape {
                        tasks.push(self.settings.update(
                            settings::Message::ProjectorTab(projector_tab::Message::FlowKeyEscape),
                            &mut self.shared,
                        ));
                    }
                    return if tasks.is_empty() {
                        Task::none()
                    } else {
                        Task::batch(tasks)
                    };
                }
                let escape = matches!(
                    &event,
                    iced::keyboard::Event::KeyPressed {
                        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                        ..
                    }
                );
                if escape && Some(window) == self.settings_id {
                    if self.settings.data.close.is_some() {
                        return self
                            .settings
                            .update(settings::Message::CloseCancel, &mut self.shared);
                    }
                    if self.settings.data.confirm.is_some() {
                        return self
                            .settings
                            .update(settings::Message::ConfirmCancel, &mut self.shared);
                    }
                }
                if !escape && !listened {
                    return Task::none();
                }
                if self.settings_id.is_none() || self.settings.tab != SettingsTab::Input {
                    return Task::none();
                }
                self.settings.update(
                    settings::Message::InputTab(settings::input_tab::Message::KeyEvent(event)),
                    &mut self.shared,
                )
            }
            Message::CopyToClipboard(text) => iced::clipboard::write(text),
            Message::Main(message) => self.main.update(message, &mut self.shared),
            Message::Settings(message) => {
                // The editor window follows the tab's open/close state. Done
                // and Cancel both close the window; only Cancel restores the
                // EditorOpen snapshot inside the tab.
                let open = matches!(
                    &message,
                    settings::Message::ProjectorTab(projector_tab::Message::EditorOpen)
                );
                let close = matches!(
                    &message,
                    settings::Message::ProjectorTab(
                        projector_tab::Message::EditorClose | projector_tab::Message::EditorCancel
                    )
                );
                let task = self.settings.update(message, &mut self.shared);
                let mut tasks = vec![task];
                if open {
                    tasks.push(Task::done(Message::OpenProjectorEditor));
                }
                if close {
                    tasks.push(Task::done(Message::CloseProjectorEditor));
                }
                // The region picker window follows the tab state declaratively,
                // so a failed Apply keeps it open while a successful one closes
                // it exactly like Cancel.
                tasks.push(self.sync_region_window());
                Task::batch(tasks)
            }
        }
    }
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: FULL_STOPPED_SIZE,
        min_size: Some(FULL_STOPPED_SIZE),
        resizable: true,
        decorations: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

fn settings_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(980.0, 760.0),
        min_size: Some(iced::Size::new(760.0, 620.0)),
        resizable: true,
        decorations: true,
        // The app intercepts the window-manager close so it can ask about
        // unsaved changes instead of closing silently.
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

fn projector_editor_window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(1040.0, 700.0),
        min_size: Some(iced::Size::new(800.0, 560.0)),
        resizable: true,
        decorations: true,
        // A normal window: it is not always-on-top by default.
        level: window::Level::Normal,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

fn region_picker_window_settings() -> window::Settings {
    window::Settings {
        // The custom-widget form (including the preview and custom list) needs
        // roughly 600 px of body height; 880 leaves room for header, footer and
        // WM chrome on a 1080p screen without showing a scrollbar initially.
        size: iced::Size::new(1200.0, 880.0),
        min_size: Some(iced::Size::new(900.0, 640.0)),
        resizable: true,
        decorations: true,
        level: window::Level::Normal,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_string(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_minimum_keeps_the_primary_actions_comfortable() {
        let settings = main_window_settings();
        let min = settings.min_size.expect("main window has a minimum size");
        assert!(min.width >= 760.0, "minimum width is too narrow: {min:?}");
        assert!(min.height >= 300.0, "minimum height is too short: {min:?}");
        assert_eq!(settings.size, Size::new(900.0, 400.0));
        assert_eq!(FULL_RUNNING_SIZE, Size::new(900.0, 350.0));
        assert!(settings.size.width > settings.size.height);
        assert!(!settings.transparent);
    }

    #[test]
    fn the_projector_editor_window_is_a_normal_resizable_window() {
        let settings = projector_editor_window_settings();
        let min = settings.min_size.expect("editor window has a minimum size");
        assert!(settings.resizable);
        assert!(settings.decorations);
        assert_eq!(settings.level, window::Level::Normal);
        assert!(settings.size.width >= min.width);
        assert!(settings.size.height >= min.height);
    }

    #[test]
    fn opening_the_projector_editor_reuses_an_open_window() {
        let mut app = App::default();
        let _ = app.update(Message::OpenProjectorEditor);
        let first = app
            .projector_editor_id
            .expect("the editor window was tracked");

        let _ = app.update(Message::OpenProjectorEditor);
        assert_eq!(app.projector_editor_id, Some(first));
    }

    #[test]
    fn closing_the_projector_editor_clears_its_window_id() {
        let mut app = App::default();
        let _ = app.update(Message::OpenProjectorEditor);
        assert!(app.projector_editor_id.is_some());

        let id = app.projector_editor_id.unwrap();
        let _ = app.update(Message::WindowClosed(id));
        assert!(app.projector_editor_id.is_none());
        assert!(!app.settings.projector_editor_open());
    }

    #[test]
    fn done_and_cancel_route_to_a_window_close() {
        for message in [
            projector_tab::Message::EditorClose,
            projector_tab::Message::EditorCancel,
        ] {
            let mut app = App::default();
            let _ = app.update(Message::OpenProjectorEditor);
            assert!(app.projector_editor_id.is_some());

            // The tab handles Done/Cancel; the app queues the window close.
            let _ = app.update(Message::Settings(settings::Message::ProjectorTab(message)));
            let _ = app.update(Message::CloseProjectorEditor);
            assert!(app.projector_editor_id.is_none());
            assert!(!app.settings.projector_editor_open());
        }
    }

    #[test]
    fn opening_the_region_picker_reuses_an_open_window() {
        let mut app = App::default();
        let _ = app.update(Message::OpenRegionPicker);
        let first = app
            .region_picker_id
            .expect("the region picker window was tracked");

        let _ = app.update(Message::OpenRegionPicker);
        assert_eq!(app.region_picker_id, Some(first));
    }

    #[test]
    fn closing_the_region_picker_clears_its_window_id() {
        let mut app = App::default();
        let _ = app.update(Message::OpenRegionPicker);
        assert!(app.region_picker_id.is_some());

        let id = app.region_picker_id.unwrap();
        let _ = app.update(Message::WindowClosed(id));
        assert!(app.region_picker_id.is_none());
        assert!(!app.settings.region_picker_open());
    }

    #[test]
    fn the_region_picker_window_is_a_normal_resizable_window() {
        let settings = region_picker_window_settings();
        let min = settings.min_size.expect("region picker has a minimum size");
        assert!(settings.resizable);
        assert!(settings.decorations);
        assert_eq!(settings.level, window::Level::Normal);
        assert!(settings.size.width >= min.width);
        assert!(settings.size.height >= min.height);
    }

    #[test]
    fn the_region_picker_starts_tall_enough_for_the_custom_widget_form() {
        let settings = region_picker_window_settings();
        assert_eq!(settings.size, iced::Size::new(1200.0, 880.0));
        assert!(
            settings.size.height <= 1080.0 - 120.0,
            "default height must leave room for WM chrome on a 1080p screen"
        );
    }

    #[test]
    fn the_settings_window_intercepts_close_requests() {
        let settings = settings_window_settings();
        assert!(!settings.exit_on_close_request);
    }

    #[test]
    fn projector_editor_key_routing_tracks_shift_and_dispatches_escape() {
        let mut app = App::default();
        let _ = app.update(Message::OpenProjectorEditor);
        let id = app.projector_editor_id.expect("editor window id");
        let _ = app.update(Message::KeyRouting {
            window: id,
            event: iced::keyboard::Event::ModifiersChanged(iced::keyboard::Modifiers::SHIFT),
            listened: false,
        });
        assert!(app.settings.projector_tab.flow_shift);
        let epoch = app.settings.projector_tab.flow_drag_cancel_epoch;
        let _ = app.update(Message::KeyRouting {
            window: id,
            event: iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                physical_key: iced::keyboard::key::Physical::Unidentified(
                    iced::keyboard::key::NativeCode::Unidentified,
                ),
                location: iced::keyboard::Location::Standard,
                modifiers: iced::keyboard::Modifiers::default(),
                text: None,
                repeat: false,
            },
            listened: false,
        });
        assert_eq!(app.settings.projector_tab.flow_drag_cancel_epoch, epoch + 1);
        let _ = app.update(Message::KeyRouting {
            window: id,
            event: iced::keyboard::Event::ModifiersChanged(iced::keyboard::Modifiers::NONE),
            listened: false,
        });
        assert!(!app.settings.projector_tab.flow_shift);
    }

    #[test]
    fn a_window_manager_close_of_dirty_settings_asks_instead_of_closing() {
        let mut app = App::default();
        let _ = app.update(Message::OpenSettings);
        let id = app.settings_id.expect("the settings window was tracked");
        app.settings.input_tab.dirty = true;

        let _ = app.update(Message::WindowCloseRequested(id));

        assert_eq!(app.settings_id, Some(id));
        assert!(app.settings.data.close.is_some());
    }

    #[test]
    fn escape_cancels_a_pending_settings_refresh_confirm_and_keeps_the_draft() {
        let mut app = App::default();
        let _ = app.update(Message::OpenSettings);
        let id = app.settings_id.expect("the settings window was tracked");
        app.settings.input_tab.dirty = true;
        let _ = app.update(Message::Settings(settings::Message::Refresh));
        assert!(app.settings.data.confirm.is_some());

        let _ = app.update(Message::KeyRouting {
            window: id,
            event: iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                physical_key: iced::keyboard::key::Physical::Unidentified(
                    iced::keyboard::key::NativeCode::Unidentified,
                ),
                location: iced::keyboard::Location::Standard,
                modifiers: iced::keyboard::Modifiers::default(),
                text: None,
                repeat: false,
            },
            listened: false,
        });

        assert!(app.settings.data.confirm.is_none());
        assert!(app.settings.input_tab.dirty);
    }

    #[test]
    fn opening_settings_is_rejected_while_a_session_runs() {
        let mut app = App::default();
        app.shared.status = Some(crate::data::Status {
            session: hyprmcsr_core::protocol::SessionInfo {
                status: hyprmcsr_core::protocol::SessionStatus::Running,
                started_ms: Some(1),
            },
            ..crate::data::Status::default()
        });
        let _ = app.update(Message::OpenSettings);
        assert!(app.settings_id.is_none());
        assert!(app.shared.error_text().contains("Stop the running session"));
    }

    #[test]
    fn main_window_layout_tracks_session_and_compact_state() {
        assert_eq!(
            main_window_layout(false, true, QuickLaunchBar::Expanded, 5, false),
            MainWindowLayout::Stopped
        );
        assert_eq!(
            main_window_layout(true, true, QuickLaunchBar::Expanded, 5, false),
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                profile_chars: 5,
                notice: false,
            }
        );
        assert_eq!(
            main_window_layout(true, true, QuickLaunchBar::Collapsed, 5, false),
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Collapsed,
                profile_chars: 5,
                notice: false,
            }
        );
        assert_eq!(
            main_window_layout(true, false, QuickLaunchBar::Expanded, 5, false),
            MainWindowLayout::ExpandedRunning
        );
    }

    #[test]
    fn compact_window_sizes_follow_the_bar_state_and_profile() {
        // The mockup profile `teams` matches the HTML fit-content widths.
        let teams = |bar| compact_main_size(bar, 5);
        assert_eq!(teams(QuickLaunchBar::Expanded), Size::new(631.0, 66.0));
        assert_eq!(teams(QuickLaunchBar::Collapsed), Size::new(399.0, 66.0));
        assert_eq!(teams(QuickLaunchBar::Hidden), Size::new(336.0, 66.0));
        // Shorter profiles shrink the fitted window.
        let coop = |bar| compact_main_size(bar, 4);
        assert_eq!(coop(QuickLaunchBar::Expanded), Size::new(623.0, 66.0));
        assert_eq!(coop(QuickLaunchBar::Collapsed), Size::new(391.0, 66.0));
        assert_eq!(coop(QuickLaunchBar::Hidden), Size::new(328.0, 66.0));
        let widths = [
            size_pixels(compact_main_size(QuickLaunchBar::Expanded, 5)).0,
            size_pixels(compact_main_size(QuickLaunchBar::Collapsed, 5)).0,
            size_pixels(compact_main_size(QuickLaunchBar::Hidden, 5)).0,
        ];
        assert!(widths[0] > widths[1]);
        assert!(widths[1] > widths[2]);
        let full = size_pixels(FULL_STOPPED_SIZE);
        for bar in QuickLaunchBar::ALL {
            let layout = main_window_layout(true, true, bar, 5, false);
            let (floating, size) = main_window_geometry(layout, false);
            assert!(floating);
            let expected = size_pixels(compact_main_size(bar, 5));
            assert_eq!(size, Some(expected), "{bar:?}");
            assert!(expected.0 < full.0);
            assert!(expected.1 < full.1);
        }
    }

    #[test]
    fn compact_notice_widens_the_window_for_toast_controls() {
        let hidden = compact_main_size(QuickLaunchBar::Hidden, 4);
        let widened = compact_layout_size(QuickLaunchBar::Hidden, 4, true);
        assert_eq!(widened.width, hidden.width + COMPACT_NOTICE_EXTRA_WIDTH);
        let layout = main_window_layout(true, true, QuickLaunchBar::Hidden, 4, true);
        assert_eq!(
            layout,
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Hidden,
                profile_chars: 4,
                notice: true,
            }
        );
        let (floating, size) = main_window_geometry(layout, false);
        assert!(floating);
        assert_eq!(size, Some(size_pixels(widened)));
    }

    #[test]
    fn compact_mode_floats_the_window_and_restores_the_configured_state() {
        let (floating, size) = main_window_geometry(
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                profile_chars: 5,
                notice: false,
            },
            false,
        );
        assert!(floating);
        assert_eq!(
            size,
            Some(size_pixels(compact_main_size(QuickLaunchBar::Expanded, 5)))
        );

        let (floating, size) = main_window_geometry(MainWindowLayout::Stopped, false);
        assert!(!floating);
        assert_eq!(size, Some(size_pixels(FULL_STOPPED_SIZE)));

        let (floating, size) = main_window_geometry(MainWindowLayout::Stopped, true);
        assert!(floating);
        assert_eq!(size, Some(size_pixels(FULL_STOPPED_SIZE)));

        let (floating, size) = main_window_geometry(MainWindowLayout::ExpandedRunning, false);
        assert!(floating);
        assert_eq!(size, Some(size_pixels(FULL_RUNNING_SIZE)));
    }
    #[test]
    fn full_window_min_size_matches_the_layout_height() {
        assert_eq!(
            main_window_constraints(MainWindowLayout::Stopped),
            (FULL_STOPPED_SIZE, FULL_STOPPED_SIZE, None)
        );
        assert_eq!(
            main_window_constraints(MainWindowLayout::ExpandedRunning),
            (FULL_RUNNING_SIZE, FULL_RUNNING_SIZE, None)
        );
        let compact = MainWindowLayout::Compact {
            bar: QuickLaunchBar::Collapsed,
            profile_chars: 5,
            notice: false,
        };
        let size = compact_main_size(QuickLaunchBar::Collapsed, 5);
        assert_eq!(main_window_constraints(compact), (size, size, Some(size)));
    }
    fn running_compact_app(bar: QuickLaunchBar) -> App {
        let mut app = App::default();
        app.shared.status = Some(crate::data::Status {
            session: hyprmcsr_core::protocol::SessionInfo {
                status: hyprmcsr_core::protocol::SessionStatus::Running,
                started_ms: Some(1),
            },
            ..crate::data::Status::default()
        });
        app.shared.gui.compact_main_window = true;
        app.shared.gui.quick_launch_bar = bar;
        app.main_window_layout = Some(MainWindowLayout::Compact {
            bar,
            profile_chars: app.shared.profile.chars().count(),
            notice: false,
        });
        app
    }

    #[test]
    fn expanded_quick_launch_does_not_collapse_while_hovered() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let _ = app.update(Message::QuickLaunchHover(true));
        assert!(app.compact_launch_hovered);
        let _ = app.update(Message::SetQuickLaunchBar(QuickLaunchBar::Expanded));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
        let generation = app.compact_expand_generation;
        let _ = app.update(Message::AutoCollapseQuickLaunch(generation));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
    }

    #[test]
    fn hover_enter_invalidates_a_pending_auto_collapse() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let _ = app.update(Message::SetQuickLaunchBar(QuickLaunchBar::Expanded));
        let pending = app.compact_expand_generation;
        let _ = app.update(Message::QuickLaunchHover(true));
        let after_enter = app.compact_expand_generation;
        assert_ne!(after_enter, pending);
        let _ = app.update(Message::AutoCollapseQuickLaunch(pending));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
    }

    #[test]
    fn hover_leave_schedules_a_fresh_auto_collapse() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let _ = app.update(Message::SetQuickLaunchBar(QuickLaunchBar::Expanded));
        let pending = app.compact_expand_generation;
        let _ = app.update(Message::QuickLaunchHover(true));
        let paused = app.compact_expand_generation;
        let _ = app.update(Message::QuickLaunchHover(false));
        let resumed = app.compact_expand_generation;
        assert_ne!(resumed, paused);
        let _ = app.update(Message::AutoCollapseQuickLaunch(pending));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
        let _ = app.update(Message::AutoCollapseQuickLaunch(resumed));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Collapsed);
    }

    #[test]
    fn stale_auto_collapse_generations_are_ignored() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let _ = app.update(Message::SetQuickLaunchBar(QuickLaunchBar::Expanded));
        let stale = app.compact_expand_generation.wrapping_sub(1);
        let _ = app.update(Message::AutoCollapseQuickLaunch(stale));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
    }

    #[test]
    fn hover_only_affects_the_expanded_compact_bar() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let generation = app.compact_expand_generation;
        let _ = app.update(Message::QuickLaunchHover(true));
        let _ = app.update(Message::QuickLaunchHover(false));
        assert_eq!(app.compact_expand_generation, generation);
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Collapsed);
        let _ = app.update(Message::AutoCollapseQuickLaunch(generation));
        assert_eq!(app.shared.gui.quick_launch_bar, QuickLaunchBar::Collapsed);

        let mut full = running_compact_app(QuickLaunchBar::Expanded);
        full.shared.gui.compact_main_window = false;
        full.main_window_layout = Some(MainWindowLayout::ExpandedRunning);
        let _ = full.update(Message::QuickLaunchHover(true));
        let _ = full.update(Message::QuickLaunchHover(false));
        assert!(!full.compact_launch_hovered);
        assert_eq!(full.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
        let _ = full.update(Message::AutoCollapseQuickLaunch(
            full.compact_expand_generation,
        ));
        assert_eq!(full.shared.gui.quick_launch_bar, QuickLaunchBar::Expanded);
    }

    #[test]
    fn compact_input_status_follows_status_refresh_without_input_tab() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        app.shared.status = Some(Status {
            binds_enabled: true,
            kanata: hyprmcsr_core::kanata::KanataState {
                configured: true,
                enabled: true,
                applied: true,
            },
            ..status_with(hyprmcsr_core::protocol::SessionStatus::Running)
        });
        let before = main_screen::CompactInputStatus::from_shared(&app.shared)
            .expect("compact input status");
        assert_eq!(before.tooltip(), "Binds on\nKanata on");
        assert!(before.shows_kanata_marker());
        assert!(app.settings_id.is_none());

        let _ = app.update(Message::StatusLoaded(Ok(Status {
            binds_enabled: false,
            kanata: hyprmcsr_core::kanata::KanataState {
                configured: true,
                enabled: false,
                applied: false,
            },
            ..status_with(hyprmcsr_core::protocol::SessionStatus::Running)
        })));
        let after = main_screen::CompactInputStatus::from_shared(&app.shared)
            .expect("compact input status");
        assert_eq!(after.tooltip(), "Binds off");
        assert!(!after.shows_kanata_marker());
        assert_eq!(after.icon(), crate::icons::Icon::KeyboardOff);
        assert_ne!(app.settings.tab, SettingsTab::Input);
        assert!(app.settings_id.is_none());
    }

    #[test]
    fn compact_size_stays_stable_when_input_status_toggles() {
        let mut app = running_compact_app(QuickLaunchBar::Collapsed);
        let profile_chars = app.shared.profile.chars().count();
        let initial_size = size_pixels(compact_main_size(QuickLaunchBar::Collapsed, profile_chars));

        app.shared.status = Some(Status {
            binds_enabled: true,
            kanata: hyprmcsr_core::kanata::KanataState {
                configured: true,
                enabled: true,
                applied: true,
            },
            ..status_with(hyprmcsr_core::protocol::SessionStatus::Running)
        });
        let _ = app.update(Message::StatusLoaded(Ok(Status {
            binds_enabled: false,
            kanata: hyprmcsr_core::kanata::KanataState {
                configured: false,
                enabled: false,
                applied: false,
            },
            ..status_with(hyprmcsr_core::protocol::SessionStatus::Running)
        })));
        assert_eq!(
            size_pixels(compact_main_size(QuickLaunchBar::Collapsed, profile_chars)),
            initial_size
        );
        assert_eq!(
            app.main_window_layout,
            Some(MainWindowLayout::Compact {
                bar: QuickLaunchBar::Collapsed,
                profile_chars,
                notice: false,
            })
        );
    }

    #[test]
    fn gui_outdated_notice_is_a_sticky_toast() {
        let mut shared = Shared::default();
        shared.notify_gui_outdated();
        shared.notify_gui_outdated();

        shared
            .notices
            .expire(Instant::now() + Duration::from_secs(3600));

        let notices: Vec<_> = shared.notices.toasts(Origin::Main).collect();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].action, "version.outdated");
        assert!(notices[0].title.contains("updated on disk"));
        assert!(
            notices[0]
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("Restart this window"))
        );
    }

    #[test]
    fn app_level_main_notices_sync_the_compact_layout_immediately() {
        let mut app = running_compact_app(QuickLaunchBar::Hidden);
        let profile_chars = app.shared.profile.chars().count();
        assert_eq!(
            app.main_window_layout,
            Some(MainWindowLayout::Compact {
                bar: QuickLaunchBar::Hidden,
                profile_chars,
                notice: false,
            })
        );

        // Opening Settings while locked fails on the app level and pushes a
        // Main toast; the compact layout must widen without waiting for Tick.
        let _ = app.update(Message::OpenSettings);

        assert_eq!(
            app.main_window_layout,
            Some(MainWindowLayout::Compact {
                bar: QuickLaunchBar::Hidden,
                profile_chars,
                notice: true,
            })
        );
    }

    fn status_with(status: hyprmcsr_core::protocol::SessionStatus) -> Status {
        Status {
            session: hyprmcsr_core::protocol::SessionInfo {
                status,
                started_ms: Some(1),
            },
            ..Status::default()
        }
    }

    #[test]
    fn stale_main_window_configured_generation_is_ignored() {
        let mut app = App {
            main_id: Some(window::Id::unique()),
            main_window_layout: Some(MainWindowLayout::Stopped),
            ..App::default()
        };
        let stale = app.main_window_configure.request();
        let latest = app.main_window_configure.request();

        let _ = app.update(Message::MainWindowConfigured(stale.generation()));

        assert!(!app.main_window_configure_is_current(stale.generation()));
        assert!(app.main_window_configure_is_current(latest.generation()));
        assert_eq!(
            app.main_window_configure.current_generation(),
            latest.generation()
        );
    }

    #[test]
    fn stop_from_compact_passes_through_notice_to_stopped_full_layout() {
        let mut app = App::default();
        app.shared.profile = "teams".to_string();
        app.shared.gui.compact_main_window = true;
        app.shared.gui.quick_launch_bar = QuickLaunchBar::Expanded;
        app.shared.gui.float_window = false;
        app.shared.status = Some(status_with(hyprmcsr_core::protocol::SessionStatus::Running));
        app.main_window_layout = Some(MainWindowLayout::Compact {
            bar: QuickLaunchBar::Expanded,
            profile_chars: 5,
            notice: false,
        });
        app.compact_launch_hovered = true;
        let before = app.main_window_configure.current_generation();

        // Stop reports success while the cached status is still running: the
        // stop toast replaces the quick-launch row in the compact layout.
        let _ = app.update(Message::Main(main_screen::Message::SessionDone {
            start: false,
            result: Ok(main_screen::SessionOutcome::default()),
        }));
        let after_toast = app.main_window_configure.current_generation();
        assert!(after_toast > before);
        assert_eq!(
            app.main_window_layout,
            Some(MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                profile_chars: 5,
                notice: true,
            })
        );

        // The status poll then reports Stopped and must win over the toast
        // layout, cancelling its pending resize and restoring the full size.
        let _ = app.update(Message::StatusLoaded(Ok(status_with(
            hyprmcsr_core::protocol::SessionStatus::Stopped,
        ))));
        let after_stopped = app.main_window_configure.current_generation();
        assert!(after_stopped > after_toast);
        assert_eq!(app.main_window_layout, Some(MainWindowLayout::Stopped));
        assert!(!app.compact_launch_hovered);

        let (floating, size) = main_window_geometry(MainWindowLayout::Stopped, false);
        assert!(!floating);
        assert_eq!(size, Some(size_pixels(FULL_STOPPED_SIZE)));
        assert_eq!(size, Some((900, 400)));
        assert_ne!(
            size,
            Some(size_pixels(compact_main_size(QuickLaunchBar::Expanded, 5)))
        );
        assert_eq!(
            main_window_constraints(MainWindowLayout::Stopped),
            (FULL_STOPPED_SIZE, FULL_STOPPED_SIZE, None)
        );
        assert!(app.main_window_configure_is_current(after_stopped));
        assert!(!app.main_window_configure_is_current(after_toast));

        // Dismissing the stop toast afterwards must not start a compact resize.
        let toast = app
            .shared
            .notices
            .toasts(Origin::Main)
            .find(|notice| notice.action == "session.stop")
            .expect("stop toast");
        let toast_id = toast.id;
        let _ = app.update(Message::Main(main_screen::Message::NoticeDismiss(toast_id)));
        assert_eq!(app.main_window_layout, Some(MainWindowLayout::Stopped));
        assert_eq!(
            app.main_window_configure.current_generation(),
            after_stopped
        );
    }

    #[test]
    fn stop_from_expanded_running_restores_stopped_constraints_and_tiled_size() {
        let mut app = App::default();
        app.shared.profile = "teams".to_string();
        app.shared.gui.compact_main_window = false;
        app.shared.gui.float_window = false;
        app.shared.status = Some(status_with(hyprmcsr_core::protocol::SessionStatus::Running));
        app.main_window_layout = Some(MainWindowLayout::ExpandedRunning);
        let before = app.main_window_configure.current_generation();

        let _ = app.update(Message::StatusLoaded(Ok(status_with(
            hyprmcsr_core::protocol::SessionStatus::Stopped,
        ))));

        assert!(app.main_window_configure.current_generation() > before);
        assert_eq!(app.main_window_layout, Some(MainWindowLayout::Stopped));
        let (floating, size) = main_window_geometry(MainWindowLayout::Stopped, false);
        assert!(!floating);
        assert_eq!(size, Some((900, 400)));
        assert_eq!(
            main_window_constraints(MainWindowLayout::Stopped),
            (FULL_STOPPED_SIZE, FULL_STOPPED_SIZE, None)
        );
        assert_ne!(
            size,
            Some(size_pixels(compact_main_size(QuickLaunchBar::Expanded, 5)))
        );
    }

    #[test]
    fn reopening_settings_clears_stale_error_banners_and_keeps_main_notices() {
        let mut app = App::default();
        app.shared.notify(
            Level::Error,
            Origin::Main,
            Place::Toast,
            "main.keep",
            "Main error stays.",
            None,
        );
        let _ = app.update(Message::OpenSettings);
        let id = app.settings_id.expect("settings window id");
        let _ = app.update(Message::Settings(settings::Message::SwitchTab(
            SettingsTab::Programs,
        )));
        let _ = app.update(Message::Settings(settings::Message::ProgramsTab(
            settings::programs_tab::Message::ProgramAdd,
        )));
        assert!(
            app.shared
                .notices
                .in_window(Origin::Settings)
                .next()
                .is_some(),
            "{}",
            app.shared.error_text()
        );

        let _ = app.update(Message::WindowClosed(id));
        let _ = app.update(Message::OpenSettings);

        assert!(
            app.shared
                .notices
                .in_window(Origin::Settings)
                .next()
                .is_none(),
            "stale settings notices returned: {}",
            app.shared.error_text()
        );
        assert!(app.shared.error_text().contains("Main error stays."));
    }

    fn no_profile_app() -> App {
        let mut app = App::default();
        app.shared.profile = "default".to_string();
        let _ = app.update(Message::ProfilesLoaded(Ok(data::Profiles {
            profiles: Vec::new(),
            default: Some("default".to_string()),
        })));
        app
    }

    #[test]
    fn no_profile_after_deleting_all_profiles_has_stopped_state() {
        let app = no_profile_app();
        assert_eq!(main_screen::status_heading(&app.shared), "Stopped");
        assert!(app.shared.no_profile());
        assert!(app.shared.status.is_none());
    }

    #[test]
    fn no_profile_after_deleting_all_profiles_opens_settings_without_errors_or_rpcs() {
        let mut app = no_profile_app();

        let _ = app.update(Message::OpenSettings);
        assert!(app.settings_id.is_some(), "settings must still open");
        assert!(
            app.shared
                .notices
                .in_window(Origin::Settings)
                .next()
                .is_none(),
            "settings opened with a notice: {}",
            app.shared.error_text()
        );

        let _ = app.update(Message::Settings(settings::Message::ConfigLoaded {
            profile: "default".to_string(),
            result: Err(CallError::message(
                "failed to read default.profile.json: No such file",
            )),
        }));
        assert!(
            app.shared.error_text().is_empty(),
            "missing profile surfaced as an error: {}",
            app.shared.error_text()
        );
        assert!(!app.shared.busy);

        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::DuplicateProfile,
        )));
        assert!(
            !app.shared.busy,
            "no-profile settings must not send a duplicate RPC for a missing profile"
        );
        let _ = app.update(Message::Main(main_screen::Message::StartSession));
        assert!(
            !app.shared.busy,
            "no-profile main must not start a session for a missing profile"
        );
        assert!(app.shared.error_text().is_empty());
    }

    #[test]
    fn creating_the_first_profile_leaves_the_empty_state_and_loads_normally() {
        let mut app = no_profile_app();
        let _ = app.update(Message::OpenSettings);
        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::NewProfileName("solo".to_string()),
        )));
        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::CreateProfile,
        )));
        assert!(app.shared.busy, "create request should be in flight");
        assert!(!app.shared.profile.is_empty());

        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::ProfileCreated {
                name: "solo".to_string(),
                result: Ok(hyprmcsr_core::protocol::ProfilePath {
                    name: "solo".to_string(),
                    path: "/tmp/hyprmcsr/solo.profile.json".to_string(),
                }),
            },
        )));
        assert!(!app.shared.busy);
        assert!(app.shared.notice_text().contains("created"));
        // The real app runs the returned task; unit tests execute it directly.
        let _ = app.update(Message::SwitchProfile("solo".to_string()));
        assert_eq!(app.shared.profile, "solo");

        let _ = app.update(Message::ProfilesLoaded(Ok(data::Profiles {
            profiles: vec![ProfileEntry {
                name: "solo".to_string(),
                path: "/tmp/hyprmcsr/solo.profile.json".to_string(),
                is_current: true,
                is_default: false,
                valid: true,
                color: None,
            }],
            default: None,
        })));
        assert!(!app.shared.no_profile());
        let _ = app.update(Message::StatusLoaded(Ok(status_with(
            hyprmcsr_core::protocol::SessionStatus::Stopped,
        ))));
        assert_eq!(main_screen::status_heading(&app.shared), "Stopped");
        assert!(app.shared.error_text().is_empty());
    }

    #[test]
    fn fresh_install_default_profile_lands_in_normal_stopped_state() {
        let mut app = App::default();
        app.shared.profile = "default".to_string();
        let _ = app.update(Message::ProfilesLoaded(Ok(data::Profiles {
            profiles: vec![ProfileEntry {
                name: "default".to_string(),
                path: "/tmp/hyprmcsr/default.profile.json".to_string(),
                is_current: true,
                is_default: true,
                valid: true,
                color: None,
            }],
            default: Some("default".to_string()),
        })));
        assert!(!app.shared.no_profile());
        assert!(app.shared.profile_ready());
        let _ = app.update(Message::StatusLoaded(Ok(status_with(
            hyprmcsr_core::protocol::SessionStatus::Stopped,
        ))));
        assert_eq!(main_screen::status_heading(&app.shared), "Stopped");
        assert_eq!(app.shared.profile, "default");

        let _ = app.update(Message::OpenSettings);
        assert!(app.settings_id.is_some());
        assert!(app.shared.error_text().is_empty());
    }

    #[test]
    fn deleting_the_last_profile_enters_the_clean_empty_state() {
        let mut app = App::default();
        app.shared.profile = "default".to_string();
        let _ = app.update(Message::ProfilesLoaded(Ok(data::Profiles {
            profiles: vec![ProfileEntry {
                name: "default".to_string(),
                path: "/tmp/hyprmcsr/default.profile.json".to_string(),
                is_current: true,
                is_default: true,
                valid: true,
                color: None,
            }],
            default: Some("default".to_string()),
        })));
        let _ = app.update(Message::StatusLoaded(Ok(status_with(
            hyprmcsr_core::protocol::SessionStatus::Stopped,
        ))));
        let _ = app.update(Message::OpenSettings);
        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::RequestDeleteProfile,
        )));
        let _ = app.update(Message::Settings(settings::Message::ProfileTab(
            settings::profile_tab::Message::ConfirmDeleteProfile,
        )));
        assert!(app.shared.busy);
        let _ = app.update(Message::Settings(settings::Message::Done {
            label: "Profile deleted.".to_string(),
            action: "profiles.delete".to_string(),
            tab: SettingsTab::Profile,
            reload: settings::Reload::Settings,
            result: Ok(()),
        }));
        assert!(!app.shared.busy);
        assert!(app.shared.notice_text().contains("deleted"));

        let _ = app.update(Message::ProfilesLoaded(Ok(data::Profiles {
            profiles: Vec::new(),
            default: Some("default".to_string()),
        })));
        assert!(app.shared.no_profile());
        assert!(app.shared.status.is_none());
        assert!(app.shared.jars.is_none());
        assert_eq!(main_screen::status_heading(&app.shared), "Stopped");
        assert!(
            app.shared.error_text().is_empty(),
            "{}",
            app.shared.error_text()
        );
        assert!(
            app.shared
                .notices
                .in_window(Origin::Settings)
                .all(|notice| notice.level != Level::Error),
            "delete must not leave a settings error"
        );
    }
}
