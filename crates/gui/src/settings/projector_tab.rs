use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iced::keyboard;
use iced::widget::image::Handle;
use iced::widget::{
    Stack, button, canvas, checkbox, column, container, pick_list, row, scrollable, slider, space,
    text, text_input, toggler,
};
use iced::{Alignment, Element, Length, Size, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::projector_editor::{self, ProjectorEditor, WidgetBox, resize_scale, scale_size};
use crate::region_picker::{Guide, RegionEditor, RegionPreview};
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_danger, t_muted, t_warn, tip};
use hyprmcsr_core::config::{
    CustomWidget, ModeConfig, ModeProjector, Monitors, Profile, ProjectorAnchor, ProjectorConfig,
    ProjectorLayout, ProjectorWidget, effective_virtual_output,
};
use hyprmcsr_core::projector::{self, ClientOptions, Geometry, SourceAnchor};
use hyprmcsr_core::projector_calc::{self, CalculatorReport};
use hyprmcsr_core::projector_process::{self, GAME_MONITOR, OTHER_MONITOR};
use hyprmcsr_core::protocol::MonitorInfo;

/// The one built-in reference capture: a 1920×1080 Minecraft screenshot at GUI
/// scale 3 with the F3 profiler visible. The region picker always draws it as
/// decoration behind the authoritative synthetic guides. Embedded so the
/// binary is self-contained in `.deb`/AppImage builds with no runtime path.
const REFERENCE_WIDTH: u32 = 1920;
const REFERENCE_HEIGHT: u32 = 1080;
const REFERENCE_GUI_SCALE: u32 = 3;
const REFERENCE_PNG: &[u8] = include_bytes!("../../assets/reference_1080p.png");

fn reference_handle() -> Handle {
    Handle::from_bytes(REFERENCE_PNG)
}

fn widget(name: &str) -> ProjectorWidget {
    ProjectorWidget {
        name: name.to_string(),
        ..ProjectorWidget::default()
    }
}

/// Parse a calculator W×H pair from two free-text fields.
fn parse_wh(width: &str, height: &str) -> Option<(u32, u32)> {
    let width = width.trim().parse::<u32>().ok()?;
    let height = height.trim().parse::<u32>().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// A fixed-width cell for the calculator's result table.
fn calc_cell<'a>(value: impl Into<String>, width: f32) -> Element<'a, Message> {
    container(text(value.into()).size(11))
        .width(Length::Fixed(width))
        .into()
}

/// A labelled, narrow W/H text field for the calculator.
fn calc_size_input<'a>(
    label: &'static str,
    value: &'a str,
    on_input: fn(String) -> Message,
) -> Element<'a, Message> {
    column![
        t_muted(label).size(11),
        text_input("", value)
            .width(Length::Fixed(84.0))
            .on_input(on_input),
    ]
    .spacing(2)
    .into()
}

fn calc_header_row<'a>() -> Element<'a, Message> {
    row![
        calc_cell("Widget", 84.0),
        calc_cell("Place", 66.0),
        calc_cell("Source [x,y,w,h]", 150.0),
        calc_cell("Destination [x,y,w,h]", 172.0),
        calc_cell("Scale / size", 92.0),
    ]
    .spacing(4)
    .into()
}

fn calc_widget_row<'a>(widget: &projector_calc::WidgetResult) -> Element<'a, Message> {
    let source = widget.source_rect;
    let destination = match widget.destination {
        Some([x, y, w, h]) => format!("{x},{y}  {w}×{h}"),
        None if widget.dropped => "dropped by the core".to_string(),
        None => "skipped (capture)".to_string(),
    };
    let scale = match (widget.scale, widget.size) {
        (Some([x, y]), _) => format!("{x}×{y}"),
        (None, Some([w, h])) => format!("size {w}×{h}"),
        _ => "—".to_string(),
    };
    row![
        calc_cell(widget.name.clone(), 84.0),
        calc_cell(widget.placement.label(), 66.0),
        calc_cell(
            format!("{},{},{}×{}", source[0], source[1], source[2], source[3]),
            150.0
        ),
        calc_cell(destination, 172.0),
        calc_cell(scale, 92.0),
    ]
    .spacing(4)
    .into()
}

/// A built-in, read-only starting point for a mode's projector setup. Presets
/// are a GUI convenience over the per-mode fields; they add no config key.
#[derive(Debug, Clone, Copy)]
struct ProjectorPreset {
    name: &'static str,
    widgets: &'static [&'static str],
    layout: ProjectorLayout,
    virtual_output: bool,
}

const PROJECTOR_PRESETS: [ProjectorPreset; 4] = [
    ProjectorPreset {
        name: "Default",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Boat Eye",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::Auto,
        virtual_output: true,
    },
    ProjectorPreset {
        name: "Tall",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::LeftRight,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Compact",
        widgets: &["eCounter", "pie", "piePercent"],
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
];

fn preset_matches(draft: &ModeDraft, virtual_output: bool) -> Option<&'static str> {
    PROJECTOR_PRESETS
        .iter()
        .find(|preset| {
            let names: Vec<String> = preset.widgets.iter().map(|name| name.to_string()).collect();
            draft
                .widgets
                .iter()
                .map(|widget| widget.name.clone())
                .eq(names)
                && draft.layout == preset.layout
                && virtual_output == preset.virtual_output
        })
        .map(|preset| preset.name)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Expands a typed path: `~` becomes the home directory and relative paths
/// become absolute, so the viewer process resolves the same file.
fn expand_path(value: &str) -> PathBuf {
    let raw = value.trim();
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        std::path::absolute(&path).unwrap_or(path)
    }
}

fn has_png_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
}

/// A soft validation hint: the projector ignores a bad path at runtime, so the
/// profile save must not fail on it.
fn background_hint(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let path = expand_path(value);
    if !path.is_file() {
        return Some(format!(
            "No file at {}. The projector will ignore it.",
            path.display()
        ));
    }
    if !has_png_extension(&path) {
        return Some(
            "The background must be a .png file. The projector will ignore it.".to_string(),
        );
    }
    None
}

#[derive(Debug, Clone)]
struct BackgroundEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct BackgroundPicker {
    dir: PathBuf,
    entries: Vec<BackgroundEntry>,
    error: Option<String>,
}

impl BackgroundPicker {
    fn open(current: &str) -> Self {
        let current = current.trim();
        let dir = if current.is_empty() {
            home_dir()
        } else {
            let path = expand_path(current);
            if path.is_dir() {
                path
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(home_dir)
            }
        };
        let mut picker = Self {
            dir,
            entries: Vec::new(),
            error: None,
        };
        picker.reload();
        picker
    }

    fn reload(&mut self) {
        match read_background_entries(&self.dir) {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(err) => {
                self.entries.clear();
                self.error = Some(err);
            }
        }
    }

    fn navigate(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.reload();
    }
}

fn read_background_entries(dir: &Path) -> Result<Vec<BackgroundEntry>, String> {
    let mut entries = Vec::new();
    for entry in
        std::fs::read_dir(dir).map_err(|err| format!("Cannot read {}: {err}", dir.display()))?
    {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let is_dir = path.is_dir();
        if !is_dir && !(path.is_file() && has_png_extension(&path)) {
            continue;
        }
        entries.push(BackgroundEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
        });
    }
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    Ok(entries)
}

/// A desktop-native file dialog helper found on `PATH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileDialogKind {
    Kdialog,
    ZenityLike,
}

#[derive(Debug, Clone)]
struct FileDialog {
    program: String,
    kind: FileDialogKind,
}

impl FileDialog {
    /// Picks the dialog the desktop already uses: kdialog on KDE, otherwise
    /// zenity, then kdialog, then the zenity-compatible forks. No new crate and
    /// no GTK/DBus build dependency.
    fn detect() -> Option<Self> {
        let on_path = |name: &str| {
            std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
            })
        };
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .map(|desktop| desktop.to_ascii_lowercase().contains("kde"))
            .unwrap_or(false);
        if kde && on_path("kdialog") {
            return Some(Self {
                program: "kdialog".to_string(),
                kind: FileDialogKind::Kdialog,
            });
        }
        if on_path("zenity") {
            return Some(Self {
                program: "zenity".to_string(),
                kind: FileDialogKind::ZenityLike,
            });
        }
        if on_path("kdialog") {
            return Some(Self {
                program: "kdialog".to_string(),
                kind: FileDialogKind::Kdialog,
            });
        }
        ["qarma", "matedialog"].into_iter().find_map(|program| {
            on_path(program).then(|| Self {
                program: program.to_string(),
                kind: FileDialogKind::ZenityLike,
            })
        })
    }

    /// Opens the dialog in `start` filtered to PNG. `Ok(None)` is a cancel;
    /// `Err` means the helper could not run, so the caller falls back to the
    /// in-app picker.
    fn run(&self, start: &Path) -> Result<Option<PathBuf>, String> {
        let start = start.display().to_string();
        let mut command = std::process::Command::new(&self.program);
        match self.kind {
            FileDialogKind::Kdialog => {
                command
                    .arg("--getopenfilename")
                    .arg(&start)
                    .arg("*.png|PNG");
            }
            FileDialogKind::ZenityLike => {
                let start = if start.ends_with('/') {
                    start
                } else {
                    format!("{start}/")
                };
                command
                    .arg("--file-selection")
                    .arg("--title=Choose a background image")
                    .arg(format!("--filename={start}"))
                    .arg("--file-filter=PNG | *.png");
            }
        }
        let output = command
            .output()
            .map_err(|err| format!("Could not run {}: {err}", self.program))?;
        if !output.status.success() {
            return Ok(None);
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok((!path.is_empty()).then(|| PathBuf::from(path)))
    }
}

/// The directory a system dialog should open in for the current value.
fn dialog_start_dir(current: &str) -> PathBuf {
    let current = current.trim();
    if current.is_empty() {
        return home_dir();
    }
    let path = expand_path(current);
    if path.is_dir() {
        path
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(home_dir)
    }
}

fn app_message(message: Message) -> app::Message {
    app::Message::Settings(settings::Message::ProjectorTab(message))
}

/// The running game window's physical framebuffer size, read once when the
/// editor opens. The daemon's status gives the window address; Hyprland gives
/// the client size (logical) and its monitor scale. Read-only, no capture.
fn running_game_window_size(shared: &Shared) -> Option<(u32, u32)> {
    let address = shared.status.as_ref()?.window.address.as_deref()?;
    let hyprland = hyprmcsr_core::hyprland::Hyprland::process();
    let clients = hyprland.clients().ok()?;
    let client = clients.iter().find(|client| client.address == address)?;
    let (width, height) = client.size?;
    let scale = client
        .monitor
        .as_deref()
        .and_then(|id| {
            let monitors = hyprland.monitors().ok()?;
            monitors
                .into_iter()
                .find(|monitor| monitor.id == id || monitor.name == id)
        })
        .map(|monitor| monitor.scale)
        .filter(|scale| *scale > 0.0)
        .unwrap_or(1.0);
    let width = (width * scale).round();
    let height = (height * scale).round();
    (width >= 1.0 && height >= 1.0).then_some((width as u32, height as u32))
}

/// The `WxH` of one output in the Monitors tab's session layout, e.g.
/// `1920x1080@144` -> `(1920, 1080)`. This is the resolution the output runs at
/// during a session, before the restore/desktop mode is applied.
fn session_layout_size(monitors: &Monitors, output: &str) -> Option<(u32, u32)> {
    let mode = monitors
        .start_layout
        .as_ref()?
        .outputs
        .get(output)?
        .mode
        .as_deref()?;
    let size = mode.split('@').next()?.trim();
    hyprmcsr_core::modes::parse_dimensions(size).ok()
}

fn sort_widgets(order: &[String], names: &mut [ProjectorWidget]) {
    names.sort_by_key(|known| {
        order
            .iter()
            .position(|candidate| candidate == &known.name)
            .unwrap_or(usize::MAX)
    });
}

/// A duplicate gets its own unique name. Built-in names and existing custom
/// widgets are never reused, so the per-mode validation stays green.
fn unique_custom_name(base: &str, draft: &ModeDraft) -> String {
    let used = |name: &str| {
        hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name)
            || draft.custom.iter().any(|custom| custom.name == name)
    };
    let mut index = 1u32;
    loop {
        let candidate = if index == 1 {
            format!("{base}-copy")
        } else {
            format!("{base}-copy{index}")
        };
        if !used(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn parse_i32_list<const N: usize>(
    value: &str,
    hint: &'static str,
) -> Result<Option<[i32; N]>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != N {
        return Err(hint);
    }
    let mut out = [0i32; N];
    for (slot, part) in out.iter_mut().zip(parts) {
        *slot = part.parse().map_err(|_| hint)?;
    }
    Ok(Some(out))
}

fn parse_u32_pair(value: &str) -> Result<Option<[u32; 2]>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != 2 {
        return Err("Use x,y (two whole numbers).");
    }
    let x = parts[0]
        .parse::<u32>()
        .map_err(|_| "Use x,y (two whole numbers).")?;
    let y = parts[1]
        .parse::<u32>()
        .map_err(|_| "Use x,y (two whole numbers).")?;
    Ok(Some([x, y]))
}

fn parse_u32(value: &str) -> Result<Option<u32>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value
        .parse::<u32>()
        .map(Some)
        .map_err(|_| "Use a whole number.")
}

fn rect_text(rect: Option<[i32; 4]>) -> String {
    rect.map(|[x, y, w, h]| format!("{x}, {y}, {w}, {h}"))
        .unwrap_or_default()
}

fn pair_text(pair: Option<[i32; 2]>) -> String {
    pair.map(|[x, y]| format!("{x}, {y}")).unwrap_or_default()
}

fn zoom_text(pair: Option<[u32; 2]>) -> String {
    pair.map(|[x, y]| format!("{x}, {y}")).unwrap_or_default()
}

fn uint_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorChoice {
    #[default]
    Auto,
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl AnchorChoice {
    const ALL: [AnchorChoice; 6] = [
        AnchorChoice::Auto,
        AnchorChoice::Center,
        AnchorChoice::TopLeft,
        AnchorChoice::TopRight,
        AnchorChoice::BottomLeft,
        AnchorChoice::BottomRight,
    ];

    fn from_anchor(anchor: Option<ProjectorAnchor>) -> Self {
        match anchor {
            None => AnchorChoice::Auto,
            Some(ProjectorAnchor::Center) => AnchorChoice::Center,
            Some(ProjectorAnchor::TopLeft) => AnchorChoice::TopLeft,
            Some(ProjectorAnchor::TopRight) => AnchorChoice::TopRight,
            Some(ProjectorAnchor::BottomLeft) => AnchorChoice::BottomLeft,
            Some(ProjectorAnchor::BottomRight) => AnchorChoice::BottomRight,
        }
    }

    fn anchor(self) -> Option<ProjectorAnchor> {
        match self {
            AnchorChoice::Auto => None,
            AnchorChoice::Center => Some(ProjectorAnchor::Center),
            AnchorChoice::TopLeft => Some(ProjectorAnchor::TopLeft),
            AnchorChoice::TopRight => Some(ProjectorAnchor::TopRight),
            AnchorChoice::BottomLeft => Some(ProjectorAnchor::BottomLeft),
            AnchorChoice::BottomRight => Some(ProjectorAnchor::BottomRight),
        }
    }

    fn label(self) -> &'static str {
        match self {
            AnchorChoice::Auto => "Automatic",
            AnchorChoice::Center => "Center",
            AnchorChoice::TopLeft => "Top left",
            AnchorChoice::TopRight => "Top right",
            AnchorChoice::BottomLeft => "Bottom left",
            AnchorChoice::BottomRight => "Bottom right",
        }
    }
}

impl std::fmt::Display for AnchorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorChoice {
    #[default]
    Auto,
    Include,
    Exclude,
}

impl CursorChoice {
    const ALL: [CursorChoice; 3] = [
        CursorChoice::Auto,
        CursorChoice::Include,
        CursorChoice::Exclude,
    ];

    fn from_option(cursor: Option<bool>) -> Self {
        match cursor {
            None => CursorChoice::Auto,
            Some(true) => CursorChoice::Include,
            Some(false) => CursorChoice::Exclude,
        }
    }

    fn cursor(self) -> Option<bool> {
        match self {
            CursorChoice::Auto => None,
            CursorChoice::Include => Some(true),
            CursorChoice::Exclude => Some(false),
        }
    }

    fn label(self) -> &'static str {
        match self {
            CursorChoice::Auto => "Automatic",
            CursorChoice::Include => "Include pointer",
            CursorChoice::Exclude => "Do not include pointer",
        }
    }
}

impl std::fmt::Display for CursorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// How a crop selected on the reference frame maps into the current mode's
/// `src`. This is separate from [`AnchorChoice`], which places the widget on the
/// projector monitor. The reference selection itself is never persisted as
/// screenshot pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceAnchorChoice {
    /// The same pixel rect in every mode (a hand-picked crop).
    #[default]
    Fixed,
    /// GUI-scaled: the top-left text and counters.
    Scale,
    /// Framebuffer-anchored to the right/bottom edge (the profiler pie).
    RightBottom,
    /// Recomputed from the mode size (the centred EyeZoom strip).
    Centered,
}

impl SourceAnchorChoice {
    const ALL: [SourceAnchorChoice; 4] = [
        SourceAnchorChoice::Fixed,
        SourceAnchorChoice::Scale,
        SourceAnchorChoice::RightBottom,
        SourceAnchorChoice::Centered,
    ];

    fn for_widget(name: &str) -> Self {
        match SourceAnchor::for_widget(name) {
            SourceAnchor::Fixed => SourceAnchorChoice::Fixed,
            SourceAnchor::Scale => SourceAnchorChoice::Scale,
            SourceAnchor::RightBottom => SourceAnchorChoice::RightBottom,
            SourceAnchor::Centered => SourceAnchorChoice::Centered,
        }
    }

    fn anchor(self) -> SourceAnchor {
        match self {
            SourceAnchorChoice::Fixed => SourceAnchor::Fixed,
            SourceAnchorChoice::Scale => SourceAnchor::Scale,
            SourceAnchorChoice::RightBottom => SourceAnchor::RightBottom,
            SourceAnchorChoice::Centered => SourceAnchor::Centered,
        }
    }

    fn label(self) -> &'static str {
        match self {
            SourceAnchorChoice::Fixed => "Fixed pixels",
            SourceAnchorChoice::Scale => "GUI scale (top-left text)",
            SourceAnchorChoice::RightBottom => "Right/bottom margin (pie)",
            SourceAnchorChoice::Centered => "Centred (EyeZoom)",
        }
    }
}

impl std::fmt::Display for SourceAnchorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct CustomWidgetForm {
    pub original: Option<String>,
    pub name: String,
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub cursor: CursorChoice,
    pub overlay_width: String,
}

