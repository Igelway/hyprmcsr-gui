use std::time::{Duration, Instant};

use iced::{Size, Task, Theme, window};
use serde::de::DeserializeOwned;

use crate::client::{self, CallError, GuiSettings};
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
    pub profile: String,
    pub status: Option<Status>,
    pub jars: Option<JarsInfo>,
    pub busy: bool,
    /// Optimistic window while an explicit Minecraft launch is still starting;
    /// cleared by the next status that reports the window (or by a timeout).
    pub minecraft_starting: Option<Instant>,
    pub notices: Notices,
    pub update_checking: bool,
    pub update_report: Option<hyprmcsr_core::update::CheckReport>,
    pub update_dismissed: bool,
    /// Watches this GUI's own executable so a rebuild on disk is noticed.
    /// Created once at startup; `None` when the binary cannot be stamped.
    pub binary_watch: Option<BinaryWatch>,
    /// Set once the watched binary was replaced; never reset.
    pub gui_outdated: bool,
    pub version_dismissed: bool,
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
    SwitchProfile(String),

    ProfilesLoaded(Result<data::Profiles, CallError>),
    StatusLoaded(Result<Status, CallError>),
    JarsLoaded(Result<JarsInfo, CallError>),
    SetFloatWindow(bool),
    SetStopDaemonOnExit(bool),
    SetQuickLaunchBar(QuickLaunchBar),
    SetCompactMainWindow(bool),
    AutoCollapseQuickLaunch(u64),
    MainWindowResized(u64),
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
    pub main_window_resize_generation: u64,
    pub compact_expand_generation: u64,
}

