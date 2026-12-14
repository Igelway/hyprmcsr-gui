use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use iced::keyboard;
use iced::widget::image::Handle;
use iced::widget::{
    Stack, button, canvas, checkbox, column, container, pick_list, row, scrollable, slider, space,
    text, text_input, toggler,
};
use iced::{Alignment, Element, Length, Point, Size, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::projector_editor::{self, ProjectorEditor, WidgetBox, resize_scale, scale_size};
use crate::region_picker::{Guide, RegionEditor, RegionImage, RegionPreview};
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, t_danger, t_muted, t_warn, tip};
use hyprmcsr_core::config::{
    AxisAnchor, AxisScale, CustomWidget, ModeConfig, ModeProjector, Monitors, Profile,
    ProjectorAnchor, ProjectorConfig, ProjectorLayout, ProjectorWidget, RegionMapping,
    effective_virtual_output,
};
use hyprmcsr_core::projector::{self, ClientOptions, Geometry, SourceAnchor};
use hyprmcsr_core::projector_process::{self, GAME_MONITOR, OTHER_MONITOR};
use hyprmcsr_core::protocol::MonitorInfo;

/// The one built-in reference capture: a 1920×1080 Minecraft screenshot at GUI
/// scale 3 with the F3 profiler visible. The region picker always draws it as
/// decoration behind the authoritative synthetic guides. Embedded so the
/// binary is self-contained in `.deb`/AppImage builds with no runtime path.
/// The frame's width, height and scale come from
/// [`projector::ReferenceFrame`].
const REFERENCE_PNG: &[u8] = include_bytes!("../../assets/reference_1080p.png");

/// The reference image handle, built once per process. `Handle::from_bytes`
/// mints a fresh id on every call, which would make Iced re-upload the texture
/// on every view build (and blank the image for a frame on the 2 s tick).
/// Caching the handle keeps one stable id, so repeated renders reuse the texture.
fn reference_handle() -> Handle {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    HANDLE
        .get_or_init(|| Handle::from_bytes(REFERENCE_PNG))
        .clone()
}