impl Default for CustomWidgetForm {
    fn default() -> Self {
        Self {
            original: None,
            name: String::new(),
            src: String::new(),
            anchor: AnchorChoice::Center,
            offset: String::new(),
            zoom: String::new(),
            cursor: CursorChoice::Auto,
            overlay_width: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct WidgetDetailForm {
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub cursor: CursorChoice,
    pub overlay_width: String,
}

/// The region picker's form. It edits a widget's source crop (`src`) and its
/// placement (`anchor`, `offset`, `zoom`/`size`) and, for a new widget, its
/// name. Edits only reach the mode draft on Apply.
#[derive(Debug, Clone)]
pub struct RegionForm {
    pub new: bool,
    pub name: String,
    pub src: String,
    /// How the reference-frame selection maps into the mode's `src`.
    pub source_anchor: SourceAnchorChoice,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub size: String,
}

impl Default for RegionForm {
    fn default() -> Self {
        Self {
            new: false,
            name: String::new(),
            src: String::new(),
            source_anchor: SourceAnchorChoice::Fixed,
            anchor: AnchorChoice::Center,
            offset: String::new(),
            zoom: String::new(),
            size: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModeDraft {
    pub widgets: Vec<ProjectorWidget>,
    pub custom: Vec<CustomWidget>,
    pub background: String,
    pub layout: ProjectorLayout,
    /// `None` inherits `modeSwitch.default.virtualOutput`; `Some` is an
    /// explicit deviation that is written to the mode.
    pub virtual_output: Option<bool>,
    pub base_preset: Option<String>,
    pub dirty: bool,
    pub extra: BTreeMap<String, Value>,
}

impl ModeDraft {
    fn from_mode(mode: &ModeConfig) -> Self {
        let (widgets, custom, background, extra) = match mode.projector.as_ref() {
            Some(setup) => (
                setup.widgets.clone(),
                setup.custom.clone(),
                setup.background.clone().unwrap_or_default(),
                setup.extra.clone(),
            ),
            None => (Vec::new(), Vec::new(), String::new(), BTreeMap::new()),
        };
        Self {
            widgets,
            custom,
            background,
            layout: mode.projector_layout.unwrap_or_default(),
            virtual_output: mode.virtual_output,
            base_preset: None,
            dirty: false,
            extra,
        }
    }

    fn widget_names(&self) -> Vec<String> {
        self.widgets
            .iter()
            .map(|widget| widget.name.clone())
            .collect()
    }

    fn available_widgets(&self) -> Vec<String> {
        let mut names: Vec<String> = hyprmcsr_core::projector::BUILTIN_WIDGETS
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        for custom in &self.custom {
            let name = custom.name.trim();
            if !name.is_empty() && !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        names
    }
}

/// One placed widget from the core, reduced to what the preview canvas needs.
#[derive(Debug, Clone, Copy)]
struct PlacedWidget {
    dst: [i64; 2],
    target: [i64; 2],
    source: [i64; 2],
}

pub struct Tab {
    pub enabled: bool,
    pub monitor: String,
    pub fps: String,
    picker: Option<BackgroundPicker>,
    had_block: bool,
    global_extra: BTreeMap<String, Value>,
    custom_form: CustomWidgetForm,
    detail_widget: String,
    detail_form: WidgetDetailForm,
    pub mode: String,
    mode_drafts: BTreeMap<String, ModeDraft>,
    default_virtual_output: bool,
    advanced_open: bool,
    pub mode_open: bool,
    preview_selected: Option<String>,
    preview_snap: bool,
    preview_zoom: f32,
    editor_open: bool,
    editor_snapshot: Option<(String, ModeDraft)>,
    /// The region picker is its own top-level window. It edits one widget's
    /// source crop and placement and commits to the mode draft on Apply.
    region_open: bool,
    region_snapshot: Option<(String, ModeDraft)>,
    region_widget: String,
    region_form: RegionForm,
    /// Validation error shown inline in the region picker window.
    region_error: Option<String>,
    client_options: ClientOptions,
    /// Size of the real game window, read once when the editor opens. It is
    /// the second session-resolution source after an explicit pixel mode size.
    game_window_size: Option<(u32, u32)>,
    /// UI-local session-resolution override. It is never written to the
    /// profile; it only tells the preview which game-window size to assume.
    session_override: Option<(u32, u32)>,
    session_width: String,
    session_height: String,
    editor_width: String,
    editor_height: String,
    /// Geometry-calculator panel: UI-local inputs, never written to the
    /// profile and never a global projector field.
    calc_open: bool,
    calc_window_w: String,
    calc_window_h: String,
    calc_output_w: String,
    calc_output_h: String,
    calc_gui_scale: String,
    calc_unicode: bool,
    calc_virtual: bool,
    calc_on_game_monitor: bool,
    calc_layout: ProjectorLayout,
    calc_widgets: Vec<String>,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            enabled: false,
            monitor: String::new(),
            fps: String::new(),
            picker: None,
            had_block: false,
            global_extra: BTreeMap::new(),
            custom_form: CustomWidgetForm::default(),
            detail_widget: String::new(),
            detail_form: WidgetDetailForm::default(),
            mode: String::new(),
            mode_drafts: BTreeMap::new(),
            default_virtual_output: false,
            advanced_open: false,
            mode_open: false,
            preview_selected: None,
            // Snapping is on by default; the editor can turn it off.
            preview_snap: true,
            preview_zoom: 1.0,
            editor_open: false,
            editor_snapshot: None,
            region_open: false,
            region_snapshot: None,
            region_widget: String::new(),
            region_form: RegionForm::default(),
            region_error: None,
            client_options: ClientOptions::default(),
            game_window_size: None,
            session_override: None,
            session_width: String::new(),
            session_height: String::new(),
            editor_width: String::new(),
            editor_height: String::new(),
            calc_open: false,
            calc_window_w: String::new(),
            calc_window_h: String::new(),
            calc_output_w: String::new(),
            calc_output_h: String::new(),
            calc_gui_scale: "auto".to_string(),
            calc_unicode: false,
            calc_virtual: false,
            calc_on_game_monitor: true,
            calc_layout: ProjectorLayout::Auto,
            calc_widgets: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Toggle(bool),
    Monitor(String),
    Fps(String),
    Background(String),
    BackgroundPick,
    PickerDirectory(PathBuf),
    PickerFile(PathBuf),
    PickerUp,
    PickerHome,
    PickerCancel,
    BackgroundPicked(Result<Option<PathBuf>, String>),
    ModeSelected(String),
    ModeToggle,
    ModeWidget {
        name: String,
        selected: bool,
    },
    ModeLayout(ProjectorLayout),
    ModeVirtualOutput(bool),
    PresetSelected(String),
    SaveAsCustom,
    CustomNew,
    CustomEdit(String),
    CustomName(String),
    CustomSrc(String),
    CustomAnchor(AnchorChoice),
    CustomOffset(String),
    CustomZoom(String),
    CustomCursor(CursorChoice),
    CustomOverlayWidth(String),
    CustomSave,
    CustomDelete(String),
    DetailSelect(String),
    DetailSrc(String),
    DetailAnchor(AnchorChoice),
    DetailOffset(String),
    DetailZoom(String),
    DetailCursor(CursorChoice),
    DetailOverlayWidth(String),
    DetailSave,
    DetailReset,
    PreviewSelect(String),
    PreviewDrag {
        name: String,
        anchor: ProjectorAnchor,
        offset: [i32; 2],
        /// The current effective integer zoom, frozen when an automatic size
        /// is pinned by the drag. `None` keeps the widget's configured zoom.
        zoom: Option<[u32; 2]>,
    },
    PreviewResize {
        name: String,
        /// Exact output size in projector pixels. It replaces `zoom`, so the
        /// size can be adjusted in fine steps while keeping the aspect ratio.
        size: [u32; 2],
    },
    PreviewSnap(bool),
    PreviewZoom(f32),
    EditorOpen,
    EditorClose,
    EditorCancel,
    SessionWidth(String),
    SessionHeight(String),
    SessionApply,
    SessionReset,
    EditorWidth(String),
    EditorHeight(String),
    EditorApplySize,
    RegionOpen,
    RegionCancel,
    RegionApply,
    RegionWidgetSelected(String),
    RegionNew,
    RegionDelete(String),
    RegionDuplicate(String),
    RegionName(String),
    RegionSrc(String),
    RegionAnchor(AnchorChoice),
    RegionOffset(String),
    RegionZoom(String),
    RegionSize(String),
    RegionSourceAnchor(SourceAnchorChoice),
    RegionDrag {
        src: [i32; 4],
    },
    RegionKey(iced::keyboard::Event),
    CustomDuplicate(String),
    AdvancedToggle,
    CalcToggle,
    CalcWindowW(String),
    CalcWindowH(String),
    CalcOutputW(String),
    CalcOutputH(String),
    CalcGuiScale(String),
    CalcUnicode(bool),
    CalcVirtual(bool),
    CalcOnGameMonitor(bool),
    CalcLayout(ProjectorLayout),
    CalcWidget {
        name: String,
        selected: bool,
    },
    Save,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        true
    }
}

impl Tab {
    pub fn reset(&mut self) {
        *self = Tab::default();
    }

    /// Done/close semantics: keep the edits in the tab and drop the snapshot.
    pub fn close_editor(&mut self) {
        self.editor_open = false;
        self.editor_snapshot = None;
        self.picker = None;
        self.close_region_picker_here();
    }

    /// Done/close semantics for the region picker: keep the committed draft
    /// edits and drop the snapshot. `RegionCancel` restores instead.
    pub fn close_region_picker(&mut self) {
        self.close_region_picker_here();
    }

    fn close_region_picker_here(&mut self) {
        self.region_open = false;
        self.region_snapshot = None;
        self.region_form = RegionForm::default();
        self.region_widget.clear();
        self.region_error = None;
    }

    #[cfg(test)]
    pub(crate) fn is_editor_open(&self) -> bool {
        self.editor_open
    }

    pub(crate) fn is_region_picker_open(&self) -> bool {
        self.region_open
    }

    pub fn sync(&mut self, config: &Option<Profile>) {
        let Some(profile) = config else {
            self.reset();
            return;
        };
        let settings = profile.projector_settings();
        self.had_block = profile.projector.is_some();
        self.monitor = settings.monitor().to_string();
        self.fps = settings
            .fps
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.global_extra = settings.extra.clone();
        self.picker = None;
        self.custom_form = CustomWidgetForm::default();
        self.detail_form = WidgetDetailForm::default();
        self.preview_selected = None;
        self.default_virtual_output = profile.mode_switch.default.virtual_output.unwrap_or(false);
        self.advanced_open = false;
        self.editor_open = false;
        self.editor_snapshot = None;
        self.region_open = false;
        self.region_snapshot = None;
        self.region_widget.clear();
        self.region_form = RegionForm::default();
        self.region_error = None;
        self.preview_zoom = 1.0;
        self.client_options = ClientOptions::default();
        self.game_window_size = None;
        self.session_override = None;
        self.session_width.clear();
        self.session_height.clear();
        self.editor_width.clear();
        self.editor_height.clear();
        self.mode_drafts.clear();
        for (name, mode) in &profile.mode_switch.modes {
            let mut draft = ModeDraft::from_mode(mode);
            draft.base_preset =
                preset_matches(&draft, self.effective_virtual(&draft)).map(str::to_string);
            self.mode_drafts.insert(name.clone(), draft);
        }
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
        self.enabled = profile.projector_settings().enabled();
        self.select_first_widget();
    }

    fn effective_virtual(&self, draft: &ModeDraft) -> bool {
        effective_virtual_output(draft.virtual_output, Some(self.default_virtual_output))
    }

    /// Read `guiScale`/`forceUnicodeFont` from the profile's Minecraft root so
    /// the preview can show the same source rects the core computes. A missing
    /// state file or `options.txt` just keeps the defaults (auto scale).
    pub fn load_client_options(&mut self, profile_name: &str) {
        let env = hyprmcsr_core::paths::Env::from_process();
        self.client_options = hyprmcsr_core::paths::Paths::discover(Some(profile_name), env)
            .ok()
            .and_then(|paths| {
                hyprmcsr_core::state::StateStore::from_paths(&paths)
                    .read(hyprmcsr_core::state::MINECRAFT_ROOT)
                    .ok()
                    .flatten()
            })
            .filter(|root| !root.trim().is_empty())
            .map(|root| {
                hyprmcsr_core::projector::read_client_options(Some(std::path::Path::new(
                    root.trim(),
                )))
            })
            .unwrap_or_default();
    }

    /// The effective mode size, falling back to `modeSwitch.default.size`.
    fn active_mode_size(&self, data: &Data) -> Option<String> {
        let profile = data.config.as_ref()?;
        profile
            .mode_switch
            .modes
            .get(&self.mode)
            .and_then(|mode| mode.size.as_deref())
            .or(profile.mode_switch.default.size.as_deref())
            .map(str::trim)
            .filter(|size| !size.is_empty())
            .map(str::to_string)
    }

    /// The session/game monitor's resolution, when it can be resolved from the
    /// Monitors tab. The projector output is a separate choice.
    fn game_monitor_size(&self, data: &Data, monitors: &[MonitorInfo]) -> Option<(u32, u32)> {
        let name = data
            .config
            .as_ref()?
            .monitors
            .as_ref()?
            .game_monitor()?
            .to_string();
        monitors
            .iter()
            .find(|monitor| monitor.name == name && !monitor.disabled)
            .filter(|monitor| monitor.width > 0.0 && monitor.height > 0.0)
            .map(|monitor| {
                (
                    monitor.width.round().max(1.0) as u32,
                    monitor.height.round().max(1.0) as u32,
                )
            })
    }

    /// The game monitor's mode in the Monitors tab's **Session layout** (for
    /// example `1920x1080@144`). This is the resolution the session actually
    /// runs at; the monitor's current/restore mode can be a larger desktop
    /// mode such as 1440p.
    fn session_start_size(&self, data: &Data) -> Option<(u32, u32)> {
        let monitors = data.config.as_ref()?.monitors.as_ref()?;
        session_layout_size(monitors, monitors.game_monitor()?)
    }

    /// The selected output monitor's mode in the Monitors tab's Session
    /// layout. On the projector's monitor this is the canvas resolution during
    /// a session, not the larger restore/desktop mode.
    fn output_start_size(&self, data: &Data, name: &str) -> Option<(u32, u32)> {
        let monitors = data.config.as_ref()?.monitors.as_ref()?;
        session_layout_size(monitors, name)
    }

    /// Resolve the monitor selector to one output through the core helper, so
    /// the preview and the daemon agree on `game`, `other` and explicit names.
    fn resolved_monitor_name(&self, data: &Data, monitors: &[MonitorInfo]) -> Option<String> {
        let selector = match self.monitor.trim() {
            "" => GAME_MONITOR,
            selector => selector,
        };
        let configured = data
            .config
            .as_ref()
            .and_then(|profile| profile.monitors.as_ref())
            .and_then(|monitors| monitors.game_monitor());
        projector_process::resolve_projector_monitor_name(selector, monitors, configured, None)
    }

    /// The explicit pixel session size from the mode (or the default mode),
    /// when it is a real `WxH` rather than `fullscreen`.
    fn active_pixel_size(&self, data: &Data) -> Option<(u32, u32)> {
        self.active_mode_size(data)
            .as_deref()
            .and_then(|size| hyprmcsr_core::modes::parse_dimensions(size).ok())
    }

    /// The session/game-window resolution the preview assumes when the user
    /// has not set an override. Priority: explicit pixel mode size, the running
    /// game window, the game monitor's **Session layout** mode, the game
    /// monitor's current mode, and only then the projector output. The
    /// projector output is never silently used as the session size before the
    /// last step.
    fn default_session_size(&self, data: &Data, monitors: &[MonitorInfo]) -> (u32, u32) {
        if let Some(size) = self.active_pixel_size(data) {
            return size;
        }
        if let Some(size) = self.game_window_size {
            return size;
        }
        if let Some(size) = self.session_start_size(data) {
            return size;
        }
        if let Some(size) = self.game_monitor_size(data, monitors) {
            return size;
        }
        self.preview_monitor(data, monitors)
    }

    /// The session (source) resolution. An explicit editor override wins; it is
    /// UI-local and is never written to the profile.
    fn preview_window(&self, data: &Data, monitors: &[MonitorInfo]) -> (u32, u32) {
        self.session_override
            .unwrap_or_else(|| self.default_session_size(data, monitors))
    }

    /// A short label for where the session resolution came from, shown next to
    /// the two values in the editor.
    fn session_source(&self, data: &Data, monitors: &[MonitorInfo]) -> &'static str {
        if self.session_override.is_some() {
            "override"
        } else if self.active_pixel_size(data).is_some() {
            "mode size"
        } else if self.game_window_size.is_some() {
            "game window"
        } else if self.session_start_size(data).is_some() {
            "session layout"
        } else if self.game_monitor_size(data, monitors).is_some() {
            "game monitor"
        } else {
            "output fallback"
        }
    }

    /// Fill the session-resolution inputs with the resolution currently used.
    /// Called when the editor opens and after Apply/Reset, never on every
    /// keystroke, so an in-progress edit is not overwritten.
    fn refresh_session_fields(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let (width, height) = self.preview_window(data, monitors);
        self.session_width = width.to_string();
        self.session_height = height.to_string();
    }

    /// The effective GUI scale the core would use. The editor does not expose
    /// a control; it always reads `guiScale` from `options.txt`.
    fn preview_gui_scale(&self, data: &Data, monitors: &[MonitorInfo]) -> u32 {
        let (window_w, window_h) = self.preview_window(data, monitors);
        projector::effective_gui_scale(window_w, window_h, self.client_options)
    }

    /// The reference frame the picker draws: always the one built-in 1080p
    /// capture at GUI scale 3. The width, height and scale are constants; only
    /// the band offset varies, taken from the mode geometry so a free selection
    /// lands in the visible band of a tall/narrow mode (`[0, 0]` otherwise).
    fn reference_frame(&self, data: &Data, monitors: &[MonitorInfo]) -> projector::ReferenceFrame {
        let (geometry, _) = self.preview_geometry(data, monitors);
        projector::ReferenceFrame {
            width: REFERENCE_WIDTH,
            height: REFERENCE_HEIGHT,
            gui_scale: REFERENCE_GUI_SCALE,
            band: projector::band_offset(&geometry),
        }
    }

    /// The embedded reference drawn behind the guides. Always present; the
    /// `Option` matches the editor's decoration field. Never a file path.
    fn editor_reference_image(&self) -> Option<Handle> {
        Some(reference_handle())
    }

    /// The synthetic guides: every built-in (except the game band) mapped back
    /// into reference pixels, with the selected widget highlighted.
    fn reference_guides(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        highlight: &str,
    ) -> Vec<Guide> {
        let Some(draft) = self.active_draft() else {
            return Vec::new();
        };
        let (geometry, gui_scale) = self.preview_geometry(data, monitors);
        let reference = self.reference_frame(data, monitors);
        let mode = geometry.window;
        projector::widget_specs(&setup_selection(draft), &geometry, gui_scale)
            .iter()
            .filter(|spec| spec.name() != "game")
            .map(|spec| {
                let [x, y, w, h] = spec.source_rect();
                let anchor = SourceAnchorChoice::for_widget(spec.name()).anchor();
                let rect =
                    projector::mode_to_reference([x, y, w, h], anchor, reference, mode, gui_scale);
                Guide {
                    name: spec.name().to_string(),
                    rect: [
                        rect[0] as f64,
                        rect[1] as f64,
                        rect[2] as f64,
                        rect[3] as f64,
                    ],
                    highlight: spec.name() == highlight,
                }
            })
            .collect()
    }

    fn projector_on_game_monitor(&self, data: &Data, virtual_mode: bool) -> bool {
        if virtual_mode {
            return false;
        }
        let selector = self.monitor.trim();
        if selector.is_empty() || selector.eq_ignore_ascii_case("game") {
            return true;
        }
        data.config
            .as_ref()
            .and_then(|profile| profile.monitors.as_ref())
            .and_then(|monitors| monitors.game_monitor())
            .is_some_and(|game| game == selector)
    }

    /// The capture geometry the core would use for this mode, built from the
    /// same pieces as `modes.rs`: the mode window, the capture output and the
    /// projector monitor. Window position is approximated as centred.
    fn preview_geometry(&self, data: &Data, monitors: &[MonitorInfo]) -> (Geometry, u32) {
        let projector = self.preview_monitor(data, monitors);
        let window = self.preview_window(data, monitors);
        let virtual_mode = self
            .active_draft()
            .is_some_and(|draft| self.effective_virtual(draft));
        let capture = if virtual_mode { window } else { projector };
        let origin = if virtual_mode {
            (0, 0)
        } else {
            (
                (capture.0 as i64 - window.0 as i64) / 2,
                (capture.1 as i64 - window.1 as i64) / 2,
            )
        };
        (
            Geometry {
                window,
                capture,
                origin,
                projector,
            },
            self.preview_gui_scale(data, monitors),
        )
    }

    fn active_draft(&self) -> Option<&ModeDraft> {
        self.mode_drafts.get(&self.mode)
    }

    fn active_draft_mut(&mut self) -> Option<&mut ModeDraft> {
        let mode = self.mode.clone();
        self.mode_drafts.get_mut(&mode)
    }

    fn edit_draft(&mut self, edit: impl FnOnce(&mut ModeDraft)) {
        if let Some(draft) = self.active_draft_mut() {
            edit(draft);
            draft.dirty = true;
        }
    }

    fn select_first_widget(&mut self) {
        let first = self
            .active_draft()
            .and_then(|draft| draft.widgets.first())
            .map(|widget| widget.name.clone())
            .unwrap_or_default();
        self.detail_widget = first;
        self.load_detail_form();
    }

    fn load_detail_form(&mut self) {
        let widget = self
            .active_draft()
            .and_then(|draft| draft.widgets.iter().find(|w| w.name == self.detail_widget));
        self.detail_form = match widget {
            Some(widget) => WidgetDetailForm {
                src: rect_text(widget.src),
                anchor: AnchorChoice::from_anchor(widget.anchor),
                offset: pair_text(widget.offset),
                zoom: zoom_text(widget.zoom),
                cursor: CursorChoice::from_option(widget.cursor),
                overlay_width: uint_text(widget.overlay_width),
            },
            None => WidgetDetailForm::default(),
        };
    }

    fn custom_widget_from_form(&self, draft: &ModeDraft) -> Result<CustomWidget, &'static str> {
        let name = self.custom_form.name.trim().to_string();
        if name.is_empty() {
            return Err("The custom widget needs a name.");
        }
        if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
            return Err("That name is already a built-in widget.");
        }
        let duplicate = draft.custom.iter().any(|custom| {
            custom.name == name
                && self.custom_form.original.as_deref() != Some(custom.name.as_str())
        });
        if duplicate {
            return Err("A custom widget with that name already exists.");
        }
        let src = parse_i32_list::<4>(&self.custom_form.src, "Use x,y,w,h (four whole numbers).")?
            .ok_or("The custom widget needs a source rect.")?;
        if src[2] <= 0 || src[3] <= 0 {
            return Err("The source rect needs a positive size.");
        }
        let anchor = self
            .custom_form
            .anchor
            .anchor()
            .ok_or("The custom widget needs an anchor.")?;
        let offset = parse_i32_list::<2>(&self.custom_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.custom_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let overlay_width = parse_u32(&self.custom_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.");
        }
        let extra = self
            .custom_form
            .original
            .as_ref()
            .and_then(|original| {
                draft
                    .custom
                    .iter()
                    .find(|custom| &custom.name == original)
                    .map(|custom| custom.extra.clone())
            })
            .unwrap_or_default();
        Ok(CustomWidget {
            name,
            src,
            anchor,
            offset,
            zoom,
            cursor: self.custom_form.cursor.cursor(),
            overlay_width,
            extra,
        })
    }

    fn replace_custom_widget(&mut self, widget: CustomWidget) {
        let original = self.custom_form.original.clone();
        self.edit_draft(|draft| {
            if let Some(original) = original
                .as_ref()
                .filter(|original| **original != widget.name)
            {
                for known in &mut draft.widgets {
                    if &known.name == original {
                        known.name = widget.name.clone();
                        known.size = None;
                    }
                }
            }
            match draft.custom.iter().position(|custom| {
                Some(&custom.name) == original.as_ref() || custom.name == widget.name
            }) {
                Some(index) => draft.custom[index] = widget.clone(),
                None => draft.custom.push(widget.clone()),
            }
            if !draft.widgets.iter().any(|known| known.name == widget.name) {
                draft.widgets.push(ProjectorWidget {
                    name: widget.name.clone(),
                    src: Some(widget.src),
                    anchor: Some(widget.anchor),
                    offset: widget.offset,
                    zoom: widget.zoom,
                    size: None,
                    overlay_width: widget.overlay_width,
                    cursor: widget.cursor,
                    extra: widget.extra.clone(),
                });
            }
            let order = draft.available_widgets();
            sort_widgets(&order, &mut draft.widgets);
        });
        self.custom_form = CustomWidgetForm::default();
        self.select_first_widget();
    }

    fn delete_custom_widget(&mut self, name: &str) {
        self.edit_draft(|draft| {
            draft.custom.retain(|custom| custom.name != name);
            draft.widgets.retain(|widget| widget.name != name);
        });
        if self.detail_widget == name {
            self.select_first_widget();
        }
        if self.custom_form.original.as_deref() == Some(name) {
            self.custom_form = CustomWidgetForm::default();
        }
    }

    fn save_detail(&mut self) -> Result<(), &'static str> {
        if self.detail_widget == "game" {
            return Err("game is centred automatically; edit the mode size on the Modes tab.");
        }
        let src = parse_i32_list::<4>(&self.detail_form.src, "Use x,y,w,h (four whole numbers).")?;
        if let Some([_, _, w, h]) = src {
            if w <= 0 || h <= 0 {
                return Err("The source rect needs a positive size.");
            }
        }
        let offset = parse_i32_list::<2>(&self.detail_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.detail_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let overlay_width = parse_u32(&self.detail_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.");
        }
        let name = self.detail_widget.clone();
        let anchor = self.detail_form.anchor.anchor();
        let cursor = self.detail_form.cursor.cursor();
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                widget.src = src;
                widget.anchor = anchor;
                widget.offset = offset;
                widget.zoom = zoom;
                // A newly typed Advanced zoom replaces a fine size override;
                // an empty zoom keeps the size.
                if zoom.is_some() {
                    widget.size = None;
                }
                widget.overlay_width = overlay_width;
                widget.cursor = cursor;
            }
        });
        Ok(())
    }

    /// The `[x, y, w, h]` source rect the core would use for `name`, seeded
    /// from `widget_specs` so a built-in without an explicit `src` shows its
    /// real computed crop instead of an empty field.
    fn region_source_rect(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        name: &str,
    ) -> Option<[i32; 4]> {
        let draft = self.active_draft()?;
        if let Some(src) = draft
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .and_then(|widget| widget.src)
        {
            return Some(src);
        }
        let (geometry, gui_scale) = self.preview_geometry(data, monitors);
        let specs = projector::widget_specs(&setup_selection(draft), &geometry, gui_scale);
        specs.iter().find(|spec| spec.name() == name).map(|spec| {
            let [x, y, w, h] = spec.source_rect();
            [x as i32, y as i32, w.max(1) as i32, h.max(1) as i32]
        })
    }

    fn load_region_form(&mut self, data: &Data, monitors: &[MonitorInfo], name: &str) {
        let Some(draft) = self.active_draft() else {
            self.region_form = RegionForm::default();
            return;
        };
        let Some(widget) = draft.widgets.iter().find(|widget| widget.name == name) else {
            self.region_form = RegionForm::default();
            return;
        };
        let mode_src = self
            .region_source_rect(data, monitors, name)
            .unwrap_or([0, 0, 100, 100]);
        let source_anchor = SourceAnchorChoice::for_widget(name);
        let reference = self.reference_frame(data, monitors);
        let (mode_w, mode_h) = self.preview_window(data, monitors);
        let mode_scale = self.preview_gui_scale(data, monitors);
        let reference_rect = projector::mode_to_reference(
            [
                mode_src[0] as i64,
                mode_src[1] as i64,
                mode_src[2] as i64,
                mode_src[3] as i64,
            ],
            source_anchor.anchor(),
            reference,
            (mode_w, mode_h),
            mode_scale,
        );
        let reference_rect =
            projector::clip_to_mode((reference.width, reference.height), reference_rect);
        let src = [
            reference_rect[0] as i32,
            reference_rect[1] as i32,
            reference_rect[2] as i32,
            reference_rect[3] as i32,
        ];
        self.region_form = RegionForm {
            new: false,
            name: name.to_string(),
            src: rect_text(Some(src)),
            source_anchor,
            anchor: AnchorChoice::from_anchor(widget.anchor),
            offset: pair_text(widget.offset),
            zoom: zoom_text(widget.zoom),
            size: zoom_text(widget.size),
        };
        self.region_widget = name.to_string();
    }

    /// A fresh custom widget: a central quarter of the reference, anchor centre.
    fn load_new_region(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let reference = self.reference_frame(data, monitors);
        let (w, h) = (reference.width as i32, reference.height as i32);
        let src = [w / 4, h / 4, (w / 2).max(1), (h / 2).max(1)];
        self.region_form = RegionForm {
            new: true,
            name: String::new(),
            src: rect_text(Some(src)),
            source_anchor: SourceAnchorChoice::Fixed,
            anchor: AnchorChoice::Center,
            offset: String::new(),
            zoom: String::new(),
            size: String::new(),
        };
        self.region_widget.clear();
    }

    fn open_region_picker(&mut self, data: &Data, monitors: &[MonitorInfo], shared: &mut Shared) {
        if self.active_draft().is_none() {
            return;
        }
        self.load_client_options(&shared.profile);
        self.game_window_size = running_game_window_size(shared);
        let selected = if !self.region_widget.is_empty()
            && self
                .active_draft()
                .is_some_and(|draft| draft.widgets.iter().any(|w| w.name == self.region_widget))
        {
            self.region_widget.clone()
        } else {
            self.preview_selected
                .clone()
                .filter(|name| {
                    self.active_draft()
                        .is_some_and(|draft| draft.widgets.iter().any(|w| &w.name == name))
                })
                .or_else(|| {
                    self.active_draft()
                        .and_then(|draft| draft.widgets.first())
                        .map(|widget| widget.name.clone())
                })
                .unwrap_or_default()
        };
        if selected.is_empty() {
            return;
        }
        self.load_region_form(data, monitors, &selected);
        self.region_open = true;
        self.region_error = None;
        let mode = self.mode.clone();
        self.region_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
    }

    fn cancel_region_picker(&mut self) {
        if let Some((mode, draft)) = self.region_snapshot.take() {
            self.mode_drafts.insert(mode, draft);
        }
        self.region_open = false;
        self.region_form = RegionForm::default();
        self.region_error = None;
    }

    fn region_src_value(&self) -> Result<[i32; 4], &'static str> {
        let src = parse_i32_list::<4>(&self.region_form.src, "Use x,y,w,h (four whole numbers).")?
            .ok_or("The source region needs x,y,w,h.")?;
        if src[2] <= 0 || src[3] <= 0 {
            return Err("The source region needs a positive width and height.");
        }
        Ok(src)
    }