/// How the main window is presented for the current session state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainWindowLayout {
    Stopped,
    Compact {
        bar: QuickLaunchBar,
        profile_chars: usize,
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
pub const COMPACT_EXPANDED_BASE_WIDTH: f32 = 605.0;
pub const COMPACT_COLLAPSED_BASE_WIDTH: f32 = 373.0;
pub const COMPACT_HIDDEN_BASE_WIDTH: f32 = 310.0;

pub fn compact_main_size(bar: QuickLaunchBar, profile_chars: usize) -> Size {
    let profile_extra = profile_chars as f32 - 5.0;
    let width = match bar {
        QuickLaunchBar::Expanded => COMPACT_EXPANDED_BASE_WIDTH + profile_extra * 8.0,
        QuickLaunchBar::Collapsed => COMPACT_COLLAPSED_BASE_WIDTH + profile_extra * 8.0,
        QuickLaunchBar::Hidden => COMPACT_HIDDEN_BASE_WIDTH + profile_extra * 8.0,
    };
    Size::new(width.ceil(), COMPACT_HEIGHT)
}

pub fn main_window_layout(
    running: bool,
    compact: bool,
    bar: QuickLaunchBar,
    profile_chars: usize,
) -> MainWindowLayout {
    if !running {
        return MainWindowLayout::Stopped;
    }
    if compact {
        MainWindowLayout::Compact { bar, profile_chars }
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
        MainWindowLayout::Compact { bar, profile_chars } => (
            true,
            Some(size_pixels(compact_main_size(bar, profile_chars))),
        ),
        MainWindowLayout::ExpandedRunning => (true, Some(size_pixels(FULL_RUNNING_SIZE))),
        MainWindowLayout::Stopped => (
            float_window,
            float_window.then(|| size_pixels(FULL_STOPPED_SIZE)),
        ),
    }
}

fn main_window_target_size(layout: MainWindowLayout) -> Size {
    match layout {
        MainWindowLayout::Compact { bar, profile_chars } => compact_main_size(bar, profile_chars),
        MainWindowLayout::ExpandedRunning => FULL_RUNNING_SIZE,
        MainWindowLayout::Stopped => FULL_STOPPED_SIZE,
    }
}

/// The full window cannot be shrunk below its intended layout height (400
/// stopped, 350 running-expanded); compact stays fixed at its fitted size.
fn main_window_min_size(layout: MainWindowLayout) -> Size {
    main_window_target_size(layout)
}

fn main_window_max_size(layout: MainWindowLayout) -> Option<Size> {
    matches!(layout, MainWindowLayout::Compact { .. }).then(|| main_window_target_size(layout))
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
        )
    }

    /// Applies the compact/full presentation to the existing main window.
    ///
    /// The size hints are deliberately relaxed first: Wayland clients cannot
    /// set their own toplevel size directly, so Hyprland is asked to resize
    /// off the UI thread. Old min/max hints (for example the previous compact
    /// width, or the larger full-window minimum) can otherwise clamp that
    /// request and leave the window at the old size until it is moved. Once
    /// the exact resize is confirmed, the layout's min/max hints are applied.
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
        let auto_collapse = if next_compact_expanded && !was_compact_expanded {
            self.compact_expand_generation = self.compact_expand_generation.wrapping_add(1);
            let generation = self.compact_expand_generation;
            Task::perform(
                async {
                    tokio::time::sleep(COMPACT_LAUNCH_AUTO_COLLAPSE).await;
                },
                move |_| Message::AutoCollapseQuickLaunch(generation),
            )
        } else {
            if !next_compact_expanded {
                self.compact_expand_generation = self.compact_expand_generation.wrapping_add(1);
            }
            Task::none()
        };
        let Some(id) = self.main_id else {
            return auto_collapse;
        };
        let compact = matches!(next, MainWindowLayout::Compact { .. });
        client::set_main_no_frame_rule(compact);
        let (floating, hypr_size) = main_window_geometry(next, self.shared.gui.float_window);
        let size = main_window_target_size(next);
        self.main_window_resize_generation = self.main_window_resize_generation.wrapping_add(1);
        let generation = self.main_window_resize_generation;
        let configure = Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(60)).await;
                let _ = tokio::task::spawn_blocking(move || {
                    client::configure_main_window(floating, hypr_size);
                })
                .await;
            },
            move |_| Message::MainWindowResized(generation),
        );
        let relaxed = window::set_resizable(id, true)
            .chain(window::set_max_size(id, None))
            .chain(window::set_min_size(id, None))
            .chain(window::resize(id, size));
        let relaxed = if compact {
            relaxed.chain(window::maximize(id, false))
        } else {
            relaxed
        };
        Task::batch([relaxed.chain(configure), auto_collapse])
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

        let task = Task::batch([
            open.map(Message::WindowOpened),
            profiles_task(),
            status_task(&app.shared.profile),
            jars_task(&app.shared.profile),
        ]);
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
                let settings = settings_window_settings();
                self.shared.settings_width = settings.size.width;
                if self.shared.gui.float_window {
                    // Ensure the rule exists even if startup IPC failed.
                    client::set_float_rule(true);
                }
                let (id, open) = window::open(settings);
                self.settings_id = Some(id);
                let open = open.map(Message::WindowOpened);
                Task::batch([open, settings::tasks(&self.shared.profile)])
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
                    if let Some(watch) = self.shared.binary_watch.as_mut() {
                        self.shared.gui_outdated = watch.poll(now);
                    }
                }
                if self.shared.busy {
                    return Task::none();
                }
                core_tasks(&self.shared.profile)
            }
            Message::Refresh => Task::batch([
                core_tasks(&self.shared.profile),
                settings::tasks(&self.shared.profile),
            ]),
            Message::SwitchProfile(name) => self.switch_profile(name),
            Message::ProfilesLoaded(result) => match result {
                Ok(response) => {
                    self.shared.resolve(Origin::Main, "profiles");
                    self.shared.profiles = response.profiles;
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
                    Task::none()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "profiles",
                    "Could not load profiles.",
                    Some(err.details()),
                ),
            },
            Message::StatusLoaded(result) => match result {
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
                    self.sync_main_window_layout()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "status",
                    "Daemon unreachable.",
                    Some(err.details()),
                ),
            },
            Message::JarsLoaded(result) => match result {
                Ok(jars) => {
                    self.shared.resolve(Origin::Main, "jars");
                    self.shared.jars = Some(jars);
                    Task::none()
                }
                Err(err) => self.shared.fail_main(
                    Place::Toast,
                    "jars",
                    "Could not load tools.",
                    Some(err.details()),
                ),
            },
            Message::SetFloatWindow(value) => {
                self.shared.gui.float_window = value;
                self.shared.gui.save();
                client::set_float_rule(value);
                let expected = self.open_window_count();
                let running_layout = self
                    .shared
                    .locked()
                    .then(|| self.desired_main_window_layout());
                std::thread::spawn(move || {
                    client::float_current(value, expected);
                    if let Some(layout) = running_layout {
                        let (floating, size) = main_window_geometry(layout, value);
                        client::configure_main_window(floating, size);
                    }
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
                self.sync_main_window_layout()
            }
            Message::SetCompactMainWindow(value) => {
                self.shared.gui.compact_main_window = value;
                self.shared.gui.save();
                self.sync_main_window_layout()
            }
            Message::AutoCollapseQuickLaunch(generation) => {
                if generation == self.compact_expand_generation
                    && self.shared.locked()
                    && self.shared.gui.compact_main_window
                    && self.shared.gui.quick_launch_bar == QuickLaunchBar::Expanded
                {
                    self.shared.gui.quick_launch_bar = QuickLaunchBar::Collapsed;
                    self.shared.gui.save();
                    return self.sync_main_window_layout();
                }
                Task::none()
            }
            Message::MainWindowResized(generation) => {
                if generation != self.main_window_resize_generation {
                    return Task::none();
                }
                let (Some(id), Some(layout)) = (self.main_id, self.main_window_layout) else {
                    return Task::none();
                };
                window::set_max_size(id, main_window_max_size(layout))
                    .chain(window::set_min_size(id, Some(main_window_min_size(layout))))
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
        transparent: true,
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
        assert!(settings.transparent);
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
            main_window_layout(false, true, QuickLaunchBar::Expanded, 5),
            MainWindowLayout::Stopped
        );
        assert_eq!(
            main_window_layout(true, true, QuickLaunchBar::Expanded, 5),
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                profile_chars: 5,
            }
        );
        assert_eq!(
            main_window_layout(true, true, QuickLaunchBar::Collapsed, 5),
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Collapsed,
                profile_chars: 5,
            }
        );
        assert_eq!(
            main_window_layout(true, false, QuickLaunchBar::Expanded, 5),
            MainWindowLayout::ExpandedRunning
        );
    }

    #[test]
    fn compact_window_sizes_follow_the_bar_state_and_profile() {
        // The mockup profile `teams` matches the HTML fit-content widths.
        let teams = |bar| compact_main_size(bar, 5);
        assert_eq!(teams(QuickLaunchBar::Expanded), Size::new(605.0, 66.0));
        assert_eq!(teams(QuickLaunchBar::Collapsed), Size::new(373.0, 66.0));
        assert_eq!(teams(QuickLaunchBar::Hidden), Size::new(310.0, 66.0));
        // Shorter profiles shrink the fitted window.
        let coop = |bar| compact_main_size(bar, 4);
        assert_eq!(coop(QuickLaunchBar::Expanded), Size::new(597.0, 66.0));
        assert_eq!(coop(QuickLaunchBar::Collapsed), Size::new(365.0, 66.0));
        assert_eq!(coop(QuickLaunchBar::Hidden), Size::new(302.0, 66.0));
        let widths = [
            size_pixels(compact_main_size(QuickLaunchBar::Expanded, 5)).0,
            size_pixels(compact_main_size(QuickLaunchBar::Collapsed, 5)).0,
            size_pixels(compact_main_size(QuickLaunchBar::Hidden, 5)).0,
        ];
        assert!(widths[0] > widths[1]);
        assert!(widths[1] > widths[2]);
        let full = size_pixels(FULL_STOPPED_SIZE);
        for bar in QuickLaunchBar::ALL {
            let layout = main_window_layout(true, true, bar, 5);
            let (floating, size) = main_window_geometry(layout, false);
            assert!(floating);
            let expected = size_pixels(compact_main_size(bar, 5));
            assert_eq!(size, Some(expected), "{bar:?}");
            assert!(expected.0 < full.0);
            assert!(expected.1 < full.1);
        }
    }

    #[test]
    fn compact_mode_floats_the_window_and_restores_the_configured_state() {
        let (floating, size) = main_window_geometry(
            MainWindowLayout::Compact {
                bar: QuickLaunchBar::Expanded,
                profile_chars: 5,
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
        assert!(size.is_none());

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
            main_window_min_size(MainWindowLayout::Stopped),
            FULL_STOPPED_SIZE
        );
        assert_eq!(
            main_window_min_size(MainWindowLayout::ExpandedRunning),
            FULL_RUNNING_SIZE
        );
        let compact = MainWindowLayout::Compact {
            bar: QuickLaunchBar::Collapsed,
            profile_chars: 5,
        };
        assert_eq!(
            main_window_min_size(compact),
            compact_main_size(QuickLaunchBar::Collapsed, 5)
        );
        assert_eq!(
            main_window_max_size(compact),
            Some(compact_main_size(QuickLaunchBar::Collapsed, 5))
        );
        assert_eq!(main_window_max_size(MainWindowLayout::Stopped), None);
        assert_eq!(
            main_window_max_size(MainWindowLayout::ExpandedRunning),
            None
        );
    }
}