fn widget(name: &str) -> ProjectorWidget {
    ProjectorWidget {
        name: name.to_string(),
        ..ProjectorWidget::default()
    }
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

/// Human-readable provenance for a mode: the active template, a custom layout
/// derived from a template, or fully custom. `base_preset` is what the user
/// chose; it is cleared by "Duplicate as custom", so a detached copy stays
/// custom even while its fields still equal a template.
fn template_state(draft: &ModeDraft, virtual_output: bool) -> String {
    let matches = preset_matches(draft, virtual_output);
    match &draft.base_preset {
        Some(base) if matches == Some(base.as_str()) => format!("Template: {base}"),
        Some(base) => format!("Custom (based on {base})"),
        None => "Custom".to_string(),
    }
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

    /// The closest preset for a stored mapping; the exact mapping is kept in
    /// the form, so a `ModeFraction` or mixed policy still round-trips.
    fn nearest(mapping: RegionMapping) -> Self {
        match mapping {
            RegionMapping::Centred => SourceAnchorChoice::Centered,
            RegionMapping::Band => SourceAnchorChoice::Fixed,
            RegionMapping::Axes { x, .. } => match (x.scale, x.anchor) {
                (AxisScale::GuiScale, _) => SourceAnchorChoice::Scale,
                (_, AxisAnchor::End) => SourceAnchorChoice::RightBottom,
                _ => SourceAnchorChoice::Fixed,
            },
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

    /// The exact mapping a dropdown choice stores.
    fn mapping(self) -> RegionMapping {
        self.anchor().mapping()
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

#[derive(Debug, Clone, Default)]
pub struct WidgetDetailForm {
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
}

/// The region picker's form. It edits a widget's source crop (`src`), its
/// placement (`anchor`, `offset`, `zoom`/`size`) and its capture options
/// (`cursor`, `overlay_width`) and, for a custom widget, its name. Edits only
/// reach the mode draft on Apply.
#[derive(Debug, Clone)]
pub struct RegionForm {
    pub new: bool,
    pub name: String,
    pub src: String,
    /// How the reference-frame selection maps into the mode's `src`. The
    /// dropdown shows the nearest preset; `mapping` is the exact stored policy.
    pub source_anchor: SourceAnchorChoice,
    pub mapping: RegionMapping,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub size: String,
    /// Include the compositor pointer in this widget's capture.
    pub cursor: CursorChoice,
    /// Labelled EyeZoom ruler columns per side (only used by the EyeZoom pane).
    pub overlay_width: String,
}

impl Default for RegionForm {
    fn default() -> Self {
        Self {
            new: false,
            name: String::new(),
            src: String::new(),
            source_anchor: SourceAnchorChoice::Fixed,
            mapping: RegionMapping::for_widget(""),
            anchor: AnchorChoice::Auto,
            offset: String::new(),
            zoom: String::new(),
            size: String::new(),
            cursor: CursorChoice::Auto,
            overlay_width: String::new(),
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
    detail_widget: String,
    detail_form: WidgetDetailForm,
    pub mode: String,
    mode_drafts: BTreeMap<String, ModeDraft>,
    default_virtual_output: bool,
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
    /// Zoom and pan of the region canvas. They live here (not in the canvas
    /// state) because the screenshot and the overlay are two stacked canvases
    /// that must share the same projection.
    region_zoom: f32,
    region_pan: [f32; 2],
    /// Validation error shown inline in the region picker window.
    region_error: Option<String>,
    /// When set, Apply maps the reference selection into every mode that shows
    /// the widget, each mode computing its own `src`. Modes without the widget
    /// or where the region is not visible are skipped.
    region_all_modes: bool,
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
            detail_widget: String::new(),
            detail_form: WidgetDetailForm::default(),
            mode: String::new(),
            mode_drafts: BTreeMap::new(),
            default_virtual_output: false,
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
            region_zoom: 1.0,
            region_pan: [0.0, 0.0],
            region_error: None,
            region_all_modes: false,
            client_options: ClientOptions::default(),
            game_window_size: None,
            session_override: None,
            session_width: String::new(),
            session_height: String::new(),
            editor_width: String::new(),
            editor_height: String::new(),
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
    ModeWidget {
        name: String,
        selected: bool,
    },
    ModeLayout(ProjectorLayout),
    ModeVirtualOutput(bool),
    PresetSelected(String),
    DuplicateAsCustom,
    DetailSelect(String),
    DetailSrc(String),
    DetailAnchor(AnchorChoice),
    DetailOffset(String),
    DetailZoom(String),
    DetailSave,
    DetailReset,
    GameCursor(CursorChoice),
    PreviewSelect(String),
    PreviewDrag {
        name: String,
        anchor: ProjectorAnchor,
        offset: [i32; 2],
        /// The current effective integer zoom, frozen when an automatic size
        /// is pinned by the drag. `None` keeps the widget's configured zoom.
        zoom: Option<[u32; 2]>,
    },
    #[cfg(test)]
    PreviewResize {
        name: String,
        /// Exact output size in projector pixels. It replaces `zoom`, so the
        /// size can be adjusted in fine steps while keeping the aspect ratio.
        size: [u32; 2],
    },
    PreviewResizePlaced {
        name: String,
        size: [u32; 2],
        anchor: ProjectorAnchor,
        offset: [i32; 2],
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
    RegionCursor(CursorChoice),
    RegionOverlayWidth(String),
    RegionSourceAnchor(SourceAnchorChoice),
    RegionAllModes(bool),
    RegionDrag {
        src: [i32; 4],
    },
    /// A zoom/pan change on the region canvas, shared by the image and overlay.
    RegionView {
        zoom: f32,
        pan: [f32; 2],
    },
    RegionKey(iced::keyboard::Event),
    Revert,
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
        self.region_zoom = 1.0;
        self.region_pan = [0.0, 0.0];
        self.region_widget.clear();
        self.region_error = None;
        self.region_all_modes = false;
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
        // A same-profile reload (for example the one a Save triggers) must not
        // tear down an editor window that is still open on screen.
        let editor_was_open = self.editor_open;
        let selected_widget = self.detail_widget.clone();
        let selected_preview = self.preview_selected.clone();
        self.had_block = profile.projector.is_some();
        self.monitor = settings.monitor().to_string();
        self.fps = settings
            .fps
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.global_extra = settings.extra.clone();
        self.picker = None;
        self.detail_form = WidgetDetailForm::default();
        self.preview_selected = None;
        self.default_virtual_output = profile.mode_switch.default.virtual_output.unwrap_or(false);
        // Set the switch before rebuilding drafts: effective_virtual reads it.
        self.enabled = settings.enabled();
        self.editor_open = false;
        self.editor_snapshot = None;
        self.region_open = false;
        self.region_snapshot = None;
        self.region_widget.clear();
        self.region_form = RegionForm::default();
        self.region_zoom = 1.0;
        self.region_pan = [0.0, 0.0];
        self.region_error = None;
        self.region_all_modes = false;
        if !editor_was_open {
            // Keep the editor-local preview state (zoom, session override and
            // size fields) when the window stays open across the reload.
            self.preview_zoom = 1.0;
            self.game_window_size = None;
            self.session_override = None;
            self.session_width.clear();
            self.session_height.clear();
            self.editor_width.clear();
            self.editor_height.clear();
        }
        self.client_options = ClientOptions::default();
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

        if editor_was_open && self.mode_drafts.contains_key(&self.mode) {
            // The editor window is still on screen after the reload. Keep it
            // open and rebuild the snapshot from the now-clean draft, keeping
            // the selected widget when it still exists.
            self.editor_open = true;
            let mode = self.mode.clone();
            self.editor_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
            let names = self
                .active_draft()
                .map(ModeDraft::widget_names)
                .unwrap_or_default();
            if !selected_widget.is_empty() && names.contains(&selected_widget) {
                self.detail_widget = selected_widget;
                self.load_detail_form();
            } else {
                self.select_first_widget();
            }
            if selected_preview
                .as_deref()
                .is_some_and(|name| names.iter().any(|known| known.as_str() == name))
            {
                self.preview_selected = selected_preview;
            }
        } else {
            self.select_first_widget();
        }
    }

    fn effective_virtual(&self, draft: &ModeDraft) -> bool {
        // The global switch gates the effective value at runtime, so the preview
        // and validation must treat every mode as using a physical monitor while
        // the projector is off. The draft's raw value is left untouched.
        self.enabled
            && effective_virtual_output(draft.virtual_output, Some(self.default_virtual_output))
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

    /// The explicit pixel session size from a mode (or the default mode), when
    /// it is a real `WxH` rather than `fullscreen`.
    fn mode_pixel_size(&self, data: &Data, mode: &str) -> Option<(u32, u32)> {
        let profile = data.config.as_ref()?;
        let size = profile
            .mode_switch
            .modes
            .get(mode)
            .and_then(|config| config.size.as_deref())
            .or(profile.mode_switch.default.size.as_deref())
            .map(str::trim)
            .filter(|size| !size.is_empty())?;
        hyprmcsr_core::modes::parse_dimensions(size).ok()
    }

    fn active_pixel_size(&self, data: &Data) -> Option<(u32, u32)> {
        self.mode_pixel_size(data, &self.mode)
    }

    /// The session/game-window resolution the preview assumes for a mode when
    /// the user has not set an override. Priority: explicit pixel mode size,
    /// the running game window, the game monitor's **Session layout** mode, the
    /// game monitor's current mode, and only then the projector output. The
    /// projector output is never silently used as the session size before the
    /// last step.
    fn default_session_size_for(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        mode: &str,
    ) -> (u32, u32) {
        if let Some(size) = self.mode_pixel_size(data, mode) {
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

    /// The session (source) resolution for a mode. An explicit editor override
    /// wins; it is UI-local and is never written to the profile.
    fn session_window_for(&self, data: &Data, monitors: &[MonitorInfo], mode: &str) -> (u32, u32) {
        self.session_override
            .unwrap_or_else(|| self.default_session_size_for(data, monitors, mode))
    }

    fn preview_window(&self, data: &Data, monitors: &[MonitorInfo]) -> (u32, u32) {
        self.session_window_for(data, monitors, &self.mode)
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
        projector::ReferenceFrame::canonical(&geometry)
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
        projector::widget_specs(&setup_selection(draft), &geometry, gui_scale)
            .iter()
            .filter(|spec| spec.name() != "game")
            .map(|spec| {
                let name = spec.name();
                let custom = draft.custom.iter().find(|custom| custom.name == name);
                let widget = draft.widgets.iter().find(|widget| widget.name == name);
                let rect =
                    match widget.and_then(|widget| projector::resolve_reference(widget, custom)) {
                        // Draw the stored reference directly so the guide no
                        // longer drifts after a geometry change.
                        Some((reference_rect, _)) => reference_rect,
                        None => {
                            let mapping = RegionMapping::for_widget(name);
                            projector::mode_to_reference_region(
                                spec.source_rect(),
                                mapping,
                                reference,
                                &geometry,
                                gui_scale,
                            )
                        }
                    };
                Guide {
                    name: name.to_string(),
                    rect: [
                        rect[0] as f64,
                        rect[1] as f64,
                        rect[2] as f64,
                        rect[3] as f64,
                    ],
                    highlight: name == highlight,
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
        self.preview_geometry_for(data, monitors, &self.mode, self.active_draft())
    }

    /// The capture geometry the core would use for any mode, built from the
    /// same pieces as `modes.rs`: the mode window, the capture output and the
    /// projector monitor. Window position is approximated as centred. Used by
    /// the preview and by the region picker's apply-to-all-modes mapping.
    fn preview_geometry_for(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        mode: &str,
        draft: Option<&ModeDraft>,
    ) -> (Geometry, u32) {
        let projector = self.preview_monitor(data, monitors);
        let window = self.session_window_for(data, monitors, mode);
        let virtual_mode = draft.is_some_and(|draft| self.effective_virtual(draft));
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
            projector::effective_gui_scale(window.0, window.1, self.client_options),
        )
    }

    /// The reference frame and mode window used to map a region selection into
    /// one specific mode. The frame's fixed width/height/scale are constants;
    /// only the band offset comes from that mode's geometry.
    fn mode_reference(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        mode: &str,
        draft: &ModeDraft,
    ) -> (projector::ReferenceFrame, Geometry, u32) {
        let (geometry, gui_scale) = self.preview_geometry_for(data, monitors, mode, Some(draft));
        let reference = projector::ReferenceFrame::canonical(&geometry);
        (reference, geometry, gui_scale)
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
            },
            None => WidgetDetailForm::default(),
        };
    }

    fn delete_custom_widget(&mut self, name: &str) {
        self.edit_draft(|draft| {
            draft.custom.retain(|custom| custom.name != name);
            draft.widgets.retain(|widget| widget.name != name);
        });
        if self.detail_widget == name {
            self.select_first_widget();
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
        let name = self.detail_widget.clone();
        let anchor = self.detail_form.anchor.anchor();
        // A hand-edited `src` is an explicit legacy override: it drops the
        // canonical reference so the typed pixels stay authoritative.
        let clear_reference = self
            .active_draft()
            .and_then(|draft| draft.widgets.iter().find(|widget| widget.name == name))
            .map(|widget| widget.src != src)
            .unwrap_or(false);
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
                if clear_reference {
                    widget.reference = None;
                    widget.reference_mapping = None;
                }
            }
            if clear_reference {
                if let Some(custom) = draft.custom.iter_mut().find(|custom| custom.name == name) {
                    custom.reference = None;
                    custom.reference_mapping = None;
                }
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

    /// The widgets the region picker can edit and delete: every widget the mode
    /// shows (except the fixed `game`) plus every custom definition, even one
    /// that is currently not in the mode's widget list.
    fn region_widget_choices(&self) -> Vec<String> {
        let Some(draft) = self.active_draft() else {
            return Vec::new();
        };
        let mut names: Vec<String> = Vec::new();
        for widget in &draft.widgets {
            if widget.name != "game" && !names.contains(&widget.name) {
                names.push(widget.name.clone());
            }
        }
        for custom in &draft.custom {
            let name = custom.name.trim();
            if !name.is_empty() && name != "game" && !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        names
    }

    fn load_region_form(&mut self, data: &Data, monitors: &[MonitorInfo], name: &str) {
        let Some(draft) = self.active_draft() else {
            self.region_form = RegionForm::default();
            return;
        };
        let widget = draft.widgets.iter().find(|widget| widget.name == name);
        let custom = draft.custom.iter().find(|custom| custom.name == name);
        if widget.is_none() && custom.is_none() {
            self.region_form = RegionForm::default();
            return;
        }
        // A custom definition may exist without being in the mode's widget
        // list (unchecked). It is still editable/deletable here; the reference
        // and placement then come from the definition.
        let resolved = match widget {
            Some(widget) => projector::resolve_reference(widget, custom),
            None => custom.and_then(|custom| {
                custom.reference.map(|reference| {
                    let mapping = custom
                        .reference_mapping
                        .unwrap_or_else(|| RegionMapping::for_widget(name));
                    (reference, mapping)
                })
            }),
        };
        let mapping = resolved
            .map(|(_, mapping)| mapping)
            .unwrap_or_else(|| RegionMapping::for_widget(name));
        let source_anchor = SourceAnchorChoice::nearest(mapping);
        let reference = self.reference_frame(data, monitors);
        // A stored reference is shown verbatim; a legacy widget is mapped back
        // from its effective `src` with its default policy.
        let reference_rect = match resolved {
            Some((reference_rect, _)) => reference_rect,
            None => {
                let mode_src = if widget.is_some() {
                    self.region_source_rect(data, monitors, name)
                } else {
                    custom.map(|custom| custom.src)
                }
                .unwrap_or([0, 0, 100, 100]);
                let (geometry, gui_scale) = self.preview_geometry(data, monitors);
                projector::mode_to_reference_region(
                    [
                        mode_src[0] as i64,
                        mode_src[1] as i64,
                        mode_src[2] as i64,
                        mode_src[3] as i64,
                    ],
                    mapping,
                    reference,
                    &geometry,
                    gui_scale,
                )
            }
        };
        let reference_rect =
            projector::clip_to_mode((reference.width, reference.height), reference_rect);
        let src = [
            reference_rect[0] as i32,
            reference_rect[1] as i32,
            reference_rect[2] as i32,
            reference_rect[3] as i32,
        ];
        let anchor = match widget {
            Some(widget) => widget.anchor,
            None => custom.map(|custom| custom.anchor),
        };
        let offset = widget
            .and_then(|widget| widget.offset)
            .or_else(|| custom.and_then(|custom| custom.offset));
        let zoom = widget
            .and_then(|widget| widget.zoom)
            .or_else(|| custom.and_then(|custom| custom.zoom));
        let size = widget.and_then(|widget| widget.size);
        let cursor = widget
            .and_then(|widget| widget.cursor)
            .or_else(|| custom.and_then(|custom| custom.cursor));
        let overlay_width = widget
            .and_then(|widget| widget.overlay_width)
            .or_else(|| custom.and_then(|custom| custom.overlay_width));
        self.region_form = RegionForm {
            new: false,
            name: name.to_string(),
            src: rect_text(Some(src)),
            source_anchor,
            mapping,
            anchor: AnchorChoice::from_anchor(anchor),
            offset: pair_text(offset),
            zoom: zoom_text(zoom),
            size: zoom_text(size),
            cursor: CursorChoice::from_option(cursor),
            overlay_width: uint_text(overlay_width),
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
            mapping: RegionMapping::for_widget(""),
            anchor: AnchorChoice::Auto,
            offset: String::new(),
            zoom: String::new(),
            size: String::new(),
            cursor: CursorChoice::Auto,
            overlay_width: String::new(),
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
        self.region_zoom = 1.0;
        self.region_pan = [0.0, 0.0];
        self.region_open = true;
        self.region_error = None;
        self.region_all_modes = false;
        let mode = self.mode.clone();
        self.region_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
    }

    fn cancel_region_picker(&mut self) {
        if let Some((mode, draft)) = self.region_snapshot.take() {
            self.mode_drafts.insert(mode, draft);
        }
        self.region_open = false;
        self.region_form = RegionForm::default();
        self.region_zoom = 1.0;
        self.region_pan = [0.0, 0.0];
        self.region_error = None;
        self.region_all_modes = false;
    }

    fn region_src_value(&self) -> Result<[i32; 4], &'static str> {
        let src = parse_i32_list::<4>(&self.region_form.src, "Use x,y,w,h (four whole numbers).")?
            .ok_or("The source region needs x,y,w,h.")?;
        if src[2] <= 0 || src[3] <= 0 {
            return Err("The source region needs a positive width and height.");
        }
        Ok(src)
    }

    /// Applies the region form. With "apply to all modes" off it edits the
    /// active mode draft (creating a new custom widget when `region_form.new`
    /// is set). With it on it maps the same reference selection into every mode
    /// that shows the widget, each mode computing its own `src`. On success the
    /// picker closes with Done semantics; the profile itself is still written by
    /// Save. A framebuffer-anchored selection that does not fit a mode is
    /// clipped and reported back as a warning.
    fn apply_region_picker(
        &mut self,
        data: &mut Data,
        monitors: &[MonitorInfo],
    ) -> Result<Option<String>, String> {
        if !self.region_form.new && self.region_widget == "game" {
            return Err(
                "game is centred automatically; edit the mode size on the Modes tab.".into(),
            );
        }
        let selection = self.region_src_value()?;

        let warning =
            if self.region_all_modes {
                self.apply_region_all_modes(data, monitors, selection)?
            } else {
                let anchor = self.region_form.anchor.anchor();
                let offset =
                    parse_i32_list::<2>(&self.region_form.offset, "Use x,y (two whole numbers).")?;
                let zoom = parse_u32_pair(&self.region_form.zoom)?;
                if let Some([x, y]) = zoom {
                    if x == 0 || y == 0 {
                        return Err("Zoom must be two integers >= 1.".into());
                    }
                }
                let size = parse_u32_pair(&self.region_form.size)?;
                if let Some([w, h]) = size {
                    if w == 0 || h == 0 {
                        return Err("The output size must be at least 1×1.".into());
                    }
                }
                let cursor = self.region_form.cursor.cursor();
                let overlay_width = parse_u32(&self.region_form.overlay_width)?;
                if overlay_width == Some(0) {
                    return Err("EyeZoom columns must be at least 1.".into());
                }
                let (geometry, mode_scale) = self.preview_geometry(data, monitors);
                let reference = projector::ReferenceFrame::canonical(&geometry);
                let mapping = self.region_form.mapping;
                let reference_selection = [
                    selection[0] as i64,
                    selection[1] as i64,
                    selection[2] as i64,
                    selection[3] as i64,
                ];
                let mapped = projector::map_reference_region(
                    reference_selection,
                    mapping,
                    reference,
                    &geometry,
                    mode_scale,
                );
                if !mapped.visible {
                    return Err(format!(
                        "The selection is not visible in this mode: {}.",
                        mapped.reason.unwrap_or_default()
                    ));
                }
                let (mode_w, mode_h) = geometry.window;
                let clipped = projector::clip_to_mode((mode_w, mode_h), mapped.rect);
                let warning = (clipped != mapped.rect).then(|| {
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

                if self.region_form.new {
                    let name = self.region_form.name.trim().to_string();
                    if name.is_empty() {
                        return Err("The new widget needs a name.".into());
                    }
                    if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
                        return Err("That name is already a built-in widget.".into());
                    }
                    let taken = self.active_draft().is_some_and(|draft| {
                        draft.custom.iter().any(|custom| custom.name == name)
                            || draft.widgets.iter().any(|widget| widget.name == name)
                    });
                    if taken {
                        return Err("A widget with that name already exists in this mode.".into());
                    }
                    let custom = CustomWidget {
                        name: name.clone(),
                        src,
                        anchor: anchor.unwrap_or(ProjectorAnchor::Center),
                        offset,
                        zoom,
                        cursor,
                        overlay_width,
                        reference: Some(reference_selection),
                        reference_mapping: Some(mapping),
                        extra: BTreeMap::new(),
                    };
                    self.edit_draft(|draft| {
                        draft.custom.push(custom.clone());
                    });
                    self.region_widget = name.clone();
                    self.detail_widget = name;
                    self.load_detail_form();
                } else {
                    let original = self.region_widget.clone();
                    let is_custom = self.active_draft().is_some_and(|draft| {
                        draft.custom.iter().any(|custom| custom.name == original)
                    });
                    // A custom widget can be renamed here; a built-in keeps its
                    // name. Check uniqueness before touching the draft.
                    let mut name = original.clone();
                    if is_custom {
                        let typed = self.region_form.name.trim().to_string();
                        if typed.is_empty() {
                            return Err("The custom widget needs a name.".into());
                        }
                        if typed != original {
                            if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&typed.as_str()) {
                                return Err("That name is already a built-in widget.".into());
                            }
                            let clash =
                                self.active_draft().is_some_and(|draft| {
                                    draft.custom.iter().any(|custom| {
                                        custom.name == typed && custom.name != original
                                    }) || draft.widgets.iter().any(|widget| {
                                        widget.name == typed && widget.name != original
                                    })
                                });
                            if clash {
                                return Err(
                                    "A widget with that name already exists in this mode.".into()
                                );
                            }
                            name = typed;
                        }
                    }
                    self.edit_draft(|draft| {
                        if name != original {
                            if let Some(custom) = draft
                                .custom
                                .iter_mut()
                                .find(|custom| custom.name == original)
                            {
                                custom.name = name.clone();
                            }
                            if let Some(widget) = draft
                                .widgets
                                .iter_mut()
                                .find(|widget| widget.name == original)
                            {
                                widget.name = name.clone();
                            }
                        }
                        if let Some(widget) =
                            draft.widgets.iter_mut().find(|widget| widget.name == name)
                        {
                            widget.src = Some(src);
                            widget.anchor = anchor;
                            widget.offset = offset;
                            widget.zoom = zoom;
                            widget.size = size;
                            widget.cursor = cursor;
                            widget.overlay_width = overlay_width;
                            widget.reference = Some(reference_selection);
                            widget.reference_mapping = Some(mapping);
                        }
                        if is_custom {
                            if let Some(custom) =
                                draft.custom.iter_mut().find(|custom| custom.name == name)
                            {
                                custom.src = src;
                                custom.anchor = anchor.unwrap_or(ProjectorAnchor::Center);
                                custom.offset = offset;
                                custom.zoom = zoom;
                                custom.cursor = cursor;
                                custom.overlay_width = overlay_width;
                                custom.reference = Some(reference_selection);
                                custom.reference_mapping = Some(mapping);
                            }
                        }
                    });
                    if name != original {
                        self.region_widget = name.clone();
                        self.preview_selected = Some(name.clone());
                        self.detail_widget = name;
                        self.load_detail_form();
                    } else if self.detail_widget == name {
                        self.load_detail_form();
                    }
                }
                warning
            };

        self.refresh_editor_size_fields(data, monitors);
        self.region_open = false;
        self.region_form = RegionForm::default();
        self.region_all_modes = false;
        Ok(warning)
    }

    /// Maps the reference selection into every mode that shows the edited
    /// widget, each mode computing its own `src` through the core helper. A
    /// mode without the widget, or whose window does not contain the selected
    /// region, is skipped instead of being clamped to a 1×1 crop. Returns a
    /// summary when any mode was skipped or clipped.
    fn apply_region_all_modes(
        &mut self,
        data: &Data,
        monitors: &[MonitorInfo],
        selection: [i32; 4],
    ) -> Result<Option<String>, String> {
        let is_new = self.region_form.new;
        let name = if is_new {
            let name = self.region_form.name.trim().to_string();
            if name.is_empty() {
                return Err("The new widget needs a name.".into());
            }
            if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
                return Err("That name is already a built-in widget.".into());
            }
            name
        } else {
            self.region_widget.clone()
        };
        let mapping = self.region_form.mapping;
        let reference_selection = [
            selection[0] as i64,
            selection[1] as i64,
            selection[2] as i64,
            selection[3] as i64,
        ];
        let anchor = self.region_form.anchor.anchor();
        let offset = parse_i32_list::<2>(&self.region_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.region_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.".into());
            }
        }
        let size = parse_u32_pair(&self.region_form.size)?;
        if let Some([w, h]) = size {
            if w == 0 || h == 0 {
                return Err("The output size must be at least 1×1.".into());
            }
        }
        let cursor = self.region_form.cursor.cursor();
        let overlay_width = parse_u32(&self.region_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.".into());
        }
        // Renaming is a per-mode identity change and cannot be fanned out
        // across the widgets that happen to share the name.
        if !is_new {
            let is_custom = self
                .active_draft()
                .is_some_and(|draft| draft.custom.iter().any(|custom| custom.name == name));
            let typed = self.region_form.name.trim();
            if is_custom && !typed.is_empty() && typed != name {
                return Err("Untick \"Apply to all modes\" to rename a custom widget.".into());
            }
        }

        // Compute every mode's own crop first, so the mutation below cannot
        // borrow a draft while another is being mapped.
        let mut planned: Vec<(String, [i32; 4])> = Vec::new();
        let mut skipped = Vec::new();
        let mut clipped = Vec::new();
        for (mode, draft) in &self.mode_drafts {
            if is_new {
                if draft.custom.iter().any(|custom| custom.name == name)
                    || draft.widgets.iter().any(|widget| widget.name == name)
                {
                    skipped.push(format!("{mode} (name already used)"));
                    continue;
                }
            } else if !draft.widgets.iter().any(|widget| widget.name == name) {
                skipped.push(format!("{mode} (widget not shown)"));
                continue;
            }
            let (reference, geometry, scale) = self.mode_reference(data, monitors, mode, draft);
            let mapped = projector::map_reference_region(
                reference_selection,
                mapping,
                reference,
                &geometry,
                scale,
            );
            if !mapped.visible {
                skipped.push(format!(
                    "{mode} ({})",
                    mapped.reason.unwrap_or_else(|| "not visible".to_string())
                ));
                continue;
            }
            let clipped_rect = projector::clip_to_mode(geometry.window, mapped.rect);
            if clipped_rect != mapped.rect {
                clipped.push(mode.clone());
            }
            planned.push((
                mode.clone(),
                [
                    clipped_rect[0] as i32,
                    clipped_rect[1] as i32,
                    clipped_rect[2] as i32,
                    clipped_rect[3] as i32,
                ],
            ));
        }

        if planned.is_empty() {
            return Err(format!(
                "The selection does not fit any mode. Skipped: {}.",
                skipped.join(", ")
            ));
        }
        let applied = planned.len();

        for (mode, src) in planned {
            let Some(draft) = self.mode_drafts.get_mut(&mode) else {
                continue;
            };
            if is_new {
                let custom = CustomWidget {
                    name: name.clone(),
                    src,
                    anchor: anchor.unwrap_or(ProjectorAnchor::Center),
                    offset,
                    zoom,
                    cursor,
                    overlay_width,
                    reference: Some(reference_selection),
                    reference_mapping: Some(mapping),
                    extra: BTreeMap::new(),
                };
                draft.custom.push(custom.clone());
            } else {
                let is_custom = draft.custom.iter().any(|custom| custom.name == name);
                if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                    widget.src = Some(src);
                    widget.anchor = anchor;
                    widget.offset = offset;
                    widget.zoom = zoom;
                    widget.size = size;
                    widget.cursor = cursor;
                    widget.overlay_width = overlay_width;
                    widget.reference = Some(reference_selection);
                    widget.reference_mapping = Some(mapping);
                }
                if is_custom {
                    if let Some(custom) = draft.custom.iter_mut().find(|custom| custom.name == name)
                    {
                        custom.src = src;
                        custom.anchor = anchor.unwrap_or(ProjectorAnchor::Center);
                        custom.offset = offset;
                        custom.zoom = zoom;
                        custom.cursor = cursor;
                        custom.overlay_width = overlay_width;
                        custom.reference = Some(reference_selection);
                        custom.reference_mapping = Some(mapping);
                    }
                }
            }
            draft.dirty = true;
        }

        if is_new {
            self.region_widget = name.clone();
            self.preview_selected = Some(name.clone());
            self.detail_widget = name;
            self.load_detail_form();
        }

        let mut notes = Vec::new();
        if !skipped.is_empty() {
            notes.push(format!("skipped {}", skipped.join(", ")));
        }
        if !clipped.is_empty() {
            notes.push(format!("clipped in {}", clipped.join(", ")));
        }
        Ok((!notes.is_empty()).then(|| {
            format!(
                "Applied the region to {applied} mode(s); {}.",
                notes.join("; ")
            )
        }))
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
                        self.region_error = Some(message);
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

    /// Whether pressing Save would write anything: the global on/off toggle, a
    /// changed monitor/FPS, an edited per-mode draft, or an open editor /
    /// region picker whose edits belong to this tab. Drives the disabled Save
    /// button and the Settings close prompt.
    pub fn has_unsaved_changes(&self, data: &Data) -> bool {
        if self.editor_open
            || self.region_open
            || self.toggle_unsaved(data)
            || self.mode_drafts.values().any(|draft| draft.dirty)
        {
            return true;
        }
        self.global_output_dirty(data)
    }

    /// The global monitor/FPS fields compared to the persisted projector block.
    /// The comparison mirrors what `save` writes: an empty or `game` monitor is
    /// the default, and an empty FPS is uncapped.
    fn global_output_dirty(&self, data: &Data) -> bool {
        let Some(profile) = data.config.as_ref() else {
            return false;
        };
        let persisted = profile.projector_settings();
        let monitor = self.monitor.trim();
        let monitor = if monitor.is_empty() || monitor.eq_ignore_ascii_case(GAME_MONITOR) {
            GAME_MONITOR
        } else {
            monitor
        };
        let fps = self.fps.trim();
        let persisted_fps = persisted
            .fps
            .map(|value| value.to_string())
            .unwrap_or_default();
        monitor != persisted.monitor() || fps != persisted_fps
    }

    /// Discard every unsaved edit without saving: the global on/off, monitor,
    /// FPS and each mode draft are rebuilt from the persisted profile. This is
    /// targeted (not a full `sync`) so an open editor window stays open and
    /// keeps editing the now-clean draft.
    fn revert_to_persisted(&mut self, data: &Data) {
        let Some(profile) = data.config.as_ref() else {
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
        self.default_virtual_output = profile.mode_switch.default.virtual_output.unwrap_or(false);
        self.enabled = settings.enabled();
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
        self.preview_selected = None;
        if self.editor_open {
            let mode = self.mode.clone();
            self.editor_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
        }
        self.select_first_widget();
    }

    /// Drop every unsaved projector edit back to the saved profile.
    pub fn discard(&mut self, data: &Data) {
        if data.config.is_none() {
            self.reset();
            return;
        }
        self.revert_to_persisted(data);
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
                self.preview_selected = None;
                self.select_first_widget();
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
                // A template is a deterministic starting point: rebuild every
                // widget entry from the template defaults instead of reusing an
                // existing entry with its arbitrary `src`/`anchor`/`offset`/
                // `zoom`/`size` overrides. Same template => same fields, no
                // matter what the mode looked like before (#159).
                let selected = self
                    .active_draft()
                    .and_then(|draft| {
                        draft
                            .widgets
                            .iter()
                            .find(|widget| widget.name == self.detail_widget)
                            .or_else(|| draft.widgets.first())
                    })
                    .map(|widget| widget.name.clone());
                self.edit_draft(|draft| {
                    draft.widgets = preset.widgets.iter().map(|name| widget(name)).collect();
                    draft.layout = preset.layout;
                    draft.virtual_output =
                        (preset.virtual_output != default_virtual).then_some(preset.virtual_output);
                    draft.base_preset = Some(preset.name.to_string());
                });
                let names = self
                    .active_draft()
                    .map(ModeDraft::widget_names)
                    .unwrap_or_default();
                // Keep the selection on a widget the new template still shows,
                // otherwise fall back to the first one.
                let pick = selected
                    .filter(|name| names.contains(name))
                    .or_else(|| names.first().cloned())
                    .unwrap_or_default();
                self.detail_widget = pick.clone();
                self.preview_selected = (!pick.is_empty()).then_some(pick);
                self.load_detail_form();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::DuplicateAsCustom => {
                self.edit_draft(|draft| draft.base_preset = None);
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
            Message::GameCursor(value) => {
                // `game` is blocked in the region picker, so its pointer stays
                // an editor-only capture option. Every other widget's pointer
                // and EyeZoom columns live in the region picker.
                self.edit_draft(|draft| {
                    if let Some(widget) = draft
                        .widgets
                        .iter_mut()
                        .find(|widget| widget.name == "game")
                    {
                        widget.cursor = value.cursor();
                    }
                });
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
                        widget.reference = None;
                        widget.reference_mapping = None;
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
            #[cfg(test)]
            Message::PreviewResize { name, size } => {
                self.apply_preview_resize(data, monitors, &name, size, None);
                Task::none()
            }
            Message::PreviewResizePlaced {
                name,
                size,
                anchor,
                offset,
            } => {
                self.apply_preview_resize(data, monitors, &name, size, Some((anchor, offset)));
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
                    self.region_error = Some(message);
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
                if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
                    self.region_error = Some(
                        "Built-in preset widgets cannot be deleted here; turn them off in the \
                         projector editor instead."
                            .into(),
                    );
                    return Task::none();
                }
                self.region_error = None;
                self.delete_custom_widget(&name);
                if self.preview_selected.as_deref() == Some(name.as_str()) {
                    self.preview_selected = None;
                }
                match self.region_widget_choices().into_iter().next() {
                    Some(next) => self.load_region_form(data, monitors, &next),
                    None => {
                        self.region_widget.clear();
                        self.region_form = RegionForm::default();
                    }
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
            Message::RegionCursor(value) => {
                self.region_error = None;
                self.region_form.cursor = value;
                Task::none()
            }
            Message::RegionOverlayWidth(value) => {
                self.region_error = None;
                self.region_form.overlay_width = value;
                Task::none()
            }
            Message::RegionSourceAnchor(value) => {
                self.region_error = None;
                self.region_form.source_anchor = value;
                self.region_form.mapping = value.mapping();
                Task::none()
            }
            Message::RegionAllModes(value) => {
                self.region_error = None;
                self.region_all_modes = value;
                Task::none()
            }
            Message::RegionDrag { src } => {
                self.region_error = None;
                self.region_form.src = rect_text(Some(src));
                Task::none()
            }
            Message::RegionView { zoom, pan } => {
                self.region_zoom = zoom;
                self.region_pan = pan;
                Task::none()
            }
            Message::RegionKey(event) => self.region_key(event, data, monitors),
            Message::Revert => {
                self.revert_to_persisted(data);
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
        let zoom = self.region_zoom;
        let pan = Point::new(self.region_pan[0], self.region_pan[1]);
        // The screenshot lives in its own layer below the overlay: Iced draws a
        // canvas image above its own shapes, so guides and the selection must be
        // a second canvas to appear on top of the reference.
        let image_layer = RegionImage {
            reference,
            image: reference_image.clone(),
            zoom,
            pan,
        };
        let editor = RegionEditor {
            reference,
            src: src_f,
            label: format!("{}×{}", src[2], src[3]),
            guides,
            zoom,
            pan,
        };
        let preview = RegionPreview {
            reference,
            src: src_f,
            image: reference_image,
        };

        let panel_width = 340.0;
        let padding = 18.0;
        let gap = 16.0;
        // The scrolling body gets whatever is left after the window padding,
        // the two header lines, the pinned footer and the column gaps. Deriving
        // the canvas height from that (instead of one fixed `height - 280`)
        // keeps the canvas sized to the real free space.
        let chrome = padding * 2.0 + (26.0 + 14.0) + 34.0 + 12.0 * 3.0;
        let available_width = (window.width - panel_width - gap - padding * 4.0).max(280.0);
        let body_height = (window.height - chrome).max(220.0);
        let fitted = projector_editor::canvas_size(reference, (available_width, body_height), 1.0);
        let reference_canvas = container(Stack::with_children([
            canvas(image_layer)
                .width(Length::Fixed(fitted.width))
                .height(Length::Fixed(fitted.height))
                .into(),
            canvas(editor)
                .width(Length::Fixed(fitted.width))
                .height(Length::Fixed(fitted.height))
                .into(),
        ]))
        .width(Length::Fill)
        .align_x(Alignment::Center);
        let preview = container(
            canvas(preview)
                .width(Length::Fixed(220.0))
                .height(Length::Fixed(140.0)),
        )
        .padding(6)
        .style(style::inset);

        let names = self.region_widget_choices();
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

        let name_field: Element<'_, Message> = if self.region_form.new || is_custom {
            column![
                t_muted("Widget name"),
                text_input("Unique name (not a built-in)", &self.region_form.name)
                    .on_input(Message::RegionName),
                t_muted("Renaming updates the widget list too.").size(11),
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
                t_muted("Built-in widgets keep their name.").size(11),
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

        let mut widget_actions = row![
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
        .spacing(8);
        // Only custom widgets can be removed here; the preset/built-in
        // widgets stay part of the mode and are toggled in the projector
        // editor instead.
        if !self.region_form.new && is_custom {
            widget_actions = widget_actions.push(
                column![
                    t_muted(" "),
                    delete_button(
                        "Remove this widget from the mode.",
                        Message::RegionDelete(self.region_widget.clone()),
                    ),
                ]
                .spacing(4),
            );
        }

        let mut right = column![
            widget_actions,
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
            row![
                column![
                    t_muted("Pointer"),
                    pick_list(
                        CursorChoice::ALL,
                        Some(self.region_form.cursor),
                        Message::RegionCursor,
                    )
                    .width(Length::Fill)
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                column![
                    t_muted("EyeZoom columns (optional)"),
                    text_input("12", &self.region_form.overlay_width)
                        .on_input(Message::RegionOverlayWidth),
                ]
                .spacing(4),
            ]
            .spacing(8),
            t_muted(format!(
                "Placed output: {target}. Size wins over zoom; leave it empty to use the zoom."
            ))
            .size(11),
            tip(
                checkbox(self.region_all_modes)
                    .label("Apply to all modes")
                    .on_toggle(Message::RegionAllModes),
                "Map this reference selection into every mode that shows the widget. Each mode \
                 computes its own source rect; modes without the widget, or where the region is \
                 not visible, are skipped.",
            ),
            text("Raw output preview").size(13),
            preview,
            text("Custom widgets").size(15),
            custom_list,
            if is_custom {
                t_muted(
                    "Renaming, crop, placement, pointer and EyeZoom columns are edited here, \
                     then Apply. Delete or Duplicate from the list.",
                )
                .size(11)
            } else {
                t_muted(
                    "Custom widgets are fully edited here: name, crop, placement, pointer and \
                     EyeZoom columns.",
                )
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
                "Apply writes to the mode draft (or every mode when the box is ticked); Save \
                 writes the profile.",
            )
            .size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                text("Region picker").size(20),
                t_muted(format!("Mode: {}", self.mode)).size(11),
                // The body scrolls when the fields are taller than the window,
                // so the Apply/Cancel footer below it always stays reachable.
                scrollable(row![left, right].spacing(gap)).height(Length::Fill),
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
        // Virtual-output guidance that used to live in the tab's widget card.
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
            "On: the game moves to a headless output exactly the mode size, so the projector can \
             show the whole window (F3 HUD above and below)."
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
            tip(
                checkbox(virtual_output)
                    .label("Run on a virtual output")
                    .on_toggle(Message::ModeVirtualOutput),
                virtual_note,
            ),
            t_muted(inheritance).size(11),
            t_muted(format!(
                "Mode size: {mode_size}. The size itself is edited on the Modes tab."
            ))
            .size(11),
        ]
        .spacing(8)
        .width(Length::Fixed(panel_width));

        let body = column![
            self.template_card(),
            row![left, right].spacing(gap),
            self.background_field(draft),
            self.detail_card(),
            t_muted(
                "Edits go into the active mode draft. Done or closing this window keeps them in \
                 the tab; Save writes the profile; Undo changes discards them; Cancel restores \
                 the state from when you opened the editor."
            )
            .size(11),
        ]
        .spacing(14);

        let mut save = button(text("Save projector settings")).style(style::primary_button);
        if self.has_unsaved_changes(data) {
            save = save.on_press(Message::Save);
        }
        let footer = row![
            save,
            self.revert_button(data),
            button(text("Done"))
                .on_press(Message::EditorClose)
                .style(style::secondary_button),
            button(text("Cancel"))
                .on_press(Message::EditorCancel)
                .style(style::danger_button),
            space::horizontal(),
            t_muted(format!("Editing mode: {}", self.mode)).size(11),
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

    /// The `game` pane's pointer setting, shown in the editor because the
    /// region picker blocks `game` (it is centred and not croppable).
    fn game_cursor_choice(&self) -> CursorChoice {
        self.active_draft()
            .and_then(|draft| draft.widgets.iter().find(|widget| widget.name == "game"))
            .map(|widget| CursorChoice::from_option(widget.cursor))
            .unwrap_or(CursorChoice::Auto)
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
        let Some((size, source)) = editor
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| (widget.size, widget.source_size))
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
            // `game` is centred and cannot be edited in the region picker, so
            // its pointer stays an editor-only capture option.
            content = content.push(
                column![
                    t_muted("Pointer in capture"),
                    pick_list(
                        CursorChoice::ALL,
                        Some(self.game_cursor_choice()),
                        Message::GameCursor,
                    )
                    .width(Length::Fill)
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                    t_muted(
                        "The other widgets' pointer and EyeZoom columns are edited in the \
                         region picker."
                    )
                    .size(10),
                ]
                .spacing(4),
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

    pub fn view(
        &self,
        data: &Data,
        _shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
        let mut master = column![row![
            text("Projector").size(18),
            space::horizontal(),
            tip(
                toggler(self.enabled)
                    .label("Show the projector")
                    .on_toggle(Message::Toggle),
                "Draw the game window's widgets on a second monitor. Off keeps every mode setup \
                 but pauses the editor.",
            ),
        ]
        .spacing(12)
        .align_y(Alignment::Center)]
        .spacing(6);
        if self.toggle_unsaved(data) {
            master =
                master.push(t_warn("Unsaved on/off change - press Save to apply it.").size(11));
        }
        let master_card = card(master);
        let save_row = self.save_footer(data);

        if !self.enabled {
            return column![
                scrollable(
                    column![
                        master_card,
                        card(t_muted(
                            "The projector is off in this profile. Turn it on to edit modes."
                        )),
                    ]
                    .spacing(14)
                )
                .height(Length::Fill),
                save_row
            ]
            .spacing(14)
            .height(Length::Fill)
            .into();
        }

        // The global output and the per-mode picker are small enough to share
        // one row, so the page stops stacking two short cards. The labels keep
        // the global vs. selected-mode distinction explicit.
        let global = column![
            text("Global").size(12).style(style::muted_text),
            self.output_card(monitors),
        ]
        .spacing(8)
        .width(Length::Fill);
        let selected = column![
            text("Selected mode").size(12).style(style::muted_text),
            self.mode_picker_card(),
        ]
        .spacing(8)
        .width(Length::Fill);
        let pair = row![global, selected].spacing(14);

        let page = column![master_card, pair, self.editor_card()].spacing(14);
        let content = scrollable(page).height(Length::Fill).width(Length::Fill);
        column![content, save_row]
            .spacing(14)
            .height(Length::Fill)
            .into()
    }

    /// The revert action shared by the tab footer and the editor footer. It is
    /// disabled while the page is clean, mirroring the Save button.
    fn revert_button(&self, data: &Data) -> Element<'_, Message> {
        let mut revert = button(text("Undo changes")).style(style::secondary_button);
        if self.has_unsaved_changes(data) {
            revert = revert.on_press(Message::Revert);
        }
        tip(
            revert,
            "Discard the unsaved global and per-mode edits, returning to the saved profile. \
             Nothing is written and the editor stays open.",
        )
    }

    /// Pinned footer save action. It is disabled while nothing has changed, so
    /// the button state itself says whether there is anything to save.
    fn save_footer(&self, data: &Data) -> Element<'_, Message> {
        let dirty = self.has_unsaved_changes(data);
        let mut save = button(text("Save projector settings")).style(style::primary_button);
        if dirty {
            save = save.on_press(Message::Save);
        }
        row![
            tip(
                save,
                "Write the global monitor/FPS and every changed mode setup to the profile.",
            ),
            self.revert_button(data),
            if dirty {
                t_warn("Unsaved changes").size(11)
            } else {
                t_muted("No unsaved changes").size(11)
            },
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    }

    /// The mode picker, promoted to a context header: "Editing mode: <name>".
    /// Every card below this one edits this mode.
    fn mode_picker_card(&self) -> Element<'_, Message> {
        if self.mode_drafts.is_empty() {
            return card(
                column![
                    text("Editing mode").size(15),
                    t_muted("No modes configured yet. Add one on the Modes tab."),
                ]
                .spacing(8),
            );
        }
        let modes: Vec<String> = self.mode_drafts.keys().cloned().collect();
        let mut content = column![
            text("Editing mode").size(15),
            t_muted(
                "The projector editor edits this mode: widgets, placement, template, background, \
                 custom widgets and virtual output. Output is global.",
            )
            .size(12),
            pick_list(modes, Some(self.mode.clone()), Message::ModeSelected)
                .width(Length::Fill)
                .style(style::dropdown)
                .menu_style(style::dropdown_menu),
        ]
        .spacing(8);
        if let Some(draft) = self.active_draft() {
            if draft.dirty {
                content = content.push(t_warn("Unsaved changes for this mode.").size(11));
            }
        }
        card(content)
    }

    /// Built-in templates as "start from a template", shown in the editor
    /// next to the widget/placement controls. The active template is
    /// highlighted; "Duplicate as custom" detaches the draft so it can be
    /// edited as a custom layout.
    fn template_card(&self) -> Element<'_, Message> {
        let Some(draft) = self.active_draft() else {
            return card(text("Start from a template").size(15));
        };
        let matches = preset_matches(draft, self.effective_virtual(draft));
        let mut presets = row![].spacing(8).align_y(Alignment::Center);
        for preset in &PROJECTOR_PRESETS {
            let active = matches == Some(preset.name);
            let style_fn = if active {
                style::tab_active
            } else {
                style::secondary_button
            };
            presets = presets.push(tip(
                button(text(preset.name))
                    .on_press(Message::PresetSelected(preset.name.to_string()))
                    .style(style_fn),
                "Replace this mode's widget selection, layout and virtual output with this \
                 read-only template. Saved modes change only when you press Save.",
            ));
        }
        let state = template_state(draft, self.effective_virtual(draft));
        let action: Element<'_, Message> = if draft.base_preset.is_some() {
            tip(
                button(text("Duplicate as custom"))
                    .on_press(Message::DuplicateAsCustom)
                    .style(style::secondary_button),
                "Keep the current setup but edit it freely as a custom layout. The built-in \
                 templates are never modified.",
            )
        } else {
            t_muted("Custom layout").size(11).into()
        };
        card(
            column![
                tip(
                    text("Start from a template").size(15),
                    "Read-only starting points. Picking one replaces this mode's widgets, layout \
                     and virtual output in the draft; saved modes and the templates themselves \
                     only change when you press Save.",
                ),
                presets,
                row![
                    t_muted("Current:").size(12),
                    text(state).size(12),
                    space::horizontal(),
                    action,
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        )
    }

    fn output_card(&self, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let monitor_options = self.monitor_options(monitors);
        card(
            column![
                row![
                    text("Output").size(15),
                    t_muted("Global for this profile").size(11),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                t_muted("Applies to every mode, not just the selected one.").size(11),
                row![
                    column![
                        t_muted("Monitor"),
                        tip(
                            pick_list(
                                monitor_options,
                                Some(self.monitor.clone()),
                                Message::Monitor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                            "\"game\" follows the Monitors tab, then the game's physical monitor. \
                             \"other\" is the first enabled non-headless output that is not the \
                             game monitor. A name or index pins one output; headless is never used.",
                        ),
                    ]
                    .spacing(4),
                    column![
                        t_muted("FPS cap"),
                        tip(
                            text_input("uncapped", &self.fps).on_input(Message::Fps),
                            "Leave empty for uncapped (damage-driven).",
                        ),
                    ]
                    .spacing(4),
                ]
                .spacing(10),
            ]
            .spacing(8),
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

    fn apply_preview_resize(
        &mut self,
        data: &mut Data,
        monitors: &[MonitorInfo],
        name: &str,
        size: [u32; 2],
        placement: Option<(ProjectorAnchor, [i32; 2])>,
    ) {
        if name == "game" {
            return;
        }
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                widget.size = Some(size);
                // An explicit size replaces the integer zoom.
                widget.zoom = None;
                if let Some((anchor, offset)) = placement {
                    widget.anchor = Some(anchor);
                    widget.offset = Some(offset);
                }
            }
        });
        if self.detail_widget == name {
            self.load_detail_form();
        }
        self.refresh_editor_size_fields(data, monitors);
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
            // Only `game` is fixed: it is centred from the mode geometry.
            // Every other widget, EyeZoom included, can be moved and resized;
            // a resize is stored as an explicit output `size`, which the core
            // honours over the computed panel.
            let is_game = name == "game";
            boxes.push(WidgetBox {
                name,
                dst,
                size: target_size,
                source_size,
                anchor,
                movable: !is_game,
                resizable: !is_game,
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
        let Some(current_size) = self
            .preview_editor(data, monitors)
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| widget.size)
        else {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.editor",
                "That widget is not part of the selected mode.",
            );
        };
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
            let mut copy = original;
            copy.name = copy_name.clone();
            draft.custom.push(copy);
            if let Some(mut widget) = draft
                .widgets
                .iter()
                .find(|widget| widget.name == name)
                .cloned()
            {
                widget.name = copy_name.clone();
                draft.widgets.push(widget);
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
        card(
            column![
                text("Placement editors").size(15),
                t_muted(
                    "Open a separate window to place, resize and crop the selected mode's widgets."
                )
                .size(11),
                row![
                    text("Projector editor").size(13),
                    space::horizontal(),
                    tip(
                        button(text("Open"))
                            .on_press(Message::EditorOpen)
                            .style(style::primary_button),
                        "Preview, place and resize this mode's widgets on the projector.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                row![
                    text("Region picker").size(13),
                    space::horizontal(),
                    tip(
                        button(text("Open"))
                            .on_press(Message::RegionOpen)
                            .style(style::secondary_button),
                        "Pick a widget's source crop on the session reference and edit its \
                         placement, including custom widgets.",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        )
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

    fn detail_card(&self) -> Element<'_, Message> {
        let Some(draft) = self.active_draft() else {
            return card(text("Widget details").size(17));
        };
        let available = draft.widget_names();
        if available.is_empty() {
            return card(
                column![
                    text("Widget details").size(17),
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
                text("Widget details").size(17),
                t_muted(
                    "Exact per-widget fields for the selected mode: source crop, placement and \
                     zoom. Drag in the preview for the common anchor/offset edits. The pointer \
                     and EyeZoom columns are edited in the region picker.",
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
                ]
                .spacing(10),
                row![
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
        template_state(draft, self.effective_virtual(draft))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyprmcsr_core::config::{ModeConfig, ModeSwitch};

    #[test]
    fn the_reference_handle_is_stable_across_calls() {
        // A fresh `Handle::from_bytes` per view build changes the id and makes
        // Iced re-upload the texture every render (the 2 s flicker). The cached
        // handle must keep one id.
        assert_eq!(reference_handle().id(), reference_handle().id());
    }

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
            reference: None,
            reference_mapping: None,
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

    fn named_key(named: keyboard::key::Named) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(named),
            modified_key: keyboard::Key::Named(named),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        }
    }

    fn save(tab: &mut Tab, data: &mut Data) -> Shared {
        let mut shared = Shared::default();
        let _ = update(tab, Message::Save, data, &mut shared);
        shared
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
    fn saving_a_background_only_mode_writes_the_background_and_no_widgets() {
        let mut data = data_with(profile_with_modes(&[(
            "tall",
            ModeConfig {
                size: Some("350x750".into()),
                projector: Some(ModeProjector::default()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let _ = update(
            &mut tab,
            Message::Background("/home/player/bg.png".into()),
            &mut data,
            &mut Shared::default(),
        );
        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());

        let profile = data.config.as_ref().unwrap();
        let setup = profile.mode_switch.modes["tall"]
            .projector
            .as_ref()
            .expect("background-only setup saved");
        assert!(setup.widgets.is_empty());
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert!(profile.wants_projector());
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
    fn the_save_button_is_disabled_until_something_changes() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(!tab.has_unsaved_changes(&data));

        // A global output change counts, and typing the persisted default back
        // clears it again.
        let _ = update(
            &mut tab,
            Message::Monitor("DP-3".into()),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.has_unsaved_changes(&data));
        let _ = update(
            &mut tab,
            Message::Monitor("game".into()),
            &mut data,
            &mut Shared::default(),
        );
        assert!(!tab.has_unsaved_changes(&data));

        let _ = update(
            &mut tab,
            Message::Fps("144".into()),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.has_unsaved_changes(&data));
        let _ = update(
            &mut tab,
            Message::Fps(String::new()),
            &mut data,
            &mut Shared::default(),
        );
        assert!(!tab.has_unsaved_changes(&data));

        // A per-mode edit and the global on/off toggle both count.
        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.has_unsaved_changes(&data));
        let _ = update(
            &mut tab,
            Message::Toggle(false),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.has_unsaved_changes(&data));
    }

    #[test]
    fn undo_changes_clears_the_unsaved_state() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(!tab.has_unsaved_changes(&data));

        // A per-mode edit and a global output change both count.
        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut Shared::default(),
        );
        let _ = update(
            &mut tab,
            Message::Monitor("DP-3".into()),
            &mut data,
            &mut Shared::default(),
        );
        assert!(tab.has_unsaved_changes(&data));

        let _ = update(&mut tab, Message::Revert, &mut data, &mut Shared::default());

        assert!(!tab.has_unsaved_changes(&data));
        let persisted = &data.config.as_ref().unwrap().mode_switch.modes["boat"];
        let setup = persisted.projector.as_ref().unwrap();
        let draft = &tab.mode_drafts["boat"];
        assert_eq!(draft.widgets, setup.widgets);
        assert_eq!(draft.custom, setup.custom);
        assert_eq!(
            draft.background,
            setup.background.clone().unwrap_or_default()
        );
        assert_eq!(draft.layout, persisted.projector_layout.unwrap_or_default());
        assert_eq!(draft.virtual_output, persisted.virtual_output);
        assert!(!draft.dirty);
        assert_eq!(tab.monitor, "game");
        assert_eq!(tab.fps, "");
        assert!(tab.enabled);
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
    fn the_global_switch_gates_the_previewed_virtual_output() {
        let data_profile = Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([(
                    "boat".to_string(),
                    ModeConfig {
                        size: Some("384x16384".into()),
                        virtual_output: Some(true),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        let mut data = data_with(data_profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(tab.effective_virtual(&tab.mode_drafts["boat"]));

        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::Toggle(false), &mut data, &mut shared);
        assert!(!tab.effective_virtual(&tab.mode_drafts["boat"]));
        // The draft's raw value survives toggling the global switch off.
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(true));

        let _ = update(&mut tab, Message::Toggle(true), &mut data, &mut shared);
        assert!(tab.effective_virtual(&tab.mode_drafts["boat"]));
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
    fn the_same_template_yields_identical_widgets_from_different_drafts() {
        let mode_a = ModeConfig {
            projector: Some(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "pie".into(),
                        src: Some([1, 2, 3, 4]),
                        anchor: Some(ProjectorAnchor::TopLeft),
                        offset: Some([7, 8]),
                        zoom: Some([9, 9]),
                        size: Some([900, 300]),
                        ..ProjectorWidget::default()
                    },
                    ProjectorWidget {
                        name: "game".into(),
                        offset: Some([50, 60]),
                        ..ProjectorWidget::default()
                    },
                ],
                custom: vec![custom_widget("tower")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mode_b = ModeConfig {
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "eyeZoom".into(),
                    src: Some([10, 20, 30, 40]),
                    size: Some([111, 222]),
                    ..ProjectorWidget::default()
                }],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("a", mode_a), ("b", mode_b)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PresetSelected("Default".into()),
            &mut data,
            &mut shared,
        );
        let a_widgets = tab.mode_drafts["a"].widgets.clone();
        let _ = update(
            &mut tab,
            Message::ModeSelected("b".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::PresetSelected("Default".into()),
            &mut data,
            &mut shared,
        );
        let b_widgets = tab.mode_drafts["b"].widgets.clone();

        assert_eq!(a_widgets, b_widgets);
        // A stale size/src/zoom/anchor/offset override must not survive.
        for widget in &a_widgets {
            assert_eq!(widget.size, None, "{}", widget.name);
            assert_eq!(widget.zoom, None, "{}", widget.name);
            assert_eq!(widget.src, None, "{}", widget.name);
            assert_eq!(widget.anchor, None, "{}", widget.name);
            assert_eq!(widget.offset, None, "{}", widget.name);
        }
        let expected: Vec<ProjectorWidget> = PROJECTOR_PRESETS
            .iter()
            .find(|preset| preset.name == "Default")
            .unwrap()
            .widgets
            .iter()
            .map(|name| super::widget(name))
            .collect();
        assert_eq!(a_widgets, expected);
    }

    #[test]
    fn selecting_a_template_refreshes_the_preview_widget_list() {
        let mut data = data_with(profile_with_modes(&[("flat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        // The mode starts with only the custom "clock" widget.
        assert_eq!(tab.preview_names(), ["clock"]);

        let _ = update(
            &mut tab,
            Message::PresetSelected("Compact".into()),
            &mut data,
            &mut shared,
        );

        assert_eq!(tab.preview_names(), ["eCounter", "pie", "piePercent"]);
        let editor = tab.preview_editor(&data, &[]);
        // The preview is the core placement: a widget is either drawn or
        // listed as not placed, but the old "clock" is gone either way.
        let mut shown: Vec<String> = editor
            .widgets
            .iter()
            .map(|box_| box_.name.clone())
            .collect();
        shown.extend(editor.not_placed.iter().cloned());
        assert!(shown.iter().any(|name| name == "pie"), "{shown:?}");
        assert!(!shown.iter().any(|name| name == "clock"), "{shown:?}");
        assert!(
            !tab.mode_drafts["flat"]
                .widgets
                .iter()
                .any(|w| w.name == "clock")
        );
    }

    #[test]
    fn duplicate_as_custom_detaches_the_template_and_saves_an_explicit_entry() {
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
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["boat"]),
            "Template: Boat Eye"
        );

        let _ = update(&mut tab, Message::DuplicateAsCustom, &mut data, &mut shared);
        // Detaching is a draft edit, not a save.
        assert!(!shared.busy);
        assert!(tab.mode_drafts["boat"].dirty);
        assert_eq!(tab.mode_card_state(&tab.mode_drafts["boat"]), "Custom");

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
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
    fn a_profile_reload_keeps_an_open_editor_alive() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::DetailSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        tab.preview_zoom = 1.5;
        assert!(tab.is_editor_open());

        // A Save reloads the profile and re-syncs the tab. The editor window is
        // still on screen, so it must keep its content instead of collapsing to
        // the "closed" placeholder.
        tab.sync(&data.config);

        assert!(tab.is_editor_open());
        assert_eq!(tab.detail_widget, "pie");
        assert!((tab.preview_zoom - 1.5).abs() < f32::EPSILON);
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
    fn placing_resize_pins_the_anchor_and_offset() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewResizePlaced {
                name: "pie".into(),
                size: [400, 400],
                anchor: ProjectorAnchor::TopLeft,
                offset: [12, 34],
            },
            &mut data,
            &mut shared,
        );
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert_eq!(pie.size, Some([400, 400]));
        assert_eq!(pie.zoom, None);
        assert_eq!(pie.anchor, Some(ProjectorAnchor::TopLeft));
        assert_eq!(pie.offset, Some([12, 34]));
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
        // The computed panel can be moved and resized; without an explicit
        // size/zoom override it keeps its computed size.
        assert!(eye.movable);
        assert!(eye.resizable);
    }

    #[test]
    fn eye_zoom_can_be_resized_up_and_down() {
        let mut data = data_with(profile_with_modes(&[(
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
        let mut shared = Shared::default();

        let before = tab.preview_editor(&data, &[]);
        let eye = before
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.size, [616.0, 810.0]);
        assert!(eye.resizable);

        let _ = update(
            &mut tab,
            Message::DetailSelect("eyeZoom".into()),
            &mut data,
            &mut shared,
        );
        // Grow: the typed 2x size is stored as explicit output pixels and the
        // core places the panel at that size.
        let _ = update(
            &mut tab,
            Message::EditorWidth("1232".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("1620".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let larger = widget(&tab.mode_drafts["boat"], "eyeZoom");
        assert_eq!(larger.size, Some([1232, 1620]));
        assert_eq!(larger.zoom, None);

        // Shrink again in one step; the preview follows the explicit size.
        let _ = update(
            &mut tab,
            Message::EditorWidth("308".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("405".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let smaller = widget(&tab.mode_drafts["boat"], "eyeZoom");
        assert_eq!(smaller.size, Some([308, 405]));
        let placed = tab.preview_editor(&data, &[]);
        let eye = placed
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.size, [308.0, 405.0]);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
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
            reference: None,
            reference_mapping: None,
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

        // Custom widgets are duplicated from the region picker now.
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionDuplicate("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionDuplicate("clock".into()),
            &mut data,
            &mut shared,
        );

        let names: Vec<String> = tab.mode_drafts["boat"]
            .custom
            .iter()
            .map(|custom| custom.name.clone())
            .collect();
        assert_eq!(names, ["clock", "clock-copy", "clock-copy2"]);
        // The original "clock" is unchecked, so its copies stay unchecked too.
        assert!(
            tab.mode_drafts["boat"]
                .widgets
                .iter()
                .all(|widget| widget.name != "clock-copy")
        );
        assert_eq!(
            tab.mode_drafts["boat"]
                .custom
                .iter()
                .find(|custom| custom.name == "clock-copy")
                .unwrap()
                .src,
            [0, 0, 50, 20]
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
            // Boat-Eye is normally captured on a virtual output, so the whole
            // tall framebuffer is capturable.
            virtual_output: Some(true),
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
    fn the_region_picker_opens_from_the_tab_and_not_inside_the_editor() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        // Opening the editor does not open the region picker; the picker keeps
        // its own entry in the tab's placement-editors card.
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        assert!(tab.is_editor_open());
        assert!(!tab.is_region_picker_open());

        let _ = update(&mut tab, Message::EditorClose, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
    }

    #[test]
    fn applying_a_region_to_all_modes_maps_each_mode_individually() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", tall_region_mode()),
            ("flat", region_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        // BTreeMap order makes "boat" the active mode; both modes show clock.
        assert_eq!(tab.mode, "boat");

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionAllModes(true),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionSrc("100, 100, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        // The tall mode adds its band offset; the flat mode keeps the pixels.
        let boat = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(boat.src, Some([100, 7_752, 40, 40]));
        let flat = tab.mode_drafts["flat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(flat.src, Some([100, 100, 40, 40]));
        assert!(tab.mode_drafts["boat"].dirty);
        assert!(tab.mode_drafts["flat"].dirty);
    }

    #[test]
    fn applying_a_region_to_all_modes_skips_modes_that_cannot_show_it() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", tall_region_mode()),
            ("flat", region_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionAllModes(true),
            &mut data,
            &mut shared,
        );
        // y = 1500 is inside the tall window but below the 1080p flat window.
        let _ = update(
            &mut tab,
            Message::RegionSrc("100, 1500, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());

        let boat = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(boat.src, Some([100, 9_152, 40, 40]));
        // The flat mode cannot show that region, so its crop is untouched.
        let flat = tab.mode_drafts["flat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(flat.src, Some([0, 0, 50, 20]));
        assert!(!tab.mode_drafts["flat"].dirty);
        assert!(
            shared.notice_text().contains("skipped"),
            "{}",
            shared.notice_text()
        );
    }

    #[test]
    fn applying_a_new_custom_widget_to_all_modes_creates_it_everywhere() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", tall_region_mode()),
            ("flat", region_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionAllModes(true),
            &mut data,
            &mut shared,
        );
        for message in [
            Message::RegionName("tower".into()),
            Message::RegionSrc("100, 100, 40, 40".into()),
            Message::RegionAnchor(AnchorChoice::TopLeft),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        assert_eq!(
            tab.mode_drafts["boat"]
                .custom
                .iter()
                .find(|custom| custom.name == "tower")
                .unwrap()
                .src,
            [100, 7_752, 40, 40]
        );
        assert_eq!(
            tab.mode_drafts["flat"]
                .custom
                .iter()
                .find(|custom| custom.name == "tower")
                .unwrap()
                .src,
            [100, 100, 40, 40]
        );
        for mode in ["boat", "flat"] {
            assert!(
                tab.mode_drafts[mode]
                    .widgets
                    .iter()
                    .all(|widget| widget.name != "tower"),
                "{mode} must keep the new custom widget unchecked"
            );
        }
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
            (
                projector::ReferenceFrame::WIDTH,
                projector::ReferenceFrame::HEIGHT,
                projector::ReferenceFrame::GUI_SCALE,
            )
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
        assert_eq!(
            (width, height),
            (
                projector::ReferenceFrame::WIDTH,
                projector::ReferenceFrame::HEIGHT
            )
        );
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
    fn escape_key_cancels_and_closes_the_region_picker() {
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
        let _ = update(
            &mut tab,
            Message::RegionKey(named_key(keyboard::key::Named::Escape)),
            &mut data,
            &mut shared,
        );

        assert!(!tab.is_region_picker_open());
        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|w| w.name == "clock")
            .unwrap();
        assert_eq!(widget.src, Some([0, 0, 50, 20]));
    }

    #[test]
    fn enter_key_applies_and_closes_the_region_picker() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSrc("10, 20, 30, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionKey(named_key(keyboard::key::Named::Enter)),
            &mut data,
            &mut shared,
        );

        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|w| w.name == "clock")
            .unwrap();
        assert_eq!(widget.src, Some([10, 20, 30, 40]));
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
        assert!(
            draft.widgets.iter().all(|w| w.name != "tower"),
            "a new custom widget starts unchecked"
        );
    }

    #[test]
    fn a_new_custom_widget_is_unchecked_until_enabled_then_joins_the_auto_layout() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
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
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        for message in [
            Message::RegionName("tower".into()),
            Message::RegionSrc("10, 20, 30, 40".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let draft = &tab.mode_drafts["boat"];
        assert!(draft.custom.iter().any(|custom| custom.name == "tower"));
        assert!(
            draft.widgets.iter().all(|widget| widget.name != "tower"),
            "the new custom widget starts unchecked"
        );
        assert!(!tab.preview_names().contains(&"tower".to_string()));

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "tower".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        let draft = &tab.mode_drafts["boat"];
        let tower = draft
            .widgets
            .iter()
            .find(|widget| widget.name == "tower")
            .expect("enabled custom widget");
        assert_eq!(tower.anchor, None);
        assert_eq!(tower.offset, None);

        let editor = tab.preview_editor(&data, &[]);
        let shown = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "tower")
            .expect("the core places the auto-layout custom widget");
        let centred_x = (editor.monitor.0 - shown.size[0]) / 2.0;
        assert!(
            (shown.dst[0] - centred_x).abs() > 1.0,
            "an enabled custom widget joins the automatic layout, not the centre: {shown:?}"
        );

        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "tower".into(),
                anchor: ProjectorAnchor::BottomRight,
                offset: [10, 20],
                zoom: None,
            },
            &mut data,
            &mut shared,
        );
        let draft = &tab.mode_drafts["boat"];
        let tower = draft
            .widgets
            .iter()
            .find(|widget| widget.name == "tower")
            .expect("enabled custom widget");
        assert_eq!(tower.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(tower.offset, Some([10, 20]));
    }

    #[test]
    fn the_reference_guides_stay_on_the_canvas_for_a_1080p_mode() {
        // Regression guard for issue #151: the computed guides must land inside
        // the reference frame, otherwise the canvas shows a selection but none
        // of the widget outlines.
        let widgets = hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
            .iter()
            .map(|name| ProjectorWidget {
                name: (*name).to_string(),
                ..ProjectorWidget::default()
            })
            .collect();
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets,
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let data = data_with(profile_with_modes(&[("m", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let guides = tab.reference_guides(&data, &[], "pie");
        assert!(!guides.is_empty(), "no guides were computed");
        for guide in &guides {
            let [x, y, w, h] = guide.rect;
            assert!(
                x >= 0.0 && y >= 0.0,
                "{} starts off-canvas: {guide:?}",
                guide.name
            );
            assert!(
                x + w <= 1920.0 + 0.5 && y + h <= 1080.0 + 0.5,
                "{} ends off-canvas: {guide:?}",
                guide.name
            );
        }
    }

    #[test]
    fn the_region_picker_edits_the_pointer_and_eyezoom_columns() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        for message in [
            Message::RegionCursor(CursorChoice::Include),
            Message::RegionOverlayWidth("6".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let widget = draft.widgets.iter().find(|w| w.name == "clock").unwrap();
        assert_eq!(widget.cursor, Some(true));
        assert_eq!(widget.overlay_width, Some(6));
        let custom = draft.custom.iter().find(|c| c.name == "clock").unwrap();
        assert_eq!(custom.cursor, Some(true));
        assert_eq!(custom.overlay_width, Some(6));
    }

    #[test]
    fn renaming_a_custom_widget_updates_the_custom_and_widget_lists() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionWidgetSelected("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionName("stopwatch".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        assert!(draft.custom.iter().any(|c| c.name == "stopwatch"));
        assert!(!draft.custom.iter().any(|c| c.name == "clock"));
        assert!(draft.widgets.iter().any(|w| w.name == "stopwatch"));
        assert!(!draft.widgets.iter().any(|w| w.name == "clock"));
        // The selection follows the renamed widget.
        assert_eq!(tab.region_widget, "stopwatch");
        assert_eq!(tab.detail_widget, "stopwatch");
        assert_eq!(tab.preview_selected.as_deref(), Some("stopwatch"));
    }

    #[test]
    fn renaming_a_custom_widget_rejects_a_builtin_or_duplicate_name() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionWidgetSelected("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionName("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        assert!(tab.region_error.is_some());
        // Nothing was renamed or removed.
        assert!(
            tab.mode_drafts["boat"]
                .custom
                .iter()
                .any(|c| c.name == "clock")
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
        let mut mode = sized_mode("384x16384", "eCounter");
        mode.virtual_output = Some(true);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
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
    #[test]
    fn applying_a_region_stores_reference_mapping_and_effective_src() {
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
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let widget = tab.mode_drafts["flat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "clock")
            .unwrap();
        assert_eq!(widget.reference, Some([100, 120, 40, 40]));
        assert_eq!(
            widget.reference_mapping,
            Some(RegionMapping::for_widget("clock"))
        );
        assert_eq!(widget.src, Some([100, 120, 40, 40]));
        let custom = tab.mode_drafts["flat"]
            .custom
            .iter()
            .find(|custom| custom.name == "clock")
            .unwrap();
        assert_eq!(custom.reference, Some([100, 120, 40, 40]));
        assert_eq!(
            custom.reference_mapping,
            Some(RegionMapping::for_widget("clock"))
        );
    }

    #[test]
    fn applying_a_region_to_all_modes_fans_out_the_same_reference() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", tall_region_mode()),
            ("flat", region_mode()),
            ("pie-only", sized_mode("1920x1080", "pie")),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionAllModes(true),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionSrc("100, 200, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(
            shared.notice_text().contains("pie-only (widget not shown)"),
            "{}",
            shared.notice_text()
        );

        let widget = |mode: &str| {
            tab.mode_drafts[mode]
                .widgets
                .iter()
                .find(|widget| widget.name == "clock")
                .unwrap()
                .clone()
        };
        let boat = widget("boat");
        let flat = widget("flat");
        // Same reference and policy, per-mode effective src (boat band offset).
        assert_eq!(boat.reference, Some([100, 200, 40, 40]));
        assert_eq!(flat.reference, Some([100, 200, 40, 40]));
        assert_eq!(boat.reference_mapping, flat.reference_mapping);
        assert_eq!(boat.src, Some([100, 7_852, 40, 40]));
        assert_eq!(flat.src, Some([100, 200, 40, 40]));
        // The skipped mode is untouched.
        assert!(
            tab.mode_drafts["pie-only"]
                .widgets
                .iter()
                .all(|widget| widget.name != "clock")
        );
    }

    #[test]
    fn the_picker_seeds_from_the_stored_reference_not_the_cached_src() {
        let mut data = data_with(profile_with_modes(&[("flat", region_mode())]));
        if let Some(mode) = data
            .config
            .as_mut()
            .and_then(|profile| profile.mode_switch.modes.get_mut("flat"))
        {
            if let Some(setup) = mode.projector.as_mut() {
                let widget = setup
                    .widgets
                    .iter_mut()
                    .find(|widget| widget.name == "clock")
                    .unwrap();
                widget.reference = Some([10, 20, 30, 40]);
                widget.reference_mapping = Some(RegionMapping::for_widget("clock"));
                // A stale cache that must not win.
                widget.src = Some([999, 999, 30, 40]);
            }
        }
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        assert_eq!(tab.region_form.src, "10, 20, 30, 40");
    }
    fn mode_with_hidden_custom() -> ModeConfig {
        ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "pie".into(),
                    ..ProjectorWidget::default()
                }],
                custom: vec![custom_widget("clock")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn the_picker_dropdown_lists_hidden_custom_widgets_too() {
        let mut data = data_with(profile_with_modes(&[("flat", mode_with_hidden_custom())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let choices = tab.region_widget_choices();
        // The shown built-in and the unused custom definition are both listed;
        // the fixed `game` widget is not.
        assert!(choices.contains(&"pie".to_string()), "{choices:?}");
        assert!(choices.contains(&"clock".to_string()), "{choices:?}");
        assert!(!choices.contains(&"game".to_string()), "{choices:?}");

        // A hidden custom definition can be loaded and edited, seeded from its
        // own `src` while it is not in the widget list.
        let _ = update(
            &mut tab,
            Message::RegionWidgetSelected("clock".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.region_widget, "clock");
        assert_eq!(tab.region_form.src, "0, 0, 50, 20");
        assert!(
            tab.mode_drafts["flat"]
                .custom
                .iter()
                .any(|c| c.name == "clock")
        );
    }

    #[test]
    fn a_builtin_preset_widget_cannot_be_deleted_from_the_picker() {
        let mut data = data_with(profile_with_modes(&[(
            "flat",
            sized_mode("1920x1080", "pie"),
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert_eq!(tab.region_widget, "pie");
        let _ = update(
            &mut tab,
            Message::RegionDelete("pie".into()),
            &mut data,
            &mut shared,
        );
        // The built-in stays part of the mode; the picker reports why.
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(tab.region_widget_choices().contains(&"pie".to_string()));
        assert!(
            tab.region_error
                .as_deref()
                .is_some_and(|error| error.contains("cannot be deleted")),
            "{:?}",
            tab.region_error
        );
        assert!(tab.is_region_picker_open());
    }

    #[test]
    fn a_hidden_custom_widget_can_be_deleted_from_the_picker() {
        let mut data = data_with(profile_with_modes(&[("flat", mode_with_hidden_custom())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionDelete("clock".into()),
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["flat"]
                .custom
                .iter()
                .all(|custom| custom.name != "clock")
        );
        // The shown pie widget is untouched.
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.region_widget_choices().contains(&"clock".to_string()));
    }
}