    /// Applies the region form to the active mode draft. A new custom widget is
    /// created when `region_form.new` is set. On success the picker closes with
    /// Done semantics; the profile itself is still written by Save. The
    /// reference-frame selection is converted to the mode's `src` here; a
    /// framebuffer-anchored selection that does not fit the mode is clipped and
    /// reported back as a warning.
    fn apply_region_picker(
        &mut self,
        data: &mut Data,
        monitors: &[MonitorInfo],
    ) -> Result<Option<String>, &'static str> {
        if !self.region_form.new && self.region_widget == "game" {
            return Err("game is centred automatically; edit the mode size on the Modes tab.");
        }
        let selection = self.region_src_value()?;
        let reference = self.reference_frame(data, monitors);
        let (mode_w, mode_h) = self.preview_window(data, monitors);
        let mode_scale = self.preview_gui_scale(data, monitors);
        let mapped = projector::reference_to_mode(
            [
                selection[0] as i64,
                selection[1] as i64,
                selection[2] as i64,
                selection[3] as i64,
            ],
            self.region_form.source_anchor.anchor(),
            reference,
            (mode_w, mode_h),
            mode_scale,
        );
        let clipped = projector::clip_to_mode((mode_w, mode_h), mapped);
        let warning = (clipped != mapped).then(|| {
            format!(
                "The selection does not fit the {mode_w}×{mode_h} mode; it was clipped to \
                 {}×{} at ({}, {}).",
                clipped[2], clipped[3], clipped[0], clipped[1]
            )
        });
        let src = [
            clipped[0] as i32,
            clipped[1] as i32,
            clipped[2] as i32,
            clipped[3] as i32,
        ];
        let anchor = self.region_form.anchor.anchor();
        let offset = parse_i32_list::<2>(&self.region_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.region_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let size = parse_u32_pair(&self.region_form.size)?;
        if let Some([w, h]) = size {
            if w == 0 || h == 0 {
                return Err("The output size must be at least 1×1.");
            }
        }

        if self.region_form.new {
            let name = self.region_form.name.trim().to_string();
            if name.is_empty() {
                return Err("The new widget needs a name.");
            }
            if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
                return Err("That name is already a built-in widget.");
            }
            let taken = self.active_draft().is_some_and(|draft| {
                draft.custom.iter().any(|custom| custom.name == name)
                    || draft.widgets.iter().any(|widget| widget.name == name)
            });
            if taken {
                return Err("A widget with that name already exists in this mode.");
            }
            let custom = CustomWidget {
                name: name.clone(),
                src,
                anchor: anchor.unwrap_or(ProjectorAnchor::Center),
                offset,
                zoom,
                cursor: None,
                overlay_width: None,
                extra: BTreeMap::new(),
            };
            let order = self
                .active_draft()
                .map(ModeDraft::available_widgets)
                .unwrap_or_default();
            self.edit_draft(|draft| {
                draft.custom.push(custom.clone());
                draft.widgets.push(ProjectorWidget {
                    name: name.clone(),
                    src: Some(src),
                    anchor: Some(custom.anchor),
                    offset,
                    zoom,
                    size,
                    overlay_width: None,
                    cursor: None,
                    extra: BTreeMap::new(),
                });
                sort_widgets(&order, &mut draft.widgets);
            });
            self.region_widget = name.clone();
            self.preview_selected = Some(name.clone());
            self.detail_widget = name;
            self.load_detail_form();
        } else {
            let name = self.region_widget.clone();
            let is_custom = self
                .active_draft()
                .is_some_and(|draft| draft.custom.iter().any(|custom| custom.name == name));
            self.edit_draft(|draft| {
                if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                    widget.src = Some(src);
                    widget.anchor = anchor;
                    widget.offset = offset;
                    widget.zoom = zoom;
                    widget.size = size;
                }
                if is_custom {
                    if let Some(custom) = draft.custom.iter_mut().find(|custom| custom.name == name)
                    {
                        custom.src = src;
                        custom.anchor = anchor.unwrap_or(ProjectorAnchor::Center);
                        custom.offset = offset;
                        custom.zoom = zoom;
                    }
                }
            });
            if self.detail_widget == name {
                self.load_detail_form();
            }
        }
        self.refresh_editor_size_fields(data, monitors);
        self.region_open = false;
        self.region_form = RegionForm::default();
        Ok(warning)
    }

    fn nudge_region(&mut self, data: &Data, monitors: &[MonitorInfo], dx: i32, dy: i32) {
        let reference = self.reference_frame(data, monitors);
        let reference = (reference.width as i32, reference.height as i32);
        let current =
            self.region_src_value()
                .unwrap_or([0, 0, reference.0.max(1), reference.1.max(1)]);
        let moved = crate::region_picker::nudge_src(reference, current, dx, dy);
        self.region_form.src = rect_text(Some(moved));
    }

    /// Keyboard shortcuts in the region picker window: Esc cancels, Enter
    /// applies, and the arrow keys nudge the source rect (Shift = 10 px).
    fn region_key(
        &mut self,
        event: keyboard::Event,
        data: &mut Data,
        monitors: &[MonitorInfo],
    ) -> Task<app::Message> {
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };
        let step = if modifiers.shift() { 10 } else { 1 };
        match key {
            keyboard::Key::Named(keyboard::key::Named::Escape) => {
                self.cancel_region_picker();
                Task::none()
            }
            keyboard::Key::Named(keyboard::key::Named::Enter) => {
                match self.apply_region_picker(data, monitors) {
                    Ok(_) => {
                        self.region_error = None;
                    }
                    Err(message) => {
                        self.region_error = Some(message.to_string());
                    }
                }
                Task::none()
            }
            keyboard::Key::Named(keyboard::key::Named::ArrowLeft) => {
                self.nudge_region(data, monitors, -step, 0);
                Task::none()
            }
            keyboard::Key::Named(keyboard::key::Named::ArrowRight) => {
                self.nudge_region(data, monitors, step, 0);
                Task::none()
            }
            keyboard::Key::Named(keyboard::key::Named::ArrowUp) => {
                self.nudge_region(data, monitors, 0, -step);
                Task::none()
            }
            keyboard::Key::Named(keyboard::key::Named::ArrowDown) => {
                self.nudge_region(data, monitors, 0, step);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn toggle_unsaved(&self, data: &Data) -> bool {
        let persisted = data
            .config
            .as_ref()
            .is_some_and(|profile| profile.projector_settings().enabled());
        self.enabled != persisted
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
        monitors: &[MonitorInfo],
    ) -> Task<app::Message> {
        match message {
            Message::Toggle(enabled) => {
                self.enabled = enabled;
                if !enabled {
                    self.picker = None;
                }
                Task::none()
            }
            Message::Monitor(value) => {
                self.monitor = value;
                Task::none()
            }
            Message::Fps(value) => {
                self.fps = value;
                Task::none()
            }
            Message::Background(value) => {
                self.edit_draft(|draft| draft.background = value);
                Task::none()
            }
            Message::BackgroundPick => {
                let current = self
                    .active_draft()
                    .map(|draft| draft.background.clone())
                    .unwrap_or_default();
                match FileDialog::detect() {
                    Some(dialog) => {
                        let start = dialog_start_dir(&current);
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || dialog.run(&start))
                                    .await
                                    .unwrap_or_else(|err| {
                                        Err(format!("file dialog worker failed: {err}"))
                                    })
                            },
                            Message::BackgroundPicked,
                        )
                        .map(app_message)
                    }
                    None => {
                        self.picker = Some(BackgroundPicker::open(&current));
                        Task::none()
                    }
                }
            }
            Message::BackgroundPicked(result) => {
                match result {
                    Ok(Some(path)) => {
                        self.edit_draft(|draft| draft.background = path.display().to_string());
                    }
                    Ok(None) => {}
                    Err(_) => {
                        // No usable system helper: show the in-app picker.
                        let current = self
                            .active_draft()
                            .map(|draft| draft.background.clone())
                            .unwrap_or_default();
                        self.picker = Some(BackgroundPicker::open(&current));
                    }
                }
                Task::none()
            }
            Message::PickerDirectory(path) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(path);
                }
                Task::none()
            }
            Message::PickerFile(path) => {
                let value = path.display().to_string();
                self.edit_draft(|draft| draft.background = value.clone());
                self.picker = None;
                Task::none()
            }
            Message::PickerUp => {
                if let Some(picker) = self.picker.as_mut() {
                    if let Some(parent) = picker.dir.parent().map(Path::to_path_buf) {
                        picker.navigate(parent);
                    }
                }
                Task::none()
            }
            Message::PickerHome => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(home_dir());
                }
                Task::none()
            }
            Message::PickerCancel => {
                self.picker = None;
                Task::none()
            }
            Message::ModeSelected(name) => {
                self.mode = name;
                self.mode_open = false;
                self.preview_selected = None;
                self.select_first_widget();
                Task::none()
            }
            Message::ModeToggle => {
                self.mode_open = !self.mode_open;
                Task::none()
            }
            Message::ModeWidget { name, selected } => {
                let order = self
                    .active_draft()
                    .map(ModeDraft::available_widgets)
                    .unwrap_or_default();
                self.edit_draft(|draft| {
                    if selected {
                        if !draft.widgets.iter().any(|known| known.name == name) {
                            draft.widgets.push(widget(&name));
                        }
                    } else {
                        draft.widgets.retain(|known| known.name != name);
                    }
                    sort_widgets(&order, &mut draft.widgets);
                });
                if self.detail_widget.is_empty() || self.detail_widget == name {
                    self.select_first_widget();
                }
                Task::none()
            }
            Message::ModeLayout(layout) => {
                self.edit_draft(|draft| draft.layout = layout);
                Task::none()
            }
            Message::ModeVirtualOutput(on) => {
                let value = (on != self.default_virtual_output).then_some(on);
                self.edit_draft(|draft| draft.virtual_output = value);
                Task::none()
            }
            Message::PresetSelected(name) => {
                let Some(preset) = PROJECTOR_PRESETS.iter().find(|preset| preset.name == name)
                else {
                    return Task::none();
                };
                let default_virtual = self.default_virtual_output;
                self.edit_draft(|draft| {
                    let mut widgets = Vec::new();
                    for name in preset.widgets {
                        if let Some(existing) =
                            draft.widgets.iter().find(|widget| widget.name == *name)
                        {
                            widgets.push(existing.clone());
                        } else {
                            widgets.push(widget(name));
                        }
                    }
                    draft.widgets = widgets;
                    draft.layout = preset.layout;
                    draft.virtual_output =
                        (preset.virtual_output != default_virtual).then_some(preset.virtual_output);
                    draft.base_preset = Some(preset.name.to_string());
                });
                self.select_first_widget();
                Task::none()
            }
            Message::SaveAsCustom => {
                self.edit_draft(|draft| draft.base_preset = None);
                self.save(data, shared)
            }
            Message::CustomNew => {
                self.custom_form = CustomWidgetForm::default();
                Task::none()
            }
            Message::CustomEdit(name) => {
                if let Some(custom) = self
                    .active_draft()
                    .and_then(|draft| draft.custom.iter().find(|custom| custom.name == name))
                {
                    self.custom_form = CustomWidgetForm {
                        original: Some(custom.name.clone()),
                        name: custom.name.clone(),
                        src: rect_text(Some(custom.src)),
                        anchor: AnchorChoice::from_anchor(Some(custom.anchor)),
                        offset: pair_text(custom.offset),
                        zoom: zoom_text(custom.zoom),
                        cursor: CursorChoice::from_option(custom.cursor),
                        overlay_width: uint_text(custom.overlay_width),
                    };
                }
                Task::none()
            }
            Message::CustomName(value) => {
                self.custom_form.name = value;
                Task::none()
            }
            Message::CustomSrc(value) => {
                self.custom_form.src = value;
                Task::none()
            }
            Message::CustomAnchor(value) => {
                self.custom_form.anchor = value;
                Task::none()
            }
            Message::CustomOffset(value) => {
                self.custom_form.offset = value;
                Task::none()
            }
            Message::CustomZoom(value) => {
                self.custom_form.zoom = value;
                Task::none()
            }
            Message::CustomCursor(value) => {
                self.custom_form.cursor = value;
                Task::none()
            }
            Message::CustomOverlayWidth(value) => {
                self.custom_form.overlay_width = value;
                Task::none()
            }
            Message::CustomSave => {
                let Some(draft) = self.active_draft() else {
                    return Task::none();
                };
                match self.custom_widget_from_form(draft) {
                    Ok(widget) => {
                        self.replace_custom_widget(widget);
                        self.refresh_editor_size_fields(data, monitors);
                        Task::none()
                    }
                    Err(message) => {
                        shared.fail_settings(SettingsTab::Projector, "projector.save", message)
                    }
                }
            }
            Message::CustomDelete(name) => {
                self.delete_custom_widget(&name);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::DetailSelect(name) => {
                self.detail_widget = name;
                self.load_detail_form();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::DetailSrc(value) => {
                self.detail_form.src = value;
                Task::none()
            }
            Message::DetailAnchor(value) => {
                self.detail_form.anchor = value;
                Task::none()
            }
            Message::DetailOffset(value) => {
                self.detail_form.offset = value;
                Task::none()
            }
            Message::DetailZoom(value) => {
                self.detail_form.zoom = value;
                Task::none()
            }
            Message::DetailCursor(value) => {
                self.detail_form.cursor = value;
                Task::none()
            }
            Message::DetailOverlayWidth(value) => {
                self.detail_form.overlay_width = value;
                Task::none()
            }
            Message::DetailSave => {
                if let Err(message) = self.save_detail() {
                    return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
                }
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::DetailReset => {
                let name = self.detail_widget.clone();
                self.edit_draft(|draft| {
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        widget.src = None;
                        widget.anchor = None;
                        widget.offset = None;
                        widget.zoom = None;
                        widget.overlay_width = None;
                        widget.cursor = None;
                    }
                });
                self.load_detail_form();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewSelect(name) => {
                self.preview_selected = Some(name.clone());
                self.detail_widget = name;
                self.load_detail_form();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewDrag {
                name,
                anchor,
                offset,
                zoom,
            } => {
                if name == "game" {
                    return Task::none();
                }
                self.edit_draft(|draft| {
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        widget.anchor = Some(anchor);
                        widget.offset = Some(offset);
                        // Pin the size the preview showed instead of letting
                        // the anchored widget fall back to 1x.
                        if widget.zoom.is_none() {
                            if let Some(zoom) = zoom {
                                widget.zoom = Some(zoom);
                            }
                        }
                    }
                });
                if self.detail_widget == name {
                    self.load_detail_form();
                }
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewResize { name, size } => {
                if name == "game" {
                    return Task::none();
                }
                self.edit_draft(|draft| {
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        widget.size = Some(size);
                        // An explicit size replaces the integer zoom.
                        widget.zoom = None;
                    }
                });
                if self.detail_widget == name {
                    self.load_detail_form();
                }
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewSnap(value) => {
                self.preview_snap = value;
                Task::none()
            }
            Message::PreviewZoom(value) => {
                self.preview_zoom = value.clamp(0.5, 2.0);
                Task::none()
            }
            Message::EditorOpen => {
                if self.active_draft().is_none() {
                    return Task::none();
                }
                self.load_client_options(&shared.profile);
                self.game_window_size = running_game_window_size(shared);
                if self.detail_widget.is_empty() {
                    self.select_first_widget();
                }
                self.editor_open = true;
                let mode = self.mode.clone();
                self.editor_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
                self.refresh_session_fields(data, monitors);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::EditorClose => {
                self.close_editor();
                Task::none()
            }
            Message::EditorCancel => {
                if let Some((mode, draft)) = self.editor_snapshot.take() {
                    self.mode_drafts.insert(mode, draft);
                }
                self.editor_open = false;
                self.select_first_widget();
                self.refresh_session_fields(data, monitors);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::SessionWidth(value) => {
                self.session_width = value;
                Task::none()
            }
            Message::SessionHeight(value) => {
                self.session_height = value;
                Task::none()
            }
            Message::SessionApply => {
                let width = self.session_width.trim().parse::<u32>();
                let height = self.session_height.trim().parse::<u32>();
                match (width, height) {
                    (Ok(width), Ok(height)) if width > 0 && height > 0 => {
                        self.session_override = Some((width, height));
                    }
                    _ => {
                        return shared.fail_settings(
                            SettingsTab::Projector,
                            "projector.session",
                            "Session width and height must be positive whole numbers.",
                        );
                    }
                }
                self.refresh_session_fields(data, monitors);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::SessionReset => {
                self.session_override = None;
                self.refresh_session_fields(data, monitors);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::EditorWidth(value) => {
                self.editor_width = value;
                Task::none()
            }
            Message::EditorHeight(value) => {
                self.editor_height = value;
                Task::none()
            }
            Message::EditorApplySize => self.apply_editor_size(data, monitors, shared),
            Message::RegionOpen => {
                self.open_region_picker(data, monitors, shared);
                Task::none()
            }
            Message::RegionCancel => {
                self.cancel_region_picker();
                Task::none()
            }
            Message::RegionApply => match self.apply_region_picker(data, monitors) {
                Ok(warning) => {
                    self.region_error = None;
                    match warning {
                        Some(warning) => shared.warn_settings(
                            SettingsTab::Projector,
                            "projector.region",
                            warning,
                        ),
                        None => Task::none(),
                    }
                }
                Err(message) => {
                    self.region_error = Some(message.to_string());
                    Task::none()
                }
            },
            Message::RegionWidgetSelected(name) => {
                self.region_error = None;
                self.load_region_form(data, monitors, &name);
                Task::none()
            }
            Message::RegionNew => {
                self.region_error = None;
                self.load_new_region(data, monitors);
                Task::none()
            }
            Message::RegionDelete(name) => {
                self.region_error = None;
                self.delete_custom_widget(&name);
                if self.region_widget == name {
                    self.region_widget.clear();
                }
                if let Some(first) = self
                    .active_draft()
                    .and_then(|draft| draft.widgets.first())
                    .map(|widget| widget.name.clone())
                {
                    self.load_region_form(data, monitors, &first);
                } else {
                    self.region_form = RegionForm::default();
                }
                Task::none()
            }
            Message::RegionDuplicate(name) => {
                self.region_error = None;
                self.duplicate_custom_widget(&name);
                if let Some(copy) = self.preview_selected.clone() {
                    self.load_region_form(data, monitors, &copy);
                }
                Task::none()
            }
            Message::RegionName(value) => {
                self.region_error = None;
                self.region_form.name = value;
                Task::none()
            }
            Message::RegionSrc(value) => {
                self.region_error = None;
                self.region_form.src = value;
                Task::none()
            }
            Message::RegionAnchor(value) => {
                self.region_error = None;
                self.region_form.anchor = value;
                Task::none()
            }
            Message::RegionOffset(value) => {
                self.region_error = None;
                self.region_form.offset = value;
                Task::none()
            }
            Message::RegionZoom(value) => {
                self.region_error = None;
                self.region_form.zoom = value;
                Task::none()
            }
            Message::RegionSize(value) => {
                self.region_error = None;
                self.region_form.size = value;
                Task::none()
            }
            Message::RegionSourceAnchor(value) => {
                self.region_error = None;
                self.region_form.source_anchor = value;
                Task::none()
            }
            Message::RegionDrag { src } => {
                self.region_error = None;
                self.region_form.src = rect_text(Some(src));
                Task::none()
            }
            Message::RegionKey(event) => self.region_key(event, data, monitors),
            Message::CustomDuplicate(name) => {
                self.duplicate_custom_widget(&name);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::AdvancedToggle => {
                self.advanced_open = !self.advanced_open;
                Task::none()
            }
            Message::CalcToggle => {
                if !self.calc_open {
                    self.refresh_calculator_defaults(data, monitors);
                }
                self.calc_open = !self.calc_open;
                Task::none()
            }
            Message::CalcWindowW(value) => {
                self.calc_window_w = value;
                Task::none()
            }
            Message::CalcWindowH(value) => {
                self.calc_window_h = value;
                Task::none()
            }
            Message::CalcOutputW(value) => {
                self.calc_output_w = value;
                Task::none()
            }
            Message::CalcOutputH(value) => {
                self.calc_output_h = value;
                Task::none()
            }
            Message::CalcGuiScale(value) => {
                self.calc_gui_scale = value;
                Task::none()
            }
            Message::CalcUnicode(on) => {
                self.calc_unicode = on;
                Task::none()
            }
            Message::CalcVirtual(on) => {
                self.calc_virtual = on;
                Task::none()
            }
            Message::CalcOnGameMonitor(on) => {
                self.calc_on_game_monitor = on;
                Task::none()
            }
            Message::CalcLayout(layout) => {
                self.calc_layout = layout;
                Task::none()
            }
            Message::CalcWidget { name, selected } => {
                if selected {
                    if !self.calc_widgets.contains(&name) {
                        self.calc_widgets.push(name);
                    }
                } else {
                    self.calc_widgets.retain(|known| known != &name);
                }
                Task::none()
            }
            Message::Save => self.save(data, shared),
        }
    }

    fn save(&mut self, data: &mut Data, shared: &mut Shared) -> Task<app::Message> {
        if data.config.is_none() {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.save",
                "Profile is not loaded yet.",
            );
        }
        let fps = match self.fps.trim() {
            "" => None,
            value => match value.parse::<u32>() {
                Ok(0) | Err(_) => {
                    return shared.fail_settings(
                        SettingsTab::Projector,
                        "projector.save",
                        "FPS must be a positive whole number.",
                    );
                }
                Ok(fps) => Some(fps),
            },
        };
        let monitor = self.monitor.trim();
        if let Some(message) = self.invalid_virtual_output(data) {
            return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
        }
        let monitor = if monitor.is_empty() || monitor.eq_ignore_ascii_case("game") {
            None
        } else {
            Some(monitor.to_string())
        };

        let enabled = self.enabled;
        let config = ProjectorConfig {
            // Only an explicit off is persisted; on removes the key again.
            enabled: (!enabled).then_some(false),
            monitor,
            fps,
            extra: self.global_extra.clone(),
        };
        let had_block = self.had_block;
        let drafts: Vec<(String, ModeDraft)> = self
            .mode_drafts
            .iter()
            .map(|(name, draft)| (name.clone(), draft.clone()))
            .collect();

        data.begin_save();
        let profile = data.config.as_mut().expect("profile checked above");
        for (name, draft) in drafts {
            let Some(mode) = profile.mode_switch.modes.get_mut(&name) else {
                continue;
            };
            if !draft.dirty {
                continue;
            }
            mode.projector = Some(setup_selection(&draft));
            mode.projector_layout =
                Some(draft.layout).filter(|layout| *layout != ProjectorLayout::Auto);
            mode.virtual_output = draft.virtual_output;
        }
        profile.projector = if config == ProjectorConfig::default() && !had_block {
            None
        } else {
            Some(config)
        };
        data.sync_advanced();
        settings::save_config(
            shared,
            &data.config,
            "Projector settings saved.",
            "projector.save",
            SettingsTab::Projector,
            Reload::Config,
        )
    }

    /// Validate the per-mode virtual-output choices before a save. A virtual
    /// output needs a real pixel size; this mirrors the core's check with a
    /// clear GUI message.
    fn invalid_virtual_output(&self, data: &Data) -> Option<String> {
        let profile = data.config.as_ref()?;
        self.mode_drafts.iter().find_map(|(name, draft)| {
            if !self.effective_virtual(draft) {
                return None;
            }
            let size = profile
                .mode_switch
                .modes
                .get(name)
                .and_then(|mode| mode.size.as_deref())
                .or(profile.mode_switch.default.size.as_deref())
                .map(str::trim);
            match size {
                Some("fullscreen") => Some(format!(
                    "Mode “{name}” cannot use a virtual output with a fullscreen size."
                )),
                Some(size) if !size.is_empty() => None,
                _ => Some(format!(
                    "Mode “{name}” needs a pixel size before it can use a virtual output."
                )),
            }
        })
    }

    /// The editor content, rendered inside its own top-level window. The
    /// background picker stays an in-window overlay so `Choose...` is never
    /// hidden behind the editor.
    pub fn editor_window<'a>(
        &'a self,
        data: &'a Data,
        monitors: &'a [MonitorInfo],
        window: Size,
    ) -> Element<'a, Message> {
        if !self.editor_open {
            return container(t_muted("The projector editor is closed."))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into();
        }
        let content = self.editor_body(data, monitors, window);
        match self.picker.as_ref() {
            Some(picker) => Stack::with_children([
                content,
                modal_layer(picker_card(picker), Message::PickerCancel),
            ])
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
            None => content,
        }
    }

    /// The region picker is its own top-level window: a session reference
    /// canvas, the source/placement fields and the mode's custom widgets.
    pub fn region_window<'a>(
        &'a self,
        data: &'a Data,
        monitors: &'a [MonitorInfo],
        window: Size,
    ) -> Element<'a, Message> {
        let Some(draft) = self.active_draft() else {
            return container(t_muted("No mode selected."))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into();
        };
        if !self.region_open {
            return container(t_muted("The region picker is closed."))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into();
        }
        let (session_w, session_h) = self.preview_window(data, monitors);
        let session_scale = self.preview_gui_scale(data, monitors);
        let frame = self.reference_frame(data, monitors);
        let reference = (frame.width as f64, frame.height as f64);
        let src = self.region_src_value().unwrap_or([
            0,
            0,
            frame.width.max(1) as i32,
            frame.height.max(1) as i32,
        ]);
        let src_f = [
            src[0] as f64,
            src[1] as f64,
            src[2].max(1) as f64,
            src[3].max(1) as f64,
        ];
        let guides = self.reference_guides(data, monitors, &self.region_widget);
        let reference_image = self.editor_reference_image();
        let editor = RegionEditor {
            reference,
            src: src_f,
            label: format!("{}×{}", src[2], src[3]),
            image: reference_image.clone(),
            guides,
        };
        let preview = RegionPreview {
            reference,
            src: src_f,
            image: reference_image,
        };

        let panel_width = 340.0;
        let padding = 18.0;
        let gap = 16.0;
        let available_width = (window.width - panel_width - gap - padding * 4.0).max(280.0);
        let viewport = (available_width, (window.height - 280.0).max(220.0));
        let fitted = projector_editor::canvas_size(reference, viewport, 1.0);
        let reference_canvas = container(
            canvas(editor)
                .width(Length::Fixed(fitted.width))
                .height(Length::Fixed(fitted.height)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center);
        let preview = container(
            canvas(preview)
                .width(Length::Fixed(220.0))
                .height(Length::Fixed(140.0)),
        )
        .padding(6)
        .style(style::inset);

        let names: Vec<String> = draft
            .widget_names()
            .into_iter()
            .filter(|name| name != "game")
            .collect();
        let current = if names.iter().any(|name| name == &self.region_widget) {
            Some(self.region_widget.clone())
        } else {
            None
        };
        let is_custom = draft
            .custom
            .iter()
            .any(|custom| custom.name == self.region_widget);
        let target = self
            .region_target_size(data, monitors, src)
            .map(|size| format!("{}×{} px", size[0], size[1]))
            .unwrap_or_else(|| "—".to_string());

        let mut custom_list = column![].spacing(6);
        if draft.custom.is_empty() {
            custom_list = custom_list.push(t_muted("No custom widgets in this mode yet.").size(11));
        }
        for custom in &draft.custom {
            custom_list = custom_list.push(
                row![
                    text(custom.name.clone()).width(Length::Fill),
                    tip(
                        button(text("Edit"))
                            .on_press(Message::RegionWidgetSelected(custom.name.clone()))
                            .style(style::secondary_button),
                        "Load this custom widget into the region picker.",
                    ),
                    tip(
                        button(text("Duplicate"))
                            .on_press(Message::RegionDuplicate(custom.name.clone()))
                            .style(style::secondary_button),
                        "Add a uniquely named copy of this custom widget.",
                    ),
                    delete_button(
                        "Remove this custom widget from the mode.",
                        Message::RegionDelete(custom.name.clone()),
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let name_field: Element<'_, Message> = if self.region_form.new {
            column![
                t_muted("Widget name"),
                text_input("Unique name (not a built-in)", &self.region_form.name)
                    .on_input(Message::RegionName),
            ]
            .spacing(4)
            .into()
        } else {
            column![
                t_muted("Widget"),
                text(if self.region_widget.is_empty() {
                    "—".to_string()
                } else {
                    self.region_widget.clone()
                })
                .size(14),
            ]
            .spacing(4)
            .into()
        };

        let left =
            column![
            row![
                text("Reference image").size(15),
                space::horizontal(),
                t_muted(format!("{}×{} px · s{}", frame.width, frame.height, frame.gui_scale))
                    .size(11),
            ]
            .align_y(Alignment::Center),
            t_muted(format!(
                "Session {session_w}×{session_h} · GUI scale {session_scale} (options.txt). \
                 The built-in 1920×1080 screenshot (GUI scale 3) is decoration only; the \
                 computed guides are authoritative."
            ))
            .size(11),
            t_muted(
                "Scroll to zoom, drag with the middle mouse button to pan. Drag on the \
                 canvas to draw, inside to move, a corner to resize; arrow keys nudge \
                 (Shift = 10 px). Esc cancels, Enter applies.",
            )
            .size(11),
            reference_canvas,
            t_muted(format!(
                "Selection {}×{} at ({}, {}) in reference pixels. It is converted to the mode's \
                 src on Apply; screenshot pixels are never stored.",
                src[2], src[3], src[0], src[1]
            ))
            .size(11),
        ]
            .spacing(10)
            .width(Length::Fill);

        let mut right = column![
            row![
                column![
                    t_muted("Edit widget"),
                    pick_list(
                        names.clone(),
                        current.clone(),
                        Message::RegionWidgetSelected
                    )
                    .width(Length::Fill)
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(4)
                .width(Length::Fill),
                column![
                    t_muted(" "),
                    button(text("New custom"))
                        .on_press(Message::RegionNew)
                        .style(style::primary_button),
                ]
                .spacing(4),
            ]
            .spacing(8),
            name_field,
            column![
                t_muted("Source rect (x,y,w,h) in reference pixels"),
                text_input("0, 0, 50, 20", &self.region_form.src).on_input(Message::RegionSrc),
            ]
            .spacing(4),
            column![
                t_muted("Source mapping (reference → mode src)"),
                pick_list(
                    SourceAnchorChoice::ALL,
                    Some(self.region_form.source_anchor),
                    Message::RegionSourceAnchor,
                )
                .width(Length::Fill)
                .style(style::dropdown)
                .menu_style(style::dropdown_menu),
            ]
            .spacing(4),
            row![
                column![
                    t_muted("Anchor"),
                    pick_list(
                        AnchorChoice::ALL,
                        Some(self.region_form.anchor),
                        Message::RegionAnchor,
                    )
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                column![
                    t_muted("Offset (x,y)"),
                    text_input("10, 10", &self.region_form.offset).on_input(Message::RegionOffset),
                ]
                .spacing(4),
            ]
            .spacing(8),
            row![
                column![
                    t_muted("Zoom (x,y)"),
                    text_input("4, 4", &self.region_form.zoom).on_input(Message::RegionZoom),
                ]
                .spacing(4),
                column![
                    t_muted("Output size (w,h, optional)"),
                    text_input("200, 80", &self.region_form.size).on_input(Message::RegionSize),
                ]
                .spacing(4),
            ]
            .spacing(8),
            t_muted(format!(
                "Placed output: {target}. Size wins over zoom; leave it empty to use the zoom."
            ))
            .size(11),
            text("Raw output preview").size(13),
            preview,
            text("Custom widgets").size(15),
            custom_list,
            if is_custom {
                t_muted(
                    "Edit the name and crop above, then Apply. Delete or Duplicate from the list.",
                )
                .size(11)
            } else {
                t_muted("Custom widgets are fully editable here: source rect and placement.")
                    .size(11)
            },
        ]
        .spacing(8)
        .width(Length::Fixed(panel_width));
        if let Some(error) = &self.region_error {
            right = right.push(t_warn(error.clone()).size(11));
        }

        let footer = row![
            button(text("Apply"))
                .on_press(Message::RegionApply)
                .style(style::primary_button),
            button(text("Cancel"))
                .on_press(Message::RegionCancel)
                .style(style::danger_button),
            space::horizontal(),
            t_muted(
                "Apply writes to the mode draft; Save in the editor or tab writes the profile."
            )
            .size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                text("Region picker").size(20),
                t_muted(format!("Mode: {}", self.mode)).size(11),
                row![left, right].spacing(gap),
                space::vertical(),
                footer,
            ]
            .spacing(12),
        )
        .padding(padding as u16)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::window)
        .into()
    }

    /// The output size the current form would place, used for the live readout.
    fn region_target_size(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        src: [i32; 4],
    ) -> Option<[u32; 2]> {
        if self.region_form.new {
            if let Ok(Some([w, h])) = parse_u32_pair(&self.region_form.size) {
                return Some([w, h]);
            }
            if let Ok(Some([zx, zy])) = parse_u32_pair(&self.region_form.zoom) {
                let axis = |size: i32, zoom: u32| {
                    (size.max(1) as i64)
                        .saturating_mul(zoom as i64)
                        .clamp(1, u32::MAX as i64) as u32
                };
                return Some([axis(src[2], zx), axis(src[3], zy)]);
            }
            return Some([src[2].max(1) as u32, src[3].max(1) as u32]);
        }
        self.preview_editor(data, monitors)
            .widgets
            .iter()
            .find(|widget| widget.name == self.region_widget)
            .map(|widget| {
                [
                    widget.size[0].round().max(1.0) as u32,
                    widget.size[1].round().max(1.0) as u32,
                ]
            })
    }

    fn editor_body<'a>(
        &'a self,
        data: &'a Data,
        monitors: &'a [MonitorInfo],
        window: Size,
    ) -> Element<'a, Message> {
        let Some(draft) = self.active_draft() else {
            return text("No mode selected.").into();
        };
        let editor = self.preview_editor(data, monitors);
        // Reserve the right-hand widget panel and the window padding, then fit
        // the whole projector into what is left. One uniform scale on both
        // axes keeps the picture's aspect exact at every window size.
        let panel_width = 330.0;
        let padding = 18.0;
        let gap = 16.0;
        let available_width = (window.width - panel_width - gap - padding * 4.0).max(320.0);
        let viewport = (available_width, (window.height - 300.0).max(240.0));
        let preview_size =
            projector_editor::canvas_size(editor.monitor, viewport, self.preview_zoom);
        // Center the canvas while it fits; scroll once the zoom grows past the
        // viewport. Both axes use one scale, so the picture never drifts or
        // changes shape when the slider moves.
        let content_width = preview_size.width.max(available_width);
        let preview = scrollable(
            container(
                canvas(editor)
                    .width(Length::Fixed(preview_size.width))
                    .height(Length::Fixed(preview_size.height)),
            )
            .width(Length::Fixed(content_width))
            .height(Length::Fixed(preview_size.height))
            .align_x(Alignment::Center),
        )
        .direction(iced::widget::scrollable::Direction::Both {
            horizontal: iced::widget::scrollable::Scrollbar::default(),
            vertical: iced::widget::scrollable::Scrollbar::default(),
        })
        .height(Length::Fixed(viewport.1));

        let session = self.preview_window(data, monitors);
        let output = self.preview_monitor(data, monitors);
        let session_source = self.session_source(data, monitors);
        let mode_size = self
            .active_mode_size(data)
            .unwrap_or_else(|| "default".to_string());
        let left = column![
            row![
                text("Preview size").size(12),
                slider(0.5..=2.0, self.preview_zoom, Message::PreviewZoom)
                    .step(0.25_f32)
                    .width(Length::Fixed(180.0)),
                t_muted(format!("{:.0}%", self.preview_zoom * 100.0)).size(11),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("Session resolution").size(12),
                text_input("Width", &self.session_width)
                    .on_input(Message::SessionWidth)
                    .width(Length::Fixed(78.0)),
                text("×"),
                text_input("Height", &self.session_height)
                    .on_input(Message::SessionHeight)
                    .width(Length::Fixed(78.0)),
                button(text("Apply"))
                    .on_press(Message::SessionApply)
                    .style(style::secondary_button),
                button(text("Auto"))
                    .on_press(Message::SessionReset)
                    .style(style::secondary_button),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            toggler(self.preview_snap)
                .label("Snap to grid and monitor edges")
                .on_toggle(Message::PreviewSnap),
            preview,
            t_muted(format!(
                "Session {}×{} ({session_source}) · Output {}×{}. The session size is \
                 preview-only and is not saved.",
                session.0, session.1, output.0, output.1
            ))
            .size(11),
        ]
        .spacing(8)
        .width(Length::Fill);

        let right = column![
            text("Selected widget").size(16),
            self.editor_size_panel(data, monitors),
            text("Widgets in this mode").size(16),
            container(scrollable(self.widget_checklist(draft)).height(Length::Fixed(170.0)))
                .padding(8)
                .width(Length::Fill)
                .style(style::inset),
            text("Projector layout").size(14),
            pick_list(
                ProjectorLayout::ALL,
                Some(draft.layout),
                Message::ModeLayout
            )
            .width(Length::Fill)
            .style(style::dropdown)
            .menu_style(style::dropdown_menu),
            button(text("Region picker (source crop)"))
                .on_press(Message::RegionOpen)
                .style(style::secondary_button)
                .width(Length::Fill),
            t_muted("Pick a widget's source region and placement, including custom widgets.")
                .size(11),
            checkbox(self.effective_virtual(draft))
                .label("Run on a virtual output")
                .on_toggle(Message::ModeVirtualOutput),
            t_muted(format!(
                "Mode size: {mode_size}. The size itself is edited on the Modes tab."
            ))
            .size(11),
        ]
        .spacing(8)
        .width(Length::Fixed(panel_width));

        let body = column![
            row![left, right].spacing(gap),
            self.background_field(draft),
            self.custom_card(draft),
            t_muted(
                "Edits go into the active mode draft. Done or closing this window keeps them in \
                 the tab; Save writes the profile; Cancel restores the state from when you \
                 opened the editor."
            )
            .size(11),
        ]
        .spacing(14);

        let footer = row![
            button(text("Save projector settings"))
                .on_press(Message::Save)
                .style(style::primary_button),
            button(text("Done"))
                .on_press(Message::EditorClose)
                .style(style::secondary_button),
            button(text("Cancel"))
                .on_press(Message::EditorCancel)
                .style(style::danger_button),
            space::horizontal(),
            t_muted(format!("Mode: {}", self.mode)).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                text("Projector editor").size(20),
                scrollable(body).height(Length::Fill),
                footer,
            ]
            .spacing(14),
        )
        .padding(padding as u16)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::window)
        .into()
    }

    fn editor_size_panel(&self, data: &Data, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let name = if self.detail_widget.is_empty() {
            self.preview_selected.clone().unwrap_or_default()
        } else {
            self.detail_widget.clone()
        };
        if name.is_empty() {
            return t_muted("Click a widget in the preview to select it.").into();
        }
        let editor = self.preview_editor(data, monitors);
        let Some((size, source, editable)) = editor
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| (widget.size, widget.source_size, widget.resizable))
        else {
            return t_muted(
                if editor.not_placed.iter().any(|dropped| dropped == &name) {
                    "Not placed by the core in this mode: the widget does not fit. \
                 Give it an anchor and offset, or choose a layout/mode where it fits."
                } else {
                    "That widget is not visible in the preview."
                },
            )
            .into();
        };
        let mut content = column![text(name.clone()).size(14)].spacing(4);
        if name == "game" {
            content = content.push(
                t_muted(format!(
                    "Fixed special widget: centred at {}×{} px for this mode and monitor. Its \
                     size follows the mode geometry, so it cannot be resized here.",
                    size[0].round() as i64,
                    size[1].round() as i64
                ))
                .size(11),
            );
            return content.into();
        }
        content = content.push(
            t_muted(format!(
                "Source {}×{} px · current {}×{} px",
                source[0].round() as i64,
                source[1].round() as i64,
                size[0].round() as i64,
                size[1].round() as i64
            ))
            .size(11),
        );
        if !editable {
            content = content.push(
                t_muted(
                    "This widget keeps its computed fractional size (EyeZoom compression) and \
                     cannot be resized here. Use the Advanced zoom fields to override it.",
                )
                .size(11),
            );
            return content.into();
        }
        content = content.push(
            row![
                column![
                    t_muted("Width (px)"),
                    text_input("e.g. 184", &self.editor_width).on_input(Message::EditorWidth),
                ]
                .spacing(4),
                column![
                    t_muted("Height (px)"),
                    text_input("e.g. 56", &self.editor_height).on_input(Message::EditorHeight),
                ]
                .spacing(4),
            ]
            .spacing(8),
        );
        content = content.push(
            row![
                button(text("Apply size"))
                    .on_press(Message::EditorApplySize)
                    .style(style::secondary_button),
                t_muted("Changes zoom, not the source crop.").size(10),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        content = content.push(
            t_muted(
                "The widget keeps its current width:height ratio: one axis drives the other. The \
                 size is adjusted in 1-pixel steps. Drag a corner handle for the same effect.",
            )
            .size(10),
        );
        content.into()
    }

    /// Prefill the calculator inputs from the current mode/monitor the first
    /// time the panel opens. Editing the fields never writes the profile.
    fn refresh_calculator_defaults(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let (window_w, window_h) = self.preview_window(data, monitors);
        let (output_w, output_h) = self.preview_monitor(data, monitors);
        self.calc_window_w = window_w.to_string();
        self.calc_window_h = window_h.to_string();
        self.calc_output_w = output_w.to_string();
        self.calc_output_h = output_h.to_string();
        let (virtual_now, layout_now, widget_names) = match self.active_draft() {
            Some(draft) => (
                self.effective_virtual(draft),
                draft.layout,
                draft
                    .widgets
                    .iter()
                    .map(|widget| widget.name.clone())
                    .collect(),
            ),
            None => (
                false,
                ProjectorLayout::Auto,
                hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
                    .iter()
                    .map(|name| name.to_string())
                    .collect(),
            ),
        };
        self.calc_virtual = virtual_now;
        self.calc_layout = layout_now;
        self.calc_on_game_monitor = !virtual_now;
        if self.calc_widgets.is_empty() {
            self.calc_widgets = widget_names;
        }
    }

    /// The widget names the calculator offers: the built-ins plus the current
    /// mode's custom widgets. Custom widgets fall out of `widget_specs`.
    fn calculator_widget_options(&self) -> Vec<String> {
        let mut names: Vec<String> = hyprmcsr_core::projector::BUILTIN_WIDGETS
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        if let Some(draft) = self.active_draft() {
            for custom in &draft.custom {
                let name = custom.name.trim();
                if !name.is_empty() && !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
        names
    }

    /// Build the standalone core input from the UI-local fields and run the
    /// canonical calculator. Only the mode's custom widget definitions are read
    /// from the profile; nothing is persisted.
    fn calculator_report(&self) -> Result<CalculatorReport, String> {
        let window = parse_wh(&self.calc_window_w, &self.calc_window_h)
            .ok_or_else(|| "Game window needs a positive W×H.".to_string())?;
        let monitor = parse_wh(&self.calc_output_w, &self.calc_output_h)
            .ok_or_else(|| "Projector output needs a positive W×H.".to_string())?;
        let gui_scale = match self.calc_gui_scale.trim() {
            "" | "auto" => 0,
            value => value
                .parse::<u32>()
                .map_err(|_| "GUI scale must be auto or 1-4.".to_string())?,
        };
        let (custom, existing) = match self.active_draft() {
            Some(draft) => (draft.custom.clone(), draft.widgets.clone()),
            None => (Vec::new(), Vec::new()),
        };
        let widgets = self
            .calc_widgets
            .iter()
            .map(|name| {
                existing
                    .iter()
                    .find(|widget| &widget.name == name)
                    .cloned()
                    .unwrap_or_else(|| widget(name))
            })
            .collect();
        Ok(projector_calc::calculate(
            &projector_calc::CalculatorInput {
                window,
                monitor,
                client: ClientOptions {
                    gui_scale,
                    force_unicode_font: self.calc_unicode,
                },
                virtual_output: self.calc_virtual,
                projector_on_game_monitor: self.calc_on_game_monitor,
                layout: self.calc_layout,
                setup: ModeProjector {
                    widgets,
                    background: None,
                    custom,
                    extra: BTreeMap::new(),
                },
            },
        ))
    }

    /// The calculator panel: free inputs, a widget selection and the core's
    /// result table. All state is UI-local.
    fn calculator_card(&self) -> Element<'_, Message> {
        let header = button(
            row![
                text("Geometry calculator").size(17),
                space::horizontal(),
                text(if self.calc_open { "▴" } else { "▾" }).size(14),
            ]
            .align_y(Alignment::Center),
        )
        .on_press(Message::CalcToggle)
        .style(style::secondary_button)
        .width(Length::Fill);
        let mut body = column![
            header,
            t_muted(
                "Preview the effective GUI scale, the source crops and where each widget lands \
                 for explicit sizes. Preview only: nothing here is saved to the profile.",
            )
            .size(11),
        ]
        .spacing(8);
        if !self.calc_open {
            return card(body);
        }

        let gui_options: Vec<String> = ["auto", "1", "2", "3", "4"]
            .iter()
            .map(|value| (*value).to_string())
            .collect();
        let inputs = column![
            row![
                t_muted("Game window").size(11),
                calc_size_input("W", &self.calc_window_w, Message::CalcWindowW),
                calc_size_input("H", &self.calc_window_h, Message::CalcWindowH),
                space::horizontal(),
                t_muted("Projector output").size(11),
                calc_size_input("W", &self.calc_output_w, Message::CalcOutputW),
                calc_size_input("H", &self.calc_output_h, Message::CalcOutputH),
            ]
            .spacing(8)
            .align_y(Alignment::End),
            row![
                column![
                    t_muted("GUI scale").size(11),
                    pick_list(
                        gui_options,
                        Some(self.calc_gui_scale.clone()),
                        Message::CalcGuiScale
                    )
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(2),
                checkbox(self.calc_unicode)
                    .label("Force Unicode")
                    .on_toggle(Message::CalcUnicode),
                checkbox(self.calc_virtual)
                    .label("Virtual output")
                    .on_toggle(Message::CalcVirtual),
                checkbox(self.calc_on_game_monitor)
                    .label("Game on this output")
                    .on_toggle(Message::CalcOnGameMonitor),
                column![
                    t_muted("Layout").size(11),
                    pick_list(
                        ProjectorLayout::ALL.to_vec(),
                        Some(self.calc_layout),
                        Message::CalcLayout
                    )
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(2),
            ]
            .spacing(12)
            .align_y(Alignment::End),
        ]
        .spacing(8);

        let mut widget_boxes = column![t_muted("Widgets").size(11)].spacing(2);
        for name in self.calculator_widget_options() {
            let selected = self.calc_widgets.iter().any(|known| known == &name);
            let label = name.clone();
            widget_boxes = widget_boxes.push(checkbox(selected).label(label.clone()).on_toggle(
                move |on| Message::CalcWidget {
                    name: label.clone(),
                    selected: on,
                },
            ));
        }

        let mut result = column![].spacing(2);
        match self.calculator_report() {
            Err(message) => result = result.push(t_warn(message).size(11)),
            Ok(report) => {
                result = result.push(
                    text(format!(
                        "Effective GUI scale {} · window {}×{} · output {}×{}",
                        report.effective_gui_scale,
                        report.geometry.window.0,
                        report.geometry.window.1,
                        report.geometry.projector.0,
                        report.geometry.projector.1,
                    ))
                    .size(12),
                );
                let reserve = match report.reserved_game_rect {
                    Some([x, y, w, h]) => format!("Game reserve [{x}, {y}, {w}, {h}]"),
                    None => "No game reserve".to_string(),
                };
                result = result.push(
                    t_muted(format!(
                        "{reserve} · {} free region(s)",
                        report.free_regions.len()
                    ))
                    .size(11),
                );
                result = result.push(calc_header_row());
                for widget in &report.widgets {
                    result = result.push(calc_widget_row(widget));
                }
                for warning in &report.warnings {
                    result = result.push(t_warn(format!("• {warning}")).size(11));
                }
            }
        }

        body = body.push(inputs).push(widget_boxes).push(result);
        card(body)
    }

    pub fn view(
        &self,
        data: &Data,
        _shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
        let toggle_unsaved = self.toggle_unsaved(data);
        let status_note = if self.enabled {
            "Every mode owns its widgets, positions, background and custom widgets. Monitor and \
             FPS are global."
        } else {
            "Editor paused and hidden; every mode setup is kept. Save turns the projector off."
        };
        let mut header = column![
            row![
                text("Projector").size(18),
                space::horizontal(),
                toggler(self.enabled)
                    .label("Show the projector during a session")
                    .on_toggle(Message::Toggle),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            t_muted("Draw widgets of the game window on a second monitor.").size(12),
            t_muted(status_note).size(11),
        ]
        .spacing(6);
        if toggle_unsaved {
            header =
                header.push(t_warn("Unsaved on/off change - press Save to apply it.").size(11));
        }
        let master_card = card(header);

        let save_hint = if toggle_unsaved {
            "Unsaved: press Save to apply the new on/off state."
        } else if self.enabled {
            "The global monitor/FPS and the selected mode's setup are written by the same save."
        } else {
            "The projector is off in the profile; Save applies any remaining edits."
        };
        let save_row = row![
            tip(
                button(text("Save projector settings"))
                    .on_press(Message::Save)
                    .style(style::primary_button),
                "Save the global monitor/FPS and every changed mode setup to the profile.",
            ),
            t_muted(save_hint).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if !self.enabled {
            return column![
                scrollable(column![master_card, self.calculator_card()]).height(Length::Fill),
                save_row
            ]
            .spacing(14)
            .height(Length::Fill)
            .into();
        }

        let output_card = self.output_card(monitors);
        let mode_card = self.mode_card(data);
        let editor_card = self.editor_card();
        let calculator_card = self.calculator_card();
        let advanced_toggle = card(
            column![
                button(
                    row![
                        text("Advanced").size(17),
                        space::horizontal(),
                        text(if self.advanced_open { "▴" } else { "▾" }).size(14),
                    ]
                    .align_y(Alignment::Center),
                )
                .on_press(Message::AdvancedToggle)
                .style(style::secondary_button)
                .width(Length::Fill),
                t_muted(
                    "Rare per-mode widget details: source rect, zoom, pointer and EyeZoom \
                     columns. Positions are also editable in the preview.",
                )
                .size(11),
            ]
            .spacing(8),
        );

        // The two editor entry points sit above the mode section, and the save
        // action is a sticky footer that stays visible while the page scrolls.
        let mut page = column![
            master_card,
            editor_card,
            mode_card,
            calculator_card,
            output_card,
            advanced_toggle
        ]
        .spacing(14);
        if self.advanced_open {
            page = page.push(self.detail_card());
        }
        let content = scrollable(page).height(Length::Fill).width(Length::Fill);
        column![content, save_row]
            .spacing(14)
            .height(Length::Fill)
            .into()
    }

    fn output_card(&self, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let monitor_options = self.monitor_options(monitors);
        card(
            column![
                text("Output").size(17),
                t_muted("Monitor and frame cap are global for the whole profile.").size(11),
                row![
                    column![
                        t_muted("Monitor"),
                        pick_list(
                            monitor_options,
                            Some(self.monitor.clone()),
                            Message::Monitor,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                    column![
                        t_muted("FPS cap (empty = uncapped)"),
                        text_input("e.g. 144", &self.fps).on_input(Message::Fps),
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                t_muted(
                    "\"game\" follows the Monitors tab's game monitor, then the game's \
                     physical monitor. \"other\" is the first enabled non-headless output \
                     that is not the game monitor, for a second screen. A monitor name or \
                     index pins one output. Headless outputs are never used.",
                )
                .size(11),
            ]
            .spacing(10),
        )
    }

    fn monitor_options(&self, monitors: &[MonitorInfo]) -> Vec<String> {
        let mut options = vec![GAME_MONITOR.to_string(), OTHER_MONITOR.to_string()];
        for monitor in monitors.iter().filter(|monitor| {
            !monitor.disabled
                && !monitor.name.is_empty()
                && !projector_process::is_headless(&monitor.name)
        }) {
            if !options.contains(&monitor.name) {
                options.push(monitor.name.clone());
            }
        }
        if !options.contains(&self.monitor) {
            options.push(self.monitor.clone());
        }
        options
    }

    fn preview_monitor(&self, data: &Data, monitors: &[MonitorInfo]) -> (u32, u32) {
        // Resolve `game`/`other`/explicit in core; the preview owns no second
        // resolution path.
        let name = self.resolved_monitor_name(data, monitors);
        // During a session the output runs at its Session layout mode, which
        // can be smaller than the monitor's current/restore desktop mode.
        if let Some(size) = name
            .as_deref()
            .and_then(|name| self.output_start_size(data, name))
        {
            return size;
        }
        let monitor = name.as_deref().and_then(|name| {
            monitors.iter().find(|monitor| {
                monitor.name == name
                    && !monitor.disabled
                    && monitor.width > 0.0
                    && monitor.height > 0.0
            })
        });
        match monitor {
            Some(monitor) => (
                monitor.width.round().max(1.0) as u32,
                monitor.height.round().max(1.0) as u32,
            ),
            None => (1920, 1080),
        }
    }

    #[cfg(test)]
    fn preview_names(&self) -> Vec<String> {
        self.active_draft()
            .map(ModeDraft::widget_names)
            .unwrap_or_default()
    }

    fn preview_editor(&self, data: &Data, monitors: &[MonitorInfo]) -> ProjectorEditor {
        let (geometry, gui_scale) = self.preview_geometry(data, monitors);
        let monitor = geometry.projector;
        let size = (monitor.0 as f64, monitor.1 as f64);
        let Some(draft) = self.active_draft() else {
            return ProjectorEditor {
                monitor: size,
                widgets: Vec::new(),
                not_placed: Vec::new(),
                selected: self.preview_selected.clone(),
                snap: self.preview_snap,
            };
        };
        let names = draft.widget_names();
        let setup = setup_selection(draft);
        let virtual_mode = self.effective_virtual(draft);
        let shows_game = names.iter().any(|name| name == "game");
        let game = projector::reserved_game_rect(
            &geometry,
            virtual_mode,
            shows_game,
            self.projector_on_game_monitor(data, virtual_mode),
        );

        let specs = projector::widget_specs(&setup, &geometry, gui_scale);
        let (placed, _warnings) = projector::place(&self.mode, monitor, game, &specs, draft.layout);
        let mut placed_sizes: BTreeMap<String, PlacedWidget> = BTreeMap::new();
        for pane in &placed {
            placed_sizes.insert(
                pane.name().to_string(),
                PlacedWidget {
                    dst: pane.dst(),
                    target: pane.target_size(),
                    source: pane.source_size(),
                },
            );
        }

        let mut boxes = Vec::new();
        let mut not_placed = Vec::new();
        for name in names {
            // The core is the only source of built-in geometry. A widget it did
            // not place (dropped because it does not fit) is listed as not
            // placed instead of being drawn at a fabricated dst/size.
            let Some(placed) = placed_sizes.get(&name) else {
                not_placed.push(name);
                continue;
            };
            let entry = draft.widgets.iter().find(|widget| widget.name == name);
            let custom = draft.custom.iter().find(|custom| custom.name == name);
            let anchor = entry
                .and_then(|entry| entry.anchor)
                .or(custom.map(|custom| custom.anchor));
            let dst = [placed.dst[0] as f64, placed.dst[1] as f64];
            let target_size = [placed.target[0] as f64, placed.target[1] as f64];
            let source_size = [
                placed.source[0].max(1) as f64,
                placed.source[1].max(1) as f64,
            ];
            // `game` is centred from the mode geometry and cannot be moved or
            // resized. EyeZoom can be moved but keeps its computed compressed
            // panel unless it has an explicit size/zoom override.
            let is_game = name == "game";
            let eye_zoom_computed = name == "eyeZoom"
                && entry.and_then(|entry| entry.size).is_none()
                && entry.and_then(|entry| entry.zoom).is_none();
            boxes.push(WidgetBox {
                name,
                dst,
                size: target_size,
                source_size,
                anchor,
                movable: !is_game,
                resizable: !is_game && !eye_zoom_computed,
            });
        }
        ProjectorEditor {
            monitor: size,
            widgets: boxes,
            not_placed,
            selected: self.preview_selected.clone(),
            snap: self.preview_snap,
        }
    }

    fn refresh_editor_size_fields(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let name = if self.detail_widget.is_empty() {
            self.preview_selected.clone().unwrap_or_default()
        } else {
            self.detail_widget.clone()
        };
        let size = self
            .preview_editor(data, monitors)
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| widget.size);
        match size {
            Some(size) => {
                self.editor_width = format!("{:.0}", size[0]);
                self.editor_height = format!("{:.0}", size[1]);
            }
            None => {
                self.editor_width.clear();
                self.editor_height.clear();
            }
        }
    }

    /// Applies the numeric width/height fields as an integer zoom. `src`
    /// stays the crop; only `zoom` changes. The actual result snaps to whole
    /// multiples of the source size, so the fields are refreshed afterwards.
    fn apply_editor_size(
        &mut self,
        data: &mut Data,
        monitors: &[MonitorInfo],
        shared: &mut Shared,
    ) -> Task<app::Message> {
        let name = self.detail_widget.clone();
        if name.is_empty() {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "Select a widget in the preview first.",
            );
        }
        if name == "game" {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "game is centred automatically; edit the mode size on the Modes tab.",
            );
        }
        let Some((current_size, resizable)) = self
            .preview_editor(data, monitors)
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| (widget.size, widget.resizable))
        else {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "That widget is not part of the selected mode.",
            );
        };
        if !resizable {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "This widget keeps its computed size and cannot be resized here.",
            );
        }
        let width = self.editor_width.trim().parse::<f64>();
        let height = self.editor_height.trim().parse::<f64>();
        let (Ok(width), Ok(height)) = (width, height) else {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "Width and height must be positive numbers.",
            );
        };
        if width <= 0.0 || height <= 0.0 {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "Width and height must be positive numbers.",
            );
        }
        // One axis drives both: the typed size is scaled back to the widget's
        // current width:height ratio and stored as exact output pixels.
        let size = scale_size(current_size, resize_scale(current_size, [width, height]));
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                widget.size = Some(size);
                widget.zoom = None;
            }
        });
        self.refresh_editor_size_fields(data, monitors);
        if self.detail_widget == name {
            self.load_detail_form();
        }
        Task::none()
    }

    /// Duplicates a custom widget under a unique name. Built-ins cannot be
    /// duplicated because a mode must not name the same widget twice; custom
    /// widgets are the case where several copies are meaningful.
    fn duplicate_custom_widget(&mut self, name: &str) {
        let Some(draft) = self.active_draft() else {
            return;
        };
        let Some(original) = draft
            .custom
            .iter()
            .find(|custom| custom.name == name)
            .cloned()
        else {
            return;
        };
        let copy_name = unique_custom_name(name, draft);
        self.edit_draft(|draft| {
            let mut copy = original.clone();
            copy.name = copy_name.clone();
            draft.custom.push(copy.clone());
            match draft
                .widgets
                .iter()
                .find(|widget| widget.name == name)
                .cloned()
            {
                Some(mut widget) => {
                    widget.name = copy_name.clone();
                    draft.widgets.push(widget);
                }
                None => draft.widgets.push(ProjectorWidget {
                    name: copy_name.clone(),
                    src: Some(copy.src),
                    anchor: Some(copy.anchor),
                    offset: copy.offset,
                    zoom: copy.zoom,
                    size: None,
                    overlay_width: copy.overlay_width,
                    cursor: copy.cursor,
                    extra: copy.extra.clone(),
                }),
            }
            let order = draft.available_widgets();
            sort_widgets(&order, &mut draft.widgets);
        });
        self.detail_widget = copy_name.clone();
        self.preview_selected = Some(copy_name);
        self.load_detail_form();
    }

    /// The tab's entry points into the two separate editor windows: the
    /// projector editor (preview, place, resize) and the region picker (source
    /// crop and placement, the custom-widget editor).
    fn editor_card(&self) -> Element<'_, Message> {
        let projector_editor = row![
            column![
                text("Projector editor").size(16),
                t_muted("Preview, place and resize this mode's widgets on the projector.").size(11),
            ]
            .spacing(2),
            space::horizontal(),
            button(text("Open editor"))
                .on_press(Message::EditorOpen)
                .style(style::primary_button),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let region_picker = row![
            column![
                text("Region picker").size(16),
                t_muted(
                    "Pick a widget's source crop on a session reference and edit its placement, \
                     including custom widgets."
                )
                .size(11),
            ]
            .spacing(2),
            space::horizontal(),
            button(text("Open region picker"))
                .on_press(Message::RegionOpen)
                .style(style::secondary_button),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        card(column![text("Editors").size(17), projector_editor, region_picker,].spacing(10))
    }

    /// The per-mode widget checkboxes, shared by the tab and the popup editor.
    fn widget_checklist(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let checked = draft.widget_names();
        let mut list = column![].spacing(6).width(Length::Fill);
        for name in draft.available_widgets() {
            let selected = checked.iter().any(|known| known == &name);
            let label = name.clone();
            list = list.push(
                checkbox(selected)
                    .label(label.clone())
                    .on_toggle(move |selected| Message::ModeWidget {
                        name: label.clone(),
                        selected,
                    }),
            );
        }
        list.into()
    }

    fn mode_card(&self, data: &Data) -> Element<'_, Message> {
        if self.mode_drafts.is_empty() {
            return card(
                column![
                    text("Mode").size(17),
                    t_muted("No modes configured yet. Add a mode on the Modes tab first.").size(12),
                ]
                .spacing(10),
            );
        }
        let modes: Vec<String> = self.mode_drafts.keys().cloned().collect();
        let Some(draft) = self.active_draft() else {
            return card(text("Mode").size(17));
        };
        let summary = match preset_matches(draft, self.effective_virtual(draft)) {
            Some(name) => format!("Template: {name}"),
            None => match &draft.base_preset {
                Some(name) => format!("Custom (based on {name})"),
                None => "Custom".to_string(),
            },
        };
        let toggle = button(
            row![
                text(summary.clone()).size(14),
                space::horizontal(),
                text(if self.mode_open { "▴" } else { "▾" }).size(14),
            ]
            .align_y(Alignment::Center),
        )
        .on_press(Message::ModeToggle)
        .style(style::secondary_button)
        .width(Length::Fill);
        let list = self.widget_checklist(draft);

        let mut preset_row = row![].spacing(8).align_y(Alignment::Center);
        for preset in &PROJECTOR_PRESETS {
            preset_row = preset_row.push(
                button(text(preset.name))
                    .on_press(Message::PresetSelected(preset.name.to_string()))
                    .style(style::secondary_button),
            );
        }
        if preset_matches(draft, self.effective_virtual(draft)).is_none() {
            preset_row = preset_row.push(
                button(text("Save as custom layout"))
                    .on_press(Message::SaveAsCustom)
                    .style(style::secondary_button),
            );
        }

        let virtual_output = self.effective_virtual(draft);
        let effective_size = data
            .config
            .as_ref()
            .and_then(|profile| {
                profile
                    .mode_switch
                    .modes
                    .get(&self.mode)
                    .and_then(|mode| mode.size.as_deref())
                    .or(profile.mode_switch.default.size.as_deref())
            })
            .map(str::trim)
            .unwrap_or("");
        let virtual_note = if !virtual_output {
            "Off: the game stays on its physical monitor."
        } else if effective_size.is_empty() {
            "A virtual output needs a pixel size. Set a size on the Modes tab."
        } else if effective_size == "fullscreen" {
            "A virtual output cannot use a fullscreen size. Set a pixel size on the Modes tab."
        } else {
            "On: the game moves to a headless output exactly the mode size, so the projector \
             can show the whole window (F3 HUD above and below)."
        };
        let inheritance = match draft.virtual_output {
            None => format!(
                "Inherits modeSwitch.default.virtualOutput (currently {}).",
                if self.default_virtual_output {
                    "on"
                } else {
                    "off"
                }
            ),
            Some(_) => "Overrides modeSwitch.default.virtualOutput for this mode.".to_string(),
        };

        let mut fields = column![
            t_muted(
                "The mode is the main object: choose it first, then edit exactly this mode. \
                 Monitor and FPS stay global.",
            )
            .size(11),
            row![
                column![
                    t_muted("Mode"),
                    pick_list(modes, Some(self.mode.clone()), Message::ModeSelected)
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                column![t_muted("Widgets"), toggle].spacing(4),
            ]
            .spacing(10),
            t_muted(format!("State: {summary}")).size(12),
            preset_row,
            t_muted(
                "Presets are built-in read-only templates. Changing widgets, layout or virtual \
                 output marks the mode Custom without modifying the template.",
            )
            .size(11),
        ]
        .spacing(8);
        if self.mode_open {
            fields = fields.push(
                container(list)
                    .padding(8)
                    .width(Length::Fill)
                    .style(style::inset),
            );
        }
        if draft.dirty {
            fields = fields.push(t_warn("Unsaved changes for this mode.").size(11));
        }
        fields = fields.push(t_muted("Select exactly the widgets this mode shows.").size(11));
        fields = fields.push(
            checkbox(virtual_output)
                .label("Run on a virtual output")
                .on_toggle(Message::ModeVirtualOutput),
        );
        fields = fields.push(t_muted(inheritance).size(11));
        fields = fields.push(t_muted(virtual_note).size(11));
        fields = fields.push(
            t_muted(
                "Projector layout, the background and the custom widgets are edited in the \
                 editor and region picker above.",
            )
            .size(11),
        );

        card(
            column![
                text("Mode").size(17),
                t_muted("Widget selection, presets and virtual output for the selected mode.")
                    .size(12),
                fields,
            ]
            .spacing(10),
        )
    }

    fn background_field(&self, draft: &ModeDraft) -> Element<'_, Message> {
        column![
            t_muted("Background image (PNG, optional, per mode)"),
            row![
                text_input("/path/to/background.png", &draft.background)
                    .on_input(Message::Background)
                    .width(Length::Fill),
                button(text("Choose..."))
                    .on_press(Message::BackgroundPick)
                    .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            match background_hint(&draft.background) {
                Some(hint) => t_danger(hint).size(11),
                None => t_muted(
                    "Drawn behind the widgets, aspect-fit with black bars (never stretched). \
                     Only PNG is read; a missing or broken file is ignored.",
                )
                .size(11),
            },
        ]
        .spacing(4)
        .into()
    }

    fn custom_card(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        if draft.custom.is_empty() {
            list = list.push(t_muted("No custom widgets for this mode yet."));
        }
        for custom in &draft.custom {
            list = list.push(
                row![
                    column![
                        text(custom.name.clone()).size(15),
                        t_muted(format!(
                            "src {} · anchor {}",
                            rect_text(Some(custom.src)),
                            AnchorChoice::from_anchor(Some(custom.anchor))
                        ))
                        .size(11),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    tip(
                        button(text("Duplicate"))
                            .on_press(Message::CustomDuplicate(custom.name.clone()))
                            .style(style::secondary_button),
                        "Add a uniquely named copy of this custom widget to the mode.",
                    ),
                    edit_button(
                        "Load this custom widget into the form.",
                        Message::CustomEdit(custom.name.clone()),
                    ),
                    delete_button(
                        "Remove this custom widget from the mode.",
                        Message::CustomDelete(custom.name.clone()),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        card(
            column![
                text("Custom widgets").size(17),
                t_muted("Extra widgets with their own source rect and place, per mode.").size(12),
                list,
                column![
                    row![
                        column![
                            t_muted("Name"),
                            text_input("Unique name (not a built-in)", &self.custom_form.name)
                                .on_input(Message::CustomName)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Source rect (x,y,w,h)"),
                            text_input("0, 0, 50, 20", &self.custom_form.src)
                                .on_input(Message::CustomSrc)
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("Anchor"),
                            pick_list(
                                AnchorChoice::ALL,
                                Some(self.custom_form.anchor),
                                Message::CustomAnchor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                        column![
                            t_muted("Offset (x,y, optional)"),
                            text_input("10, 10", &self.custom_form.offset)
                                .on_input(Message::CustomOffset)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Zoom (x,y, optional)"),
                            text_input("4, 4", &self.custom_form.zoom)
                                .on_input(Message::CustomZoom)
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("EyeZoom columns (optional)"),
                            text_input("12", &self.custom_form.overlay_width)
                                .on_input(Message::CustomOverlayWidth)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Pointer"),
                            pick_list(
                                CursorChoice::ALL,
                                Some(self.custom_form.cursor),
                                Message::CustomCursor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        tip(
                            button(text(if self.custom_form.original.is_some() {
                                "Update widget"
                            } else {
                                "Add widget"
                            }))
                            .on_press(Message::CustomSave)
                            .style(style::secondary_button),
                            "Change the mode; the Save projector settings button writes it.",
                        ),
                        button(text("New widget"))
                            .on_press(Message::CustomNew)
                            .style(style::secondary_button),
                    ]
                    .spacing(8),
                ]
                .spacing(8),
            ]
            .spacing(10),
        )
    }

    fn detail_card(&self) -> Element<'_, Message> {
        let Some(draft) = self.active_draft() else {
            return card(text("Advanced").size(17));
        };
        let available = draft.widget_names();
        if available.is_empty() {
            return card(
                column![
                    text("Advanced").size(17),
                    t_muted("Select a widget for this mode first.").size(12),
                ]
                .spacing(10),
            );
        }
        let selected = if available.contains(&self.detail_widget) {
            self.detail_widget.clone()
        } else {
            available.first().cloned().unwrap_or_default()
        };
        card(
            column![
                text("Advanced").size(17),
                t_muted(
                    "Rare per-widget details for the selected mode. The preview already edits \
                     anchor and offset.",
                )
                .size(12),
                column![
                    t_muted("Widget"),
                    pick_list(available, Some(selected), Message::DetailSelect)
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                row![
                    column![
                        t_muted("Source rect (x,y,w,h, optional)"),
                        text_input("14, 38, 23, 7", &self.detail_form.src)
                            .on_input(Message::DetailSrc)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Anchor"),
                        pick_list(
                            AnchorChoice::ALL,
                            Some(self.detail_form.anchor),
                            Message::DetailAnchor,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                row![
                    column![
                        t_muted("Offset (x,y, optional)"),
                        text_input("360, 0", &self.detail_form.offset)
                            .on_input(Message::DetailOffset)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Zoom (x,y, optional)"),
                        text_input("1, 2", &self.detail_form.zoom).on_input(Message::DetailZoom)
                    ]
                    .spacing(4),
                    column![
                        t_muted("EyeZoom columns (optional)"),
                        text_input("12", &self.detail_form.overlay_width)
                            .on_input(Message::DetailOverlayWidth)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                row![
                    column![
                        t_muted("Pointer"),
                        pick_list(
                            CursorChoice::ALL,
                            Some(self.detail_form.cursor),
                            Message::DetailCursor,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                    tip(
                        button(text("Apply details"))
                            .on_press(Message::DetailSave)
                            .style(style::secondary_button),
                        "Change the mode; the Save projector settings button writes it.",
                    ),
                    button(text("Reset to automatic"))
                        .on_press(Message::DetailReset)
                        .style(style::danger_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
    }
}

fn setup_selection(draft: &ModeDraft) -> ModeProjector {
    let background = {
        let raw = draft.background.trim();
        if raw.is_empty() {
            None
        } else {
            Some(expand_path(raw).display().to_string())
        }
    };
    ModeProjector {
        widgets: draft.widgets.clone(),
        background,
        custom: draft.custom.clone(),
        extra: draft.extra.clone(),
    }
}

fn modal_layer<'a>(content: Element<'a, Message>, close: Message) -> Element<'a, Message> {
    let scrim: Element<'a, Message> = button(text(""))
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(close)
        .style(style::scrim)
        .into();
    let layer: Element<'a, Message> = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    Stack::with_children([scrim, layer])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn picker_card(picker: &BackgroundPicker) -> Element<'_, Message> {
    let mut list = column![].spacing(4);
    for entry in &picker.entries {
        let label = if entry.is_dir {
            format!("{}/", entry.name)
        } else {
            entry.name.clone()
        };
        let message = if entry.is_dir {
            Message::PickerDirectory(entry.path.clone())
        } else {
            Message::PickerFile(entry.path.clone())
        };
        let style_fn = if entry.is_dir {
            style::tab_button
        } else {
            style::secondary_button
        };
        list = list.push(
            button(text(label))
                .width(Length::Fill)
                .padding(6)
                .on_press(message)
                .style(style_fn),
        );
    }
    if picker.entries.is_empty() {
        list = list.push(t_muted("No PNG files or folders"));
    }
    let listing = scrollable(list)
        .height(Length::Fixed(260.0))
        .width(Length::Fill);

    let mut body = column![
        text("Choose a background image (PNG)").size(18),
        row![
            button(text("Up"))
                .on_press(Message::PickerUp)
                .style(style::secondary_button),
            button(text("Home"))
                .on_press(Message::PickerHome)
                .style(style::secondary_button),
            t_muted(picker.dir.display().to_string()).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        container(listing)
            .padding(8)
            .width(Length::Fill)
            .style(style::inset),
        t_muted("Only .png files are listed.").size(11),
    ]
    .spacing(10);
    if let Some(error) = &picker.error {
        body = body.push(t_danger(error.clone()).size(11));
    }
    body = body.push(
        button(text("Cancel"))
            .on_press(Message::PickerCancel)
            .style(style::secondary_button),
    );

    container(body)
        .padding(18)
        .width(Length::Fixed(620.0))
        .style(style::card)
        .into()
}

#[cfg(test)]
impl Tab {
    fn mode_card_state(&self, draft: &ModeDraft) -> String {
        match preset_matches(draft, self.effective_virtual(draft)) {
            Some(name) => format!("Template: {name}"),
            None => match &draft.base_preset {
                Some(name) => format!("Custom (based on {name})"),
                None => "Custom".to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyprmcsr_core::config::{ModeConfig, ModeSwitch};

    fn profile_with_modes(modes: &[(&str, ModeConfig)]) -> Profile {
        Profile {
            mode_switch: ModeSwitch {
                modes: modes
                    .iter()
                    .map(|(name, mode)| (name.to_string(), mode.clone()))
                    .collect(),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        }
    }

    fn data_with(profile: Profile) -> Data {
        Data {
            config: Some(profile),
            ..Data::default()
        }
    }

    fn custom_widget(name: &str) -> CustomWidget {
        CustomWidget {
            name: name.to_string(),
            src: [0, 0, 50, 20],
            anchor: ProjectorAnchor::TopLeft,
            offset: None,
            zoom: None,
            cursor: None,
            overlay_width: None,
            extra: BTreeMap::new(),
        }
    }

    fn update(
        tab: &mut Tab,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        tab.update(message, data, shared, &[])
    }

    fn save(tab: &mut Tab, data: &mut Data) -> Shared {
        let mut shared = Shared::default();
        let _ = update(tab, Message::Save, data, &mut shared);
        shared
    }

    fn select_default_calc_widgets(tab: &mut Tab) {
        tab.calc_widgets = hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
            .iter()
            .map(|name| (*name).to_string())
            .collect();
    }

    #[test]
    fn the_calculator_reports_scale_sources_and_destinations() {
        // Standalone: no profile is loaded, only the UI-local fields are set.
        let mut tab = Tab {
            calc_window_w: "384".into(),
            calc_window_h: "16384".into(),
            calc_output_w: "1920".into(),
            calc_output_h: "1080".into(),
            calc_gui_scale: "auto".into(),
            calc_virtual: true,
            calc_on_game_monitor: false,
            calc_layout: ProjectorLayout::Auto,
            ..Tab::default()
        };
        select_default_calc_widgets(&mut tab);

        let report = tab.calculator_report().unwrap();
        assert_eq!(report.effective_gui_scale, 1);
        let game = report
            .widgets
            .iter()
            .find(|widget| widget.name == "game")
            .unwrap();
        assert_eq!(game.source_rect, [0, 7652, 384, 1080]);
        assert_eq!(game.destination, Some([768, 0, 384, 1080]));
        let eye = report
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.source_rect[2], 30);
        assert_eq!(eye.destination, Some([76, 135, 616, 810]));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn the_calculator_surfaces_input_errors_and_core_drops() {
        let mut tab = Tab {
            calc_window_w: "0".into(),
            calc_window_h: "1080".into(),
            calc_output_w: "1920".into(),
            calc_output_h: "1080".into(),
            ..Tab::default()
        };
        assert!(tab.calculator_report().is_err());

        tab.calc_window_w = "1920".into();
        tab.calc_virtual = false;
        tab.calc_on_game_monitor = true;
        tab.calc_widgets = vec!["pie".into()];
        let report = tab.calculator_report().unwrap();
        assert!(report.widgets[0].dropped);
        assert_eq!(report.widgets[0].destination, None);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("does not fit")),
            "{:?}",
            report.warnings
        );
    }

    fn setup_mode() -> ModeConfig {
        ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector_layout: Some(ProjectorLayout::LeftRight),
            projector: Some(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "game".into(),
                        anchor: Some(ProjectorAnchor::Center),
                        offset: Some([10, 20]),
                        ..ProjectorWidget::default()
                    },
                    ProjectorWidget {
                        name: "pie".into(),
                        zoom: Some([1, 2]),
                        ..ProjectorWidget::default()
                    },
                ],
                background: Some("/home/player/bg.png".into()),
                custom: vec![custom_widget("clock")],
                extra: BTreeMap::new(),
            }),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn a_per_mode_setup_round_trips_through_sync_and_save() {
        let mode = setup_mode();
        let mut data = data_with(profile_with_modes(&[("boat", mode.clone())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        assert_eq!(tab.mode, "boat");
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
        assert_eq!(tab.mode_drafts["boat"].custom.len(), 1);
        assert_eq!(tab.mode_drafts["boat"].background, "/home/player/bg.png");
        assert_eq!(tab.mode_drafts["boat"].layout, ProjectorLayout::LeftRight);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(true));
        assert!(tab.enabled);

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].projector,
            mode.projector
        );
    }

    #[test]
    fn saving_writes_only_monitor_and_fps_globally() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                monitor: Some("DP-2".into()),
                fps: Some(144),
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let value = serde_json::to_value(data.config.as_ref().unwrap()).unwrap();
        let projector = value["projector"].as_object().unwrap();
        assert_eq!(projector["monitor"], serde_json::json!("DP-2"));
        assert_eq!(projector["fps"], serde_json::json!(144));
        for legacy in ["widgets", "background", "overrides", "custom"] {
            assert!(!projector.contains_key(legacy), "{projector:?}");
        }
    }

    #[test]
    fn the_off_toggle_is_unsaved_until_the_profile_is_saved() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(tab.enabled);
        assert!(!tab.toggle_unsaved(&data));

        let _ = update(
            &mut tab,
            Message::Toggle(false),
            &mut data,
            &mut Shared::default(),
        );
        assert!(!tab.enabled);
        assert!(tab.toggle_unsaved(&data));

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        assert!(!tab.toggle_unsaved(&data));
        let profile = data.config.as_ref().unwrap();
        // Only the global flag changes; the complete per-mode setup survives.
        assert_eq!(profile.projector_settings().enabled, Some(false));
        let setup = profile.mode_switch.modes["boat"]
            .projector
            .as_ref()
            .expect("mode setup kept");
        assert_eq!(setup.widget_names(), ["game", "pie"]);
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert_eq!(setup.custom[0].name, "clock");
        let value = serde_json::to_value(profile).unwrap();
        assert_eq!(value["projector"]["enabled"], serde_json::json!(false));
    }

    #[test]
    fn turning_back_on_removes_the_enabled_key_and_keeps_the_setup() {
        let mut profile = profile_with_modes(&[("boat", setup_mode())]);
        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(!tab.enabled);

        let _ = update(
            &mut tab,
            Message::Toggle(true),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.enabled);
        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());

        let profile = data.config.as_ref().unwrap();
        assert_eq!(profile.projector_settings().enabled, None);
        let value = serde_json::to_value(profile).unwrap();
        assert!(
            !value["projector"]
                .as_object()
                .unwrap()
                .contains_key("enabled"),
            "{value}"
        );
        assert_eq!(
            profile.mode_switch.modes["boat"].projector,
            setup_mode().projector
        );
    }

    #[test]
    fn toggling_back_on_restores_the_mode_drafts() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::Toggle(false), &mut data, &mut shared);
        let _ = update(&mut tab, Message::Toggle(true), &mut data, &mut shared);

        assert!(tab.enabled);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
    }

    #[test]
    fn a_mode_inherits_the_default_virtual_output_without_a_key() {
        let mut data = data_with(Profile {
            mode_switch: ModeSwitch {
                default: ModeConfig {
                    virtual_output: Some(true),
                    ..ModeConfig::default()
                },
                modes: BTreeMap::from([(
                    "boat".to_string(),
                    ModeConfig {
                        size: Some("384x16384".into()),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert_eq!(tab.mode_drafts["boat"].virtual_output, None);
        assert!(tab.effective_virtual(&tab.mode_drafts["boat"]));

        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(false),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(false));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            Some(false)
        );

        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(true),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].virtual_output, None);
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            None
        );
    }

    #[test]
    fn a_virtual_output_needs_a_pixel_size() {
        let mut data = data_with(profile_with_modes(&[(
            "full",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(true),
            &mut data,
            &mut shared,
        );
        let shared = save(&mut tab, &mut data);

        assert!(
            shared.error_text().contains("virtual output"),
            "{}",
            shared.error_text()
        );
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["full"].virtual_output,
            None
        );
    }

    #[test]
    fn a_builtin_preset_is_a_read_only_template() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["boat"]),
            "Template: Boat Eye"
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "coords".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["boat"]),
            "Custom (based on Boat Eye)"
        );
        // The template itself never changes.
        assert!(
            PROJECTOR_PRESETS
                .iter()
                .find(|preset| preset.name == "Boat Eye")
                .is_some_and(|preset| {
                    preset.widgets == hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
                })
        );
    }

    #[test]
    fn save_as_custom_writes_an_explicit_mode_entry() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::Toggle(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::SaveAsCustom, &mut data, &mut shared);

        assert!(shared.busy, "{}", shared.error_text());
        let mode = &data.config.as_ref().unwrap().mode_switch.modes["boat"];
        assert!(mode.projector.is_some());
        assert_eq!(mode.virtual_output, Some(true));
    }

    #[test]
    fn dragging_in_the_preview_updates_the_active_mode() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::BottomRight,
                offset: [10, 20],
                zoom: None,
            },
            &mut data,
            &mut shared,
        );
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data
            .config
            .as_ref()
            .unwrap()
            .projector_setup("boat")
            .unwrap();
        let pie = setup
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(pie.offset, Some([10, 20]));
        assert_eq!(pie.zoom, Some([1, 2]));
    }

    #[test]
    fn switching_modes_keeps_unsaved_per_mode_edits() {
        let mut data = data_with(profile_with_modes(&[
            (
                "boat",
                ModeConfig {
                    size: Some("384x16384".into()),
                    ..ModeConfig::default()
                },
            ),
            (
                "tall",
                ModeConfig {
                    size: Some("350x750".into()),
                    ..ModeConfig::default()
                },
            ),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ModeSelected("tall".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(true),
            &mut data,
            &mut shared,
        );

        assert!(tab.mode_drafts["boat"].dirty);
        assert!(tab.mode_drafts["tall"].dirty);
        assert_eq!(tab.mode_drafts["boat"].layout, ProjectorLayout::AboveBelow);
        assert_eq!(tab.mode_drafts["tall"].virtual_output, Some(true));

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        let modes = &data.config.as_ref().unwrap().mode_switch.modes;
        assert_eq!(
            modes["boat"].projector_layout,
            Some(ProjectorLayout::AboveBelow)
        );
        assert_eq!(modes["tall"].virtual_output, Some(true));
    }

    #[test]
    fn the_preview_follows_the_selected_mode() {
        let mode = setup_mode();
        let data = data_with(profile_with_modes(&[
            (
                "boat",
                ModeConfig {
                    size: Some("384x16384".into()),
                    virtual_output: Some(true),
                    ..ModeConfig::default()
                },
            ),
            ("tall", mode),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        tab.mode = "tall".into();
        assert_eq!(tab.preview_names(), ["game", "pie"]);
        // The pie size is the core's placement, not a GUI table.
        let editor = tab.preview_editor(&data, &[]);
        let pie = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .expect("the core places the pie in this mode");
        assert_eq!(pie.size, [319.0, 338.0]);

        tab.mode = "boat".into();
        assert!(tab.preview_names().is_empty());
    }

    fn widget<'a>(draft: &'a ModeDraft, name: &str) -> &'a ProjectorWidget {
        draft
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .unwrap_or_else(|| panic!("missing widget {name}"))
    }

    #[test]
    fn editor_cancel_restores_the_snapshot_and_done_keeps_edits() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        assert!(tab.editor_open);
        let _ = update(
            &mut tab,
            Message::PreviewResize {
                name: "pie".into(),
                size: [638, 676],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([638, 676])
        );
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").zoom, None);

        let _ = update(&mut tab, Message::EditorCancel, &mut data, &mut shared);
        assert!(!tab.editor_open);
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").size, None);
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").zoom, Some([1, 2]));

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::PreviewResize {
                name: "pie".into(),
                size: [638, 676],
            },
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorClose, &mut data, &mut shared);
        assert!(!tab.editor_open);
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([638, 676])
        );

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data
            .config
            .as_ref()
            .unwrap()
            .projector_setup("boat")
            .unwrap();
        let pie = setup
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.size, Some([638, 676]));
        assert_eq!(pie.zoom, None);
    }

    #[test]
    fn resizing_updates_only_the_active_mode_draft() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", setup_mode()),
            (
                "tall",
                ModeConfig {
                    size: Some("350x750".into()),
                    projector: Some(ModeProjector {
                        widgets: vec![ProjectorWidget {
                            name: "pie".into(),
                            zoom: Some([1, 1]),
                            ..ProjectorWidget::default()
                        }],
                        ..ModeProjector::default()
                    }),
                    ..ModeConfig::default()
                },
            ),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert_eq!(tab.mode, "boat");
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewResize {
                name: "pie".into(),
                size: [400, 400],
            },
            &mut data,
            &mut shared,
        );

        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([400, 400])
        );
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").zoom, None);
        assert_eq!(widget(&tab.mode_drafts["tall"], "pie").size, None);
        assert_eq!(widget(&tab.mode_drafts["tall"], "pie").zoom, Some([1, 1]));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let modes = &data.config.as_ref().unwrap().mode_switch.modes;
        assert_eq!(
            modes["boat"].projector.as_ref().unwrap().widgets[1].size,
            Some([400, 400])
        );
        assert_eq!(
            modes["boat"].projector.as_ref().unwrap().widgets[1].zoom,
            None
        );
        assert_eq!(
            modes["tall"].projector.as_ref().unwrap().widgets[0].zoom,
            Some([1, 1])
        );
    }

    #[test]
    fn game_is_fixed_in_the_editor() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewResize {
                name: "game".into(),
                size: [4, 4],
            },
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "game".into(),
                anchor: ProjectorAnchor::BottomRight,
                offset: [5, 6],
                zoom: Some([2, 2]),
            },
            &mut data,
            &mut shared,
        );
        let game = widget(&tab.mode_drafts["boat"], "game");
        assert_eq!(game.anchor, Some(ProjectorAnchor::Center));
        assert_eq!(game.offset, Some([10, 20]));
        assert_eq!(game.zoom, None);
        assert_eq!(game.size, None);

        let _ = update(
            &mut tab,
            Message::DetailSelect("game".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::DetailZoom("4, 4".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::DetailSave, &mut data, &mut shared);
        assert!(
            shared.error_text().contains("centred"),
            "{}",
            shared.error_text()
        );
    }

    #[test]
    fn the_preview_uses_the_core_game_band() {
        let data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(ModeProjector {
                    widgets: vec![ProjectorWidget {
                        name: "game".into(),
                        ..ProjectorWidget::default()
                    }],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.mode = "boat".into();

        let editor = tab.preview_editor(&data, &[]);
        let game = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "game")
            .unwrap();
        // The 384x16384 window's band on a 1920x1080 projector is 384x1080,
        // centred: the core geometry, not a GUI formula.
        assert_eq!(game.size, [384.0, 1080.0]);
        assert_eq!(game.dst, [768.0, 0.0]);
        assert!(!game.movable);
        assert!(!game.resizable);
    }

    #[test]
    fn a_widget_the_core_drops_is_marked_not_placed() {
        // A 350x750 tall window on a 1920x1080 output with an above/below
        // layout leaves two 165 px strips; the core drops the pie there.
        let data = data_with(profile_with_modes(&[(
            "tall",
            ModeConfig {
                size: Some("350x750".into()),
                projector_layout: Some(ProjectorLayout::AboveBelow),
                projector: Some(ModeProjector {
                    widgets: vec![
                        ProjectorWidget {
                            name: "eCounter".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "pie".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "piePercent".into(),
                            ..ProjectorWidget::default()
                        },
                    ],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.mode = "tall".into();

        let editor = tab.preview_editor(&data, &[]);
        assert!(
            editor.not_placed.contains(&"pie".to_string()),
            "the core dropped the pie: {:?}",
            editor.not_placed
        );
        assert!(
            editor.widgets.iter().all(|widget| widget.name != "pie"),
            "a dropped widget must not get a fabricated box"
        );
        assert!(
            editor
                .widgets
                .iter()
                .any(|widget| widget.name == "eCounter"),
            "the widgets that do fit are still drawn"
        );
    }

    #[test]
    fn a_custom_widget_is_drawn_at_source_times_zoom() {
        let custom = CustomWidget {
            zoom: Some([4, 4]),
            ..custom_widget("clock")
        };
        let data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(ModeProjector {
                    widgets: vec![ProjectorWidget {
                        name: "clock".into(),
                        ..ProjectorWidget::default()
                    }],
                    custom: vec![custom],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.mode = "boat".into();

        let editor = tab.preview_editor(&data, &[]);
        let shown = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .expect("the core places the custom widget");
        // The custom widget's config crop is 50x20; at zoom 4x4 the output is
        // 200x80 (config data, not a built-in geometry table).
        assert_eq!(shown.size, [200.0, 80.0]);
        assert_eq!(shown.source_size, [50.0, 20.0]);
    }

    #[test]
    fn the_preview_matches_core_place_for_a_normal_mode() {
        let data = data_with(profile_with_modes(&[(
            "normal",
            ModeConfig {
                size: Some("1280x720".into()),
                projector: Some(ModeProjector {
                    widgets: vec![
                        ProjectorWidget {
                            name: "eCounter".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "pie".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "coords".into(),
                            ..ProjectorWidget::default()
                        },
                    ],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.mode = "normal".into();

        let editor = tab.preview_editor(&data, &[]);

        let (geometry, gui_scale) = tab.preview_geometry(&data, &[]);
        let draft = &tab.mode_drafts[&tab.mode];
        let setup = setup_selection(draft);
        let virtual_mode = tab.effective_virtual(draft);
        let shows_game = draft.widgets.iter().any(|widget| widget.name == "game");
        let game = projector::reserved_game_rect(
            &geometry,
            virtual_mode,
            shows_game,
            tab.projector_on_game_monitor(&data, virtual_mode),
        );
        let specs = projector::widget_specs(&setup, &geometry, gui_scale);
        let (placed, warnings) =
            projector::place(&tab.mode, geometry.projector, game, &specs, draft.layout);
        assert!(
            !placed.is_empty(),
            "test needs placed widgets: {warnings:?}"
        );

        // Every pane the core placed is drawn at exactly the core dst, target
        // size and source size; the editor invents nothing.
        for pane in &placed {
            let shown = editor
                .widgets
                .iter()
                .find(|widget| widget.name == pane.name())
                .unwrap_or_else(|| panic!("missing preview box for {}", pane.name()));
            assert_eq!(shown.dst, pane.dst().map(|value| value as f64));
            assert_eq!(shown.size, pane.target_size().map(|value| value as f64));
            assert_eq!(
                shown.source_size,
                pane.source_size().map(|value| value as f64)
            );
        }
        // The preview has no box or "not placed" entry for anything beyond the
        // core result: exactly the dropped widgets are listed as not placed.
        let placed_names: Vec<&str> = placed.iter().map(|pane| pane.name()).collect();
        let expected_not_placed: Vec<String> = draft
            .widgets
            .iter()
            .map(|widget| widget.name.clone())
            .filter(|name| !placed_names.contains(&name.as_str()))
            .collect();
        assert_eq!(editor.not_placed, expected_not_placed);
    }

    #[test]
    fn the_preview_reads_gui_scale_from_options() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("1920x1080".into()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        // Default options.txt is auto (4 at 1920x1080); there is no editor
        // override control and nothing extra is written on save.
        assert_eq!(tab.preview_gui_scale(&data, &[]), 4);

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let value = serde_json::to_value(data.config.as_ref().unwrap()).unwrap();
        assert!(
            !value.to_string().to_ascii_lowercase().contains("guiscale"),
            "the editor must not persist a GUI scale: {value}"
        );
    }

    #[test]
    fn a_fullscreen_mode_previews_the_game_monitor_not_the_output() {
        use hyprmcsr_core::config::Monitors;
        use hyprmcsr_core::protocol::MonitorInfo;

        let mut profile = profile_with_modes(&[(
            "default",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]);
        profile.monitors = Some(Monitors {
            game_monitor: Some("DP-1".into()),
            ..Monitors::defaults()
        });
        let data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.monitor = "DP-2".into();

        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                width: 1920.0,
                height: 1080.0,
                ..MonitorInfo::default()
            },
        ];
        // The window follows the session/game monitor; the projector output
        // stays the separate 1920x1080 choice.
        assert_eq!(tab.preview_window(&data, &monitors), (2560, 1440));
        assert_eq!(tab.preview_monitor(&data, &monitors), (1920, 1080));
    }

    #[test]
    fn the_other_target_previews_the_second_output_through_core() {
        use hyprmcsr_core::config::Monitors;
        use hyprmcsr_core::protocol::MonitorInfo;

        let mut profile = profile_with_modes(&[(
            "default",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]);
        profile.monitors = Some(Monitors {
            game_monitor: Some("DP-1".into()),
            ..Monitors::defaults()
        });
        let data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.monitor = OTHER_MONITOR.into();

        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "HEADLESS-1".into(),
                width: 384.0,
                height: 16384.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                width: 1920.0,
                height: 1080.0,
                ..MonitorInfo::default()
            },
        ];
        // The game monitor is DP-1; `other` skips the headless output and picks
        // DP-2, exactly as the daemon would.
        assert_eq!(tab.preview_monitor(&data, &monitors), (1920, 1080));

        // With no second physical output, `other` resolves to none: the preview
        // falls back instead of inventing an output.
        let only_game = [MonitorInfo {
            name: "DP-1".into(),
            width: 2560.0,
            height: 1440.0,
            ..MonitorInfo::default()
        }];
        assert_eq!(tab.resolved_monitor_name(&data, &only_game), None);
        assert_eq!(tab.preview_monitor(&data, &only_game), (1920, 1080));
    }

    #[test]
    fn the_projector_monitor_picker_offers_game_other_and_physical_outputs() {
        use hyprmcsr_core::protocol::MonitorInfo;

        let tab = Tab {
            monitor: GAME_MONITOR.into(),
            ..Tab::default()
        };
        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "HEADLESS-1".into(),
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                disabled: true,
                ..MonitorInfo::default()
            },
        ];
        assert_eq!(
            tab.monitor_options(&monitors),
            vec!["game", "other", "DP-1"]
        );
    }

    #[test]
    fn eye_zoom_keeps_its_non_square_destination() {
        let data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector_layout: Some(ProjectorLayout::LeftRight),
                projector: Some(ModeProjector {
                    widgets: vec![
                        ProjectorWidget {
                            name: "game".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "eyeZoom".into(),
                            ..ProjectorWidget::default()
                        },
                    ],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let editor = tab.preview_editor(&data, &[]);
        let eye = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        // docs/CONFIG.md: 30x1300 source becomes a 616x810 panel on 1920x1080;
        // the preview must not square it off.
        assert_eq!(eye.source_size, [30.0, 1300.0]);
        assert_eq!(eye.size, [616.0, 810.0]);
        assert!(eye.size[0] / eye.size[1] > 0.7 && eye.size[0] / eye.size[1] < 0.8);
    }

    #[test]
    fn an_anchored_eye_zoom_can_be_moved_with_the_computed_panel() {
        // An anchor/offset must move EyeZoom without shrinking it to its raw
        // 30x1300 source strip in the editor.
        let data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector_layout: Some(ProjectorLayout::LeftRight),
                projector: Some(ModeProjector {
                    widgets: vec![
                        ProjectorWidget {
                            name: "game".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "eyeZoom".into(),
                            anchor: Some(ProjectorAnchor::BottomLeft),
                            offset: Some([0, 182]),
                            ..ProjectorWidget::default()
                        },
                    ],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let editor = tab.preview_editor(&data, &[]);
        let eye = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.source_size, [30.0, 1300.0]);
        assert_eq!(eye.size, [616.0, 810.0]);
        // The computed panel can be moved but keeps its computed size.
        assert!(eye.movable);
        assert!(!eye.resizable);
    }

    #[test]
    fn numeric_size_edits_size_and_keeps_the_widget_aspect() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::DetailSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorWidth("638".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("338".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);

        let pie = widget(&tab.mode_drafts["boat"], "pie");
        // The pie's current 1:2 shape is preserved; the width doubles both
        // axes and the result is stored as exact output pixels.
        assert_eq!(pie.size, Some([638, 676]));
        assert_eq!(pie.zoom, None);
        assert_eq!(pie.src, None);
    }

    #[test]
    fn session_resolution_prefers_the_mode_then_game_window_then_monitor() {
        use hyprmcsr_core::config::Monitors;
        use hyprmcsr_core::protocol::MonitorInfo;

        let mut profile = profile_with_modes(&[(
            "default",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]);
        profile.monitors = Some(Monitors {
            game_monitor: Some("DP-1".into()),
            ..Monitors::defaults()
        });
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.monitor = "DP-2".into();

        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
        ];
        // Fullscreen with no running window falls back to the game monitor's
        // current 1440p mode; the output is the separate DP-2 choice.
        assert_eq!(tab.preview_window(&data, &monitors), (2560, 1440));
        assert_eq!(tab.preview_monitor(&data, &monitors), (2560, 1440));
        assert_eq!(tab.session_source(&data, &monitors), "game monitor");

        // The running 1080p game window beats the 1440p monitor mode. This is
        // the issue-125 case: a 1080p session on a 1440p output.
        tab.game_window_size = Some((1920, 1080));
        assert_eq!(tab.preview_window(&data, &monitors), (1920, 1080));
        assert_eq!(tab.preview_monitor(&data, &monitors), (2560, 1440));
        assert_eq!(tab.session_source(&data, &monitors), "game window");

        // An explicit pixel mode size beats the running window.
        data.config
            .as_mut()
            .unwrap()
            .mode_switch
            .modes
            .get_mut("default")
            .unwrap()
            .size = Some("1600x900".into());
        assert_eq!(tab.preview_window(&data, &monitors), (1600, 900));
        assert_eq!(tab.session_source(&data, &monitors), "mode size");

        // The UI-local override wins over everything and never touches the
        // output.
        tab.session_override = Some((1920, 1080));
        assert_eq!(tab.preview_window(&data, &monitors), (1920, 1080));
        assert_eq!(tab.preview_monitor(&data, &monitors), (2560, 1440));
        assert_eq!(tab.session_source(&data, &monitors), "override");
    }

    #[test]
    fn the_monitors_session_layout_sets_the_session_and_output_resolution() {
        use hyprmcsr_core::config::{MonitorLayout, MonitorOutput, Monitors};
        use hyprmcsr_core::protocol::MonitorInfo;

        let mut start = MonitorLayout::default();
        start.outputs.insert(
            "DP-1".into(),
            MonitorOutput {
                mode: Some("1920x1080@144".into()),
                ..MonitorOutput::default()
            },
        );
        start.outputs.insert(
            "DP-2".into(),
            MonitorOutput {
                mode: Some("2560x1440@144".into()),
                ..MonitorOutput::default()
            },
        );
        let mut profile = profile_with_modes(&[(
            "default",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]);
        profile.monitors = Some(Monitors {
            game_monitor: Some("DP-1".into()),
            start_layout: Some(start),
            ..Monitors::defaults()
        });
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
        ];

        // Output "game" -> DP-1 runs at the 1080p Session layout, not the
        // 1440p desktop/restore mode the monitor currently reports.
        assert_eq!(tab.preview_window(&data, &monitors), (1920, 1080));
        assert_eq!(tab.preview_monitor(&data, &monitors), (1920, 1080));
        assert_eq!(tab.session_source(&data, &monitors), "session layout");

        // A separate output keeps its own Session-layout resolution.
        tab.monitor = "DP-2".into();
        assert_eq!(tab.preview_window(&data, &monitors), (1920, 1080));
        assert_eq!(tab.preview_monitor(&data, &monitors), (2560, 1440));

        // The running game window still wins over the configured layout.
        tab.game_window_size = Some((1600, 900));
        assert_eq!(tab.preview_window(&data, &monitors), (1600, 900));
        assert_eq!(tab.session_source(&data, &monitors), "game window");

        // And an explicit pixel mode size wins over both.
        tab.game_window_size = None;
        data.config
            .as_mut()
            .unwrap()
            .mode_switch
            .modes
            .get_mut("default")
            .unwrap()
            .size = Some("350x750".into());
        assert_eq!(tab.preview_window(&data, &monitors), (350, 750));
        assert_eq!(tab.session_source(&data, &monitors), "mode size");
    }

    #[test]
    fn the_session_override_is_ui_local_and_not_saved() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::SessionWidth("1920".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::SessionHeight("1080".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::SessionApply, &mut data, &mut shared);
        assert_eq!(tab.session_override, Some((1920, 1080)));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let value = serde_json::to_value(data.config.as_ref().unwrap()).unwrap();
        assert!(
            !value.to_string().to_ascii_lowercase().contains("session"),
            "the session override must stay UI-local: {value}"
        );
    }

    #[test]
    fn an_anchored_custom_widget_lands_at_the_core_destination() {
        use hyprmcsr_core::config::Monitors;
        use hyprmcsr_core::protocol::MonitorInfo;

        let clock = CustomWidget {
            name: "clock".into(),
            src: [0, 0, 50, 20],
            anchor: ProjectorAnchor::TopLeft,
            offset: Some([10, 10]),
            zoom: Some([4, 4]),
            cursor: None,
            overlay_width: None,
            extra: BTreeMap::new(),
        };
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "clock".into(),
                    anchor: Some(ProjectorAnchor::TopLeft),
                    offset: Some([10, 10]),
                    zoom: Some([4, 4]),
                    ..ProjectorWidget::default()
                }],
                custom: vec![clock],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut profile = profile_with_modes(&[("boat", mode)]);
        profile.monitors = Some(Monitors {
            game_monitor: Some("DP-1".into()),
            ..Monitors::defaults()
        });
        let data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.monitor = "DP-2".into();

        let monitors = [
            MonitorInfo {
                name: "DP-1".into(),
                width: 1920.0,
                height: 1080.0,
                ..MonitorInfo::default()
            },
            MonitorInfo {
                name: "DP-2".into(),
                width: 2560.0,
                height: 1440.0,
                ..MonitorInfo::default()
            },
        ];

        let editor = tab.preview_editor(&data, &monitors);
        let shown = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .expect("the custom widget is in the preview");

        // offset [10, 10] scales by monitorH / 1080 = 1.333 and rounds to 13;
        // the 50x20 source at zoom 4x4 is 200x80.
        assert_eq!(shown.dst, [13.0, 13.0]);
        assert_eq!(shown.size, [200.0, 80.0]);
        assert_eq!(shown.source_size, [50.0, 20.0]);

        // It matches the exact core result, not a preview cascade.
        let (geometry, gui_scale) = tab.preview_geometry(&data, &monitors);
        let draft = &tab.mode_drafts[&tab.mode];
        let setup = setup_selection(draft);
        let specs = projector::widget_specs(&setup, &geometry, gui_scale);
        let (placed, _warnings) =
            projector::place(&tab.mode, geometry.projector, None, &specs, draft.layout);
        let expected = placed
            .iter()
            .find(|pane| pane.name() == "clock")
            .expect("core places the anchored custom widget");
        assert_eq!(shown.dst, expected.dst().map(|value| value as f64));
        assert_eq!(shown.size, expected.target_size().map(|value| value as f64));
        assert_eq!(
            shown.source_size,
            expected.source_size().map(|value| value as f64)
        );
    }

    #[test]
    fn duplicating_a_custom_widget_uses_a_unique_name() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::CustomDuplicate("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::CustomDuplicate("clock".into()),
            &mut data,
            &mut shared,
        );

        let names: Vec<String> = tab.mode_drafts["boat"]
            .custom
            .iter()
            .map(|custom| custom.name.clone())
            .collect();
        assert_eq!(names, ["clock", "clock-copy", "clock-copy2"]);
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "clock-copy").src,
            Some([0, 0, 50, 20])
        );

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let profile = data.config.as_ref().unwrap();
        assert!(hyprmcsr_core::config::validate_profile(profile).is_ok());
        assert_eq!(
            profile.mode_switch.modes["boat"]
                .projector
                .as_ref()
                .unwrap()
                .custom
                .len(),
            3
        );
    }

    fn region_mode() -> ModeConfig {
        ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "clock".into(),
                    src: Some([0, 0, 50, 20]),
                    anchor: Some(ProjectorAnchor::TopLeft),
                    offset: Some([10, 10]),
                    zoom: Some([4, 4]),
                    ..ProjectorWidget::default()
                }],
                custom: vec![custom_widget("clock")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    fn tall_region_mode() -> ModeConfig {
        ModeConfig {
            size: Some("384x16384".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "clock".into(),
                    src: Some([42, 7_766, 69, 21]),
                    anchor: Some(ProjectorAnchor::TopLeft),
                    ..ProjectorWidget::default()
                }],
                custom: vec![custom_widget("clock")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn a_1080p_reference_selection_lands_in_the_visible_band_of_a_tall_mode() {
        let mut data = data_with(profile_with_modes(&[("boat", tall_region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        // The stored band crop (y = 7766) is shown on the 1080p reference at
        // y = 7766 - 7652 = 114 with the fixed anchor.
        assert_eq!(tab.region_form.src, "42, 114, 69, 21");
        assert_eq!(tab.region_form.source_anchor, SourceAnchorChoice::Fixed);

        let _ = update(
            &mut tab,
            Message::RegionSrc("42, 114, 69, 21".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        // The selection moves into the visible band, not to the framebuffer top.
        assert_eq!(widget.src, Some([42, 7_766, 69, 21]));
    }

    #[test]
    fn the_band_mapping_round_trips_when_reopening_the_picker() {
        let mut data = data_with(profile_with_modes(&[("boat", tall_region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSrc("300, 200, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        let applied = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap()
            .src
            .unwrap();
        assert_eq!(applied, [300, 7_852, 40, 40]);

        // Reopening maps the stored crop back to the same reference pixels.
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert_eq!(tab.region_form.src, "300, 200, 40, 40");
    }

    #[test]
    fn an_ordinary_mode_reference_selection_is_unchanged() {
        // No band: 1080p reference on a 1080p mode keeps the selected pixels.
        let mut data = data_with(profile_with_modes(&[("flat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSrc("100, 120, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);

        let widget = tab.mode_drafts["flat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(widget.src, Some([100, 120, 40, 40]));
    }

    #[test]
    fn the_reference_frame_is_the_builtin_1080p_capture() {
        // Tall mode: the constants are fixed and only the band comes from the
        // geometry, so a selection lands in the visible band.
        let data = data_with(profile_with_modes(&[("boat", tall_region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let frame = tab.reference_frame(&data, &[]);
        assert_eq!(
            (frame.width, frame.height, frame.gui_scale),
            (REFERENCE_WIDTH, REFERENCE_HEIGHT, REFERENCE_GUI_SCALE)
        );
        assert_eq!(
            (frame.width, frame.height, frame.gui_scale),
            (1920, 1080, 3)
        );
        let (geometry, _) = tab.preview_geometry(&data, &[]);
        assert_eq!(frame.band, projector::band_offset(&geometry));
        assert_eq!(frame.band, [0, 7652]);

        // Ordinary 1080p mode: same constants, zero band.
        let data = data_with(profile_with_modes(&[("flat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let frame = tab.reference_frame(&data, &[]);
        assert_eq!(
            (frame.width, frame.height, frame.gui_scale),
            (1920, 1080, 3)
        );
        assert_eq!(frame.band, [0, 0]);
    }

    #[test]
    fn the_embedded_reference_is_a_1920x1080_png() {
        assert_eq!(
            &REFERENCE_PNG[..8],
            &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
        );
        assert_eq!(&REFERENCE_PNG[12..16], b"IHDR");
        let width = u32::from_be_bytes(REFERENCE_PNG[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(REFERENCE_PNG[20..24].try_into().unwrap());
        assert_eq!((width, height), (REFERENCE_WIDTH, REFERENCE_HEIGHT));
    }

    #[test]
    fn the_region_editor_uses_the_embedded_reference_not_a_path() {
        let mut data = data_with(profile_with_modes(&[("flat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);

        // The picker feeds the embedded bytes to the editor/preview; there is
        // no file path and the image is always present.
        let image = tab
            .editor_reference_image()
            .expect("the built-in reference is always drawn");
        assert!(matches!(image, Handle::Bytes(..)), "{image:?}");
    }

    #[test]
    fn the_region_picker_applies_source_and_placement() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());

        for message in [
            Message::RegionSrc("10, 20, 100, 50".into()),
            Message::RegionAnchor(AnchorChoice::TopRight),
            Message::RegionOffset("5, 6".into()),
            Message::RegionZoom("2, 2".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let widget = draft.widgets.iter().find(|w| w.name == "clock").unwrap();
        assert_eq!(widget.src, Some([10, 20, 100, 50]));
        assert_eq!(widget.anchor, Some(ProjectorAnchor::TopRight));
        assert_eq!(widget.offset, Some([5, 6]));
        assert_eq!(widget.zoom, Some([2, 2]));
        let custom = draft.custom.iter().find(|c| c.name == "clock").unwrap();
        assert_eq!(custom.src, [10, 20, 100, 50]);
        assert_eq!(custom.anchor, ProjectorAnchor::TopRight);
        assert_eq!(custom.offset, Some([5, 6]));
        assert_eq!(custom.zoom, Some([2, 2]));
    }

    #[test]
    fn cancelling_the_region_picker_restores_the_draft() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSrc("200, 200, 100, 100".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionCancel, &mut data, &mut shared);

        assert!(!tab.is_region_picker_open());
        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|w| w.name == "clock")
            .unwrap();
        assert_eq!(widget.src, Some([0, 0, 50, 20]));
    }

    #[test]
    fn a_new_custom_widget_is_created_from_the_region_picker() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        for message in [
            Message::RegionName("tower".into()),
            Message::RegionSrc("100, 100, 40, 40".into()),
            Message::RegionAnchor(AnchorChoice::TopLeft),
            Message::RegionOffset("0, 0".into()),
            Message::RegionZoom("3, 3".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let custom = draft.custom.iter().find(|c| c.name == "tower").unwrap();
        assert_eq!(custom.src, [100, 100, 40, 40]);
        assert_eq!(custom.anchor, ProjectorAnchor::TopLeft);
        assert_eq!(custom.zoom, Some([3, 3]));
        assert_eq!(
            draft
                .widgets
                .iter()
                .find(|w| w.name == "tower")
                .unwrap()
                .src,
            Some([100, 100, 40, 40])
        );
    }

    #[test]
    fn a_region_without_a_name_does_not_close_the_picker() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);

        assert!(tab.is_region_picker_open());
        assert!(tab.region_error.is_some());
    }

    fn sized_mode(size: &str, widget_name: &str) -> ModeConfig {
        ModeConfig {
            size: Some(size.into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: widget_name.into(),
                    ..ProjectorWidget::default()
                }],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn a_reference_selection_maps_back_to_the_mode_src() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            sized_mode("384x16384", "eCounter"),
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        // The computed boat-eye E counter (14,38,23,7) shows on the s=3
        // reference as (42,114,69,21).
        assert_eq!(tab.region_form.src, "42, 114, 69, 21");

        let _ = update(
            &mut tab,
            Message::RegionSrc("42, 114, 69, 21".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionSourceAnchor(SourceAnchorChoice::Scale),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "eCounter")
            .unwrap();
        assert_eq!(widget.src, Some([14, 38, 23, 7]));
    }

    #[test]
    fn a_narrow_mode_clips_a_right_bottom_selection_with_a_warning() {
        let mut data = data_with(profile_with_modes(&[(
            "narrow",
            sized_mode("300x750", "pie"),
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        let _ = update(
            &mut tab,
            Message::RegionSourceAnchor(SourceAnchorChoice::RightBottom),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(
            shared.notice_text().contains("clipped"),
            "{}",
            shared.notice_text()
        );

        let widget = tab.mode_drafts["narrow"]
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        let src = widget.src.unwrap();
        assert_eq!(src[0], 0, "{src:?}");
        assert!(src[0] + src[2] <= 300, "{src:?}");
    }
}
