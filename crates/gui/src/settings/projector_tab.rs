use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use iced::keyboard;
use iced::widget::image::Handle;
use iced::widget::text::Wrapping;
use iced::widget::{
    Stack, button, canvas, checkbox, column, container, pick_list, row, scrollable, slider, space,
    text, text_input, toggler,
};
use iced::{Alignment, Element, Fill, Length, Point, Size, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::data::{ProfileDetail, ProfileEntry};
use crate::icons::Icon;
use crate::notice::{Level, Origin, Place};
use crate::projector_editor::{
    self, FlowCanvasInfo, FlowConflictOverlay, FlowDragPreview, FlowGuidesOverlay, FlowTokenMeta,
    FlowZoneOverlay, ProjectorEditor, SizeAxis, WidgetBox,
};
use crate::region_picker::{Guide, RegionEditor, RegionImage, RegionPreview};
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{
    card, delete_button, duplicate_button, icon_button, t_danger, t_muted, t_warn, tip,
};
use hyprmcsr_core::config::{
    AxisAnchor, AxisScale, CustomWidget, FlowToken, FlowTokenKind, ModeConfig, ModeProjector,
    Monitors, Profile, ProjectorAnchor, ProjectorConfig, ProjectorFlow, ProjectorLayout,
    ProjectorWidget, RegionMapping, effective_virtual_output, normalize_game_widgets,
};
use hyprmcsr_core::projector::{self, ClientOptions, Geometry, SourceAnchor};
use hyprmcsr_core::projector_flow;
use hyprmcsr_core::projector_process::{self, GAME_MONITOR, OTHER_MONITOR};
use hyprmcsr_core::protocol::{MonitorInfo, Request};

/// The one built-in reference capture: a 1920×1080 Minecraft screenshot at GUI
/// scale 3 with the F3 profiler visible. The region picker always draws it as
/// decoration behind the authoritative synthetic guides. Embedded so the
/// binary is self-contained in `.deb`/AppImage builds with no runtime path.
/// The frame's width, height and scale come from
/// [`projector::ReferenceFrame`].
const REFERENCE_PNG: &[u8] = include_bytes!("../../assets/reference_1080p.png");

/// Iced's default vertical scrollbar is 10 px wide. With `.spacing(...)` the
/// scrollbar is embedded in the layout instead of floating over content, so
/// the available width has to reserve the bar plus its gap to the content.
const SCROLLBAR_WIDTH: f32 = 10.0;
const SCROLLBAR_GAP: f32 = 8.0;
const SCROLLBAR_RESERVED_WIDTH: f32 = SCROLLBAR_WIDTH + SCROLLBAR_GAP;

/// Width left for the reference canvas after the fixed right panel, the row
/// gap, the window padding and the embedded scrollbar reservation.
fn region_available_width(window_width: f32) -> f32 {
    let panel_width = 340.0;
    let padding = 18.0;
    let gap = 16.0;
    (window_width - panel_width - gap - padding * 2.0 - SCROLLBAR_RESERVED_WIDTH).max(280.0)
}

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

const PROJECTOR_PRESETS: [ProjectorPreset; 2] = [
    ProjectorPreset {
        name: "Boat Eye",
        widgets: &["eyeZoom", "pie", "piePercent", "eCounter"],
        layout: ProjectorLayout::Auto,
        virtual_output: true,
    },
    ProjectorPreset {
        name: "Tall",
        widgets: &["eCounter", "pie", "piePercent"],
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
];

fn preset_expected_widgets(preset: &ProjectorPreset) -> Vec<String> {
    preset
        .widgets
        .iter()
        .filter(|name| **name != "game")
        .map(|name| name.to_string())
        .collect()
}

fn preset_matches(draft: &ModeDraft, virtual_output: bool) -> Option<&'static str> {
    PROJECTOR_PRESETS
        .iter()
        .find(|preset| {
            let names = preset_expected_widgets(preset);
            draft
                .widgets
                .iter()
                .filter(|widget| widget.name != "game")
                .map(|widget| widget.name.clone())
                .eq(names)
                && draft.layout == preset.layout
                && virtual_output == preset.virtual_output
        })
        .map(|preset| preset.name)
}

const MANUAL_MODE_KEY: &str = "manualMode";
const MANUAL_ASPECT_LOCK_KEY: &str = "manualAspectLocked";
const MANUAL_ASPECT_RATIO_KEY: &str = "manualAspectRatio";
const PLACEMENT_EXTRA_KEYS: [&str; 2] = [MANUAL_ASPECT_LOCK_KEY, MANUAL_ASPECT_RATIO_KEY];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyTarget {
    AllOther,
    Mode(String),
}

impl std::fmt::Display for CopyTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyTarget::AllOther => f.write_str("All other modes"),
            CopyTarget::Mode(name) => f.write_str(name),
        }
    }
}

fn widget_manual_aspect_locked(widget: &ProjectorWidget) -> bool {
    widget
        .extra
        .get(MANUAL_ASPECT_LOCK_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn widget_manual_aspect_ratio(widget: &ProjectorWidget) -> Option<[f64; 2]> {
    let pair = widget.extra.get(MANUAL_ASPECT_RATIO_KEY)?.as_array()?;
    if pair.len() != 2 {
        return None;
    }
    let width = pair[0].as_f64()?;
    let height = pair[1].as_f64()?;
    (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
        .then_some([width, height])
}

fn store_manual_aspect_ratio(widget: &mut ProjectorWidget, size: [f64; 2]) {
    if !size[0].is_finite() || !size[1].is_finite() || size[0] <= 0.0 || size[1] <= 0.0 {
        return;
    }
    widget.extra.insert(
        MANUAL_ASPECT_RATIO_KEY.to_string(),
        Value::Array(vec![Value::from(size[0]), Value::from(size[1])]),
    );
}

fn aspect_locked_size(ratio: [f64; 2], driver: SizeAxis, value: f64) -> [u32; 2] {
    let ratio_w = ratio[0].max(0.0001);
    let ratio_h = ratio[1].max(0.0001);
    match driver {
        SizeAxis::Width => {
            let max_width = 4096.0_f64.min(4096.0 * ratio_w / ratio_h).max(1.0);
            let width = value.round().clamp(1.0, max_width);
            let height = (width * ratio_h / ratio_w).round().clamp(1.0, 4096.0);
            [width as u32, height as u32]
        }
        SizeAxis::Height => {
            let max_height = 4096.0_f64.min(4096.0 * ratio_h / ratio_w).max(1.0);
            let height = value.round().clamp(1.0, max_height);
            let width = (height * ratio_w / ratio_h).round().clamp(1.0, 4096.0);
            [width as u32, height as u32]
        }
    }
}

fn aspect_locked_driver(current: [f64; 2], entered: [f64; 2]) -> SizeAxis {
    let sx = if current[0] > 0.0 {
        entered[0] / current[0]
    } else {
        1.0
    };
    let sy = if current[1] > 0.0 {
        entered[1] / current[1]
    } else {
        1.0
    };
    if (sx - 1.0).abs() >= (sy - 1.0).abs() {
        SizeAxis::Width
    } else {
        SizeAxis::Height
    }
}

/// Human-readable provenance for a mode: the active template, a custom layout
/// derived from a template, or fully custom. `base_preset` is what the user
/// chose.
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

const BACKGROUND_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

fn has_background_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            BACKGROUND_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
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
    if !has_background_extension(&path) {
        return Some(
            "The background must be a PNG, JPG, WebP or BMP file. The projector will ignore it."
                .to_string(),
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
        if !is_dir && !(path.is_file() && has_background_extension(&path)) {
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

    /// Opens the dialog in `start` filtered to static image formats. `Ok(None)`
    /// is a cancel; `Err` means the helper could not run, so the caller falls
    /// back to the in-app picker.
    fn run(&self, start: &Path) -> Result<Option<PathBuf>, String> {
        let start = start.display().to_string();
        let mut command = std::process::Command::new(&self.program);
        match self.kind {
            FileDialogKind::Kdialog => {
                command
                    .arg("--getopenfilename")
                    .arg(&start)
                    .arg("*.png *.jpg *.jpeg *.webp *.bmp|Images");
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
                    .arg("--file-filter=Images | *.png *.jpg *.jpeg *.webp *.bmp");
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

fn copy_layout_into(source: &ModeDraft, target: &mut ModeDraft, target_virtual_output: bool) {
    let existing_widgets: BTreeMap<String, ProjectorWidget> = target
        .widgets
        .iter()
        .cloned()
        .map(|widget| (widget.name.clone(), widget))
        .collect();
    let mut widgets = Vec::with_capacity(source.widgets.len());
    for source_widget in &source.widgets {
        let mut copied = source_widget.clone();
        if let Some(existing) = existing_widgets.get(&source_widget.name) {
            copied.src = existing.src;
            copied.reference = existing.reference;
            copied.reference_mapping = existing.reference_mapping;
            copied.cursor = existing.cursor;
            copied.overlay_width = existing.overlay_width;
            let mut extra = existing.extra.clone();
            for key in PLACEMENT_EXTRA_KEYS {
                extra.remove(key);
            }
            for key in PLACEMENT_EXTRA_KEYS {
                if let Some(value) = source_widget.extra.get(key) {
                    extra.insert(key.to_string(), value.clone());
                }
            }
            copied.extra = extra;
        } else if !hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&source_widget.name.as_str())
            && target
                .custom
                .iter()
                .any(|custom| custom.name == source_widget.name)
        {
            copied.src = None;
            copied.reference = None;
            copied.reference_mapping = None;
            copied.cursor = None;
            copied.overlay_width = None;
        }
        widgets.push(copied);
    }
    let mut referenced: Vec<String> = source
        .widgets
        .iter()
        .map(|widget| widget.name.clone())
        .collect();
    if let Some(flow) = source.flow.as_ref() {
        for token in flow.zones.values().flatten().flatten() {
            if !referenced.contains(&token.widget) {
                referenced.push(token.widget.clone());
            }
        }
    }
    for source_custom in &source.custom {
        if !referenced.contains(&source_custom.name) {
            continue;
        }
        if let Some(existing) = target
            .custom
            .iter_mut()
            .find(|custom| custom.name == source_custom.name)
        {
            existing.anchor = source_custom.anchor;
            existing.offset = source_custom.offset;
            existing.zoom = source_custom.zoom;
        } else {
            target.custom.push(source_custom.clone());
        }
    }
    normalize_game_widgets(&mut widgets, target_virtual_output);
    target.widgets = widgets;
    target.layout = source.layout;
    target.manual = source.manual;
    if source.manual {
        target
            .extra
            .insert(MANUAL_MODE_KEY.to_string(), Value::Bool(true));
        target.flow = None;
    } else {
        target.extra.remove(MANUAL_MODE_KEY);
        target.flow = source.flow.clone();
    }
    target.base_preset = source.base_preset.clone();
}

fn sort_widgets(order: &[String], names: &mut [ProjectorWidget]) {
    names.sort_by_key(|known| {
        order
            .iter()
            .position(|candidate| candidate == &known.name)
            .unwrap_or(usize::MAX)
    });
}

fn flow_zone_order(flow: &ProjectorFlow) -> Vec<String> {
    let mut keys = Vec::new();
    for key in projector_flow::SIDE_ZONE_KEYS
        .into_iter()
        .chain(projector_flow::LEGACY_SIDE_ZONE_KEYS)
        .chain(projector_flow::FIELD_ZONE_KEYS)
    {
        if flow.zones.contains_key(key) && !keys.iter().any(|known| known == key) {
            keys.push(key.to_string());
        }
    }
    for key in flow.zones.keys() {
        if !keys.iter().any(|known| known == key) {
            keys.push(key.clone());
        }
    }
    keys
}

fn flow_has_fields(flow: &ProjectorFlow) -> bool {
    flow.zones
        .keys()
        .any(|zone| projector_flow::FIELD_ZONE_KEYS.contains(&zone.as_str()))
}

fn selected_flow_resize_reset_uid(flow: &ProjectorFlow, selected: Option<&str>) -> Option<String> {
    let selected = selected?;
    flow.zones
        .values()
        .flat_map(|rows| rows.iter().flatten())
        .find(|token| {
            token.kind == FlowTokenKind::Widget && token.widget == selected && token.size.is_some()
        })
        .and_then(|token| token.uid.as_deref())
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
}

fn flow_token_at_mut<'a>(
    flow: &'a mut ProjectorFlow,
    zone: &str,
    row: usize,
    col: usize,
) -> Option<&'a mut FlowToken> {
    flow.zones
        .get_mut(zone)
        .and_then(|rows| rows.get_mut(row))
        .and_then(|tokens| tokens.get_mut(col))
}

fn flow_token_by_uid<'a>(flow: &'a ProjectorFlow, uid: &str) -> Option<&'a FlowToken> {
    let (zone, row, col) = projector_flow::flow_token_location(flow, uid)?;
    flow.zones.get(&zone)?.get(row)?.get(col)
}

fn flow_token_by_uid_mut<'a>(flow: &'a mut ProjectorFlow, uid: &str) -> Option<&'a mut FlowToken> {
    let (zone, row, col) = projector_flow::flow_token_location(flow, uid)?;
    flow_token_at_mut(flow, &zone, row, col)
}

fn pointer_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    (dx * dx + dy * dy).sqrt()
}

fn point_in_rect_padded(rect: [f64; 4], pointer: [f64; 2], pad: f64) -> bool {
    pointer[0] >= rect[0] - pad
        && pointer[0] <= rect[0] + rect[2] + pad
        && pointer[1] >= rect[1] - pad
        && pointer[1] <= rect[1] + rect[3] + pad
}

fn flow_target_zone(target: &projector_flow::FlowDropTarget) -> Option<String> {
    match target {
        projector_flow::FlowDropTarget::NewRow { zone, .. }
        | projector_flow::FlowDropTarget::Dock { zone, .. }
        | projector_flow::FlowDropTarget::Gap { zone, .. } => Some(zone.clone()),
        projector_flow::FlowDropTarget::Swap { .. }
        | projector_flow::FlowDropTarget::NoOp
        | projector_flow::FlowDropTarget::Blocked { .. } => None,
    }
}

fn flow_target_rect(
    layout: &projector_flow::FlowLayout,
    target: &projector_flow::FlowDropTarget,
) -> Option<[f64; 4]> {
    let rect = match target {
        projector_flow::FlowDropTarget::Dock { target_uid, .. }
        | projector_flow::FlowDropTarget::Gap { target_uid, .. }
        | projector_flow::FlowDropTarget::Swap { target_uid } => layout
            .placements
            .iter()
            .find(|placement| {
                !placement.unplaced && placement.uid.as_deref() == Some(target_uid.as_str())
            })
            .map(|placement| placement.rect)?,
        projector_flow::FlowDropTarget::NewRow { zone, .. } => *layout.metrics.zones.get(zone)?,
        projector_flow::FlowDropTarget::NoOp | projector_flow::FlowDropTarget::Blocked { .. } => {
            return None;
        }
    };
    Some([rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64])
}

fn flow_drag_hysteresis_keeps(
    current: &FlowDragHysteresis,
    pointer: [f64; 2],
    raw: &projector_flow::FlowDropTarget,
) -> bool {
    use projector_flow::{FlowDropSide, FlowDropTarget};
    if matches!(
        raw,
        FlowDropTarget::Gap { .. } | FlowDropTarget::Swap { .. } | FlowDropTarget::Blocked { .. }
    ) {
        return false;
    }
    match &current.target {
        FlowDropTarget::Dock {
            target_uid, side, ..
        } => match raw {
            FlowDropTarget::NewRow { .. } => false,
            FlowDropTarget::Dock {
                target_uid: raw_uid,
                side: raw_side,
                ..
            } if raw_uid == target_uid && raw_side != side => {
                let Some(rect) = current.target_rect else {
                    return false;
                };
                let center_x = rect[0] + rect[2] / 2.0;
                let beyond_center = match raw_side {
                    FlowDropSide::Before => pointer[0] < center_x - DRAG_SIDE_DEADBAND,
                    FlowDropSide::After => pointer[0] > center_x + DRAG_SIDE_DEADBAND,
                };
                !beyond_center
            }
            _ => {
                current
                    .target_rect
                    .is_some_and(|rect| point_in_rect_padded(rect, pointer, DRAG_HYSTERESIS_PAD))
                    && pointer_distance(pointer, current.sticky_anchor) <= DRAG_HYSTERESIS_PAD
            }
        },
        _ => false,
    }
}

fn resolve_flow_drag_hysteresis(
    current: Option<&FlowDragHysteresis>,
    uid: &str,
    pointer: [f64; 2],
    raw: projector_flow::FlowDropTarget,
    raw_rect: Option<[f64; 4]>,
    shift: bool,
) -> (FlowDragHysteresis, bool) {
    let fresh = |target: projector_flow::FlowDropTarget, rect: Option<[f64; 4]>| {
        let zone = flow_target_zone(&target);
        (
            FlowDragHysteresis {
                uid: uid.to_string(),
                last_pointer: pointer,
                sticky_anchor: pointer,
                target,
                target_rect: rect,
                zone,
                shift,
            },
            true,
        )
    };
    let Some(current) = current.filter(|current| current.uid == uid && current.shift == shift)
    else {
        return fresh(raw, raw_rect);
    };
    if pointer_distance(pointer, current.last_pointer) <= DRAG_POINTER_DEADBAND {
        let mut next = current.clone();
        next.last_pointer = pointer;
        return (next, false);
    }
    if raw == current.target {
        let mut next = current.clone();
        next.last_pointer = pointer;
        return (next, false);
    }
    if flow_drag_hysteresis_keeps(current, pointer, &raw) {
        let mut next = current.clone();
        next.last_pointer = pointer;
        return (next, false);
    }
    fresh(raw, raw_rect)
}

fn sync_widgets_from_flow(draft: &mut ModeDraft) {
    let Some(flow) = draft.flow.as_ref() else {
        return;
    };
    let old_widgets = draft.widgets.clone();
    let old_by_name: BTreeMap<String, ProjectorWidget> = old_widgets
        .iter()
        .cloned()
        .map(|widget| (widget.name.clone(), widget))
        .collect();
    let mut flow_widget_names = Vec::new();
    let mut token_names = Vec::new();
    for zone in flow_zone_order(flow) {
        let Some(rows) = flow.zones.get(&zone) else {
            continue;
        };
        for row in rows {
            for token in row {
                if !token_names.contains(&token.widget) {
                    token_names.push(token.widget.clone());
                }
                if token.kind == FlowTokenKind::Widget
                    && token.widget != "game"
                    && !flow_widget_names.contains(&token.widget)
                {
                    flow_widget_names.push(token.widget.clone());
                }
            }
        }
    }
    let mut widgets = Vec::new();
    let mut seen = Vec::new();
    if let Some(game) = old_by_name.get("game") {
        seen.push(game.name.clone());
        widgets.push(game.clone());
    }
    for name in flow_widget_names {
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        widgets.push(
            old_by_name
                .get(&name)
                .cloned()
                .unwrap_or_else(|| widget(&name)),
        );
    }
    for existing in &old_widgets {
        let name = &existing.name;
        if seen.contains(name) || token_names.contains(name) {
            continue;
        }
        let is_custom = draft.custom.iter().any(|custom| custom.name == *name);
        if name == "game" || is_custom {
            seen.push(name.clone());
            widgets.push(existing.clone());
        }
    }
    draft.widgets = widgets;
}

fn flow_home_zone(draft: &ModeDraft, name: &str) -> String {
    let fields = draft.layout == ProjectorLayout::AboveBelow
        || draft.flow.as_ref().is_some_and(flow_has_fields);
    if fields {
        return "top-left".to_string();
    }
    projector_flow::auto_side_zone(name)
        .unwrap_or("right-bottom")
        .to_string()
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

fn rename_flow_widget_tokens(flow: &mut ProjectorFlow, old: &str, new: &str) -> bool {
    let mut used: std::collections::BTreeSet<String> = flow
        .zones
        .values()
        .flat_map(|rows| rows.iter())
        .flat_map(|row| row.iter())
        .filter(|token| token.widget != old)
        .filter_map(|token| {
            token
                .uid
                .as_deref()
                .filter(|uid| !uid.is_empty())
                .map(str::to_string)
        })
        .collect();
    let mut changed = false;
    for rows in flow.zones.values_mut() {
        for row in rows.iter_mut() {
            for token in row.iter_mut() {
                if token.widget != old {
                    continue;
                }
                let old_uid = token.uid.clone();
                token.widget = new.to_string();
                if let Some(old_uid) = old_uid {
                    let candidate = if old_uid == old {
                        Some(new.to_string())
                    } else {
                        old_uid
                            .strip_prefix(&format!("{old}-"))
                            .map(|suffix| format!("{new}-{suffix}"))
                    };
                    if let Some(candidate) = candidate {
                        if candidate != token.uid.as_deref().unwrap_or("")
                            && used.contains(&candidate)
                        {
                            token.uid = Some(old_uid);
                        } else {
                            if candidate != old_uid {
                                used.insert(candidate.clone());
                            }
                            token.uid = Some(candidate);
                        }
                    }
                }
                changed = true;
            }
        }
    }
    changed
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

fn uint_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// How a crop selected on the reference frame maps into the current mode's
/// `src`. The reference selection itself is never persisted as screenshot
/// pixels; output placement stays in the projector editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceAnchorChoice {
    /// The same pixel rect in every mode (a hand-picked crop).
    Fixed,
    /// GUI-scaled: the top-left text and counters.
    #[default]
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

/// The region picker's form. It edits a widget's source crop (`src`), its
/// source mapping and its EyeZoom columns and, for a custom widget, its name.
/// Output placement is edited only in the projector editor. Edits only reach
/// the mode draft on Apply.
#[derive(Debug, Clone)]
pub struct RegionForm {
    pub new: bool,
    pub name: String,
    pub src: String,
    /// How the reference-frame selection maps into the mode's `src`. The
    /// dropdown shows the nearest preset; `mapping` is the exact stored policy.
    pub source_anchor: SourceAnchorChoice,
    pub mapping: RegionMapping,
    /// Labelled EyeZoom ruler columns per side (only used by the EyeZoom pane).
    pub overlay_width: String,
}

impl Default for RegionForm {
    fn default() -> Self {
        Self {
            new: false,
            name: String::new(),
            src: String::new(),
            source_anchor: SourceAnchorChoice::Scale,
            mapping: SourceAnchor::Scale.mapping(),
            overlay_width: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModeDraft {
    pub widgets: Vec<ProjectorWidget>,
    pub custom: Vec<CustomWidget>,
    pub background: String,
    pub layout: ProjectorLayout,
    pub flow: Option<ProjectorFlow>,
    pub manual: bool,
    /// `None` inherits `modeSwitch.default.virtualOutput`; `Some` is an
    /// explicit deviation that is written to the mode.
    pub virtual_output: Option<bool>,
    pub base_preset: Option<String>,
    pub dirty: bool,
    pub extra: BTreeMap<String, Value>,
}

impl ModeDraft {
    fn from_mode(mode: &ModeConfig) -> Self {
        let (widgets, custom, background, flow, extra) = match mode.projector.as_ref() {
            Some(setup) => (
                setup.widgets.clone(),
                setup.custom.clone(),
                setup.background.clone().unwrap_or_default(),
                setup.flow.clone(),
                setup.extra.clone(),
            ),
            None => (Vec::new(), Vec::new(), String::new(), None, BTreeMap::new()),
        };
        let manual = extra
            .get(MANUAL_MODE_KEY)
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Self {
            widgets,
            custom,
            background,
            layout: mode.projector_layout.unwrap_or_default(),
            flow,
            manual,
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

fn draft_matches_persisted_mode(profile: &Profile, name: &str, draft: &ModeDraft) -> bool {
    let Some(mode) = profile.mode_switch.modes.get(name) else {
        return true;
    };
    let setup_matches = match mode.projector.as_ref() {
        Some(setup) => {
            setup.widgets == draft.widgets
                && setup.custom == draft.custom
                && setup.background.as_deref().unwrap_or("") == draft.background
                && setup.flow == draft.flow
                && setup.extra == draft.extra
        }
        None => {
            draft.widgets.is_empty()
                && draft.custom.is_empty()
                && draft.background.is_empty()
                && draft.flow.is_none()
                && draft.extra.is_empty()
        }
    };
    let layout = mode
        .projector_layout
        .filter(|layout| *layout != ProjectorLayout::Auto);
    setup_matches
        && layout == Some(draft.layout).filter(|layout| *layout != ProjectorLayout::Auto)
        && mode.virtual_output == draft.virtual_output
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CopySummary {
    imported: Vec<String>,
    skipped: Vec<String>,
}

fn copy_source_options(profiles: &[ProfileEntry], current: &str) -> Vec<String> {
    profiles
        .iter()
        .filter(|entry| entry.name != current)
        .map(|entry| entry.name.clone())
        .collect()
}

/// Copies each matching mode's complete projector setup from `source` into the
/// target drafts. Mode names missing from the source are skipped and reported;
/// non-projector mode fields and global profile settings are not touched.
fn apply_projector_copy(
    drafts: &mut BTreeMap<String, ModeDraft>,
    source: &Profile,
    default_virtual_output: bool,
) -> CopySummary {
    let mut summary = CopySummary::default();
    for (name, draft) in drafts.iter_mut() {
        let Some(source_mode) = source.mode_switch.modes.get(name) else {
            summary.skipped.push(name.clone());
            continue;
        };
        let before = draft.clone();
        let (widgets, custom, background, flow, extra) = match source_mode.projector.as_ref() {
            Some(setup) => (
                setup.widgets.clone(),
                setup.custom.clone(),
                setup.background.clone().unwrap_or_default(),
                setup.flow.clone(),
                setup.extra.clone(),
            ),
            None => (Vec::new(), Vec::new(), String::new(), None, BTreeMap::new()),
        };
        let virtual_output = source_mode.virtual_output;
        let mut widgets = widgets;
        normalize_game_widgets(
            &mut widgets,
            effective_virtual_output(virtual_output, Some(default_virtual_output)),
        );
        let manual = extra
            .get(MANUAL_MODE_KEY)
            .and_then(Value::as_bool)
            .unwrap_or(false);
        draft.widgets = widgets;
        draft.custom = custom;
        draft.background = background;
        draft.layout = source_mode.projector_layout.unwrap_or_default();
        draft.flow = flow;
        draft.manual = manual;
        draft.virtual_output = virtual_output;
        draft.extra = extra;
        let changed = draft.widgets != before.widgets
            || draft.custom != before.custom
            || draft.background != before.background
            || draft.layout != before.layout
            || draft.flow != before.flow
            || draft.manual != before.manual
            || draft.virtual_output != before.virtual_output
            || draft.extra != before.extra;
        if changed {
            draft.dirty = true;
        }
        summary.imported.push(name.clone());
    }
    summary
}

/// One placed widget from the core, reduced to what the preview canvas needs.
#[derive(Debug, Clone, Copy)]
struct PlacedWidget {
    dst: [i64; 2],
    target: [i64; 2],
    source: [i64; 2],
}

/// Drag hysteresis constants in output/screen pixels, matching the mockup.
pub const DRAG_HYSTERESIS_PAD: f64 = 10.0;
pub const DRAG_SIDE_DEADBAND: f64 = 7.0;
pub const DRAG_POINTER_DEADBAND: f64 = 2.0;

/// Sticky target state for one active flow drag.
#[derive(Debug, Clone, PartialEq)]
struct FlowDragHysteresis {
    uid: String,
    last_pointer: [f64; 2],
    sticky_anchor: [f64; 2],
    target: projector_flow::FlowDropTarget,
    target_rect: Option<[f64; 4]>,
    zone: Option<String>,
    shift: bool,
}

pub struct Tab {
    pub enabled: bool,
    pub monitor: String,
    pub fps: String,
    picker: Option<BackgroundPicker>,
    had_block: bool,
    global_extra: BTreeMap<String, Value>,
    detail_widget: String,
    pub mode: String,
    mode_drafts: BTreeMap<String, ModeDraft>,
    copy_target: Option<CopyTarget>,
    default_virtual_output: bool,
    preview_selected: Option<String>,
    preview_snap: bool,
    preview_zoom: f32,
    preview_pan: [f32; 2],
    editor_open: bool,
    editor_snapshot: Option<(String, ModeDraft)>,
    undo_stack: Vec<BTreeMap<String, ModeDraft>>,
    redo_stack: Vec<BTreeMap<String, ModeDraft>>,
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
    client_options: ClientOptions,
    /// Size of the real game window, read once when the editor opens. It is
    /// the second session-resolution source after an explicit pixel mode size.
    game_window_size: Option<(u32, u32)>,
    /// UI-local session-resolution override. It is never written to the
    /// profile; it only tells the preview which game-window size to assume.
    session_override: Option<(u32, u32)>,
    session_width: String,
    session_height: String,
    manual_x: String,
    manual_y: String,
    editor_width: String,
    editor_height: String,
    manual_pending_off: bool,
    flow_error: Option<String>,
    flow_drag_preview: Option<FlowDragPreview>,
    flow_drag_hysteresis: Option<FlowDragHysteresis>,
    pub(crate) flow_drag_cancel_epoch: u64,
    pub(crate) flow_shift: bool,
    copy_source: Option<String>,
    copy_request: Option<(String, String)>,
    show_preview: bool,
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
            mode: String::new(),
            mode_drafts: BTreeMap::new(),
            copy_target: None,
            default_virtual_output: false,
            preview_selected: None,
            // Snapping is on by default; the editor can turn it off.
            preview_snap: true,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
            editor_open: false,
            editor_snapshot: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            region_open: false,
            region_snapshot: None,
            region_widget: String::new(),
            region_form: RegionForm::default(),
            region_zoom: 1.0,
            region_pan: [0.0, 0.0],
            region_error: None,
            client_options: ClientOptions::default(),
            game_window_size: None,
            session_override: None,
            session_width: String::new(),
            session_height: String::new(),
            manual_x: String::new(),
            manual_y: String::new(),
            editor_width: String::new(),
            editor_height: String::new(),
            manual_pending_off: false,
            flow_error: None,
            flow_drag_preview: None,
            flow_drag_hysteresis: None,
            flow_drag_cancel_epoch: 0,
            flow_shift: false,
            copy_source: None,
            copy_request: None,
            show_preview: false,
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
    CopySourceSelected(String),
    CopyProfileLayout,
    SourceProfileLoaded {
        profile: String,
        source: String,
        result: Result<Box<ProfileDetail>, CallError>,
    },
    ModeSelected(String),
    TogglePreview,
    CopyTargetSelected(CopyTarget),
    CopyLayout,
    ModeWidget {
        name: String,
        selected: bool,
    },
    ModeLayout(ProjectorLayout),
    /// Tests only: the UI shows the virtual-output state as derived, so it
    /// cannot be toggled from the mode panel.
    #[cfg(test)]
    ModeVirtualOutput(bool),
    PresetSelected(String),
    PreviewSelect(String),
    PreviewClear,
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
    PreviewZoom(f32),
    /// A zoom/pan change on the fixed preview canvas (wheel zoom or middle-drag pan).
    PreviewView {
        zoom: f32,
        pan: [f32; 2],
    },
    PreviewSnap(bool),
    #[cfg(test)]
    FlowResetAuto,
    FlowDragHover {
        uid: String,
        pointer: [f64; 2],
    },
    FlowDragCancel,
    FlowKeyEscape,
    FlowResizeCommit {
        uid: String,
        size: [f64; 2],
    },
    FlowResizeReset {
        uid: String,
    },
    FlowModifiers(bool),
    FlowTokenDrop {
        uid: String,
        pointer: [f64; 2],
    },
    FlowReject(String),
    FlowLockPosition {
        zone: String,
        row: usize,
        col: usize,
    },
    FlowLockSize {
        zone: String,
        row: usize,
        col: usize,
    },
    EditorOpen,
    EditorClose,
    EditorCancel,
    #[cfg(test)]
    SessionWidth(String),
    #[cfg(test)]
    SessionHeight(String),
    #[cfg(test)]
    SessionApply,
    EditorWidth(String),
    EditorHeight(String),
    EditorApplySize,
    EditorSizeSubmit(SizeAxis),
    ManualMode(bool),
    ManualOffConfirm,
    ManualOffCancel,
    ManualAspectLock(bool),
    ManualX(String),
    ManualY(String),
    RegionOpen,
    RegionCancel,
    RegionApply,
    RegionWidgetSelected(String),
    RegionNew,
    RegionDelete(String),
    RegionDuplicate(String),
    RegionName(String),
    RegionSrc(String),
    RegionOverlayWidth(String),
    RegionSourceAnchor(SourceAnchorChoice),
    RegionDrag {
        src: [i32; 4],
    },
    /// A zoom/pan change on the region canvas, shared by the image and overlay.
    RegionView {
        zoom: f32,
        pan: [f32; 2],
    },
    RegionKey(iced::keyboard::Event),
    Undo,
    Redo,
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
        self.clear_history();
        self.picker = None;
        self.manual_pending_off = false;
        self.reset_flow_interaction();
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
    }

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
        self.copy_request = None;
        self.reset_flow_interaction();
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
        self.manual_pending_off = false;
        if !editor_was_open {
            // Keep the editor-local preview state (zoom, session override and
            // size fields) when the window stays open across the reload.
            self.preview_zoom = 1.0;
            self.preview_pan = [0.0, 0.0];
            self.game_window_size = None;
            self.session_override = None;
            self.session_width.clear();
            self.session_height.clear();
            self.manual_x.clear();
            self.manual_y.clear();
            self.editor_width.clear();
            self.editor_height.clear();
        }
        self.client_options = ClientOptions::default();
        self.clear_history();
        self.mode_drafts.clear();
        for (name, mode) in &profile.mode_switch.modes {
            let draft = self.normalize_loaded_draft(mode);
            self.mode_drafts.insert(name.clone(), draft);
        }
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
        if self
            .copy_target
            .as_ref()
            .is_some_and(|target| match target {
                CopyTarget::AllOther => self.mode_drafts.len() <= 1,
                CopyTarget::Mode(name) => {
                    name == &self.mode || !self.mode_drafts.contains_key(name)
                }
            })
        {
            self.copy_target = None;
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
        self.enabled && self.configured_virtual(draft)
    }

    /// The mode's configured virtual-output value, ignoring the global projector
    /// switch. Used when persisting/normalizing the stored draft so turning the
    /// global switch off never rewrites a virtual mode's stored widget state.
    fn configured_virtual(&self, draft: &ModeDraft) -> bool {
        effective_virtual_output(draft.virtual_output, Some(self.default_virtual_output))
    }

    fn normalize_loaded_draft(&self, mode: &ModeConfig) -> ModeDraft {
        let mut draft = ModeDraft::from_mode(mode);
        let configured_virtual = self.configured_virtual(&draft);
        normalize_game_widgets(&mut draft.widgets, configured_virtual);
        draft.base_preset =
            preset_matches(&draft, self.effective_virtual(&draft)).map(str::to_string);
        draft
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

    #[cfg(test)]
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

    /// A short label for where the session resolution came from.
    #[cfg(test)]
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
    #[cfg(test)]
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

    /// The synthetic guides: every effective built-in (including the virtual
    /// mode's automatic game band) mapped back into reference pixels, with the
    /// selected widget highlighted.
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
        projector::widget_specs(&self.effective_setup_for(draft), &geometry, gui_scale)
            .iter()
            .map(|spec| {
                let name = spec.name();
                let custom = draft.custom.iter().find(|custom| custom.name == name);
                let widget = draft.widgets.iter().find(|widget| widget.name == name);
                let rect = match widget
                    .and_then(|widget| projector::resolve_reference(widget, custom, reference))
                {
                    // Draw the stored reference directly so the guide no
                    // longer drifts after a geometry change.
                    Some((reference_rect, _)) => reference_rect,
                    None => {
                        let default = widget
                            .filter(|widget| widget.src.is_none() && widget.reference.is_none())
                            .and_then(|_| projector::default_reference(name));
                        match default {
                            Some(reference_rect) if custom.is_none() => reference_rect,
                            _ => {
                                let mapping = RegionMapping::for_widget(name);
                                projector::mode_to_reference_region(
                                    spec.source_rect(),
                                    mapping,
                                    reference,
                                    &geometry,
                                    gui_scale,
                                )
                            }
                        }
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
        let before = self.history_snapshot();
        if let Some(draft) = self.active_draft_mut() {
            edit(draft);
            draft.dirty = true;
        }
        self.sync_active_game();
        self.finish_history_edit(before);
    }

    fn copy_target_options(&self) -> Vec<CopyTarget> {
        if self.active_draft().is_none() || self.mode_drafts.len() <= 1 {
            return Vec::new();
        }
        let mut options = vec![CopyTarget::AllOther];
        options.extend(
            self.mode_drafts
                .keys()
                .filter(|name| *name != &self.mode)
                .map(|name| CopyTarget::Mode(name.clone())),
        );
        options
    }

    fn selected_copy_target(&self) -> Option<CopyTarget> {
        let options = self.copy_target_options();
        if options.is_empty() {
            return None;
        }
        self.copy_target
            .clone()
            .filter(|target| options.contains(target))
            .or_else(|| options.first().cloned())
    }

    fn effective_copy_target(&self) -> Option<CopyTarget> {
        let options = self.copy_target_options();
        if options.is_empty() {
            return None;
        }
        match &self.copy_target {
            Some(target) => Some(target.clone()),
            None => options.first().cloned(),
        }
    }

    fn copy_selected_layout(&mut self, target: CopyTarget) {
        let Some(source) = self.active_draft().cloned() else {
            return;
        };
        let source_mode = self.mode.clone();
        let targets: Vec<String> = match target {
            CopyTarget::AllOther => self
                .mode_drafts
                .keys()
                .filter(|name| *name != &source_mode)
                .cloned()
                .collect(),
            CopyTarget::Mode(name) => {
                if name == source_mode || !self.mode_drafts.contains_key(&name) {
                    return;
                }
                vec![name]
            }
        };
        if targets.is_empty() {
            return;
        }
        let before = self.history_snapshot();
        for name in targets {
            let Some(current) = self.mode_drafts.get(&name) else {
                continue;
            };
            let mut candidate = current.clone();
            copy_layout_into(&source, &mut candidate, self.configured_virtual(current));
            if candidate == *current {
                continue;
            }
            candidate.dirty = true;
            if let Some(draft) = self.mode_drafts.get_mut(&name) {
                *draft = candidate;
            }
        }
        self.finish_history_edit(before);
    }

    fn history_snapshot(&self) -> Option<BTreeMap<String, ModeDraft>> {
        self.editor_open.then(|| self.mode_drafts.clone())
    }

    fn finish_history_edit(&mut self, before: Option<BTreeMap<String, ModeDraft>>) {
        let Some(before) = before else {
            return;
        };
        if self.mode_drafts == before {
            return;
        }
        self.undo_stack.push(before);
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn undo(&mut self) {
        let Some(previous) = self.undo_stack.pop() else {
            return;
        };
        let current = std::mem::replace(&mut self.mode_drafts, previous);
        self.redo_stack.push(current);
        self.history_restored();
    }

    fn redo(&mut self) {
        let Some(next) = self.redo_stack.pop() else {
            return;
        };
        let current = std::mem::replace(&mut self.mode_drafts, next);
        self.undo_stack.push(current);
        self.history_restored();
    }

    fn history_restored(&mut self) {
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
        let names = self
            .active_draft()
            .map(ModeDraft::widget_names)
            .unwrap_or_default();
        if self.detail_widget.is_empty() || !names.contains(&self.detail_widget) {
            self.select_first_widget();
        }
        if self
            .preview_selected
            .as_deref()
            .is_some_and(|name| !names.iter().any(|known| known == name))
        {
            self.preview_selected = None;
        }
        self.manual_pending_off = false;
        self.flow_error = None;
        self.reset_flow_interaction();
    }

    fn sync_active_game(&mut self) {
        let virtual_output = self
            .active_draft()
            .is_some_and(|draft| self.configured_virtual(draft));
        let Some(draft) = self.active_draft_mut() else {
            return;
        };
        normalize_game_widgets(&mut draft.widgets, virtual_output);
    }

    /// The mode setup with the automatic game widget derived from the effective
    /// virtual output, so preview/flow/reference never trust a stored checkbox.
    fn effective_setup_for(&self, draft: &ModeDraft) -> ModeProjector {
        let mut setup = setup_selection(draft);
        normalize_game_widgets(&mut setup.widgets, self.effective_virtual(draft));
        setup
    }

    fn effective_widget_names(&self, draft: &ModeDraft) -> Vec<String> {
        let virtual_output = self.effective_virtual(draft);
        let mut widgets = draft.widgets.clone();
        normalize_game_widgets(&mut widgets, virtual_output);
        widgets.into_iter().map(|widget| widget.name).collect()
    }

    fn preview_inputs_for(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        mode: &str,
        draft: &ModeDraft,
    ) -> (
        Geometry,
        Option<projector::Rect>,
        Vec<projector::WidgetSpec>,
    ) {
        let (geometry, gui_scale) = self.preview_geometry_for(data, monitors, mode, Some(draft));
        let setup = self.effective_setup_for(draft);
        let virtual_mode = self.effective_virtual(draft);
        let shows_game = setup.widgets.iter().any(|widget| widget.name == "game");
        let game = projector::reserved_game_rect(
            &geometry,
            virtual_mode,
            shows_game,
            self.projector_on_game_monitor(data, virtual_mode),
        );
        let specs = projector::widget_specs(&setup, &geometry, gui_scale);
        (geometry, game, specs)
    }

    fn preview_inputs(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
    ) -> (
        Geometry,
        Option<projector::Rect>,
        Vec<projector::WidgetSpec>,
    ) {
        self.preview_inputs_for(data, monitors, &self.mode, draft)
    }

    /// The explicit custom flow override when present, otherwise the automatic
    /// core flow built from the selected widgets and this mode's geometry.
    fn effective_flow_for(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        mode: &str,
        draft: &ModeDraft,
    ) -> ProjectorFlow {
        let (geometry, game, _) = self.preview_inputs_for(data, monitors, mode, draft);
        let setup = self.effective_setup_for(draft);
        projector_flow::effective_flow(&setup, geometry.projector, game, draft.layout)
            .unwrap_or_default()
    }

    fn effective_flow(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
    ) -> ProjectorFlow {
        self.effective_flow_for(data, monitors, &self.mode, draft)
    }

    fn ensured_effective_flow(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
    ) -> ProjectorFlow {
        let mut flow = self.effective_flow(data, monitors, draft);
        projector_flow::ensure_flow_uids(&mut flow);
        flow
    }

    fn flow_layout_for_flow(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
        flow: &ProjectorFlow,
    ) -> Option<projector_flow::FlowLayout> {
        if flow.is_empty() {
            return None;
        }
        let (geometry, game, specs) = self.preview_inputs(data, monitors, draft);
        Some(projector_flow::compute_flow_layout(
            &self.mode,
            geometry.projector,
            game,
            &specs,
            flow,
            draft.layout,
        ))
    }

    fn preview_flow_layout(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
    ) -> Option<projector_flow::FlowLayout> {
        if draft.manual {
            return None;
        }
        let flow = self.ensured_effective_flow(data, monitors, draft);
        self.flow_layout_for_flow(data, monitors, draft, &flow)
    }

    /// Map a displayed placement coordinate to its stable token UID. Layout
    /// placements use migrated zones, which can differ from the stored flow's
    /// raw zones after a legacy migration or an orientation switch.
    fn flow_token_uid_at_display_position(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
        flow: &ProjectorFlow,
        location: (&str, usize, usize),
    ) -> Option<String> {
        let (zone, row, col) = location;
        self.flow_layout_for_flow(data, monitors, draft, flow)?
            .placements
            .iter()
            .find(|placement| {
                !placement.unplaced
                    && placement.zone == zone
                    && placement.row_index == row
                    && placement.col_index == col
            })
            .and_then(|placement| placement.uid.clone())
            .filter(|uid| !uid.is_empty())
    }

    fn clear_flow_drag(&mut self) {
        self.flow_drag_preview = None;
        self.flow_drag_hysteresis = None;
    }

    fn cancel_flow_drag(&mut self) {
        self.clear_flow_drag();
        self.flow_drag_cancel_epoch = self.flow_drag_cancel_epoch.wrapping_add(1);
    }

    fn reset_flow_interaction(&mut self) {
        self.clear_flow_drag();
        self.flow_shift = false;
    }

    fn flow_drop_target_at(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        uid: &str,
        pointer: [f64; 2],
        shift: bool,
    ) -> Option<(
        ProjectorFlow,
        projector_flow::FlowLayout,
        projector_flow::FlowDropTarget,
    )> {
        let draft = self.active_draft()?;
        let flow = self.ensured_effective_flow(data, monitors, draft);
        let layout = self.flow_layout_for_flow(data, monitors, draft, &flow)?;
        let target = projector_flow::flow_drop_target_with_modifiers(
            &flow,
            &layout,
            uid,
            (pointer[0], pointer[1]),
            shift,
        );
        Some((flow, layout, target))
    }

    fn flow_drag_proposal(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        draft: &ModeDraft,
        flow: &ProjectorFlow,
        uid: &str,
        target: &projector_flow::FlowDropTarget,
    ) -> BTreeMap<String, projector_flow::FlowRect> {
        if matches!(
            target,
            projector_flow::FlowDropTarget::NoOp | projector_flow::FlowDropTarget::Blocked { .. }
        ) {
            return BTreeMap::new();
        }
        let mut proposal_flow = flow.clone();
        if projector_flow::apply_flow_drop(&mut proposal_flow, uid, target).is_err() {
            return BTreeMap::new();
        }
        let (geometry, game, specs) = self.preview_inputs_for(data, monitors, &self.mode, draft);
        let layout = projector_flow::compute_flow_layout(
            &self.mode,
            geometry.projector,
            game,
            &specs,
            &proposal_flow,
            draft.layout,
        );
        layout
            .placements
            .into_iter()
            .filter(|placement| !placement.unplaced)
            .filter_map(|placement| {
                placement
                    .uid
                    .filter(|uid| !uid.is_empty())
                    .map(|uid| (uid, placement.rect))
            })
            .collect()
    }

    fn handle_flow_drag_hover(
        &mut self,
        data: &Data,
        monitors: &[MonitorInfo],
        uid: String,
        pointer: [f64; 2],
    ) {
        let Some(draft) = self.active_draft().cloned() else {
            self.clear_flow_drag();
            return;
        };
        let flow = self.ensured_effective_flow(data, monitors, &draft);
        let Some(layout) = self.flow_layout_for_flow(data, monitors, &draft, &flow) else {
            self.clear_flow_drag();
            return;
        };
        let raw = projector_flow::flow_drop_target_with_modifiers(
            &flow,
            &layout,
            &uid,
            (pointer[0], pointer[1]),
            self.flow_shift,
        );
        let raw_rect = flow_target_rect(&layout, &raw);
        let (next_hysteresis, target_changed) = resolve_flow_drag_hysteresis(
            self.flow_drag_hysteresis.as_ref(),
            &uid,
            pointer,
            raw,
            raw_rect,
            self.flow_shift,
        );
        let previous = self.flow_drag_preview.as_ref();
        let preview_matches = previous
            .is_some_and(|preview| preview.uid == uid && preview.target == next_hysteresis.target);
        let rebuild = target_changed || !preview_matches;
        let proposal = if rebuild {
            self.flow_drag_proposal(data, monitors, &draft, &flow, &uid, &next_hysteresis.target)
        } else {
            previous
                .map(|preview| preview.proposal.clone())
                .unwrap_or_default()
        };
        let target = next_hysteresis.target.clone();
        self.flow_drag_hysteresis = Some(next_hysteresis);
        self.flow_drag_preview = Some(FlowDragPreview {
            uid,
            pointer,
            target,
            proposal,
        });
    }

    fn capture_flow_position_lock(
        &mut self,
        data: &Data,
        monitors: &[MonitorInfo],
        uid: &str,
    ) -> Result<(), String> {
        let draft = self
            .active_draft()
            .cloned()
            .ok_or_else(|| "No mode selected.".to_string())?;
        let mut candidate = self.ensured_effective_flow(data, monitors, &draft);
        let Some(token) = flow_token_by_uid(&candidate, uid) else {
            return Err("Token not found.".to_string());
        };
        if token.kind != FlowTokenKind::Widget {
            return Err("Position locks apply to widget tokens.".to_string());
        }
        let (geometry, game, specs) = self.preview_inputs(data, monitors, &draft);
        let capture = projector_flow::capture_lock_rect(
            &self.mode,
            geometry.projector,
            game,
            &specs,
            &candidate,
            draft.layout,
            uid,
        )
        .ok_or_else(|| "The token is not placed in the current layout.".to_string())?;
        let Some(token) = flow_token_by_uid_mut(&mut candidate, uid) else {
            return Err("Token not found.".to_string());
        };
        token.uid = Some(uid.to_string());
        token.locks.position = true;
        token.lock_rect = Some(capture.lock_rect);
        token.lock_output = Some(capture.lock_output);
        self.edit_draft(|draft| draft.flow = Some(candidate));
        Ok(())
    }

    fn select_first_widget(&mut self) {
        let first = self
            .active_draft()
            .and_then(|draft| {
                draft
                    .widgets
                    .iter()
                    .find(|widget| widget.name != "game")
                    .or_else(|| draft.widgets.first())
            })
            .map(|widget| widget.name.clone())
            .unwrap_or_default();
        self.detail_widget = first;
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
        let specs = projector::widget_specs(&self.effective_setup_for(draft), &geometry, gui_scale);
        specs.iter().find(|spec| spec.name() == name).map(|spec| {
            let [x, y, w, h] = spec.source_rect();
            [x as i32, y as i32, w.max(1) as i32, h.max(1) as i32]
        })
    }

    /// The widgets the region picker can inspect and edit: every widget the mode
    /// shows (except the fixed `game`), every built-in default region, plus every
    /// custom definition, even one that is currently not in the mode's widget
    /// list.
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
        for name in hyprmcsr_core::projector::BUILTIN_WIDGETS {
            if name != "game" && !names.iter().any(|known| known == name) {
                names.push(name.to_string());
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
        let is_builtin = hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name);
        if widget.is_none() && custom.is_none() && !is_builtin {
            self.region_form = RegionForm::default();
            return;
        }
        let reference = self.reference_frame(data, monitors);
        // A custom definition may exist without being in the mode's widget
        // list (unchecked). It is still editable/deletable here; the reference
        // and placement then come from the definition.
        let resolved = match widget {
            Some(widget) => projector::resolve_reference(widget, custom, reference),
            None => {
                custom.and_then(|custom| projector::resolve_custom_reference(custom, reference))
            }
        };
        let mapping = resolved
            .map(|(_, mapping)| mapping)
            .unwrap_or_else(|| RegionMapping::for_widget(name));
        let source_anchor = SourceAnchorChoice::nearest(mapping);
        // A stored reference is shown verbatim; a legacy widget is mapped back
        // from its effective `src` with its default policy.
        let reference_rect = match resolved {
            Some((reference_rect, _)) => reference_rect,
            None => {
                let uses_builtin_default = is_builtin
                    && custom.is_none()
                    && widget
                        .is_none_or(|widget| widget.src.is_none() && widget.reference.is_none());
                let default = uses_builtin_default
                    .then(|| projector::default_reference(name))
                    .flatten();
                match default {
                    Some(reference_rect) => reference_rect,
                    _ => {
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
                }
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
        let overlay_width = widget
            .and_then(|widget| widget.overlay_width)
            .or_else(|| custom.and_then(|custom| custom.overlay_width));
        self.region_form = RegionForm {
            new: false,
            name: name.to_string(),
            src: rect_text(Some(src)),
            source_anchor,
            mapping,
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
            source_anchor: SourceAnchorChoice::Scale,
            mapping: SourceAnchor::Scale.mapping(),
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
            && self.region_widget != "game"
            && self
                .active_draft()
                .is_some_and(|draft| draft.widgets.iter().any(|w| w.name == self.region_widget))
        {
            self.region_widget.clone()
        } else {
            self.preview_selected
                .clone()
                .filter(|name| {
                    name != "game"
                        && self
                            .active_draft()
                            .is_some_and(|draft| draft.widgets.iter().any(|w| &w.name == name))
                })
                .or_else(|| {
                    self.active_draft().and_then(|draft| {
                        draft
                            .widgets
                            .iter()
                            .find(|widget| widget.name != "game")
                            .map(|widget| widget.name.clone())
                            .or_else(|| draft.custom.first().map(|custom| custom.name.clone()))
                    })
                })
                .or_else(|| {
                    hyprmcsr_core::projector::BUILTIN_WIDGETS
                        .iter()
                        .find(|name| **name != "game")
                        .map(|name| (*name).to_string())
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
        let mode = self.mode.clone();
        self.region_snapshot = self.active_draft().cloned().map(|draft| (mode, draft));
    }

    fn cancel_region_picker(&mut self) {
        if let Some((mode, draft)) = self.region_snapshot.take() {
            self.mode_drafts.insert(mode, draft);
        }
        self.clear_history();
        self.region_open = false;
        self.region_form = RegionForm::default();
        self.region_zoom = 1.0;
        self.region_pan = [0.0, 0.0];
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

    fn region_widget_is_builtin(&self) -> bool {
        if self.region_form.new {
            return false;
        }
        let name = self.region_widget.as_str();
        hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name)
            && !self
                .active_draft()
                .is_some_and(|draft| draft.custom.iter().any(|custom| custom.name == name))
    }

    fn region_widget_is_eyezoom(&self) -> bool {
        self.region_widget_is_builtin() && self.region_widget == "eyeZoom"
    }

    fn region_geometry_editable(&self) -> bool {
        !self.region_widget_is_builtin()
    }

    fn region_shows_eyezoom_columns(&self) -> bool {
        self.region_widget_is_eyezoom()
    }

    /// Applies the region form to every mode that shows the edited widget.
    /// Custom widgets map the reference selection into each mode's own `src`
    /// (creating a new custom widget where its name is free). Built-in geometry
    /// is read-only; only the eyeZoom columns field is applied, across every
    /// mode that shows `eyeZoom`. On success the picker closes with Done
    /// semantics; the profile itself is still written by Save. A
    /// framebuffer-anchored selection that does not fit a mode is clipped and
    /// reported back as a warning.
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
        let warning = if self.region_widget_is_builtin() {
            if self.region_widget_is_eyezoom() {
                let overlay_width = parse_u32(&self.region_form.overlay_width)?;
                if overlay_width == Some(0) {
                    return Err("EyeZoom columns must be at least 1.".into());
                }
                self.apply_eyezoom_columns(overlay_width)
            } else {
                None
            }
        } else {
            let selection = self.region_src_value()?;
            self.apply_region_all_modes(data, monitors, selection)?
        };

        self.refresh_editor_size_fields(data, monitors);
        self.region_open = false;
        self.region_form = RegionForm::default();
        Ok(warning)
    }

    fn apply_eyezoom_columns(&mut self, overlay_width: Option<u32>) -> Option<String> {
        let before_history = self.history_snapshot();
        let mut applied = 0usize;
        let mut skipped = Vec::new();
        for (mode, draft) in &mut self.mode_drafts {
            if let Some(widget) = draft
                .widgets
                .iter_mut()
                .find(|widget| widget.name == "eyeZoom")
            {
                widget.overlay_width = overlay_width;
                draft.dirty = true;
                applied += 1;
            } else {
                skipped.push(format!("{mode} (widget not shown)"));
            }
        }
        self.finish_history_edit(before_history);
        if applied == 0 {
            return Some(format!(
                "No mode shows eyeZoom; skipped {}.",
                skipped.join(", ")
            ));
        }
        (!skipped.is_empty()).then(|| {
            format!(
                "Updated EyeZoom columns in {applied} mode(s); skipped {}.",
                skipped.join(", ")
            )
        })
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
        let original = self.region_widget.clone();
        let active_is_custom = !is_new
            && self
                .active_draft()
                .is_some_and(|draft| draft.custom.iter().any(|custom| custom.name == original));
        let name = if is_new {
            let name = self.region_form.name.trim().to_string();
            if name.is_empty() {
                return Err("The new widget needs a name.".into());
            }
            if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
                return Err("That name is already a built-in widget.".into());
            }
            name
        } else if active_is_custom {
            let typed = self.region_form.name.trim().to_string();
            if typed.is_empty() {
                return Err("The custom widget needs a name.".into());
            }
            if typed != original {
                if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&typed.as_str()) {
                    return Err("That name is already a built-in widget.".into());
                }
                for (mode, draft) in &self.mode_drafts {
                    let has_original = draft.custom.iter().any(|custom| custom.name == original)
                        || draft.widgets.iter().any(|widget| widget.name == original);
                    if !has_original {
                        continue;
                    }
                    let clash = draft
                        .custom
                        .iter()
                        .any(|custom| custom.name == typed && custom.name != original)
                        || draft
                            .widgets
                            .iter()
                            .any(|widget| widget.name == typed && widget.name != original);
                    if clash {
                        return Err(format!(
                            "A widget with that name already exists in mode {mode}."
                        ));
                    }
                }
            }
            typed
        } else {
            original.clone()
        };
        let rename = !is_new && active_is_custom && name != original;
        let mapping = self.region_form.mapping;
        let reference_selection = [
            selection[0] as i64,
            selection[1] as i64,
            selection[2] as i64,
            selection[3] as i64,
        ];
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
            } else {
                let has_custom =
                    active_is_custom && draft.custom.iter().any(|custom| custom.name == original);
                let has_widget = draft.widgets.iter().any(|widget| widget.name == original);
                if !has_custom && !has_widget {
                    skipped.push(format!("{mode} (widget not shown)"));
                    continue;
                }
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

        let before_history = self.history_snapshot();
        if rename {
            for draft in self.mode_drafts.values_mut() {
                let mut changed = false;
                if let Some(custom) = draft
                    .custom
                    .iter_mut()
                    .find(|custom| custom.name == original)
                {
                    custom.name = name.clone();
                    changed = true;
                }
                if let Some(widget) = draft
                    .widgets
                    .iter_mut()
                    .find(|widget| widget.name == original)
                {
                    widget.name = name.clone();
                    changed = true;
                }
                if let Some(flow) = draft.flow.as_mut() {
                    if rename_flow_widget_tokens(flow, &original, &name) {
                        changed = true;
                    }
                }
                if changed {
                    draft.dirty = true;
                }
            }
        }
        for (mode, src) in planned {
            let Some(draft) = self.mode_drafts.get_mut(&mode) else {
                continue;
            };
            if is_new {
                let custom = CustomWidget {
                    name: name.clone(),
                    src,
                    anchor: ProjectorAnchor::Center,
                    offset: None,
                    zoom: None,
                    cursor: None,
                    overlay_width: None,
                    reference: Some(reference_selection),
                    reference_mapping: Some(mapping),
                    extra: BTreeMap::new(),
                };
                draft.custom.push(custom);
            } else {
                let is_custom = draft.custom.iter().any(|custom| custom.name == name);
                if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                    widget.src = Some(src);
                    widget.reference = Some(reference_selection);
                    widget.reference_mapping = Some(mapping);
                }
                if is_custom {
                    if let Some(custom) = draft.custom.iter_mut().find(|custom| custom.name == name)
                    {
                        custom.src = src;
                        custom.reference = Some(reference_selection);
                        custom.reference_mapping = Some(mapping);
                    }
                }
            }
            draft.dirty = true;
        }
        self.finish_history_edit(before_history);

        if is_new || rename {
            self.region_widget = name.clone();
            self.preview_selected = Some(name.clone());
            self.detail_widget = name;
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
        if !self.region_geometry_editable() {
            return;
        }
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
        shared: &mut Shared,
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
                    Ok(warning) => {
                        self.region_error = None;
                        match warning {
                            Some(warning) => {
                                shared.warn_projector(self.editor_open, "projector.region", warning)
                            }
                            None => Task::none(),
                        }
                    }
                    Err(message) => {
                        self.region_error = Some(message);
                        Task::none()
                    }
                }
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
    /// changed monitor/FPS or an edited per-mode draft. Drives the disabled
    /// Save/Undo buttons, independent of whether an editor window is open.
    fn has_saveable_changes(&self, data: &Data) -> bool {
        self.toggle_unsaved(data)
            || self.mode_drafts.values().any(|draft| draft.dirty)
            || self.global_output_dirty(data)
    }

    /// Close-prompt semantics: an open editor or region picker also counts as
    /// unsaved because closing Settings would discard its window state.
    pub fn has_unsaved_changes(&self, data: &Data) -> bool {
        self.editor_open || self.region_open || self.has_saveable_changes(data)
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
        monitor != persisted.monitor()
            || fps != persisted_fps
            || self.global_extra != persisted.extra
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
        self.manual_pending_off = false;
        self.flow_error = None;
        self.clear_history();
        self.mode_drafts.clear();
        for (name, mode) in &profile.mode_switch.modes {
            let draft = self.normalize_loaded_draft(mode);
            self.mode_drafts.insert(name.clone(), draft);
        }
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
        self.preview_selected = None;
        self.reset_flow_interaction();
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

    fn apply_source_profile(&mut self, source: &Profile) -> CopySummary {
        let before_history = self.history_snapshot();
        let summary =
            apply_projector_copy(&mut self.mode_drafts, source, self.default_virtual_output);
        if summary.imported.is_empty() {
            return summary;
        }
        let enabled = self.enabled;
        let default_virtual = self.default_virtual_output;
        for name in &summary.imported {
            if let Some(draft) = self.mode_drafts.get_mut(name) {
                let virtual_output = enabled
                    && effective_virtual_output(draft.virtual_output, Some(default_virtual));
                draft.base_preset = preset_matches(draft, virtual_output).map(str::to_string);
            }
        }
        self.finish_history_edit(before_history);
        self.history_restored();
        summary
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
            Message::CopySourceSelected(name) => {
                self.copy_request = None;
                self.copy_source = (name != shared.profile).then_some(name);
                Task::none()
            }
            Message::CopyProfileLayout => {
                let options = copy_source_options(&shared.profiles, &shared.profile);
                let Some(source) = self
                    .copy_source
                    .clone()
                    .filter(|name| options.iter().any(|option| option == name))
                else {
                    return shared.fail_projector(
                        self.editor_open,
                        "projector.copy",
                        "Choose another profile to copy the projector layout from.",
                    );
                };
                if data.config.is_none() {
                    return shared.fail_projector(
                        self.editor_open,
                        "projector.copy",
                        "Profile is not loaded yet.",
                    );
                }
                let profile = shared.profile.clone();
                self.copy_request = Some((profile.clone(), source.clone()));
                let requested_source = source.clone();
                app::rpc_task(
                    None,
                    Request::ProfilesGet { name: source },
                    move |result: Result<Box<ProfileDetail>, CallError>| {
                        app_message(Message::SourceProfileLoaded {
                            profile: profile.clone(),
                            source: requested_source.clone(),
                            result,
                        })
                    },
                )
            }
            Message::SourceProfileLoaded {
                profile,
                source,
                result,
            } => {
                let Some(expected) = self.copy_request.clone() else {
                    return Task::none();
                };
                if profile != shared.profile
                    || expected != (profile.clone(), source.clone())
                    || self.copy_source.as_deref() != Some(source.as_str())
                {
                    return Task::none();
                }
                self.copy_request = None;
                let detail = match result {
                    Ok(detail) => detail,
                    Err(err) => {
                        return shared.fail_projector_with(
                            self.editor_open,
                            "projector.copy",
                            format!("Could not load profile “{source}”."),
                            Some(err.details()),
                        );
                    }
                };
                if data.config.is_none() {
                    return shared.fail_projector(
                        self.editor_open,
                        "projector.copy",
                        "Profile is not loaded yet.",
                    );
                }
                let summary = self.apply_source_profile(&detail.config);
                if summary.imported.is_empty() {
                    let message = if self.mode_drafts.is_empty() {
                        "No modes configured in this profile; nothing was copied.".to_string()
                    } else {
                        format!(
                            "No matching modes between this profile and “{source}”; nothing was copied."
                        )
                    };
                    return shared.fail_projector(self.editor_open, "projector.copy", message);
                }
                self.refresh_editor_size_fields(data, monitors);
                let place = if self.editor_open {
                    Place::ProjectorEditor
                } else {
                    Place::SettingsTab(SettingsTab::Projector)
                };
                let count = summary.imported.len();
                let title = if summary.skipped.is_empty() {
                    format!(
                        "Copied projector layout from “{source}” for {count} mode(s). Press Save projector settings to keep it."
                    )
                } else {
                    format!(
                        "Copied projector layout from “{source}” for {count} mode(s); skipped {} mode(s) not in source: {}. Press Save projector settings to keep it.",
                        summary.skipped.len(),
                        summary.skipped.join(", ")
                    )
                };
                let level = if summary.skipped.is_empty() {
                    Level::Success
                } else {
                    Level::Warning
                };
                shared.notify(
                    level,
                    Origin::Settings,
                    place,
                    "projector.copy",
                    title,
                    None,
                );
                Task::none()
            }
            Message::TogglePreview => {
                self.show_preview = !self.show_preview;
                Task::none()
            }
            Message::ModeSelected(name) => {
                self.mode = name;
                if self.copy_target.as_ref() == Some(&CopyTarget::Mode(self.mode.clone())) {
                    self.copy_target = None;
                }
                self.preview_selected = None;
                self.preview_pan = [0.0, 0.0];
                self.reset_flow_interaction();
                self.select_first_widget();
                Task::none()
            }
            Message::CopyTargetSelected(target) => {
                self.copy_target = Some(target);
                Task::none()
            }
            Message::CopyLayout => {
                if let Some(target) = self.effective_copy_target() {
                    self.copy_selected_layout(target);
                }
                Task::none()
            }
            Message::ModeWidget { name, selected } => {
                if name == "game" {
                    return Task::none();
                }
                let order = self
                    .active_draft()
                    .map(ModeDraft::available_widgets)
                    .unwrap_or_default();
                self.edit_draft(|draft| {
                    if draft.manual {
                        if !selected {
                            draft.widgets.retain(|known| known.name != name);
                            sort_widgets(&order, &mut draft.widgets);
                            return;
                        }
                        if !draft.widgets.iter().any(|known| known.name == name) {
                            let mut entry = widget(&name);
                            entry.anchor = Some(ProjectorAnchor::Center);
                            entry.offset = Some([0, 0]);
                            draft.widgets.push(entry);
                        }
                        sort_widgets(&order, &mut draft.widgets);
                        return;
                    }
                    if !selected {
                        if draft.flow.is_some() {
                            if let Some(flow) = draft.flow.as_mut() {
                                for rows in flow.zones.values_mut() {
                                    for row in rows.iter_mut() {
                                        row.retain(|token| token.widget != name);
                                    }
                                    rows.retain(|row| !row.is_empty());
                                }
                                flow.zones.retain(|_, rows| !rows.is_empty());
                            }
                            if draft.flow.as_ref().is_some_and(|flow| flow.is_empty()) {
                                draft.flow = None;
                            }
                            draft.widgets.retain(|known| known.name != name);
                            if draft.flow.is_some() {
                                sync_widgets_from_flow(draft);
                            } else {
                                sort_widgets(&order, &mut draft.widgets);
                            }
                            return;
                        }
                        draft.widgets.retain(|known| known.name != name);
                        sort_widgets(&order, &mut draft.widgets);
                        return;
                    }
                    if draft.flow.is_some() {
                        let home = flow_home_zone(draft, &name);
                        let mut target = None;
                        if let Some(flow) = draft.flow.as_ref() {
                            for zone in flow_zone_order(flow) {
                                let rows = flow.zones.get(&zone).cloned().unwrap_or_default();
                                for (row_index, row) in rows.iter().enumerate() {
                                    for (col_index, token) in row.iter().enumerate() {
                                        if token.widget == name {
                                            target = Some((
                                                zone.clone(),
                                                row_index,
                                                col_index,
                                                token.kind,
                                            ));
                                            break;
                                        }
                                    }
                                    if target.is_some() {
                                        break;
                                    }
                                }
                                if target.is_some() {
                                    break;
                                }
                            }
                        }
                        if let Some(flow) = draft.flow.as_mut() {
                            if let Some((zone, row, col, kind)) = target {
                                if kind == FlowTokenKind::Gap {
                                    if let Some(token) = flow_token_at_mut(flow, &zone, row, col) {
                                        token.kind = FlowTokenKind::Widget;
                                    }
                                }
                            } else {
                                flow.zones.entry(home).or_default().push(vec![FlowToken {
                                    uid: None,
                                    ..FlowToken::widget(&name)
                                }]);
                            }
                            projector_flow::ensure_flow_uids(flow);
                        }
                        sync_widgets_from_flow(draft);
                        return;
                    }
                    if !draft.widgets.iter().any(|known| known.name == name) {
                        draft.widgets.push(widget(&name));
                    }
                    sort_widgets(&order, &mut draft.widgets);
                });
                if self.detail_widget.is_empty() || self.detail_widget == name {
                    self.select_first_widget();
                }
                Task::none()
            }
            Message::ModeLayout(layout) => {
                if self.active_draft().is_some_and(|draft| draft.manual) {
                    self.disable_manual_mode(data, monitors);
                }
                self.edit_draft(|draft| draft.layout = layout);
                Task::none()
            }
            #[cfg(test)]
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
                    draft.flow = None;
                    draft.virtual_output =
                        (preset.virtual_output != default_virtual).then_some(preset.virtual_output);
                    draft.base_preset = Some(preset.name.to_string());
                    draft.manual = false;
                    draft.extra.remove(MANUAL_MODE_KEY);
                });
                self.manual_pending_off = false;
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
                self.preview_pan = [0.0, 0.0];
                self.reset_flow_interaction();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewSelect(name) => {
                // The reserved game band is a read-only reference, never a
                // selectable widget.
                if name == "game" {
                    return Task::none();
                }
                self.preview_selected = Some(name.clone());
                self.detail_widget = name;
                self.manual_pending_off = false;
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::PreviewClear => {
                self.preview_selected = None;
                self.detail_widget.clear();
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
                        // the anchored widget fall back to 1x. Manual widgets
                        // already carry an explicit size.
                        if widget.zoom.is_none() && widget.size.is_none() {
                            if let Some(zoom) = zoom {
                                widget.zoom = Some(zoom);
                            }
                        }
                    }
                });
                if self.detail_widget == name {
                    self.refresh_editor_size_fields(data, monitors);
                }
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
            Message::PreviewZoom(value) => {
                let next = value.clamp(0.5, 2.0);
                self.preview_pan = projector_editor::centered_preview_pan(
                    self.preview_zoom,
                    next,
                    self.preview_pan,
                );
                self.preview_zoom = next;
                Task::none()
            }
            Message::PreviewView { zoom, pan } => {
                self.preview_zoom = zoom.clamp(0.5, 2.0);
                self.preview_pan = pan;
                Task::none()
            }
            Message::PreviewSnap(value) => {
                self.preview_snap = value;
                Task::none()
            }
            #[cfg(test)]
            Message::FlowResetAuto => {
                self.edit_draft(|draft| draft.flow = None);
                self.flow_error = None;
                self.reset_flow_interaction();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::FlowDragHover { uid, pointer } => {
                self.handle_flow_drag_hover(data, monitors, uid, pointer);
                Task::none()
            }
            Message::FlowDragCancel => {
                self.cancel_flow_drag();
                Task::none()
            }
            Message::FlowKeyEscape => {
                self.cancel_flow_drag();
                Task::none()
            }
            Message::FlowResizeCommit { uid, size } => {
                self.clear_flow_drag();
                let Some(draft) = self.active_draft().cloned() else {
                    return Task::none();
                };
                let mut flow = self.ensured_effective_flow(data, monitors, &draft);
                let Some(layout) = self.flow_layout_for_flow(data, monitors, &draft, &flow) else {
                    self.flow_error = Some(format!("Token not found: {uid}"));
                    return Task::none();
                };
                match projector_flow::resize_flow_token(
                    &mut flow,
                    &layout,
                    &uid,
                    (size[0], size[1]),
                ) {
                    Ok(true) => {
                        self.edit_draft(|draft| {
                            draft.flow = Some(flow);
                            sync_widgets_from_flow(draft);
                        });
                        self.flow_error = None;
                    }
                    Ok(false) => {
                        self.flow_error = None;
                    }
                    Err(message) => {
                        self.flow_error = Some(message);
                    }
                }
                Task::none()
            }
            Message::FlowResizeReset { uid } => {
                let Some(draft) = self.active_draft().cloned() else {
                    return Task::none();
                };
                let mut flow = self.ensured_effective_flow(data, monitors, &draft);
                match projector_flow::reset_flow_token_size(&mut flow, &uid) {
                    Ok(true) => {
                        self.edit_draft(|draft| {
                            draft.flow = Some(flow);
                            sync_widgets_from_flow(draft);
                        });
                        self.flow_error = None;
                    }
                    Ok(false) => {
                        self.flow_error = None;
                    }
                    Err(message) => {
                        self.flow_error = Some(message);
                    }
                }
                Task::none()
            }
            Message::FlowModifiers(shift) => {
                if self.flow_shift != shift {
                    self.flow_shift = shift;
                    self.flow_drag_hysteresis = None;
                    if let Some(preview) = self.flow_drag_preview.clone() {
                        self.handle_flow_drag_hover(data, monitors, preview.uid, preview.pointer);
                    }
                }
                Task::none()
            }
            Message::FlowTokenDrop { uid, pointer } => {
                let preview = self.flow_drag_preview.take();
                self.flow_drag_hysteresis = None;
                let Some(draft) = self.active_draft().cloned() else {
                    return Task::none();
                };
                let (mut flow, target) = match preview.filter(|preview| preview.uid == uid) {
                    Some(preview) => (
                        self.ensured_effective_flow(data, monitors, &draft),
                        preview.target,
                    ),
                    None => {
                        let Some((flow, _, target)) = self.flow_drop_target_at(
                            data,
                            monitors,
                            &uid,
                            pointer,
                            self.flow_shift,
                        ) else {
                            return Task::none();
                        };
                        (flow, target)
                    }
                };
                match &target {
                    projector_flow::FlowDropTarget::Blocked { reason } => {
                        self.flow_error = Some(reason.clone());
                        return Task::none();
                    }
                    projector_flow::FlowDropTarget::NoOp => {
                        self.flow_error = None;
                        return Task::none();
                    }
                    _ => {}
                }
                match projector_flow::apply_flow_drop(&mut flow, &uid, &target) {
                    Ok(true) => {
                        self.edit_draft(move |draft| {
                            draft.flow = Some(flow);
                            sync_widgets_from_flow(draft);
                        });
                        self.flow_error = None;
                    }
                    Ok(false) => {
                        self.flow_error = None;
                    }
                    Err(message) => {
                        self.flow_error = Some(message);
                    }
                }
                Task::none()
            }
            Message::FlowReject(message) => {
                self.flow_error = Some(message);
                self.clear_flow_drag();
                Task::none()
            }
            Message::FlowLockPosition { zone, row, col } => {
                let Some(draft) = self.active_draft().cloned() else {
                    return Task::none();
                };
                let mut flow = self.ensured_effective_flow(data, monitors, &draft);
                let Some(uid) = self.flow_token_uid_at_display_position(
                    data,
                    monitors,
                    &draft,
                    &flow,
                    (&zone, row, col),
                ) else {
                    self.flow_error = Some("Token not found.".to_string());
                    return Task::none();
                };
                let Some(token) = flow_token_by_uid(&flow, &uid) else {
                    self.flow_error = Some("Token not found.".to_string());
                    return Task::none();
                };
                let state = (token.kind, token.locks.position);
                match state {
                    (FlowTokenKind::Widget, false) => {
                        match self.capture_flow_position_lock(data, monitors, &uid) {
                            Ok(()) => self.flow_error = None,
                            Err(message) => self.flow_error = Some(message),
                        }
                    }
                    (_, true) => {
                        if let Some(token) = flow_token_by_uid_mut(&mut flow, &uid) {
                            token.locks.position = false;
                            token.lock_rect = None;
                            token.lock_output = None;
                        }
                        self.edit_draft(|draft| draft.flow = Some(flow));
                        self.flow_error = None;
                    }
                    (FlowTokenKind::Gap, false) => {
                        self.flow_error =
                            Some("Position locks apply to widget tokens.".to_string());
                    }
                }
                Task::none()
            }
            Message::FlowLockSize { zone, row, col } => {
                let Some(draft) = self.active_draft().cloned() else {
                    return Task::none();
                };
                let mut flow = self.ensured_effective_flow(data, monitors, &draft);
                let Some(uid) = self.flow_token_uid_at_display_position(
                    data,
                    monitors,
                    &draft,
                    &flow,
                    (&zone, row, col),
                ) else {
                    self.flow_error = Some("Token not found.".to_string());
                    return Task::none();
                };
                let Some(token) = flow_token_by_uid_mut(&mut flow, &uid) else {
                    self.flow_error = Some("Token not found.".to_string());
                    return Task::none();
                };
                token.locks.size = !token.locks.size;
                self.edit_draft(|draft| draft.flow = Some(flow));
                self.flow_error = None;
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
                self.preview_pan = [0.0, 0.0];
                self.clear_history();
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
                self.clear_history();
                self.reset_flow_interaction();
                self.select_first_widget();
                self.refresh_session_fields(data, monitors);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            #[cfg(test)]
            Message::SessionWidth(value) => {
                self.session_width = value;
                Task::none()
            }
            #[cfg(test)]
            Message::SessionHeight(value) => {
                self.session_height = value;
                Task::none()
            }
            #[cfg(test)]
            Message::SessionApply => {
                let width = self.session_width.trim().parse::<u32>();
                let height = self.session_height.trim().parse::<u32>();
                match (width, height) {
                    (Ok(width), Ok(height)) if width > 0 && height > 0 => {
                        self.session_override = Some((width, height));
                    }
                    _ => {
                        return shared.fail_projector(
                            self.editor_open,
                            "projector.session",
                            "Session width and height must be positive whole numbers.",
                        );
                    }
                }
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
            Message::EditorApplySize => self.apply_manual_placement(data, monitors, shared, None),
            Message::EditorSizeSubmit(axis) => {
                self.apply_manual_placement(data, monitors, shared, Some(axis))
            }
            Message::ManualX(value) => {
                self.manual_x = value;
                Task::none()
            }
            Message::ManualY(value) => {
                self.manual_y = value;
                Task::none()
            }
            Message::ManualMode(on) => {
                if on {
                    self.enable_manual_mode(data, monitors);
                } else if self.active_draft().is_some_and(|draft| draft.manual) {
                    self.manual_pending_off = true;
                }
                Task::none()
            }
            Message::ManualOffCancel => {
                self.manual_pending_off = false;
                Task::none()
            }
            Message::ManualOffConfirm => {
                self.disable_manual_mode(data, monitors);
                Task::none()
            }
            Message::ManualAspectLock(locked) => {
                let name = self.detail_widget.clone();
                if name.is_empty() || name == "game" {
                    return Task::none();
                }
                let current_size = self
                    .preview_editor(data, monitors)
                    .widgets
                    .iter()
                    .find(|widget| widget.name == name)
                    .map(|widget| widget.size);
                self.edit_draft(|draft| {
                    if !draft.manual {
                        return;
                    }
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        if locked {
                            widget
                                .extra
                                .insert(MANUAL_ASPECT_LOCK_KEY.to_string(), Value::Bool(true));
                            if let Some(size) = current_size {
                                store_manual_aspect_ratio(widget, size);
                            }
                        } else {
                            widget.extra.remove(MANUAL_ASPECT_LOCK_KEY);
                            widget.extra.remove(MANUAL_ASPECT_RATIO_KEY);
                        }
                    }
                });
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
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
                        Some(warning) => {
                            shared.warn_projector(self.editor_open, "projector.region", warning)
                        }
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
                if !self.region_widget_is_builtin() {
                    self.region_error = None;
                    self.region_form.name = value;
                }
                Task::none()
            }
            Message::RegionSrc(value) => {
                if self.region_geometry_editable() {
                    self.region_error = None;
                    self.region_form.src = value;
                }
                Task::none()
            }
            Message::RegionOverlayWidth(value) => {
                if self.region_widget_is_eyezoom() {
                    self.region_error = None;
                    self.region_form.overlay_width = value;
                }
                Task::none()
            }
            Message::RegionSourceAnchor(value) => {
                if self.region_geometry_editable() {
                    self.region_error = None;
                    self.region_form.source_anchor = value;
                    self.region_form.mapping = value.mapping();
                }
                Task::none()
            }
            Message::RegionDrag { src } => {
                if self.region_geometry_editable() {
                    self.region_error = None;
                    self.region_form.src = rect_text(Some(src));
                }
                Task::none()
            }
            Message::RegionView { zoom, pan } => {
                self.region_zoom = zoom;
                self.region_pan = pan;
                Task::none()
            }
            Message::RegionKey(event) => self.region_key(event, data, monitors, shared),
            Message::Undo => {
                self.undo();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::Redo => {
                self.redo();
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::Revert => {
                self.revert_to_persisted(data);
                self.refresh_editor_size_fields(data, monitors);
                Task::none()
            }
            Message::Save => self.save(data, shared, monitors),
        }
    }

    fn save(
        &mut self,
        data: &mut Data,
        shared: &mut Shared,
        monitors: &[MonitorInfo],
    ) -> Task<app::Message> {
        if data.config.is_none() {
            return shared.fail_projector(
                self.editor_open,
                "projector.save",
                "Profile is not loaded yet.",
            );
        }
        let fps = match self.fps.trim() {
            "" => None,
            value => match value.parse::<u32>() {
                Ok(0) | Err(_) => {
                    return shared.fail_projector(
                        self.editor_open,
                        "projector.save",
                        "FPS must be a positive whole number.",
                    );
                }
                Ok(fps) => Some(fps),
            },
        };
        let monitor = self.monitor.trim();
        if let Some(message) = self.invalid_virtual_output(data) {
            return shared.fail_projector(self.editor_open, "projector.save", message);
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
        let drafts: Vec<(String, ModeDraft, Option<ProjectorFlow>, bool)> =
            self.mode_drafts
                .iter()
                .map(|(name, draft)| {
                    let mut draft = draft.clone();
                    let virtual_output = self.configured_virtual(&draft);
                    normalize_game_widgets(&mut draft.widgets, virtual_output);
                    let flow = if draft.manual {
                        None
                    } else {
                        let flow = self.effective_flow_for(data, monitors, name, &draft);
                        if draft.flow.is_some() || !draft.widgets.is_empty() {
                            Some(flow)
                        } else {
                            None
                        }
                    };
                    let persist = draft.dirty
                        || !data.config.as_ref().is_some_and(|profile| {
                            draft_matches_persisted_mode(profile, name, &draft)
                        });
                    (name.clone(), draft, flow, persist)
                })
                .collect();

        data.begin_save();
        let profile = data.config.as_mut().expect("profile checked above");
        for (name, draft, flow, persist) in drafts {
            let Some(mode) = profile.mode_switch.modes.get_mut(&name) else {
                continue;
            };
            if !persist {
                continue;
            }
            mode.projector = Some(setup_selection_with_flow(&draft, flow));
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
        self.clear_history();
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
            editable: self.region_geometry_editable(),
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
        let available_width = region_available_width(window.width);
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
                .width(Length::Fill)
                .height(Length::Fixed(160.0)),
        )
        .width(Length::Fill)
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
        let is_builtin = self.region_widget_is_builtin();
        let is_eyezoom = self.region_shows_eyezoom_columns();

        let mut custom_list = column![].spacing(6);
        for custom in &draft.custom {
            custom_list = custom_list.push(text(custom.name.clone()));
        }

        let name_field: Element<'_, Message> = if self.region_form.new || is_custom {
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

        let left = column![text("Reference image").size(15), reference_canvas]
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
                icon_button(
                    Icon::Plus,
                    "New custom widget",
                    Message::RegionNew,
                    style::primary_button,
                ),
            ]
            .spacing(4),
        ]
        .spacing(8);
        // Only custom widgets can be duplicated or removed here; the
        // preset/built-in widgets stay part of the mode and are toggled in the
        // projector editor instead.
        if !self.region_form.new && is_custom {
            widget_actions = widget_actions.push(
                column![
                    t_muted(" "),
                    duplicate_button(
                        "Duplicate widget",
                        Message::RegionDuplicate(self.region_widget.clone()),
                    ),
                ]
                .spacing(4),
            );
            widget_actions = widget_actions.push(
                column![
                    t_muted(" "),
                    delete_button(
                        "Remove widget",
                        Message::RegionDelete(self.region_widget.clone()),
                    ),
                ]
                .spacing(4),
            );
        }

        let mut right = column![widget_actions, name_field]
            .spacing(8)
            .width(Length::Fixed(panel_width));
        if is_builtin {
            right = right.push(t_muted("Cannot be changed."));
            if is_eyezoom {
                right = right.push(
                    column![
                        t_muted("EyeZoom columns (optional)"),
                        text_input("12", &self.region_form.overlay_width)
                            .on_input(Message::RegionOverlayWidth),
                    ]
                    .spacing(4),
                );
            }
        } else {
            right = right.push(
                column![
                    t_muted("Source rect (x,y,w,h) in reference pixels"),
                    text_input("0, 0, 50, 20", &self.region_form.src).on_input(Message::RegionSrc),
                ]
                .spacing(4),
            );
            right = right.push(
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
            );
        }
        right = right.push(text("Raw output preview").size(13));
        right = right.push(preview);
        right = right.push(text("Custom widgets").size(15));
        right = right.push(custom_list);
        if let Some(error) = &self.region_error {
            right = right.push(t_warn(error.clone()));
        }

        let footer = row![
            button(text("Apply"))
                .on_press(Message::RegionApply)
                .style(style::primary_button),
            button(text("Cancel"))
                .on_press(Message::RegionCancel)
                .style(style::secondary_button),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                text("Region picker").size(20),
                t_muted(format!("Mode: {}", self.mode)),
                // The body scrolls when the fields are taller than the window,
                // so the Apply/Cancel footer below it always stays reachable.
                scrollable(row![left, right].spacing(gap))
                    .height(Length::Fill)
                    .spacing(SCROLLBAR_GAP),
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
        let panel_width = 360.0;
        let padding = 14.0;
        let gap = 12.0;
        let available_width = (window.width - panel_width - gap - padding * 4.0).max(320.0);
        let viewport = (available_width, (window.height - 260.0).max(200.0));
        // Fit the monitor once into the viewport; zoom and pan are applied
        // inside the canvas mapping so the fixed preview size never changes.
        let preview_size = projector_editor::canvas_size(editor.monitor, viewport, 1.0);
        let preview_height = preview_size.height;
        let preview = container(
            canvas(editor)
                .width(Length::Fixed(preview_size.width))
                .height(Length::Fixed(preview_size.height)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center);

        let mut preview_toolbar = row![
            text("Preview size"),
            slider(0.5..=2.0, self.preview_zoom, Message::PreviewZoom)
                .step(0.25_f32)
                .width(Length::Fixed(160.0)),
            t_muted(format!("{:.0}%", self.preview_zoom * 100.0)),
            space::horizontal(),
        ];
        if !draft.manual {
            preview_toolbar = preview_toolbar.push(t_muted("Shift-drag: swap tiles"));
        }
        let preview_toolbar = preview_toolbar.spacing(6).align_y(Alignment::Center);
        let history_bar = row![
            space::horizontal(),
            self.history_button("\u{21b6}", "Undo", self.can_undo(), Message::Undo),
            self.history_button("\u{21b7}", "Redo", self.can_redo(), Message::Redo),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let left = column![history_bar, preview].spacing(4).width(Length::Fill);

        let mut right_column = column![
            text("Selected widget").size(13),
            self.editor_size_panel(data, monitors),
        ]
        .spacing(6)
        .width(Length::Fill);
        right_column = right_column.push(tip(
            checkbox(draft.manual)
                .label("Manual mode")
                .on_toggle(Message::ManualMode),
            "Place and size widgets freely in the preview. Switching back to tiles discards \
             manual positions and sizes.",
        ));
        if draft.manual {
            right_column = right_column.push(tip(
                checkbox(self.preview_snap)
                    .label("Snap to grid and edges")
                    .on_toggle(Message::PreviewSnap),
                "Snap dragged widgets and corner resizes to the 10 px grid, nearby widget edges and guides.",
            ));
        }
        if draft.manual && self.manual_pending_off {
            right_column = right_column.push(t_warn(
                "Switching back to tiles discards manual positions and sizes.",
            ));
            right_column = right_column.push(
                row![
                    button(text("Discard & use tiles"))
                        .on_press(Message::ManualOffConfirm)
                        .style(style::danger_button),
                    button(text("Cancel"))
                        .on_press(Message::ManualOffCancel)
                        .style(style::secondary_button),
                ]
                .spacing(6),
            );
        }
        let right = container(
            scrollable(right_column)
                .height(Length::Fill)
                .spacing(SCROLLBAR_GAP),
        )
        .padding(10)
        .width(Length::Fixed(panel_width))
        .height(Length::Fixed(preview_height))
        .style(style::card);

        let mut body = column![
            self.background_field(draft),
            preview_toolbar,
            row![left, right].spacing(gap).align_y(Alignment::End),
        ]
        .spacing(8);
        if let Some(layout) = self.preview_flow_layout(data, monitors, draft) {
            for conflict in &layout.conflicts {
                body = body.push(t_warn(conflict.message.clone()));
            }
            if !layout.dropped.is_empty() {
                let dropped: Vec<String> = layout
                    .dropped
                    .iter()
                    .map(|drop| {
                        let kind = match drop.kind {
                            FlowTokenKind::Widget => "widget",
                            FlowTokenKind::Gap => "gap",
                        };
                        format!("{} ({kind}, {})", drop.widget, drop.zone)
                    })
                    .collect();
                body = body.push(t_warn(format!("Dropped: {}", dropped.join(", "))));
            }
            for warning in &layout.warnings {
                if layout
                    .conflicts
                    .iter()
                    .any(|conflict| conflict.message == *warning)
                {
                    continue;
                }
                body = body.push(t_warn(warning.clone()));
            }
        }
        if let Some(error) = &self.flow_error {
            body = body.push(t_warn(error.clone()));
        }

        let mut save = button(text("Save projector settings")).style(style::primary_button);
        if self.has_saveable_changes(data) {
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
                .style(style::secondary_button),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                text("Projector editor").size(20),
                scrollable(body).height(Length::Fill).spacing(SCROLLBAR_GAP),
                footer,
            ]
            .spacing(10),
        )
        .padding(padding as u16)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::window)
        .into()
    }

    fn editor_size_panel(&self, data: &Data, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let name = self.selected_widget_name();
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
                    "Not placed by the core: it does not fit this mode."
                } else {
                    "That widget is not visible in the preview."
                },
            )
            .into();
        };
        let mut content = column![text(name.clone()).size(13)].spacing(4);
        if name == "game" {
            content = content.push(t_muted(format!(
                "Fixed, centred · {}×{} px",
                size[0].round() as i64,
                size[1].round() as i64
            )));
            return content.into();
        }
        let draft = self.active_draft();
        let manual = draft.is_some_and(|draft| draft.manual);
        if !manual {
            content = content.push(t_muted(format!(
                "Source {}×{} · current {}×{} px",
                source[0].round() as i64,
                source[1].round() as i64,
                size[0].round() as i64,
                size[1].round() as i64
            )));
            if let Some(draft) = draft {
                let flow = self.ensured_effective_flow(data, monitors, draft);
                if let Some(uid) = selected_flow_resize_reset_uid(&flow, Some(&name)) {
                    content = content.push(tip(
                        button(text("Reset size"))
                            .on_press(Message::FlowResizeReset { uid })
                            .style(style::secondary_button),
                        "Restore the widget's natural default size.",
                    ));
                }
            }
            return content.into();
        }
        let aspect_locked = draft
            .and_then(|draft| draft.widgets.iter().find(|widget| widget.name == name))
            .is_some_and(widget_manual_aspect_locked);
        content = content.push(t_muted("Position (px)"));
        content = content.push(
            row![
                text_input("X", &self.manual_x)
                    .on_input(Message::ManualX)
                    .width(Length::Fixed(62.0)),
                text_input("Y", &self.manual_y)
                    .on_input(Message::ManualY)
                    .width(Length::Fixed(62.0)),
            ]
            .spacing(6),
        );
        content = content.push(t_muted("Size (px)"));
        content = content.push(
            row![
                text_input("W", &self.editor_width)
                    .on_input(Message::EditorWidth)
                    .on_submit(Message::EditorSizeSubmit(SizeAxis::Width))
                    .width(Length::Fixed(62.0)),
                text_input("H", &self.editor_height)
                    .on_input(Message::EditorHeight)
                    .on_submit(Message::EditorSizeSubmit(SizeAxis::Height))
                    .width(Length::Fixed(62.0)),
            ]
            .spacing(6),
        );
        content = content.push(
            row![
                button(text("Apply"))
                    .on_press(Message::EditorApplySize)
                    .style(style::secondary_button),
                checkbox(aspect_locked)
                    .label("Lock aspect ratio")
                    .on_toggle(Message::ManualAspectLock),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        content.into()
    }

    pub fn view(
        &self,
        data: &Data,
        shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
        let master_card = self.global_card(data, monitors);
        let save_row = self.save_footer(data);

        if !self.enabled {
            return column![
                scrollable(
                    column![
                        master_card,
                        card(t_muted(
                            "The projector is off in this profile. Turn it on to edit modes."
                        )),
                        self.copy_layout_card_off(shared),
                    ]
                    .spacing(14),
                )
                .height(Length::Fill)
                .spacing(SCROLLBAR_GAP),
                save_row
            ]
            .spacing(14)
            .height(Length::Fill)
            .into();
        }

        let page = column![master_card, self.mode_panel(data, shared, monitors)].spacing(14);
        let content = scrollable(page)
            .height(Length::Fill)
            .width(Length::Fill)
            .spacing(SCROLLBAR_GAP);
        column![content, save_row]
            .spacing(14)
            .height(Length::Fill)
            .into()
    }

    fn history_button(
        &self,
        glyph: &'static str,
        hint: &'static str,
        enabled: bool,
        message: Message,
    ) -> Element<'_, Message> {
        let mut button = button(text(glyph).size(15))
            .style(style::secondary_button)
            .padding([4, 8]);
        if enabled {
            button = button.on_press(message);
        }
        tip(button, hint)
    }

    /// The revert action shared by the tab footer and the editor footer. It is
    /// disabled while the page is clean, mirroring the Save button.
    fn revert_button(&self, data: &Data) -> Element<'_, Message> {
        let mut revert = button(text("Undo changes")).style(style::secondary_button);
        if self.has_saveable_changes(data) {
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
        let dirty = self.has_saveable_changes(data);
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

    fn global_card(&self, data: &Data, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let monitor_options = self.monitor_options(monitors);
        let limit_fps = !self.fps.trim().is_empty();
        let mut output = row![
            t_muted("Monitor"),
            tip(
                pick_list(
                    monitor_options,
                    Some(self.monitor.clone()),
                    Message::Monitor,
                )
                .width(Length::Fixed(220.0))
                .style(style::dropdown)
                .menu_style(style::dropdown_menu),
                "\"game\" follows the Monitors tab, then the game's physical monitor. \
                 \"other\" is the first enabled non-headless output that is not the \
                 game monitor. A name or index pins one output; headless is never used.",
            ),
            checkbox(limit_fps).label("Limit FPS").on_toggle(|on| {
                if on {
                    Message::Fps("60".to_string())
                } else {
                    Message::Fps(String::new())
                }
            }),
        ]
        .spacing(14)
        .align_y(Alignment::Center);
        if limit_fps {
            output = output.push(tip(
                text_input("60", &self.fps)
                    .on_input(Message::Fps)
                    .width(Length::Fixed(90.0)),
                "Leave empty for uncapped. Low FPS caps increase projector latency.",
            ));
        }
        let mut content = column![row![
            text("Projector").size(17),
            t_muted("global for this profile").size(12),
            space::horizontal(),
            tip(
                toggler(self.enabled)
                    .label("Show the projector")
                    .on_toggle(Message::Toggle),
                "Draw the game window's widgets on a second monitor. Off keeps every mode setup \
                 but pauses the editor.",
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)]
        .spacing(12);
        if self.toggle_unsaved(data) {
            content =
                content.push(t_warn("Unsaved on/off change - press Save to apply it.").size(11));
        }
        content = content.push(output);
        card(content)
    }

    fn mode_panel(
        &self,
        data: &Data,
        shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
        if self.mode_drafts.is_empty() {
            return card(
                column![
                    text("Mode").size(17),
                    t_muted("No modes configured yet. Add one on the Modes tab."),
                ]
                .spacing(8),
            );
        }
        let modes: Vec<String> = self.mode_drafts.keys().cloned().collect();
        let meta = self.mode_meta(data);
        let mut header = row![
            container(text(""))
                .width(3)
                .height(34)
                .style(style::stripe(style::accent())),
            t_muted("Mode"),
            pick_list(modes, Some(self.mode.clone()), Message::ModeSelected)
                .width(Length::Fixed(240.0))
                .style(style::dropdown)
                .menu_style(style::dropdown_menu),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if !meta.is_empty() {
            header = header.push(t_muted(meta).size(12));
        }
        header = header
            .push(space::horizontal())
            .push(t_muted("Everything below applies to this mode").size(12));
        let mut content = column![header].spacing(14);
        if let Some(draft) = self.active_draft() {
            if draft.dirty {
                content = content.push(t_warn("Unsaved changes for this mode.").size(11));
            }
            content = content.push(self.panel_divider());
            content = content.push(text("Widgets").size(12).style(style::muted_text));
            content = content.push(self.widget_chips(draft));
            content = content.push(text("Layout").size(12).style(style::muted_text));
            content = content.push(self.layout_row(draft));
            content = content.push(self.virtual_output_row(data, draft));
            content = content.push(self.preview_section(data, monitors));
            content = content.push(self.panel_divider());
            content = content.push(self.template_section(draft));
            content = content.push(self.copy_mode_section());
            content = content.push(self.copy_profile_section(shared));
        }
        card(content)
    }

    fn panel_divider(&self) -> Element<'_, Message> {
        container(text(""))
            .width(Fill)
            .height(1)
            .style(style::divider)
            .into()
    }

    fn mode_meta(&self, data: &Data) -> String {
        let Some(profile) = &data.config else {
            return String::new();
        };
        let mode = profile.mode_switch.modes.get(&self.mode);
        let size = mode
            .and_then(|mode| mode.size.clone())
            .or_else(|| profile.mode_switch.default.size.clone())
            .unwrap_or_default();
        let size = if size.trim().is_empty() {
            "default size".to_string()
        } else {
            size.trim().to_string()
        };
        let hotkey = profile
            .binds
            .mode_switch
            .get(&self.mode)
            .cloned()
            .unwrap_or_default();
        if hotkey.trim().is_empty() {
            size
        } else {
            format!("{size} · {hotkey}")
        }
    }

    fn widget_chips(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let checked = draft.widget_names();
        let mut chips = row![].spacing(6).align_y(Alignment::Center);
        for name in draft.available_widgets() {
            if name == "game" {
                continue;
            }
            let active = checked.iter().any(|known| known == &name);
            let label = if active {
                format!("✓ {name}")
            } else {
                name.clone()
            };
            chips = chips.push(
                button(text(label).size(12))
                    .padding([5, 10])
                    .style(style::chip(active))
                    .on_press(Message::ModeWidget {
                        name: name.clone(),
                        selected: !active,
                    }),
            );
        }
        chips.into()
    }

    fn layout_row(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let mut segment = row![].spacing(4).align_y(Alignment::Center);
        for layout in [
            ProjectorLayout::Auto,
            ProjectorLayout::LeftRight,
            ProjectorLayout::AboveBelow,
        ] {
            let active = !draft.manual && draft.layout == layout;
            let label = match layout {
                ProjectorLayout::Auto => "Auto",
                ProjectorLayout::LeftRight => "Left-right",
                ProjectorLayout::AboveBelow => "Above-below",
            };
            segment = segment.push(
                button(text(label).size(12))
                    .padding([6, 12])
                    .style(if active {
                        style::tab_active
                    } else {
                        style::tab_button
                    })
                    .on_press(Message::ModeLayout(layout)),
            );
        }
        segment = segment.push(
            button(text("Custom").size(12))
                .padding([6, 12])
                .style(if draft.manual {
                    style::tab_active
                } else {
                    style::tab_button
                })
                .on_press(Message::ManualMode(true)),
        );
        let mut row = row![segment].spacing(10).align_y(Alignment::Center);
        let edit_label = if draft.manual {
            "Edit…"
        } else {
            "Edit layout…"
        };
        row = row.push(tip(
            button(text(edit_label).size(12))
                .padding([6, 12])
                .on_press(Message::EditorOpen)
                .style(if draft.manual {
                    style::primary_button
                } else {
                    style::secondary_button
                }),
            "Open the separate Projector editor window to place, resize and reorder this mode's widgets.",
        ));
        row = row.push(tip(
            button(text("Region picker…").size(12))
                .padding([6, 12])
                .on_press(Message::RegionOpen)
                .style(style::secondary_button),
            "Open the separate Region picker window to crop widget sources and edit custom widgets.",
        ));
        row.into()
    }

    fn template_section(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let matches = preset_matches(draft, self.effective_virtual(draft));
        let mut presets = row![].spacing(6).align_y(Alignment::Center);
        for preset in &PROJECTOR_PRESETS {
            let active = matches == Some(preset.name);
            presets = presets.push(tip(
                button(text(preset.name).size(12))
                    .padding([5, 10])
                    .on_press(Message::PresetSelected(preset.name.to_string()))
                    .style(if active {
                        style::tab_active
                    } else {
                        style::secondary_button
                    }),
                "Replace this mode's widget selection, layout and virtual output with this \
                 read-only template. Saved modes change only when you press Save.",
            ));
        }
        let state = template_state(draft, self.effective_virtual(draft));
        column![
            row![
                text("Start from a template")
                    .size(12)
                    .style(style::muted_text),
                t_muted(state).size(11),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            presets,
        ]
        .spacing(6)
        .into()
    }

    fn copy_mode_section(&self) -> Element<'_, Message> {
        let options = self.copy_target_options();
        if options.is_empty() {
            return column![
                text("Copy layout to another mode")
                    .size(12)
                    .style(style::muted_text),
                t_muted("Add another mode to copy this mode's layout.").size(11),
            ]
            .spacing(4)
            .into();
        }
        let selected = self.selected_copy_target();
        let mut copy = button(text("Copy layout"))
            .padding([6, 12])
            .style(style::secondary_button);
        if selected.is_some() {
            copy = copy.on_press(Message::CopyLayout);
        }
        column![
            row![
                text("Copy layout to another mode").size(12).style(style::muted_text),
                t_muted(
                    "Layout, placement, manual state and flow with locks; source crops, background and virtual output stay per mode."
                )
                .size(11),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                pick_list(options, selected, Message::CopyTargetSelected)
                    .width(Length::Fixed(220.0))
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                tip(
                    copy,
                    "Copy only the layout into the chosen mode(s). Press Save to write it.",
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(6)
        .into()
    }

    fn copy_profile_section(&self, shared: &Shared) -> Element<'_, Message> {
        column![
            text("Copy layout from another profile")
                .size(12)
                .style(style::muted_text),
            self.copy_profile_controls(shared),
        ]
        .spacing(6)
        .into()
    }

    fn copy_profile_controls(&self, shared: &Shared) -> Element<'_, Message> {
        let options = copy_source_options(&shared.profiles, &shared.profile);
        let selected = self
            .copy_source
            .clone()
            .filter(|name| options.iter().any(|option| option == name));
        let loading = self.copy_request.is_some();
        let mut controls = row![].spacing(8).align_y(Alignment::Center);
        if options.is_empty() {
            controls = controls.push(t_muted("No other profiles available.").size(11));
        } else {
            controls = controls.push(tip(
                pick_list(options, selected.clone(), Message::CopySourceSelected)
                    .placeholder("Choose profile")
                    .width(Length::Fixed(220.0))
                    .style(style::dropdown)
                    .menu_style(style::dropdown_menu),
                "Choose the profile to copy the projector layout from. The current profile is excluded.",
            ));
        }
        let mut action = button(text(if loading { "Loading..." } else { "Copy layout" }))
            .padding([6, 12])
            .style(style::primary_button);
        if selected.is_some() && !loading {
            action = action.on_press(Message::CopyProfileLayout);
        }
        controls = controls.push(tip(
            action,
            "Copy the matching modes' projector setup from the chosen profile into this profile's drafts. Nothing is saved until you press Save projector settings.",
        ));
        controls.into()
    }

    fn copy_layout_card_off(&self, shared: &Shared) -> Element<'_, Message> {
        card(column![
            text("Copy projector layout from another profile").size(15),
            t_muted(
                "One-time copy, not a link: copies widgets, custom widgets, background, flow, layout and virtual output for modes with the same name. Mode sizes, hotkeys and global output stay unchanged; modes missing in the source are skipped."
            )
            .size(11),
            self.copy_profile_controls(shared),
        ]
        .spacing(6))
    }

    fn virtual_output_note(&self, data: &Data, draft: &ModeDraft) -> String {
        let virtual_output = self.effective_virtual(draft);
        if !virtual_output {
            return "Off: the game stays on its physical monitor.".to_string();
        }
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
        if effective_size.is_empty() {
            "A virtual output needs a pixel size. Set a size on the Modes tab.".to_string()
        } else if effective_size == "fullscreen" {
            "A virtual output cannot use a fullscreen size. Set a pixel size on the Modes tab."
                .to_string()
        } else {
            "On: the game moves to a headless output exactly the mode size, so the projector can \
             show the whole window (F3 HUD above and below)."
                .to_string()
        }
    }

    fn virtual_output_row(&self, data: &Data, draft: &ModeDraft) -> Element<'_, Message> {
        // Derived status, not a control: it comes from the profile/template
        // and the global projector switch.
        let on = self.effective_virtual(draft);
        let note = self.virtual_output_note(data, draft);
        row![
            t_muted("Virtual output"),
            tip(
                button(text(if on { "on" } else { "off" }).size(11))
                    .padding([3, 10])
                    .style(style::chip(on)),
                note.clone(),
            ),
            tip(text("?").size(11).style(style::muted_text), note),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    fn preview_section(&self, data: &Data, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let label = if self.show_preview {
            "▾ Hide preview"
        } else {
            "▸ Show preview"
        };
        let mut content = column![
            button(text(label).size(12))
                .padding(0)
                .style(style::link_button)
                .on_press(Message::TogglePreview)
        ]
        .spacing(8);
        if self.show_preview {
            let editor = self.preview_editor(data, monitors);
            let size = projector_editor::canvas_size(editor.monitor, (760.0, 300.0), 1.0);
            content = content.push(
                row![
                    canvas(editor)
                        .width(Length::Fixed(size.width))
                        .height(Length::Fixed(size.height)),
                    t_muted("Placement as set in the editor.").size(11),
                ]
                .spacing(12)
                .align_y(Alignment::End),
            );
        }
        content.into()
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
            .map(|draft| self.effective_widget_names(draft))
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
        let current_ratio = self
            .active_draft()
            .and_then(|draft| draft.widgets.iter().find(|widget| widget.name == name))
            .filter(|widget| widget_manual_aspect_locked(widget))
            .and_then(widget_manual_aspect_ratio)
            .or_else(|| {
                self.preview_editor(data, monitors)
                    .widgets
                    .iter()
                    .find(|widget| widget.name == name)
                    .map(|widget| widget.size)
            });
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                if widget_manual_aspect_locked(widget)
                    && widget_manual_aspect_ratio(widget).is_none()
                {
                    if let Some(ratio) = current_ratio {
                        store_manual_aspect_ratio(widget, ratio);
                    }
                }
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
            self.refresh_editor_size_fields(data, monitors);
        }
    }

    fn preview_editor(&self, data: &Data, monitors: &[MonitorInfo]) -> ProjectorEditor {
        let monitor = self.preview_geometry(data, monitors).0.projector;
        let size = (monitor.0 as f64, monitor.1 as f64);
        let Some(draft) = self.active_draft() else {
            return ProjectorEditor {
                monitor: size,
                widgets: Vec::new(),
                not_placed: Vec::new(),
                selected: self.preview_selected.clone(),
                snap: self.preview_snap,
                flow: None,
                flow_cancel_epoch: self.flow_drag_cancel_epoch,
                preview_zoom: self.preview_zoom,
                preview_pan: self.preview_pan,
            };
        };
        let names = self.effective_widget_names(draft);
        let (geometry, game, specs) = self.preview_inputs(data, monitors, draft);
        let monitor = geometry.projector;
        let flow = if draft.manual {
            ProjectorFlow::default()
        } else {
            self.ensured_effective_flow(data, monitors, draft)
        };
        if flow.is_empty() && draft.manual {
            let (placed, _warnings) =
                place_preview(&self.mode, monitor, game, &specs, draft, &flow);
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
                let movable = !is_game;
                let aspect_locked = !draft.manual || entry.is_some_and(widget_manual_aspect_locked);
                let aspect_ratio = if aspect_locked && draft.manual {
                    entry.and_then(widget_manual_aspect_ratio).or_else(|| {
                        (target_size[0] > 0.0 && target_size[1] > 0.0).then_some(target_size)
                    })
                } else {
                    None
                };
                boxes.push(WidgetBox {
                    name,
                    dst,
                    size: target_size,
                    source_size,
                    anchor,
                    movable,
                    resizable: movable,
                    aspect_locked,
                    aspect_ratio,
                    flow: None,
                });
            }
            return ProjectorEditor {
                monitor: size,
                widgets: boxes,
                not_placed,
                selected: self.preview_selected.clone(),
                snap: self.preview_snap,
                flow: None,
                flow_cancel_epoch: self.flow_drag_cancel_epoch,
                preview_zoom: self.preview_zoom,
                preview_pan: self.preview_pan,
            };
        }

        let layout = projector_flow::compute_flow_layout(
            &self.mode,
            monitor,
            game,
            &specs,
            &flow,
            draft.layout,
        );
        let (placed, _warnings) = place_preview(&self.mode, monitor, game, &specs, draft, &flow);
        let mut spec_sizes: BTreeMap<String, [f64; 2]> = BTreeMap::new();
        for spec in &specs {
            let source = spec.source_size();
            spec_sizes.insert(
                spec.name().to_string(),
                [source[0].max(1) as f64, source[1].max(1) as f64],
            );
        }
        let scale = monitor.1 as f64 / 1080.0;
        let mut boxes = Vec::new();
        let mut not_placed = Vec::new();
        let mut seen_names: Vec<String> = Vec::new();

        if let Some(pane) = placed.iter().find(|pane| pane.name() == "game") {
            let entry = draft.widgets.iter().find(|widget| widget.name == "game");
            let custom = draft.custom.iter().find(|custom| custom.name == "game");
            let anchor = entry
                .and_then(|entry| entry.anchor)
                .or(custom.map(|custom| custom.anchor));
            boxes.push(WidgetBox {
                name: "game".to_string(),
                dst: [pane.dst()[0] as f64, pane.dst()[1] as f64],
                size: [pane.target_size()[0] as f64, pane.target_size()[1] as f64],
                source_size: [
                    pane.source_size()[0].max(1) as f64,
                    pane.source_size()[1].max(1) as f64,
                ],
                anchor,
                movable: false,
                resizable: false,
                aspect_locked: false,
                aspect_ratio: None,
                flow: None,
            });
            seen_names.push("game".to_string());
        }

        for placement in &layout.placements {
            if placement.widget == "game" {
                continue;
            }
            let uid = placement.uid.clone().unwrap_or_default();
            let token = (!uid.is_empty())
                .then(|| projector_flow::flow_token_location(&flow, &uid))
                .flatten()
                .and_then(|(zone, row, col)| flow.zones.get(&zone)?.get(row)?.get(col));
            if placement.unplaced {
                let label = match placement.kind {
                    FlowTokenKind::Gap => format!("{} (gap)", placement.widget),
                    FlowTokenKind::Widget => placement.widget.clone(),
                };
                not_placed.push(label);
                if !seen_names.contains(&placement.widget) {
                    seen_names.push(placement.widget.clone());
                }
                continue;
            }
            let source_size = spec_sizes
                .get(&placement.widget)
                .copied()
                .or_else(|| {
                    projector_flow::widget_base(&placement.widget)
                        .map(|(w, h)| [w * scale, h * scale])
                })
                .unwrap_or([
                    placement.rect.w.max(1) as f64,
                    placement.rect.h.max(1) as f64,
                ]);
            let locks = token.map(|token| token.locks).unwrap_or(placement.locks);
            let lock_rect = token.and_then(|token| token.lock_rect);
            let lock_output = token.and_then(|token| token.lock_output.clone());
            let position_locked = placement.position_locked || placement.fixed || locks.position;
            let uid = if uid.is_empty() {
                format!(
                    "{}:{}:{}",
                    placement.zone, placement.row_index, placement.col_index
                )
            } else {
                uid
            };
            boxes.push(WidgetBox {
                name: placement.widget.clone(),
                dst: [placement.rect.x as f64, placement.rect.y as f64],
                size: [placement.rect.w as f64, placement.rect.h as f64],
                source_size,
                anchor: None,
                movable: false,
                resizable: false,
                aspect_locked: false,
                aspect_ratio: None,
                flow: Some(FlowTokenMeta {
                    uid,
                    zone: placement.zone.clone(),
                    row: placement.row_index,
                    col: placement.col_index,
                    kind: placement.kind,
                    locks,
                    position_locked,
                    fixed: placement.fixed,
                    lock_rect,
                    lock_output,
                    size: token.and_then(|token| token.size),
                }),
            });
            if !seen_names.contains(&placement.widget) {
                seen_names.push(placement.widget.clone());
            }
        }
        for name in names {
            if seen_names.contains(&name) {
                continue;
            }
            let gap_label = format!("{name} (gap)");
            if not_placed.contains(&gap_label) {
                continue;
            }
            not_placed.push(name);
        }

        let zone_defs: Vec<(&str, &str)> = match layout.metrics.orientation {
            projector_flow::FlowOrientation::LeftRight => vec![
                ("left-top", "Left top"),
                ("left-middle", "Left middle"),
                ("left-bottom", "Left bottom"),
                ("right-top", "Right top"),
                ("right-middle", "Right middle"),
                ("right-bottom", "Right bottom"),
            ],
            projector_flow::FlowOrientation::AboveBelow => vec![
                ("top-left", "Top left"),
                ("top-center", "Top center"),
                ("top-right", "Top right"),
                ("bottom-left", "Bottom left"),
                ("bottom-center", "Bottom center"),
                ("bottom-right", "Bottom right"),
            ],
        };
        let zones = zone_defs
            .into_iter()
            .filter_map(|(key, label)| {
                layout.metrics.zones.get(key).map(|rect| FlowZoneOverlay {
                    key: key.to_string(),
                    label: label.to_string(),
                    rect: [rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64],
                })
            })
            .filter(|zone| zone.rect[2] > 0.0 && zone.rect[3] > 0.0)
            .collect();
        let game_overlay = layout
            .metrics
            .game
            .map(|rect| [rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64]);
        let guides = Some(FlowGuidesOverlay {
            left_x: layout.metrics.guides.left_x as f64,
            right_x: layout.metrics.guides.right_x as f64,
            center_y: layout.metrics.guides.center_y as f64,
        });
        let conflicts = layout
            .conflicts
            .iter()
            .map(|conflict| FlowConflictOverlay {
                rect: [
                    conflict.rect.x as f64,
                    conflict.rect.y as f64,
                    conflict.rect.w as f64,
                    conflict.rect.h as f64,
                ],
                message: conflict.message.clone(),
            })
            .collect();
        ProjectorEditor {
            monitor: size,
            widgets: boxes,
            not_placed,
            selected: self.preview_selected.clone(),
            snap: self.preview_snap,
            flow_cancel_epoch: self.flow_drag_cancel_epoch,
            preview_zoom: self.preview_zoom,
            preview_pan: self.preview_pan,
            flow: Some(FlowCanvasInfo {
                zones,
                game: game_overlay,
                guides,
                conflicts,
                drop: self.flow_drag_preview.clone(),
            }),
        }
    }

    fn enable_manual_mode(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let Some(draft) = self.active_draft().cloned() else {
            return;
        };
        if draft.manual {
            return;
        }
        let placements: BTreeMap<String, projector_flow::FlowRect> = self
            .preview_flow_layout(data, monitors, &draft)
            .map(|layout| {
                layout
                    .placements
                    .into_iter()
                    .filter(|placement| !placement.unplaced && placement.widget != "game")
                    .map(|placement| (placement.widget, placement.rect))
                    .collect()
            })
            .unwrap_or_default();
        let scale = (self.preview_editor(data, monitors).monitor.1 / 1080.0).max(0.001);
        self.edit_draft(|draft| {
            draft.manual = true;
            draft.flow = None;
            draft
                .extra
                .insert(MANUAL_MODE_KEY.to_string(), Value::Bool(true));
            for widget in &mut draft.widgets {
                if widget.name == "game" {
                    continue;
                }
                if let Some(rect) = placements.get(&widget.name) {
                    widget.anchor = Some(ProjectorAnchor::TopLeft);
                    widget.offset = Some([
                        (rect.x as f64 / scale).round() as i32,
                        (rect.y as f64 / scale).round() as i32,
                    ]);
                    widget.size = Some([rect.w.max(1) as u32, rect.h.max(1) as u32]);
                    widget.zoom = None;
                } else if widget.anchor.is_none() {
                    widget.anchor = Some(ProjectorAnchor::Center);
                    widget.offset = Some([0, 0]);
                }
            }
        });
        self.manual_pending_off = false;
        self.reset_flow_interaction();
        self.flow_error = None;
        self.refresh_editor_size_fields(data, monitors);
    }

    fn disable_manual_mode(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        self.edit_draft(|draft| {
            draft.manual = false;
            draft.extra.remove(MANUAL_MODE_KEY);
            for widget in &mut draft.widgets {
                if widget.name == "game" {
                    continue;
                }
                widget.anchor = None;
                widget.offset = None;
                widget.zoom = None;
                widget.size = None;
                widget.extra.remove(MANUAL_ASPECT_LOCK_KEY);
                widget.extra.remove(MANUAL_ASPECT_RATIO_KEY);
            }
        });
        self.manual_pending_off = false;
        self.reset_flow_interaction();
        self.flow_error = None;
        self.refresh_editor_size_fields(data, monitors);
    }

    fn refresh_editor_size_fields(&mut self, data: &Data, monitors: &[MonitorInfo]) {
        let name = self.selected_widget_name();
        let widget = self
            .preview_editor(data, monitors)
            .widgets
            .into_iter()
            .find(|widget| widget.name == name);
        match widget {
            Some(widget) => {
                self.manual_x = format!("{:.0}", widget.dst[0]);
                self.manual_y = format!("{:.0}", widget.dst[1]);
                self.editor_width = format!("{:.0}", widget.size[0]);
                self.editor_height = format!("{:.0}", widget.size[1]);
            }
            None => {
                self.manual_x.clear();
                self.manual_y.clear();
                self.editor_width.clear();
                self.editor_height.clear();
            }
        }
    }

    fn selected_widget_name(&self) -> String {
        if self.detail_widget.is_empty() {
            self.preview_selected.clone().unwrap_or_default()
        } else {
            self.detail_widget.clone()
        }
    }

    fn apply_manual_placement(
        &mut self,
        data: &mut Data,
        monitors: &[MonitorInfo],
        shared: &mut Shared,
        driver_axis: Option<SizeAxis>,
    ) -> Task<app::Message> {
        let name = self.selected_widget_name();
        if name.is_empty() {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "Select a widget in the preview first.",
            );
        }
        let Some(draft) = self.active_draft() else {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "No mode selected.",
            );
        };
        if !draft.manual {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "Enable manual mode before editing position and size.",
            );
        }
        if name == "game" {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "game stays centred; edit the mode size on the Modes tab.",
            );
        }
        let Some(widget) = draft.widgets.iter().find(|widget| widget.name == name) else {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "That widget is not part of the selected mode.",
            );
        };
        let aspect_locked = widget_manual_aspect_locked(widget);
        let stored_ratio = widget_manual_aspect_ratio(widget);
        let Some(current_size) = self
            .preview_editor(data, monitors)
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .map(|widget| widget.size)
        else {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "That widget is not part of the selected mode.",
            );
        };
        let parse_number = |value: &str| {
            value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
        };
        let (Some(x), Some(y)) = (parse_number(&self.manual_x), parse_number(&self.manual_y))
        else {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "Position X and Y must be numbers.",
            );
        };
        let parse_positive = |value: &str| parse_number(value).filter(|value| *value > 0.0);
        let size = if aspect_locked {
            let ratio = stored_ratio.unwrap_or(current_size);
            let (driver, value) = match driver_axis {
                Some(axis) => {
                    let raw = match axis {
                        SizeAxis::Width => &self.editor_width,
                        SizeAxis::Height => &self.editor_height,
                    };
                    let Some(value) = parse_positive(raw) else {
                        return shared.fail_projector(
                            self.editor_open,
                            "projector.editor",
                            "Width and height must be positive numbers.",
                        );
                    };
                    (axis, value)
                }
                None => {
                    let (Some(width), Some(height)) = (
                        parse_positive(&self.editor_width),
                        parse_positive(&self.editor_height),
                    ) else {
                        return shared.fail_projector(
                            self.editor_open,
                            "projector.editor",
                            "Width and height must be positive numbers.",
                        );
                    };
                    let driver = aspect_locked_driver(current_size, [width, height]);
                    let value = match driver {
                        SizeAxis::Width => width,
                        SizeAxis::Height => height,
                    };
                    (driver, value)
                }
            };
            aspect_locked_size(ratio, driver, value)
        } else {
            let (Some(width), Some(height)) = (
                parse_positive(&self.editor_width),
                parse_positive(&self.editor_height),
            ) else {
                return shared.fail_projector(
                    self.editor_open,
                    "projector.editor",
                    "Width and height must be positive numbers.",
                );
            };
            [
                width.round().clamp(1.0, u32::MAX as f64) as u32,
                height.round().clamp(1.0, u32::MAX as f64) as u32,
            ]
        };
        let scale = (self.preview_editor(data, monitors).monitor.1 / 1080.0).max(0.001);
        let offset = [(x / scale).round(), (y / scale).round()];
        if !(-(i32::MAX as f64)..=(i32::MAX as f64)).contains(&offset[0])
            || !(-(i32::MAX as f64)..=(i32::MAX as f64)).contains(&offset[1])
        {
            return shared.fail_projector(
                self.editor_open,
                "projector.editor",
                "Position is out of range.",
            );
        }
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                if aspect_locked && stored_ratio.is_none() {
                    store_manual_aspect_ratio(widget, current_size);
                }
                widget.anchor = Some(ProjectorAnchor::TopLeft);
                widget.offset = Some([offset[0] as i32, offset[1] as i32]);
                widget.size = Some(size);
                widget.zoom = None;
            }
        });
        self.refresh_editor_size_fields(data, monitors);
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
    }

    fn background_field(&self, draft: &ModeDraft) -> Element<'_, Message> {
        container(
            column![
                row![
                    text("Background image").size(13),
                    t_muted("(optional, per mode)")
                        .size(10)
                        .wrapping(Wrapping::None)
                        .width(Length::Shrink),
                    space::horizontal(),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                row![
                    text_input("/path/to/background.png", &draft.background)
                        .on_input(Message::Background)
                        .width(Length::Fill),
                    button(text("Choose..."))
                        .on_press(Message::BackgroundPick)
                        .style(style::secondary_button),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                match background_hint(&draft.background) {
                    Some(hint) => t_danger(hint).size(10),
                    None => t_muted(
                        "PNG, JPG, WebP or BMP, drawn behind the widgets (missing files are ignored).",
                    )
                    .size(10),
                },
            ]
            .spacing(4),
        )
        .padding(10)
        .width(Length::Fill)
        .style(style::card)
        .into()
    }
}

fn place_preview(
    mode: &str,
    monitor: (u32, u32),
    game: Option<projector::Rect>,
    specs: &[projector::WidgetSpec],
    draft: &ModeDraft,
    flow: &ProjectorFlow,
) -> (Vec<projector::PlacedPane>, Vec<String>) {
    if flow.is_empty() {
        projector::place(mode, monitor, game, specs, draft.layout)
    } else {
        projector_flow::place_with_flow(mode, monitor, game, specs, flow, draft.layout)
    }
}

fn setup_selection_with_flow(draft: &ModeDraft, flow: Option<ProjectorFlow>) -> ModeProjector {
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
        flow,
        extra: draft.extra.clone(),
    }
}

fn setup_selection(draft: &ModeDraft) -> ModeProjector {
    let flow = if draft.manual {
        None
    } else {
        draft.flow.clone()
    };
    setup_selection_with_flow(draft, flow)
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
        list = list.push(t_muted("No image files or folders"));
    }
    let listing = scrollable(list)
        .height(Length::Fixed(260.0))
        .width(Length::Fill)
        .spacing(SCROLLBAR_GAP);

    let mut body = column![
        text("Choose a background image").size(18),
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
        t_muted("PNG, JPG, WebP and BMP files are listed.").size(11),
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
    use hyprmcsr_core::config::{Command, ModeConfig, ModeSwitch, Monitors, Sensitivity};

    #[test]
    fn the_reference_handle_is_stable_across_calls() {
        // A fresh `Handle::from_bytes` per view build changes the id and makes
        // Iced re-upload the texture every render (the 2 s flicker). The cached
        // handle must keep one id.
        assert_eq!(reference_handle().id(), reference_handle().id());
    }

    #[test]
    fn region_layout_reserves_the_embedded_scrollbar_next_to_the_canvas() {
        // The right panel is fixed-width. Subtracting the row gap, window
        // padding and the embedded scrollbar (bar + gap) keeps the canvas from
        // pushing the right panel horizontally past the window edge.
        let canvas = region_available_width(1200.0);
        assert_eq!(canvas, 790.0);
        assert_eq!(
            340.0 + 16.0 + 18.0 * 2.0 + SCROLLBAR_RESERVED_WIDTH + canvas,
            1200.0
        );
        // Narrow windows clamp to the minimum canvas width instead of going
        // negative.
        assert_eq!(region_available_width(400.0), 280.0);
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
                flow: None,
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
    fn preview_toggle_and_leaving_custom_layout_update_the_draft() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert!(!tab.show_preview);
        let _ = update(&mut tab, Message::TogglePreview, &mut data, &mut shared);
        assert!(tab.show_preview);

        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].manual);
        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        let draft = &tab.mode_drafts["boat"];
        assert!(!draft.manual);
        assert_eq!(draft.layout, ProjectorLayout::AboveBelow);
        assert!(draft.dirty);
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
    fn opening_the_editor_without_edits_keeps_save_and_undo_clean() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert!(!tab.has_saveable_changes(&data));
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        // The Settings close prompt still treats an open editor as unsaved, but
        // the Save/Undo footers only reflect actual saveable edits.
        assert!(tab.has_unsaved_changes(&data));
        assert!(!tab.has_saveable_changes(&data));
        let _ = tab.editor_window(&data, &[], Size::new(1160.0, 800.0));

        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        assert!(tab.has_unsaved_changes(&data));
        assert!(tab.has_saveable_changes(&data));

        let _ = update(&mut tab, Message::EditorCancel, &mut data, &mut shared);
        assert!(!tab.has_saveable_changes(&data));
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        assert!(tab.has_unsaved_changes(&data));
        assert!(!tab.has_saveable_changes(&data));
    }

    #[test]
    fn non_virtual_output_strips_game_and_game_is_not_a_widget_toggle() {
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: vec![super::widget("game"), super::widget("pie")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert!(!tab.effective_virtual(&tab.mode_drafts["flat"]));
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);

        // `game` is automatic, not a free checklist choice.
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "game".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.mode_drafts["flat"].dirty);
        tab.mode_drafts
            .get_mut("flat")
            .unwrap()
            .widgets
            .insert(0, super::widget("game"));
        assert_eq!(tab.preview_names(), ["pie"]);
        let editor = tab.preview_editor(&data, &[]);
        assert!(editor.widgets.iter().all(|widget| widget.name != "game"));
        tab.mode_drafts
            .get_mut("flat")
            .unwrap()
            .widgets
            .retain(|widget| widget.name != "game");

        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(true),
            &mut data,
            &mut shared,
        );
        assert!(tab.effective_virtual(&tab.mode_drafts["flat"]));
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["game", "pie"]);
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "game".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["game", "pie"]);
    }

    #[test]
    fn non_virtual_output_strips_game_in_flow_mode_too() {
        let mut mode = flow_boat_mode();
        mode.virtual_output = Some(false);
        mode.projector.as_mut().unwrap().flow = Some(projector_flow::default_boat_flow());
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert!(!tab.effective_virtual(&tab.mode_drafts["boat"]));
        let flow_before = tab.mode_drafts["boat"].flow.clone();
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"game".to_string())
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "game".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"game".to_string())
        );
        assert_eq!(tab.mode_drafts["boat"].flow, flow_before);
    }

    #[test]
    fn turning_virtual_output_off_removes_game_and_keeps_flow_synced() {
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().widgets = vec![super::widget("pie")];
        mode.projector.as_mut().unwrap().flow = Some(ProjectorFlow {
            zones: BTreeMap::from([("right".to_string(), vec![vec![FlowToken::widget("pie")]])]),
            ..ProjectorFlow::default()
        });
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        // Virtual output always includes the automatic game widget, even when
        // the stored widget list lacks it.
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);

        let _ = update(
            &mut tab,
            Message::ModeVirtualOutput(false),
            &mut data,
            &mut shared,
        );
        assert!(!tab.effective_virtual(&tab.mode_drafts["boat"]));
        let draft = &tab.mode_drafts["boat"];
        assert_eq!(draft.widget_names(), ["pie"]);
        assert!(
            draft
                .flow
                .as_ref()
                .is_some_and(|flow| flow.zones.contains_key("right"))
        );
    }

    #[test]
    fn non_virtual_draft_without_game_does_not_add_game_on_edit_and_save() {
        let mode = sized_mode("1920x1080", "pie");
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.effective_virtual(&tab.mode_drafts["flat"]));

        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::LeftRight),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data.config.as_ref().unwrap().mode_switch.modes["flat"]
            .projector
            .as_ref()
            .unwrap();
        assert_eq!(setup.widget_names(), ["pie"]);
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

        let draft = &tab.mode_drafts["boat"];
        assert!(draft.flow.is_none());
        let (geometry, game, _) = tab.preview_inputs(&data, &[], draft);
        let expected = projector_flow::auto_flow(
            &draft.widget_names(),
            geometry.projector,
            game,
            draft.layout,
        );
        assert_eq!(tab.effective_flow(&data, &[], draft), expected);
        assert_eq!(expected.zones["left-middle"][0][0].widget, "eyeZoom");
        assert_eq!(
            expected.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["pie", "piePercent"]]
        );
        assert!(!expected.zones.contains_key("right-bottom"));
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "eCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["boat"]),
            "Custom (based on Boat Eye)"
        );
        // The template itself never changes and does not list `game` manually.
        assert!(
            PROJECTOR_PRESETS
                .iter()
                .find(|preset| preset.name == "Boat Eye")
                .is_some_and(|preset| {
                    preset.widgets == ["eyeZoom", "pie", "piePercent", "eCounter"]
                })
        );
    }

    #[test]
    fn the_same_template_yields_identical_drafts_from_manual_and_plain_modes() {
        let mode_a = ModeConfig {
            size: Some("384x16384".into()),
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
                extra: BTreeMap::from([(MANUAL_MODE_KEY.to_string(), Value::Bool(true))]),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mode_b = ModeConfig {
            size: Some("384x16384".into()),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "eyeZoom".into(),
                    src: Some([10, 20, 30, 40]),
                    size: Some([111, 222]),
                    ..ProjectorWidget::default()
                }],
                custom: vec![custom_widget("tower")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("a", mode_a), ("b", mode_b)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert!(tab.mode_drafts["a"].manual);
        assert!(!tab.mode_drafts["b"].manual);

        let _ = update(
            &mut tab,
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        let a_draft = tab.mode_drafts["a"].clone();
        let _ = update(
            &mut tab,
            Message::ModeSelected("b".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        let b_draft = tab.mode_drafts["b"].clone();

        assert_eq!(a_draft, b_draft);
        assert!(!a_draft.manual);
        assert!(!a_draft.extra.contains_key(MANUAL_MODE_KEY));
        assert_eq!(a_draft.base_preset.as_deref(), Some("Boat Eye"));
        assert_eq!(
            a_draft.widget_names(),
            ["game", "eyeZoom", "pie", "piePercent", "eCounter"]
        );
        // A stale size/src/zoom/anchor/offset override must not survive.
        for widget in &a_draft.widgets {
            assert_eq!(widget.size, None, "{}", widget.name);
            assert_eq!(widget.zoom, None, "{}", widget.name);
            assert_eq!(widget.src, None, "{}", widget.name);
            assert_eq!(widget.anchor, None, "{}", widget.name);
            assert_eq!(widget.offset, None, "{}", widget.name);
        }
    }

    #[test]
    fn only_the_boat_eye_and_tall_templates_are_offered() {
        assert_eq!(
            PROJECTOR_PRESETS
                .iter()
                .map(|preset| preset.name)
                .collect::<Vec<_>>(),
            ["Boat Eye", "Tall"]
        );
        assert!(
            PROJECTOR_PRESETS
                .iter()
                .find(|preset| preset.name == "Tall")
                .is_some_and(|preset| {
                    preset.widgets == ["eCounter", "pie", "piePercent"]
                        && !preset.widgets.contains(&"eyeZoom")
                        && !preset.virtual_output
                })
        );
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

        let before = tab.mode_drafts["boat"].clone();
        for removed in ["Default", "Compact"] {
            let _ = update(
                &mut tab,
                Message::PresetSelected(removed.into()),
                &mut data,
                &mut shared,
            );
            assert_eq!(tab.mode_drafts["boat"], before, "{removed}");
        }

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
            Message::PreviewSelect("pie".into()),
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
            modes["tall"]
                .projector
                .as_ref()
                .unwrap()
                .widgets
                .iter()
                .find(|widget| widget.name == "pie")
                .unwrap()
                .zoom,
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

        // The game band is a read-only reference and cannot be selected.
        let selected_before = tab.preview_selected.clone();
        let detail_before = tab.detail_widget.clone();
        let _ = update(
            &mut tab,
            Message::PreviewSelect("game".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.preview_selected, selected_before);
        assert_eq!(tab.detail_widget, detail_before);
        assert_ne!(tab.detail_widget, "game");

        // Defensive: even a stale game selection cannot edit its placement.
        tab.detail_widget = "game".into();
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        assert!(
            shared.error_text().contains("stays centred"),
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
    fn virtual_mode_derives_game_band_without_stored_game_in_manual_and_flow_paths() {
        for manual in [false, true] {
            let mode = ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(ModeProjector {
                    widgets: vec![super::widget("pie")],
                    extra: if manual {
                        BTreeMap::from([(MANUAL_MODE_KEY.to_string(), Value::Bool(true))])
                    } else {
                        BTreeMap::new()
                    },
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            };
            let data = data_with(profile_with_modes(&[("boat", mode)]));
            let mut tab = Tab::default();
            tab.sync(&data.config);
            assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
            // Even if the draft's stored widget list omits `game`, the virtual
            // output still derives it for preview/flow/reference/overlap.
            tab.mode_drafts
                .get_mut("boat")
                .unwrap()
                .widgets
                .retain(|widget| widget.name != "game");
            let draft = tab.mode_drafts["boat"].clone();
            assert_eq!(tab.preview_names(), ["game", "pie"]);
            let (_, game, _) = tab.preview_inputs(&data, &[], &draft);
            assert_eq!(game.map(|rect| rect.to_array()), Some([768, 0, 384, 1080]));
            let editor = tab.preview_editor(&data, &[]);
            let game = editor
                .widgets
                .iter()
                .find(|widget| widget.name == "game")
                .unwrap_or_else(|| panic!("missing automatic game box (manual={manual})"));
            assert_eq!(game.size, [384.0, 1080.0]);
            assert_eq!(game.dst, [768.0, 0.0]);
            let guides = tab.reference_guides(&data, &[], "pie");
            assert!(
                guides.iter().any(|guide| guide.name == "game"),
                "virtual game band must be a reference guide (manual={manual})"
            );
        }
    }

    #[test]
    fn saving_virtual_mode_persists_automatic_game_widget() {
        let mode = ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector: Some(ModeProjector {
                widgets: vec![super::widget("pie")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap();
        assert_eq!(setup.widget_names(), ["game", "pie"]);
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
    fn a_custom_widget_is_placed_by_the_automatic_core_flow() {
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
        let layout = tab
            .preview_flow_layout(&data, &[], &tab.mode_drafts["boat"])
            .unwrap();
        let rect = layout.rects["clock"];
        assert_eq!(shown.dst, [rect.x as f64, rect.y as f64]);
        assert_eq!(shown.size, [rect.w as f64, rect.h as f64]);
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
        let flow = tab.effective_flow(&data, &[], draft);
        let (placed, warnings) =
            place_preview(&tab.mode, geometry.projector, game, &specs, draft, &flow);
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
    fn the_preview_scales_flow_widgets_with_the_configured_gui_scale() {
        let data = data_with(profile_with_modes(&[(
            "flat",
            ModeConfig {
                size: Some("640x480".into()),
                projector: Some(ModeProjector {
                    widgets: ["eyeZoom", "eCounter"]
                        .iter()
                        .map(|name| ProjectorWidget {
                            name: (*name).to_string(),
                            ..ProjectorWidget::default()
                        })
                        .collect(),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let monitors = [MonitorInfo {
            name: "DP-1".into(),
            width: 2560.0,
            height: 1440.0,
            ..MonitorInfo::default()
        }];
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.mode = "flat".into();

        tab.client_options = ClientOptions {
            gui_scale: 1,
            force_unicode_font: false,
        };
        let one = tab.preview_editor(&data, &monitors);
        let one_counter = one
            .widgets
            .iter()
            .find(|widget| widget.name == "eCounter")
            .expect("eCounter preview box");
        assert_eq!(one_counter.source_size, [23.0, 7.0]);
        assert_eq!(one_counter.size, [245.0, 75.0]);

        tab.client_options = ClientOptions {
            gui_scale: 2,
            force_unicode_font: false,
        };
        let two = tab.preview_editor(&data, &monitors);
        let two_counter = two
            .widgets
            .iter()
            .find(|widget| widget.name == "eCounter")
            .expect("eCounter preview box");
        assert_eq!(two_counter.source_size, [46.0, 14.0]);
        assert_eq!(two_counter.size, [491.0, 149.0]);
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
    fn eye_zoom_auto_flow_uses_computed_panel_and_disables_legacy_drag() {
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
        // The automatic token flow owns placement and size; legacy drag/resize
        // stays disabled until the flow is customised with flow locks.
        assert!(!eye.movable);
        assert!(!eye.resizable);
    }

    #[test]
    fn manual_mode_edits_position_and_size_and_saves_without_flow() {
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
        assert!(!eye.resizable);

        let _ = update(
            &mut tab,
            Message::PreviewSelect("eyeZoom".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].manual);
        let _ = update(
            &mut tab,
            Message::ManualX("100".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ManualY("50".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorWidth("1200".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("1600".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let eye_saved = widget(&tab.mode_drafts["boat"], "eyeZoom");
        assert_eq!(eye_saved.anchor, Some(ProjectorAnchor::TopLeft));
        assert_eq!(eye_saved.offset, Some([100, 50]));
        assert_eq!(eye_saved.size, Some([1200, 1600]));
        assert_eq!(eye_saved.zoom, None);
        let placed = tab.preview_editor(&data, &[]);
        let eye = placed
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.dst, [100.0, 50.0]);
        assert_eq!(eye.size, [1200.0, 1600.0]);
        assert!(eye.resizable);
        assert!(!eye.aspect_locked);

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap();
        assert!(setup.flow.is_none());
        assert_eq!(
            setup.extra.get("manualMode").and_then(Value::as_bool),
            Some(true)
        );
        let eye = setup
            .widgets
            .iter()
            .find(|widget| widget.name == "eyeZoom")
            .unwrap();
        assert_eq!(eye.size, Some([1200, 1600]));
    }

    #[test]
    fn manual_aspect_lock_keeps_ratio_while_unlocked_resize_is_free() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::EditorWidth("638".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("438".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert_eq!(pie.size, Some([638, 438]));

        let unlocked = tab.preview_editor(&data, &[]);
        let pie = unlocked
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert!(pie.resizable);
        assert!(!pie.aspect_locked);

        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ManualX("40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ManualY("30".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorWidth("1276".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("438".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert_eq!(pie.size, Some([1276, 876]));
        assert_eq!(pie.offset, Some([40, 30]));
        let locked = tab.preview_editor(&data, &[]);
        let pie = locked
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert!(pie.resizable);
        assert!(pie.aspect_locked);
    }

    #[test]
    fn manual_aspect_lock_enter_and_apply_use_the_exact_stored_ratio() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::EditorWidth("413".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("257".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([413, 257])
        );

        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget_manual_aspect_ratio(widget(&tab.mode_drafts["boat"], "pie")),
            Some([413.0, 257.0])
        );

        let _ = update(
            &mut tab,
            Message::EditorWidth("700".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Width),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([700, 436])
        );
        assert_eq!(tab.editor_width, "700");
        assert_eq!(tab.editor_height, "436");
        assert_eq!(
            widget_manual_aspect_ratio(widget(&tab.mode_drafts["boat"], "pie")),
            Some([413.0, 257.0])
        );

        let _ = update(
            &mut tab,
            Message::EditorWidth("413".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Width),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([413, 257])
        );

        let _ = update(
            &mut tab,
            Message::EditorHeight("800".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Height),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([1286, 800])
        );
        assert_eq!(tab.editor_width, "1286");
        assert_eq!(tab.editor_height, "800");

        let _ = update(
            &mut tab,
            Message::EditorWidth("500".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([500, 311])
        );
        assert_eq!(
            widget_manual_aspect_ratio(widget(&tab.mode_drafts["boat"], "pie")),
            Some([413.0, 257.0])
        );
    }

    #[test]
    fn manual_aspect_ratio_persists_through_save_and_reload() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::EditorWidth("413".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("257".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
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
        assert!(widget_manual_aspect_locked(pie));
        assert_eq!(widget_manual_aspect_ratio(pie), Some([413.0, 257.0]));

        let mut reloaded = Tab::default();
        reloaded.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut reloaded,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let editor = reloaded.preview_editor(&data, &[]);
        let pie = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert!(pie.aspect_locked);
        assert_eq!(pie.aspect_ratio, Some([413.0, 257.0]));
        let _ = update(
            &mut reloaded,
            Message::EditorWidth("700".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut reloaded,
            Message::EditorSizeSubmit(SizeAxis::Width),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&reloaded.mode_drafts["boat"], "pie").size,
            Some([700, 436])
        );
    }

    #[test]
    fn manual_unlocked_enter_resizes_freely_and_unlock_clears_the_ratio() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
            &mut data,
            &mut shared,
        );
        assert!(
            widget(&tab.mode_drafts["boat"], "pie")
                .extra
                .contains_key("manualAspectRatio")
        );
        let _ = update(
            &mut tab,
            Message::ManualAspectLock(false),
            &mut data,
            &mut shared,
        );
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert!(!widget_manual_aspect_locked(pie));
        assert_eq!(widget_manual_aspect_ratio(pie), None);

        let _ = update(
            &mut tab,
            Message::EditorWidth("123".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("456".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Width),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([123, 456])
        );
        let _ = update(
            &mut tab,
            Message::EditorWidth("200".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("300".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Height),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([200, 300])
        );
    }

    #[test]
    fn manual_canvas_metadata_carries_the_locked_aspect_ratio() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::EditorWidth("413".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("257".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
            &mut data,
            &mut shared,
        );
        let editor = tab.preview_editor(&data, &[]);
        let pie = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert!(pie.aspect_locked);
        assert_eq!(pie.aspect_ratio, Some([413.0, 257.0]));

        let _ = update(
            &mut tab,
            Message::PreviewResizePlaced {
                name: "pie".into(),
                size: [700, 436],
                anchor: ProjectorAnchor::TopLeft,
                offset: [100, 100],
            },
            &mut data,
            &mut shared,
        );
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert_eq!(pie.size, Some([700, 436]));
        assert_eq!(widget_manual_aspect_ratio(pie), Some([413.0, 257.0]));
    }

    #[test]
    fn manual_snap_toggle_reaches_the_preview_editor() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        assert!(tab.preview_editor(&data, &[]).snap);
        let _ = update(
            &mut tab,
            Message::PreviewSnap(false),
            &mut data,
            &mut shared,
        );
        assert!(!tab.preview_editor(&data, &[]).snap);
        let _ = update(&mut tab, Message::PreviewSnap(true), &mut data, &mut shared);
        assert!(tab.preview_editor(&data, &[]).snap);
    }

    #[test]
    fn switching_manual_mode_off_requires_confirmation_and_clears_manual_fields() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].manual);
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert!(pie.anchor.is_some());
        assert!(pie.size.is_some());

        let _ = update(&mut tab, Message::ManualMode(false), &mut data, &mut shared);
        assert!(tab.manual_pending_off);
        assert!(tab.mode_drafts["boat"].manual);
        let _ = update(&mut tab, Message::ManualOffCancel, &mut data, &mut shared);
        assert!(!tab.manual_pending_off);
        assert!(tab.mode_drafts["boat"].manual);

        let _ = update(&mut tab, Message::ManualMode(false), &mut data, &mut shared);
        let _ = update(&mut tab, Message::ManualOffConfirm, &mut data, &mut shared);
        assert!(!tab.mode_drafts["boat"].manual);
        assert!(!tab.mode_drafts["boat"].extra.contains_key("manualMode"));
        let pie = widget(&tab.mode_drafts["boat"], "pie");
        assert_eq!(pie.anchor, None);
        assert_eq!(pie.size, None);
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

        assert_eq!(shown.source_size, [50.0, 20.0]);

        // The automatic token flow places the custom widget through the core,
        // not through the legacy anchor/offset/zoom destination.
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts[&tab.mode])
            .unwrap();
        let rect = layout.rects["clock"];
        assert_eq!(shown.dst, [rect.x as f64, rect.y as f64]);
        assert_eq!(shown.size, [rect.w as f64, rect.h as f64]);

        let (geometry, gui_scale) = tab.preview_geometry(&data, &monitors);
        let draft = &tab.mode_drafts[&tab.mode];
        let setup = setup_selection(draft);
        let specs = projector::widget_specs(&setup, &geometry, gui_scale);
        let (_, game, _) = tab.preview_inputs(&data, &monitors, draft);
        let flow = tab.effective_flow(&data, &monitors, draft);
        let (placed, _warnings) =
            place_preview(&tab.mode, geometry.projector, game, &specs, draft, &flow);
        let expected = placed
            .iter()
            .find(|pane| pane.name() == "clock")
            .expect("core places the custom widget");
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
        let mut mode = tall_region_mode();
        let fixed = SourceAnchor::Fixed.mapping();
        if let Some(setup) = mode.projector.as_mut() {
            for widget in &mut setup.widgets {
                widget.reference = Some([42, 114, 69, 21]);
                widget.reference_mapping = Some(fixed);
            }
            for custom in &mut setup.custom {
                custom.reference = Some([42, 114, 69, 21]);
                custom.reference_mapping = Some(fixed);
            }
        }
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        // The stored band crop (y = 7766) is shown on the 1080p reference at
        // y = 7766 - 7652 = 114 with the fixed anchor.
        assert_eq!(tab.region_form.src, "42, 114, 69, 21");
        assert_eq!(tab.region_form.source_anchor, SourceAnchorChoice::Fixed);
        assert_eq!(tab.region_form.mapping, SourceAnchor::Fixed.mapping());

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
            Message::RegionSourceAnchor(SourceAnchorChoice::Fixed),
            &mut data,
            &mut shared,
        );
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
    fn an_explicit_fixed_selection_is_unchanged_in_an_ordinary_mode() {
        // No band: explicit Fixed pixels on a 1080p mode keeps the selected pixels.
        let mut data = data_with(profile_with_modes(&[("flat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSourceAnchor(SourceAnchorChoice::Fixed),
            &mut data,
            &mut shared,
        );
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
    fn applying_a_region_applies_to_all_modes_by_default() {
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
            Message::RegionSourceAnchor(SourceAnchorChoice::Fixed),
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
        assert_eq!(boat.reference_mapping, Some(SourceAnchor::Fixed.mapping()));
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
        assert_eq!(boat.src, Some([33, 500, 13, 13]));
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
        for message in [
            Message::RegionName("tower".into()),
            Message::RegionSrc("100, 100, 40, 40".into()),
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
            [33, 33, 13, 13]
        );
        assert_eq!(
            tab.mode_drafts["flat"]
                .custom
                .iter()
                .find(|custom| custom.name == "tower")
                .unwrap()
                .src,
            [133, 133, 53, 53]
        );
        for mode in ["boat", "flat"] {
            let custom = tab.mode_drafts[mode]
                .custom
                .iter()
                .find(|custom| custom.name == "tower")
                .unwrap();
            assert_eq!(
                custom.reference_mapping,
                Some(SourceAnchor::Scale.mapping()),
                "{mode}"
            );
            assert_eq!(custom.anchor, ProjectorAnchor::Center, "{mode}");
            assert_eq!(custom.offset, None, "{mode}");
            assert_eq!(custom.zoom, None, "{mode}");
        }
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
    fn background_extensions_accept_static_formats_but_not_gif() {
        for name in ["bg.png", "bg.JPG", "bg.jpeg", "bg.webp", "bg.bmp"] {
            assert!(
                has_background_extension(Path::new(name)),
                "{name} should be accepted"
            );
        }
        assert!(!has_background_extension(Path::new("bg.gif")));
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
    fn the_region_picker_applies_source_and_preserves_output_placement() {
        let mut mode = region_mode();
        if let Some(setup) = mode.projector.as_mut() {
            let widget = setup
                .widgets
                .iter_mut()
                .find(|widget| widget.name == "clock")
                .unwrap();
            widget.size = Some([200, 80]);
            widget.cursor = Some(true);
            widget.overlay_width = Some(7);
            let custom = setup
                .custom
                .iter_mut()
                .find(|custom| custom.name == "clock")
                .unwrap();
            custom.anchor = ProjectorAnchor::BottomRight;
            custom.offset = Some([3, 4]);
            custom.zoom = Some([2, 2]);
            custom.cursor = Some(true);
            custom.overlay_width = Some(7);
        }
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        let _ = update(
            &mut tab,
            Message::RegionSrc("10, 20, 100, 50".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let widget = draft.widgets.iter().find(|w| w.name == "clock").unwrap();
        assert_eq!(widget.src, Some([13, 27, 133, 67]));
        assert_eq!(widget.anchor, Some(ProjectorAnchor::TopLeft));
        assert_eq!(widget.offset, Some([10, 10]));
        assert_eq!(widget.zoom, Some([4, 4]));
        assert_eq!(widget.size, Some([200, 80]));
        assert_eq!(widget.cursor, Some(true));
        assert_eq!(widget.overlay_width, Some(7));
        let custom = draft.custom.iter().find(|c| c.name == "clock").unwrap();
        assert_eq!(custom.src, [13, 27, 133, 67]);
        assert_eq!(custom.anchor, ProjectorAnchor::BottomRight);
        assert_eq!(custom.offset, Some([3, 4]));
        assert_eq!(custom.zoom, Some([2, 2]));
        assert_eq!(custom.cursor, Some(true));
        assert_eq!(custom.overlay_width, Some(7));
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
        assert_eq!(widget.src, Some([13, 27, 40, 53]));
    }

    #[test]
    fn a_new_custom_widget_is_created_with_centre_defaults_from_the_region_picker() {
        let mut data = data_with(profile_with_modes(&[("boat", region_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        assert_eq!(tab.region_form.source_anchor, SourceAnchorChoice::Scale);
        assert_eq!(tab.region_form.mapping, SourceAnchor::Scale.mapping());
        for message in [
            Message::RegionName("tower".into()),
            Message::RegionSrc("100, 100, 40, 40".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let custom = draft.custom.iter().find(|c| c.name == "tower").unwrap();
        assert_eq!(custom.src, [133, 133, 53, 53]);
        assert_eq!(
            custom.reference_mapping,
            Some(SourceAnchor::Scale.mapping())
        );
        assert_eq!(custom.anchor, ProjectorAnchor::Center);
        assert_eq!(custom.offset, None);
        assert_eq!(custom.zoom, None);
        assert_eq!(custom.cursor, None);
        assert_eq!(custom.overlay_width, None);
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
    fn eyezoom_columns_apply_to_every_mode_showing_eyezoom_and_ignore_other_fields() {
        let mut first = sized_mode("1920x1080", "eyeZoom");
        if let Some(setup) = first.projector.as_mut() {
            setup.widgets.push(super::widget("pie"));
        }
        let mut data = data_with(profile_with_modes(&[
            ("a", first),
            ("b", sized_mode("384x16384", "eyeZoom")),
            ("other", sized_mode("1920x1080", "pie")),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert_eq!(tab.region_widget, "eyeZoom");
        assert!(tab.region_shows_eyezoom_columns());
        for message in [
            Message::RegionOverlayWidth("6".into()),
            Message::RegionSrc("1, 2, 3, 4".into()),
            Message::RegionSourceAnchor(SourceAnchorChoice::Fixed),
            Message::RegionName("renamed".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert!(
            shared.notice_text().contains("other (widget not shown)"),
            "{}",
            shared.notice_text()
        );

        for mode in ["a", "b"] {
            let widget = tab.mode_drafts[mode]
                .widgets
                .iter()
                .find(|widget| widget.name == "eyeZoom")
                .unwrap();
            assert_eq!(widget.overlay_width, Some(6), "{mode}");
            assert_eq!(widget.src, None, "{mode}");
            assert_eq!(widget.anchor, None, "{mode}");
            assert_eq!(widget.offset, None, "{mode}");
            assert_eq!(widget.zoom, None, "{mode}");
            assert_eq!(widget.size, None, "{mode}");
            assert_eq!(widget.reference, None, "{mode}");
        }
        assert!(
            tab.mode_drafts["other"]
                .widgets
                .iter()
                .find(|widget| widget.name == "pie")
                .unwrap()
                .overlay_width
                .is_none()
        );

        let _ = update(
            &mut tab,
            Message::RegionWidgetSelected("pie".into()),
            &mut data,
            &mut shared,
        );
        assert!(!tab.region_shows_eyezoom_columns());
    }

    #[test]
    fn custom_widgets_hide_eyezoom_columns_and_preserve_existing_overlay_width() {
        let mut mode = region_mode();
        if let Some(setup) = mode.projector.as_mut() {
            setup
                .widgets
                .iter_mut()
                .find(|widget| widget.name == "clock")
                .unwrap()
                .overlay_width = Some(7);
            setup
                .custom
                .iter_mut()
                .find(|custom| custom.name == "clock")
                .unwrap()
                .overlay_width = Some(7);
        }
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert_eq!(tab.region_widget, "clock");
        assert!(!tab.region_shows_eyezoom_columns());
        let _ = update(&mut tab, Message::RegionNew, &mut data, &mut shared);
        assert!(!tab.region_shows_eyezoom_columns());

        let _ = update(
            &mut tab,
            Message::RegionWidgetSelected("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionOverlayWidth("2".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionSrc("10, 20, 30, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let draft = &tab.mode_drafts["boat"];
        let widget = draft.widgets.iter().find(|w| w.name == "clock").unwrap();
        assert_eq!(widget.overlay_width, Some(7));
        let custom = draft.custom.iter().find(|c| c.name == "clock").unwrap();
        assert_eq!(custom.overlay_width, Some(7));
        assert_eq!(custom.src, [13, 27, 40, 53]);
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
    fn renaming_a_custom_widget_fans_out_across_modes_and_flow_tokens() {
        let mut first = region_mode();
        if let Some(setup) = first.projector.as_mut() {
            setup.flow = Some(ProjectorFlow {
                zones: BTreeMap::from([(
                    "right".to_string(),
                    vec![vec![FlowToken::widget("clock")]],
                )]),
                ..ProjectorFlow::default()
            });
        }
        let second = region_mode();
        let mut data = data_with(profile_with_modes(&[("boat", first), ("flat", second)]));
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

        for mode in ["boat", "flat"] {
            let draft = &tab.mode_drafts[mode];
            assert!(draft.custom.iter().any(|c| c.name == "stopwatch"), "{mode}");
            assert!(!draft.custom.iter().any(|c| c.name == "clock"), "{mode}");
            assert!(
                draft.widgets.iter().any(|w| w.name == "stopwatch"),
                "{mode}"
            );
            assert!(!draft.widgets.iter().any(|w| w.name == "clock"), "{mode}");
        }
        let token = &tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right"][0][0];
        assert_eq!(token.widget, "stopwatch");
        assert_eq!(token.uid.as_deref(), Some("stopwatch"));
        assert_eq!(tab.region_widget, "stopwatch");
        assert_eq!(tab.detail_widget, "stopwatch");
    }

    #[test]
    fn renaming_a_custom_widget_rejects_collisions_in_any_affected_mode() {
        let first = region_mode();
        let mut second = region_mode();
        if let Some(setup) = second.projector.as_mut() {
            setup.custom.push(custom_widget("timer"));
        }
        let mut data = data_with(profile_with_modes(&[("boat", first), ("flat", second)]));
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
            Message::RegionName("timer".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        assert!(
            tab.region_error
                .as_deref()
                .is_some_and(|error| error.contains("already exists")),
            "{:?}",
            tab.region_error
        );
        for mode in ["boat", "flat"] {
            let draft = &tab.mode_drafts[mode];
            assert!(draft.custom.iter().any(|c| c.name == "clock"), "{mode}");
            assert!(!draft.custom.iter().any(|c| c.name == "timer") || mode == "flat");
            assert!(draft.widgets.iter().any(|w| w.name == "clock"), "{mode}");
        }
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
    fn builtin_region_picker_is_read_only_and_apply_does_not_overwrite() {
        let mut mode = sized_mode("384x16384", "eCounter");
        mode.virtual_output = Some(true);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        // The computed boat-eye E counter (14,38,23,7) shows on the s=3
        // reference as (42,114,69,21), but only as a read-only summary.
        assert_eq!(tab.region_form.src, "42, 114, 69, 21");

        for message in [
            Message::RegionSrc("1, 2, 3, 4".into()),
            Message::RegionSourceAnchor(SourceAnchorChoice::Fixed),
            Message::RegionName("renamed".into()),
            Message::RegionOverlayWidth("6".into()),
            Message::RegionDrag { src: [1, 2, 3, 4] },
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        assert_eq!(tab.region_form.src, "42, 114, 69, 21");

        let before = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "eCounter")
            .unwrap()
            .clone();
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());

        let widget = tab.mode_drafts["boat"]
            .widgets
            .iter()
            .find(|widget| widget.name == "eCounter")
            .unwrap();
        assert_eq!(widget.src, before.src);
        assert_eq!(widget.anchor, before.anchor);
        assert_eq!(widget.offset, before.offset);
        assert_eq!(widget.zoom, before.zoom);
        assert_eq!(widget.size, before.size);
        assert_eq!(widget.overlay_width, before.overlay_width);
        assert_eq!(widget.reference, before.reference);
        assert_eq!(widget.reference_mapping, before.reference_mapping);
        assert_eq!(widget.name, "eCounter");
        assert!(!tab.mode_drafts["boat"].dirty);
    }

    #[test]
    fn reference_region_builtin_guides_show_exact_defaults_and_stay_read_only() {
        let expected = [
            ("coords", [72.0, 273.0, 566.0, 26.0]),
            ("chunkCoords", [106.0, 327.0, 256.0, 28.0]),
            ("blockCoords", [96.0, 300.0, 289.0, 27.0]),
            ("facing", [111.0, 354.0, 684.0, 26.0]),
        ];
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: expected
                    .iter()
                    .map(|(name, _)| super::widget(name))
                    .collect(),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("m", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let guides = tab.reference_guides(&data, &[], "coords");
        for (name, rect) in expected {
            let guide = guides
                .iter()
                .find(|guide| guide.name == name)
                .unwrap_or_else(|| panic!("missing guide {name}"));
            assert_eq!(guide.rect, rect, "{name}");
        }

        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        for (name, rect) in expected {
            let _ = update(
                &mut tab,
                Message::RegionWidgetSelected(name.into()),
                &mut data,
                &mut shared,
            );
            assert!(tab.region_widget_is_builtin(), "{name}");
            assert_eq!(
                tab.region_form.src,
                format!(
                    "{}, {}, {}, {}",
                    rect[0] as i32, rect[1] as i32, rect[2] as i32, rect[3] as i32
                ),
                "{name}"
            );
            let _ = update(
                &mut tab,
                Message::RegionSrc("1, 2, 3, 4".into()),
                &mut data,
                &mut shared,
            );
            assert_eq!(
                tab.region_form.src,
                format!(
                    "{}, {}, {}, {}",
                    rect[0] as i32, rect[1] as i32, rect[2] as i32, rect[3] as i32
                ),
                "{name}"
            );
        }
        let before = tab.mode_drafts["m"]
            .widgets
            .iter()
            .find(|widget| widget.name == "facing")
            .unwrap()
            .clone();
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let after = tab.mode_drafts["m"]
            .widgets
            .iter()
            .find(|widget| widget.name == "facing")
            .unwrap();
        assert_eq!(after.src, before.src);
        assert_eq!(after.reference, before.reference);
        assert_eq!(after.reference_mapping, before.reference_mapping);
        assert!(!tab.mode_drafts["m"].dirty);
    }

    #[test]
    fn region_picker_lists_and_previews_unused_default_widgets() {
        let mode = sized_mode("1920x1080", "pie");
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        let choices = tab.region_widget_choices();
        for name in [
            "coords",
            "chunkCoords",
            "blockCoords",
            "facing",
            "eCounter",
            "pie",
        ] {
            assert!(
                choices.contains(&name.to_string()),
                "{name} missing: {choices:?}"
            );
        }
        for (name, rect) in [
            ("coords", "72, 273, 566, 26"),
            ("chunkCoords", "106, 327, 256, 28"),
            ("blockCoords", "96, 300, 289, 27"),
            ("facing", "111, 354, 684, 26"),
        ] {
            let _ = update(
                &mut tab,
                Message::RegionWidgetSelected(name.into()),
                &mut data,
                &mut shared,
            );
            assert_eq!(tab.region_widget, name);
            assert_eq!(tab.region_form.src, rect, "{name}");
            assert!(tab.region_widget_is_builtin(), "{name}");
            assert!(!tab.region_geometry_editable(), "{name}");
        }
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.mode_drafts["flat"].dirty);
    }

    #[test]
    fn region_picker_opens_a_mode_without_widgets_on_a_default_region() {
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        assert_eq!(tab.region_widget, "eyeZoom");
        assert!(tab.region_widget_is_builtin());
        assert_eq!(tab.region_form.src, "945, 0, 30, 1080");
    }

    #[test]
    fn old_custom_f3_picker_displays_and_applies_gui_scale_mapping() {
        let selection = [107, 327, 278, 27];
        let old_mapping = SourceAnchor::Fixed.mapping();
        let expected_mapping = SourceAnchor::Scale.mapping();
        let mut mode = sized_mode("350x1080", "ChunkCoords");
        mode.projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                name: "ChunkCoords".into(),
                src: Some([107, 327, 243, 27]),
                reference: Some(selection),
                reference_mapping: Some(old_mapping),
                ..ProjectorWidget::default()
            }],
            custom: vec![CustomWidget {
                name: "ChunkCoords".into(),
                src: [107, 327, 278, 27],
                anchor: ProjectorAnchor::TopLeft,
                offset: None,
                zoom: None,
                cursor: None,
                overlay_width: None,
                reference: Some(selection),
                reference_mapping: Some(old_mapping),
                extra: BTreeMap::new(),
            }],
            ..ModeProjector::default()
        });
        let mut data = data_with(profile_with_modes(&[("tall", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert_eq!(tab.region_form.src, "107, 327, 278, 27");
        assert_eq!(tab.region_form.source_anchor, SourceAnchorChoice::Scale);
        assert_eq!(tab.region_form.mapping, expected_mapping);

        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(!tab.is_region_picker_open());
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        let widget = tab.mode_drafts["tall"]
            .widgets
            .iter()
            .find(|widget| widget.name == "ChunkCoords")
            .unwrap();
        assert_eq!(widget.src, Some([36, 109, 93, 9]));
        assert_eq!(widget.reference_mapping, Some(expected_mapping));
        let custom = tab.mode_drafts["tall"]
            .custom
            .iter()
            .find(|custom| custom.name == "ChunkCoords")
            .unwrap();
        assert_eq!(custom.src, [36, 109, 93, 9]);
        assert_eq!(custom.reference_mapping, Some(expected_mapping));
    }

    #[test]
    fn a_narrow_mode_clips_a_right_bottom_selection_with_a_warning() {
        let mut mode = region_mode();
        mode.size = Some("300x750".into());
        let mut data = data_with(profile_with_modes(&[("narrow", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        assert!(tab.is_region_picker_open());
        let _ = update(
            &mut tab,
            Message::RegionSrc("1600, 300, 40, 40".into()),
            &mut data,
            &mut shared,
        );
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
            .find(|widget| widget.name == "clock")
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
        assert_eq!(
            widget.reference_mapping,
            Some(SourceAnchor::Scale.mapping())
        );
        assert_eq!(widget.src, Some([133, 160, 53, 53]));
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
        assert_eq!(custom.src, [133, 160, 53, 53]);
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
        // Same reference and GUI-scale policy, per-mode effective src.
        assert_eq!(boat.reference, Some([100, 200, 40, 40]));
        assert_eq!(flat.reference, Some([100, 200, 40, 40]));
        assert_eq!(boat.reference_mapping, flat.reference_mapping);
        assert_eq!(boat.reference_mapping, Some(SourceAnchor::Scale.mapping()));
        assert_eq!(boat.src, Some([33, 67, 13, 13]));
        assert_eq!(flat.src, Some([133, 267, 53, 53]));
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
        assert_eq!(tab.region_form.src, "0, 0, 38, 15");
        assert_eq!(tab.region_form.source_anchor, SourceAnchorChoice::Scale);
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
        // The shown pie widget is untouched; a non-virtual draft has no game.
        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.region_widget_choices().contains(&"clock".to_string()));
    }
    fn flow_boat_mode() -> ModeConfig {
        ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector: Some(ModeProjector {
                widgets: [
                    "game",
                    "eyeZoom",
                    "pie",
                    "piePercent",
                    "eCounter",
                    "cCounter",
                    "coords",
                ]
                .iter()
                .map(|name| super::widget(name))
                .collect(),
                flow: None,
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    fn flow_with_pie_in_right_bottom() -> ProjectorFlow {
        let mut flow = projector_flow::default_boat_flow();
        let pie_row = flow.zones.get_mut("right-middle").unwrap().pop().unwrap();
        flow.zones.insert("right-bottom".to_string(), vec![pie_row]);
        flow
    }

    fn flow_boat_mode_with_pie_in_right_bottom() -> ModeConfig {
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow_with_pie_in_right_bottom());
        mode
    }

    fn token_pos(flow: &ProjectorFlow, name: &str) -> (String, usize, usize) {
        for (zone, rows) in &flow.zones {
            for (row_index, row) in rows.iter().enumerate() {
                for (col_index, token) in row.iter().enumerate() {
                    if token.kind == FlowTokenKind::Widget && token.widget == name {
                        return (zone.clone(), row_index, col_index);
                    }
                }
            }
        }
        panic!("missing flow token {name}");
    }

    fn flow_monitors() -> [MonitorInfo; 1] {
        [MonitorInfo {
            name: "DP-1".into(),
            width: 1920.0,
            height: 1080.0,
            ..MonitorInfo::default()
        }]
    }

    fn placement_rect(layout: &projector_flow::FlowLayout, uid: &str) -> projector_flow::FlowRect {
        layout
            .placements
            .iter()
            .find(|placement| !placement.unplaced && placement.uid.as_deref() == Some(uid))
            .map(|placement| placement.rect)
            .unwrap_or_else(|| panic!("missing placement {uid}"))
    }

    #[test]
    fn flow_draft_round_trips_and_reset_to_auto_and_revert() {
        let flow = projector_flow::default_boat_flow();
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow.clone());
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert_eq!(tab.mode_drafts["boat"].flow, Some(flow.clone()));

        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].dirty);

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let persisted = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap()
            .flow
            .clone();
        assert_eq!(persisted, tab.mode_drafts["boat"].flow);
        assert!(
            persisted.as_ref().unwrap().zones["right-top"][0][0]
                .locks
                .size
        );

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let _ = update(&mut tab, Message::EditorCancel, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].flow, persisted);

        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let _ = update(&mut tab, Message::Revert, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].flow, persisted);
        assert!(!tab.mode_drafts["boat"].dirty);
    }

    #[test]
    fn auto_flow_selects_orientation_from_window_ratio_and_widget_toggles() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert!(tab.mode_drafts["boat"].flow.is_none());
        let tall_flow = tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]);
        assert_eq!(tall_flow, projector_flow::default_boat_flow());
        let tall_layout = tab
            .preview_flow_layout(&data, &[], &tab.mode_drafts["boat"])
            .unwrap();
        assert_eq!(
            tall_layout.metrics.orientation,
            projector_flow::FlowOrientation::LeftRight
        );
        assert_eq!(tall_layout.rects["eyeZoom"].to_array(), [77, 135, 616, 810]);
        assert_eq!(
            tall_layout.rects["piePercent"].to_array(),
            [1664, 481, 88, 248]
        );

        // A wide/short window automatically switches to the 2x3 fields.
        tab.session_override = Some((1920, 420));
        let wide_layout = tab
            .preview_flow_layout(&data, &[], &tab.mode_drafts["boat"])
            .unwrap();
        assert_eq!(
            wide_layout.metrics.orientation,
            projector_flow::FlowOrientation::AboveBelow
        );
        let wide_flow = tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]);
        assert_eq!(wide_flow.zones["top-left"][0][0].widget, "cCounter");
        assert_eq!(wide_flow.zones["top-center"][0][0].widget, "eCounter");
        assert_eq!(wide_flow.zones["top-right"][0][0].widget, "coords");
        assert_eq!(
            wide_flow.zones["bottom-center"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["pie", "piePercent"]
        );
        tab.session_override = None;

        // Widget checklist edits keep flow None and update the automatic flow.
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "eyeZoom".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let without_eye = tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]);
        assert!(
            !without_eye
                .zones
                .get("left-middle")
                .is_some_and(|rows| !rows.is_empty())
        );
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "eyeZoom".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]),
            projector_flow::default_boat_flow()
        );
    }

    #[test]
    fn save_writes_auto_flow_custom_edits_persist_and_reset_restores_auto() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let expected = tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]);

        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::Auto),
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let persisted = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap()
            .flow
            .clone()
            .expect("saving an automatic layout persists the generated flow");
        assert_eq!(persisted, expected);
        projector_flow::validate_flow(&persisted).unwrap();

        // Editing a token materializes a custom override and persists it.
        let (zone, row, col) = token_pos(&expected, "pie");
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: zone.clone(),
                row,
                col,
            },
            &mut data,
            &mut shared,
        );
        let custom = tab.mode_drafts["boat"]
            .flow
            .clone()
            .expect("token edit materializes flow");
        assert_ne!(custom, expected);
        let locked = &custom.zones[&zone][row][col];
        assert_eq!(locked.widget, "pie");
        assert!(locked.locks.size);
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"]
                .projector
                .as_ref()
                .unwrap()
                .flow,
            Some(custom)
        );

        // Reset discards the custom override and restores the automatic flow.
        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].flow.is_none());
        assert_eq!(
            tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]),
            expected
        );
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"]
                .projector
                .as_ref()
                .unwrap()
                .flow,
            Some(expected)
        );
    }

    #[test]
    fn flow_position_lock_captures_and_unlocks_and_size_lock_toggles() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let widgets_before = tab.mode_drafts["boat"].widgets.clone();
        let baseline = tab
            .preview_flow_layout(&data, &[], &tab.mode_drafts["boat"])
            .unwrap()
            .rects["cCounter"];

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        let token = tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-top"][0][0].clone();
        assert!(token.locks.position);
        assert!(token.lock_rect.is_some());
        assert!(token.lock_output.is_some());
        assert_eq!(token.uid.as_deref(), Some("cCounter"));
        assert_eq!(tab.mode_drafts["boat"].widgets, widgets_before);
        let locked = tab
            .preview_flow_layout(&data, &[], &tab.mode_drafts["boat"])
            .unwrap()
            .rects["cCounter"];
        assert_eq!(locked, baseline);

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        let token = tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-top"][0][0].clone();
        assert!(!token.locks.position);
        assert!(token.lock_rect.is_none());
        assert!(token.lock_output.is_none());

        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-top"][0][0]
                .locks
                .size
        );
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            !tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-top"][0][0]
                .locks
                .size
        );
    }

    #[test]
    fn flow_lock_handlers_follow_migrated_legacy_zones_by_uid() {
        let legacy = ProjectorFlow {
            zones: BTreeMap::from([
                ("left".to_string(), vec![vec![FlowToken::widget("eyeZoom")]]),
                (
                    "right".to_string(),
                    vec![
                        vec![FlowToken::widget("cCounter")],
                        vec![FlowToken::widget("eCounter")],
                        vec![FlowToken::widget("coords")],
                        vec![FlowToken::widget("pie"), FlowToken::widget("piePercent")],
                    ],
                ),
            ]),
            ..ProjectorFlow::default()
        };
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(legacy);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);

        let editor = tab.preview_editor(&data, &monitors);
        let meta = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "coords")
            .and_then(|widget| widget.flow.clone())
            .expect("coords flow meta");
        assert_eq!(meta.uid, "coords");
        assert_eq!(
            (meta.zone.as_str(), meta.row, meta.col),
            ("right-middle", 1, 0)
        );
        let raw = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(raw.zones.contains_key("right"));
        assert!(!raw.zones.contains_key("right-middle"));

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: meta.zone.clone(),
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "coords").unwrap();
        assert_eq!(zone, "right");
        assert!(flow.zones[&zone][row][col].locks.position);
        assert!(flow.zones[&zone][row][col].lock_rect.is_some());
        assert!(flow.zones[&zone][row][col].lock_output.is_some());

        let editor = tab.preview_editor(&data, &monitors);
        let meta = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "coords")
            .and_then(|widget| widget.flow.clone())
            .expect("locked coords flow meta");
        assert!(meta.position_locked);

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: meta.zone.clone(),
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "coords").unwrap();
        assert!(!flow.zones[&zone][row][col].locks.position);
        assert!(flow.zones[&zone][row][col].lock_rect.is_none());
        assert!(flow.zones[&zone][row][col].lock_output.is_none());

        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: meta.zone.clone(),
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "coords").unwrap();
        assert!(flow.zones[&zone][row][col].locks.size);

        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: meta.zone,
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "coords").unwrap();
        assert!(!flow.zones[&zone][row][col].locks.size);

        for message in [
            Message::FlowLockPosition {
                zone: "missing".into(),
                row: 0,
                col: 0,
            },
            Message::FlowLockSize {
                zone: "missing".into(),
                row: 0,
                col: 0,
            },
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
            assert_eq!(tab.flow_error.as_deref(), Some("Token not found."));
        }
    }

    #[test]
    fn flow_lock_handlers_follow_orientation_switch_by_uid() {
        let flow = projector_flow::default_boat_flow();
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        tab.session_override = Some((1920, 420));
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);

        let editor = tab.preview_editor(&data, &monitors);
        let meta = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "cCounter")
            .and_then(|widget| widget.flow.clone())
            .expect("cCounter flow meta");
        assert_eq!(meta.uid, "cCounter");
        assert!(matches!(
            meta.zone.as_str(),
            "top-left"
                | "top-center"
                | "top-right"
                | "bottom-left"
                | "bottom-center"
                | "bottom-right"
        ));
        let raw = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(raw.zones.contains_key("right-top"));
        assert!(!raw.zones.contains_key(&meta.zone));

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: meta.zone.clone(),
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert_eq!(zone, "right-top");
        assert!(flow.zones[&zone][row][col].locks.position);
        assert!(flow.zones[&zone][row][col].lock_rect.is_some());
        assert!(flow.zones[&zone][row][col].lock_output.is_some());

        let editor = tab.preview_editor(&data, &monitors);
        let meta = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "cCounter")
            .and_then(|widget| widget.flow.clone())
            .expect("locked cCounter flow meta");
        assert!(meta.position_locked);

        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: meta.zone.clone(),
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert!(flow.zones[&zone][row][col].locks.size);

        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: meta.zone,
                row: meta.row,
                col: meta.col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert!(!flow.zones[&zone][row][col].locks.position);
        assert!(flow.zones[&zone][row][col].lock_rect.is_none());
        assert!(flow.zones[&zone][row][col].lock_output.is_none());
    }

    #[test]
    fn flow_gap_toggle_and_checklist_preserve_token_fields() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let effective = tab.effective_flow(&data, &[], &tab.mode_drafts["boat"]);
        let (zone, row, col) = token_pos(&effective, "cCounter");
        let pie_pos = token_pos(&effective, "pie");
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: zone.clone(),
                row,
                col,
            },
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: pie_pos.0,
                row: pie_pos.1,
                col: pie_pos.2,
            },
            &mut data,
            &mut shared,
        );
        {
            let flow = tab
                .mode_drafts
                .get_mut("boat")
                .unwrap()
                .flow
                .as_mut()
                .unwrap();
            let (zone, row, col) = projector_flow::flow_token_location(flow, "eCounter").unwrap();
            flow.zones.get_mut(&zone).unwrap()[row][col].size =
                Some(projector_flow::FlowSize { w: 200.0, h: 60.0 });
        }

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "cCounter" && token.kind != FlowTokenKind::Gap)
        );
        assert!(!flow.zones.contains_key("right-top"));
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["coords"], vec!["pie", "piePercent"]]
        );
        assert!(!flow.zones.contains_key("right-bottom"));
        assert_eq!(
            flow.zones["left-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eyeZoom"]]
        );
        let (zone, row, col) = projector_flow::flow_token_location(flow, "eCounter").unwrap();
        assert_eq!(
            flow.zones[&zone][row][col].size,
            Some(projector_flow::FlowSize { w: 200.0, h: 60.0 })
        );
        let pie = &flow.zones["right-middle"][2][0];
        assert!(pie.locks.size);
        assert_eq!(pie.uid.as_deref(), Some("pie"));
        assert!(
            !tab.mode_drafts["boat"]
                .widgets
                .iter()
                .any(|widget| widget.name == "cCounter")
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert_eq!(
            flow.zones["right-top"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["cCounter"]]
        );
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        let token = &flow.zones[&zone][row][col];
        assert_eq!((zone.as_str(), row, col), ("right-top", 0, 0));
        assert_eq!(token.kind, FlowTokenKind::Widget);
        assert_eq!(token.uid.as_deref(), Some("cCounter"));
        assert!(!token.locks.size);
        assert_eq!(token.size, None);
        assert!(flow.zones["right-middle"][2][0].locks.size);
        assert!(
            tab.mode_drafts["boat"]
                .widgets
                .iter()
                .any(|widget| widget.name == "cCounter")
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "piePercent".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["coords"], vec!["pie"]]
        );
        assert!(flow.zones["right-middle"][2][0].locks.size);
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "piePercent" && token.kind != FlowTokenKind::Gap)
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "pie".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(!flow.zones.contains_key("right-bottom"));
        assert_eq!(
            flow.zones["right-top"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["cCounter"]]
        );
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["coords"]]
        );
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "pie" && token.kind != FlowTokenKind::Gap)
        );
        assert!(
            !tab.mode_drafts["boat"]
                .widgets
                .iter()
                .any(|widget| widget.name == "pie" || widget.name == "piePercent")
        );
    }

    #[test]
    fn flow_checklist_uncheck_last_widget_resets_flow_and_reselect_restores_auto() {
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().widgets = vec![super::widget("cCounter")];
        mode.projector.as_mut().unwrap().flow = Some(ProjectorFlow {
            zones: BTreeMap::from([(
                "right".to_string(),
                vec![vec![FlowToken::widget("cCounter")]],
            )]),
            ..ProjectorFlow::default()
        });
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        assert!(tab.mode_drafts["boat"].flow.is_some());

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_none());
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game"]);
        let effective = tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]);
        assert!(effective.is_empty());
        assert!(
            effective
                .zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.kind != FlowTokenKind::Gap)
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_none());
        assert_eq!(
            tab.mode_drafts["boat"].widget_names(),
            vec!["game", "cCounter"]
        );
        let effective = tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]);
        assert_eq!(
            effective.zones["right-top"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["cCounter"]
        );
    }

    #[test]
    fn preview_uses_core_flow_placement_and_disables_legacy_drag() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let expected = [
            ("eyeZoom", "left-middle", 0, 0, [77.0, 135.0, 616.0, 810.0]),
            ("cCounter", "right-top", 0, 0, [1321.0, 152.0, 376.0, 56.0]),
            (
                "eCounter",
                "right-middle",
                0,
                0,
                [1321.0, 306.0, 184.0, 56.0],
            ),
            ("coords", "right-middle", 1, 0, [1321.0, 386.0, 566.0, 26.0]),
            ("pie", "right-middle", 2, 0, [1321.0, 436.0, 319.0, 338.0]),
            (
                "piePercent",
                "right-middle",
                2,
                1,
                [1664.0, 481.0, 88.0, 248.0],
            ),
        ];
        let editor = tab.preview_editor(&data, &monitors);
        for (name, zone, row, col, rect) in expected {
            let shown = editor
                .widgets
                .iter()
                .find(|widget| widget.name == name)
                .unwrap_or_else(|| panic!("missing preview box for {name}"));
            assert_eq!(shown.dst, [rect[0], rect[1]], "{name}");
            assert_eq!(shown.size, [rect[2], rect[3]], "{name}");
            let meta = shown.flow.as_ref().expect("flow metadata");
            assert_eq!(meta.uid, name);
            assert_eq!(meta.kind, FlowTokenKind::Widget);
            assert_eq!(meta.zone, zone);
            assert_eq!((meta.row, meta.col), (row, col));
            assert!(!shown.movable, "{name} must not legacy-drag in flow mode");
            assert!(
                !shown.resizable,
                "{name} must not legacy-resize in flow mode"
            );
            assert!(shown.is_flow_draggable(), "{name} should flow-drag");
        }
        let game = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "game")
            .expect("game pane preserved from core");
        assert!(game.flow.is_none());
        assert!(!game.movable && !game.resizable);

        // A legacy anchor/offset override is not publishable into flow placement.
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
        let after = tab.preview_editor(&data, &monitors);
        let pie = after
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.dst, [1321.0, 436.0]);
        assert_eq!(pie.size, [319.0, 338.0]);
    }

    #[test]
    fn flow_preview_draws_gaps_ensures_uids_and_builds_canvas_info() {
        let mut flow = projector_flow::default_boat_flow();
        {
            let token = &mut flow.zones.get_mut("right-middle").unwrap()[1][0];
            token.kind = FlowTokenKind::Gap;
            token.uid = None;
        }
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let before = tab.mode_drafts["boat"].flow.clone();
        let editor = tab.preview_editor(&data, &flow_monitors());
        let gap = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "coords")
            .expect("gap token box drawn");
        let meta = gap.flow.as_ref().unwrap();
        assert_eq!(meta.kind, FlowTokenKind::Gap);
        assert_eq!(meta.uid, "coords");
        assert_eq!(
            (meta.zone.as_str(), meta.row, meta.col),
            ("right-middle", 1, 0)
        );
        assert_eq!(projector_editor::token_label(gap), "coords (gap)");
        assert!(gap.is_flow_gap());
        assert!(gap.is_flow_draggable());
        assert_eq!(
            tab.mode_drafts["boat"].flow, before,
            "preview uid assignment must not mutate the draft"
        );
        assert_eq!(
            tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-middle"][1][0].uid,
            None
        );
        let info = editor.flow.as_ref().expect("flow canvas info");
        assert!(info.zones.iter().any(|zone| zone.label == "Left middle"));
        assert!(info.zones.iter().any(|zone| zone.label == "Right top"));
        assert!(info.game.is_some());
        assert!(info.guides.is_some());
    }

    #[test]
    fn flow_preview_carries_lock_metadata() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        for message in [
            Message::FlowLockSize {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            Message::FlowLockPosition {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let editor = tab.preview_editor(&data, &flow_monitors());
        let c_counter = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "cCounter")
            .unwrap();
        let meta = c_counter.flow.as_ref().unwrap();
        assert!(meta.locks.position);
        assert!(meta.locks.size);
        assert!(meta.position_locked);
        assert!(meta.fixed);
        assert!(meta.lock_rect.is_some());
        assert!(meta.lock_output.is_some());
        assert!(!c_counter.is_flow_draggable());
    }

    #[test]
    fn flow_drag_preview_vertical_gap_inserts_new_row_between_rows() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            flow_boat_mode_with_pie_in_right_bottom(),
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();

        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let coords = placement_rect(&layout, "coords");
        let pie = placement_rect(&layout, "pie");
        assert_eq!((coords.y + coords.h, pie.y), (593, 731));
        let pointer = [1400.0, 550.0];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "piePercent".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("drag preview");
        assert_eq!(preview.uid, "piePercent");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::NewRow {
                zone: "right-middle".into(),
                row_index: 1,
            }
        );
        assert!(!matches!(
            preview.target,
            projector_flow::FlowDropTarget::Dock { .. }
        ));
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "piePercent".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"]
            .flow
            .as_ref()
            .expect("drop materializes the flow");
        assert_eq!(
            projector_flow::flow_token_location(flow, "piePercent"),
            Some(("right-middle".into(), 1, 0))
        );
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["piePercent"], vec!["coords"]]
        );
        assert_eq!(
            flow.zones["right-bottom"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["pie"]]
        );
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.kind != FlowTokenKind::Gap)
        );
    }

    #[test]
    fn flow_drag_preview_reorder_dock_and_drop_materialize_the_flow() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("drag preview");
        assert_eq!(preview.uid, "coords");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::NewRow {
                zone: "right-top".into(),
                row_index: 0,
            }
        );
        let editor = tab.preview_editor(&data, &monitors);
        assert_eq!(
            editor.flow.as_ref().unwrap().drop.as_ref().unwrap().target,
            preview.target
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap().clone();
        assert_eq!(
            projector_flow::flow_token_location(&flow, "coords"),
            Some(("right-top".into(), 0, 0))
        );
        assert!(
            tab.mode_drafts["boat"]
                .widgets
                .iter()
                .any(|widget| widget.name == "coords")
        );

        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        tab.mode_drafts.get_mut("boat").unwrap().flow = Some(flow_with_pie_in_right_bottom());
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let pie = placement_rect(&layout, "pie");
        let before_pie = [
            pie.x as f64 + pie.w as f64 / 2.0 - 10.0,
            pie.y as f64 + 10.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: before_pie,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-bottom".into(),
                target_uid: "pie".into(),
                side: projector_flow::FlowDropSide::Before,
            }
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer: before_pie,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap().clone();
        let coords = projector_flow::flow_token_location(&flow, "coords").unwrap();
        let pie_pos = projector_flow::flow_token_location(&flow, "pie").unwrap();
        assert_eq!((coords.1, coords.2), (0, 0));
        assert_eq!((pie_pos.1, pie_pos.2), (0, 1));

        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        tab.mode_drafts.get_mut("boat").unwrap().flow = Some(flow_with_pie_in_right_bottom());
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let c_counter = placement_rect(&layout, "cCounter");
        let after_counter = [
            c_counter.x as f64 + c_counter.w as f64 / 2.0 + 10.0,
            c_counter.y as f64 + 10.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: after_counter,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-top".into(),
                target_uid: "cCounter".into(),
                side: projector_flow::FlowDropSide::After,
            }
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer: after_counter,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert_eq!(
            projector_flow::flow_token_location(flow, "coords"),
            Some(("right-top".into(), 0, 1))
        );
    }

    #[test]
    fn flow_drag_reorder_persists_per_mode_syncs_widgets_and_reloads() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", flow_boat_mode()),
            ("tall", flow_boat_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        assert!(tab.mode_drafts["tall"].flow.is_none());
        assert!(!tab.mode_drafts["tall"].dirty);

        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let c_counter = placement_rect(&layout, "cCounter");
        let pointer = [
            c_counter.x as f64 + c_counter.w as f64 / 2.0 + 8.0,
            c_counter.y as f64 + 10.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("reorder preview");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-top".into(),
                target_uid: "cCounter".into(),
                side: projector_flow::FlowDropSide::After,
            }
        );
        assert!(
            preview.proposal.contains_key("coords") && preview.proposal.contains_key("cCounter"),
            "the drag proposal reflows the target row and the dragged tile"
        );

        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"]
            .flow
            .as_ref()
            .expect("drag reorder materializes the flow")
            .clone();
        assert_eq!(
            projector_flow::flow_token_location(&flow, "coords"),
            Some(("right-top".into(), 0, 1))
        );
        assert_eq!(
            projector_flow::flow_token_location(&flow, "cCounter"),
            Some(("right-top".into(), 0, 0))
        );
        projector_flow::validate_flow(&flow).unwrap();
        let expected_order = [
            "game",
            "eyeZoom",
            "cCounter",
            "coords",
            "eCounter",
            "pie",
            "piePercent",
        ];
        assert_eq!(
            tab.mode_drafts["boat"].widget_names(),
            expected_order,
            "the synced widget list follows the new flow order"
        );
        assert!(tab.mode_drafts["tall"].flow.is_none());
        assert!(!tab.mode_drafts["tall"].dirty);

        let reflowed = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        assert!(reflowed.conflicts.is_empty(), "{:?}", reflowed.conflicts);
        let coords = reflowed
            .placements
            .iter()
            .find(|placement| placement.uid.as_deref() == Some("coords"))
            .expect("coords placed");
        let c_counter = reflowed
            .placements
            .iter()
            .find(|placement| placement.uid.as_deref() == Some("cCounter"))
            .expect("cCounter placed");
        assert_eq!(coords.row_index, c_counter.row_index);
        assert_eq!((coords.col_index, c_counter.col_index), (1, 0));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let persisted = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap();
        assert_eq!(persisted.flow, Some(flow.clone()));
        assert_eq!(
            persisted
                .widgets
                .iter()
                .map(|widget| widget.name.as_str())
                .collect::<Vec<_>>(),
            expected_order
        );
        assert!(
            data.config.as_ref().unwrap().mode_switch.modes["tall"]
                .projector
                .as_ref()
                .is_none_or(|setup| setup.flow.is_none()),
            "the reorder stays scoped to the edited mode"
        );

        let mut reloaded = Tab::default();
        reloaded.sync(&data.config);
        assert_eq!(reloaded.mode_drafts["boat"].flow, Some(flow));
        assert_eq!(reloaded.mode_drafts["boat"].widget_names(), expected_order);
        let reloaded_layout = reloaded
            .preview_flow_layout(&data, &monitors, &reloaded.mode_drafts["boat"])
            .unwrap();
        assert_eq!(
            placement_rect(&reloaded_layout, "coords"),
            placement_rect(&reflowed, "coords")
        );
    }

    #[test]
    fn flow_drop_moves_across_fields_and_migrates_orientation() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        tab.session_override = Some((1920, 420));
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        assert_eq!(
            layout.metrics.orientation,
            projector_flow::FlowOrientation::AboveBelow
        );
        let pie = placement_rect(&layout, "pie");
        let pointer = [
            pie.x as f64 + pie.w as f64 / 2.0 + 10.0,
            pie.y as f64 + 10.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "cCounter".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "bottom-center".into(),
                target_uid: "pie".into(),
                side: projector_flow::FlowDropSide::After,
            }
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "cCounter".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(
            flow.zones
                .keys()
                .all(|key| projector_flow::FIELD_ZONE_KEYS.contains(&key.as_str()))
        );
        let c_counter = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        let pie_pos = projector_flow::flow_token_location(flow, "pie").unwrap();
        assert_eq!(c_counter.0, "bottom-center");
        assert_eq!(c_counter.1, pie_pos.1);
        assert_eq!(c_counter.2, pie_pos.2 + 1);
        projector_flow::validate_flow(flow).unwrap();
    }

    #[test]
    fn flow_locked_drag_is_rejected_and_noop_drop_keeps_auto_flow() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        let before = tab.mode_drafts["boat"].flow.clone();
        assert!(
            before.as_ref().unwrap().zones["right-top"][0][0]
                .locks
                .position
        );
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "cCounter".into(),
                pointer: [1600.0, 960.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(matches!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Blocked { .. }
        ));
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "cCounter".into(),
                pointer: [1600.0, 960.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].flow, before);
        assert!(
            tab.flow_error
                .as_deref()
                .is_some_and(|error| error.contains("Position is locked"))
        );
        assert!(tab.flow_drag_preview.is_none());
        let _ = update(
            &mut tab,
            Message::FlowReject("manuell blockiert".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.flow_error.as_deref(), Some("manuell blockiert"));

        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let c_counter = placement_rect(&layout, "cCounter");
        let center = [
            c_counter.x as f64 + c_counter.w as f64 / 2.0,
            c_counter.y as f64 + c_counter.h as f64 / 2.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "cCounter".into(),
                pointer: center,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::NoOp
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "cCounter".into(),
                pointer: center,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_none());
        assert!(tab.flow_error.is_none());
        assert!(tab.flow_drag_preview.is_none());
    }

    #[test]
    fn flow_drag_cancel_and_preview_clear_reset_state() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.preview_selected.as_deref(), Some("pie"));
        assert_eq!(tab.detail_widget, "pie");
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [1600.0, 960.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_drag_preview.is_some());
        let _ = update(&mut tab, Message::FlowDragCancel, &mut data, &mut shared);
        assert!(tab.flow_drag_preview.is_none());
        let _ = update(&mut tab, Message::PreviewClear, &mut data, &mut shared);
        assert!(tab.preview_selected.is_none());
        assert!(tab.detail_widget.is_empty());
    }

    #[test]
    fn canvas_lock_handlers_work_after_drag_and_keep_selection() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::PreviewSelect("coords".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        let (zone, row, col) = projector_flow::flow_token_location(
            tab.mode_drafts["boat"].flow.as_ref().unwrap(),
            "coords",
        )
        .unwrap();
        assert_eq!((zone.as_str(), row, col), ("right-top", 0, 0));
        assert_eq!(tab.preview_selected.as_deref(), Some("coords"));
        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: zone.clone(),
                row,
                col,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let token = &tab.mode_drafts["boat"].flow.as_ref().unwrap().zones[&zone][row][col];
        assert!(token.locks.position);
        assert!(token.lock_rect.is_some());
        assert!(token.lock_output.is_some());
        assert_eq!(tab.preview_selected.as_deref(), Some("coords"));
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: zone.clone(),
                row,
                col,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["boat"].flow.as_ref().unwrap().zones[&zone][row][col]
                .locks
                .size
        );
        assert!(tab.flow_error.is_none());
        let editor = tab.preview_editor(&data, &monitors);
        assert!(editor.flow.is_some());
    }

    #[test]
    fn non_virtual_game_reserve_stays_visible_after_removing_all_widgets() {
        let mode = ModeConfig {
            size: Some("1920x300".into()),
            projector: Some(ModeProjector {
                widgets: vec![super::widget("pie")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("wide", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(tab.preview_editor(&data, &[]).flow.is_some());

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "pie".into(),
                selected: false,
            },
            &mut data,
            &mut Shared::default(),
        );
        let editor = tab.preview_editor(&data, &[]);
        assert!(editor.widgets.is_empty());
        let flow = editor
            .flow
            .as_ref()
            .expect("game reserve keeps the flow canvas");
        assert!(
            flow.game.is_some(),
            "reserved game window must stay visible"
        );
    }

    #[test]
    fn flow_drag_hysteresis_helpers_apply_deadbands_and_stickiness() {
        use projector_flow::{FlowDropSide, FlowDropTarget};
        let dock = FlowDropTarget::Dock {
            zone: "right".into(),
            target_uid: "pie".into(),
            side: FlowDropSide::Before,
        };
        let dock_after = FlowDropTarget::Dock {
            zone: "right".into(),
            target_uid: "pie".into(),
            side: FlowDropSide::After,
        };
        let dock_rect = [100.0, 100.0, 200.0, 100.0];
        let (state, changed) = resolve_flow_drag_hysteresis(
            None,
            "coords",
            [120.0, 150.0],
            dock.clone(),
            Some(dock_rect),
            false,
        );
        assert!(changed);
        assert_eq!(state.target, dock);
        assert_eq!(state.sticky_anchor, [120.0, 150.0]);

        let raw_swap = FlowDropTarget::Swap {
            target_uid: "pie".into(),
        };
        let (deadband, changed) = resolve_flow_drag_hysteresis(
            Some(&state),
            "coords",
            [121.0, 151.0],
            raw_swap.clone(),
            Some(dock_rect),
            false,
        );
        assert!(!changed);
        assert_eq!(deadband.target, dock);
        assert_eq!(deadband.sticky_anchor, [120.0, 150.0]);
        assert_eq!(deadband.last_pointer, [121.0, 151.0]);

        let (explicit, changed) = resolve_flow_drag_hysteresis(
            Some(&deadband),
            "coords",
            [123.0, 150.0],
            raw_swap.clone(),
            Some(dock_rect),
            false,
        );
        assert!(changed);
        assert_eq!(explicit.target, raw_swap);

        let zone_rect = [900.0, 0.0, 1020.0, 1080.0];
        let raw_new_row = FlowDropTarget::NewRow {
            zone: "right".into(),
            row_index: 1,
        };
        let (entered, changed) = resolve_flow_drag_hysteresis(
            Some(&deadband),
            "coords",
            [126.0, 150.0],
            raw_new_row.clone(),
            Some(zone_rect),
            false,
        );
        assert!(changed);
        assert_eq!(entered.target, raw_new_row);

        let next_row = FlowDropTarget::NewRow {
            zone: "right".into(),
            row_index: 2,
        };
        let (left_anchor, changed) = resolve_flow_drag_hysteresis(
            Some(&entered),
            "coords",
            [133.0, 150.0],
            next_row.clone(),
            Some(zone_rect),
            false,
        );
        assert!(changed);
        assert_eq!(left_anchor.target, next_row);

        let (fresh, _) = resolve_flow_drag_hysteresis(
            None,
            "coords",
            [150.0, 150.0],
            dock.clone(),
            Some(dock_rect),
            false,
        );
        let (_left_rect, changed) = resolve_flow_drag_hysteresis(
            Some(&fresh),
            "coords",
            [311.0, 150.0],
            FlowDropTarget::NewRow {
                zone: "right".into(),
                row_index: 3,
            },
            Some(zone_rect),
            false,
        );
        assert!(changed);

        let (side_state, _) = resolve_flow_drag_hysteresis(
            None,
            "coords",
            [180.0, 150.0],
            dock.clone(),
            Some(dock_rect),
            false,
        );
        let (side_kept, changed) = resolve_flow_drag_hysteresis(
            Some(&side_state),
            "coords",
            [203.0, 150.0],
            dock_after.clone(),
            Some(dock_rect),
            false,
        );
        assert!(!changed);
        assert_eq!(side_kept.target, dock);
        let (side_flipped, changed) = resolve_flow_drag_hysteresis(
            Some(&side_kept),
            "coords",
            [208.0, 150.0],
            dock_after.clone(),
            Some(dock_rect),
            false,
        );
        assert!(changed);
        assert_eq!(side_flipped.target, dock_after);

        let row0 = FlowDropTarget::NewRow {
            zone: "right".into(),
            row_index: 0,
        };
        let row2 = FlowDropTarget::NewRow {
            zone: "right".into(),
            row_index: 2,
        };
        let (row_state, _) = resolve_flow_drag_hysteresis(
            None,
            "coords",
            [1600.0, 20.0],
            row0,
            Some(zone_rect),
            false,
        );
        let (row_moved, changed) = resolve_flow_drag_hysteresis(
            Some(&row_state),
            "coords",
            [1605.0, 25.0],
            row2.clone(),
            Some(zone_rect),
            false,
        );
        assert!(changed);
        assert_eq!(row_moved.target, row2);
        let left_row = FlowDropTarget::NewRow {
            zone: "left".into(),
            row_index: 0,
        };
        let (row_zone, changed) = resolve_flow_drag_hysteresis(
            Some(&row_moved),
            "coords",
            [1603.0, 21.0],
            left_row.clone(),
            Some([0.0, 0.0, 1920.0, 1080.0]),
            false,
        );
        assert!(changed);
        assert_eq!(row_zone.target, left_row);
    }

    #[test]
    fn flow_drag_into_the_gap_above_pie_switches_to_new_row_immediately() {
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow_with_pie_in_right_bottom());
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let pie = placement_rect(&layout, "pie");
        let x = pie.x as f64 + pie.w as f64 / 2.0;

        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "eCounter".into(),
                pointer: [x, pie.y as f64 + 2.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(matches!(
            &tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock { target_uid, .. } if target_uid == "pie"
        ));

        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "eCounter".into(),
                pointer: [x, pie.y as f64 - 2.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::NewRow {
                zone: "right-bottom".into(),
                row_index: 0,
            }
        );
    }

    #[test]
    fn flow_escape_and_cancel_clear_preview_hysteresis_and_bump_epoch() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_drag_preview.is_some());
        assert!(tab.flow_drag_hysteresis.is_some());
        let epoch = tab.flow_drag_cancel_epoch;
        let _ = update(&mut tab, Message::FlowKeyEscape, &mut data, &mut shared);
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_drag_hysteresis.is_none());
        assert_eq!(tab.flow_drag_cancel_epoch, epoch + 1);

        let _ = update(
            &mut tab,
            Message::FlowModifiers(true),
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_shift);
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [1600.0, 20.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_drag_preview.is_some());
        let _ = update(&mut tab, Message::FlowDragCancel, &mut data, &mut shared);
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_drag_hysteresis.is_none());
        assert_eq!(tab.flow_drag_cancel_epoch, epoch + 2);
        assert!(tab.flow_shift);

        let _ = update(&mut tab, Message::EditorClose, &mut data, &mut shared);
        assert!(!tab.flow_shift);
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_drag_hysteresis.is_none());

        let _ = update(
            &mut tab,
            Message::FlowModifiers(true),
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_shift);
        let _ = update(
            &mut tab,
            Message::ModeSelected("boat".into()),
            &mut data,
            &mut shared,
        );
        assert!(!tab.flow_shift);
        assert!(tab.flow_drag_preview.is_none());
        assert!(tab.flow_drag_hysteresis.is_none());
    }

    #[test]
    fn flow_shift_swap_hover_and_drop_materialize_the_flow() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowModifiers(true),
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_shift);
        let before_flow = tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]);
        let coords_before = projector_flow::flow_token_location(&before_flow, "coords").unwrap();
        let pie_before = projector_flow::flow_token_location(&before_flow, "pie").unwrap();
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let pie = placement_rect(&layout, "pie");
        let pointer = [
            pie.x as f64 + pie.w as f64 / 2.0 + 5.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("swap preview");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::Swap {
                target_uid: "pie".into(),
            }
        );
        assert!(!preview.proposal.is_empty());
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert_eq!(
            projector_flow::flow_token_location(flow, "coords"),
            Some(pie_before.clone())
        );
        assert_eq!(
            projector_flow::flow_token_location(flow, "pie"),
            Some(coords_before)
        );
        projector_flow::validate_flow(flow).unwrap();
    }

    #[test]
    fn flow_gap_drop_fills_gap_materializes_source_gap_and_rejects_gap_source() {
        let mut flow = flow_with_pie_in_right_bottom();
        let coords_before = projector_flow::flow_token_location(&flow, "coords").unwrap();
        let mut gap = FlowToken::gap("piePercent");
        gap.uid = Some("gap-slot".into());
        flow.zones.get_mut("right-bottom").unwrap()[0][1] = gap;
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();

        let before = tab.mode_drafts["boat"].flow.clone();
        tab.flow_drag_preview = Some(FlowDragPreview {
            uid: "gap-slot".into(),
            pointer: [1600.0, 960.0],
            target: projector_flow::FlowDropTarget::Gap {
                zone: "right-bottom".into(),
                target_uid: "gap-slot".into(),
            },
            proposal: BTreeMap::new(),
        });
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "gap-slot".into(),
                pointer: [1600.0, 960.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].flow, before);
        assert_eq!(
            tab.flow_error.as_deref(),
            Some("Only widgets can fill a gap.")
        );
        assert!(tab.flow_drag_preview.is_none());

        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let gap_rect = placement_rect(&layout, "gap-slot");
        let pointer = [
            gap_rect.x as f64 + gap_rect.w as f64 / 2.0,
            gap_rect.y as f64 + gap_rect.h as f64 / 2.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("gap preview");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::Gap {
                zone: "right-bottom".into(),
                target_uid: "gap-slot".into(),
            }
        );
        assert!(!preview.proposal.is_empty());
        assert!(preview.proposal.contains_key("coords"));
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert_eq!(
            projector_flow::flow_token_location(flow, "coords"),
            Some(("right-bottom".into(), 0, 1))
        );
        assert!(projector_flow::flow_token_location(flow, "gap-slot").is_none());
        let source_gap = &flow.zones[&coords_before.0][coords_before.1][coords_before.2];
        assert_eq!(source_gap.kind, FlowTokenKind::Gap);
        assert_eq!(source_gap.widget, "coords");
        projector_flow::validate_flow(flow).unwrap();
    }

    #[test]
    fn flow_locked_target_blocks_before_valid_side_and_accepts_after() {
        let mut flow = flow_with_pie_in_right_bottom();
        {
            let right = flow.zones.get_mut("right-bottom").unwrap();
            right[0] = vec![FlowToken::widget("pie")];
            right.push(vec![FlowToken::widget("piePercent")]);
        }
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::FlowLockPosition {
                zone: "right-bottom".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["boat"].flow.as_ref().unwrap().zones["right-bottom"][0][0]
                .locks
                .position
        );
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let pie = placement_rect(&layout, "pie");
        let center = [
            pie.x as f64 + pie.w as f64 / 2.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: center,
            },
            &mut data,
            &mut shared,
        );
        let blocked = tab.flow_drag_preview.as_ref().expect("blocked preview");
        assert!(matches!(
            &blocked.target,
            projector_flow::FlowDropTarget::Blocked { reason }
                if reason.contains("no valid side")
        ));
        assert!(blocked.proposal.is_empty());

        let right_edge = [
            pie.x as f64 + pie.w as f64 - 5.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        ];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "piePercent".into(),
                pointer: right_edge,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-bottom".into(),
                target_uid: "pie".into(),
                side: projector_flow::FlowDropSide::After,
            }
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "piePercent".into(),
                pointer: right_edge,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let pie_loc = projector_flow::flow_token_location(flow, "pie").unwrap();
        let percent_loc = projector_flow::flow_token_location(flow, "piePercent").unwrap();
        assert_eq!(percent_loc.0, pie_loc.0);
        assert_eq!(percent_loc.1, pie_loc.1);
        assert_eq!(percent_loc.2, pie_loc.2 + 1);
        assert!(flow.zones[&pie_loc.0][pie_loc.1][pie_loc.2].locks.position);
        projector_flow::validate_flow(flow).unwrap();
    }

    #[test]
    fn flow_drag_preview_proposal_reflows_and_is_empty_for_blocked() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let committed_layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let committed_counter = placement_rect(&committed_layout, "cCounter");
        let pointer = [1600.0, 20.0];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "piePercent".into(),
                pointer,
            },
            &mut data,
            &mut shared,
        );
        let preview = tab.flow_drag_preview.as_ref().expect("proposal preview");
        assert_eq!(
            preview.target,
            projector_flow::FlowDropTarget::NewRow {
                zone: "right-top".into(),
                row_index: 0,
            }
        );
        assert!(!preview.proposal.is_empty());
        let draft = tab.mode_drafts["boat"].clone();
        let flow = tab.ensured_effective_flow(&data, &monitors, &draft);
        let mut expected_flow = flow.clone();
        projector_flow::apply_flow_drop(&mut expected_flow, "piePercent", &preview.target).unwrap();
        let expected_layout = tab
            .flow_layout_for_flow(&data, &monitors, &draft, &expected_flow)
            .unwrap();
        assert_eq!(
            preview.proposal.get("piePercent"),
            Some(&placement_rect(&expected_layout, "piePercent"))
        );
        assert_ne!(
            preview.proposal.get("cCounter"),
            Some(&committed_counter),
            "tokens below the new row must reflow in the proposal"
        );

        let _ = update(&mut tab, Message::FlowDragCancel, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: [-1.0, 10.0],
            },
            &mut data,
            &mut shared,
        );
        let blocked = tab.flow_drag_preview.as_ref().expect("blocked preview");
        assert!(matches!(
            blocked.target,
            projector_flow::FlowDropTarget::Blocked { .. }
        ));
        assert!(blocked.proposal.is_empty());
    }

    #[test]
    fn flow_drop_commits_the_last_shown_preview_target_across_side_deadband() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            flow_boat_mode_with_pie_in_right_bottom(),
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let pie = placement_rect(&layout, "pie");
        let center_x = pie.x as f64 + pie.w as f64 / 2.0;
        let y = pie.y as f64 + pie.h as f64 / 2.0;
        let before_pointer = [center_x - 4.0, y];
        let after_pointer = [center_x + 3.0, y];
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: before_pointer,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-bottom".into(),
                target_uid: "pie".into(),
                side: projector_flow::FlowDropSide::Before,
            }
        );
        let _ = update(
            &mut tab,
            Message::FlowDragHover {
                uid: "coords".into(),
                pointer: after_pointer,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_drag_preview.as_ref().unwrap().target,
            projector_flow::FlowDropTarget::Dock {
                zone: "right-bottom".into(),
                target_uid: "pie".into(),
                side: projector_flow::FlowDropSide::Before,
            },
            "the side deadband keeps the shown target"
        );
        let _ = update(
            &mut tab,
            Message::FlowTokenDrop {
                uid: "coords".into(),
                pointer: after_pointer,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let pie_loc = projector_flow::flow_token_location(flow, "pie").unwrap();
        let coords_loc = projector_flow::flow_token_location(flow, "coords").unwrap();
        assert_eq!(coords_loc.0, pie_loc.0);
        assert_eq!(coords_loc.1, pie_loc.1);
        assert_eq!(coords_loc.2 + 1, pie_loc.2);
    }

    fn boat_eye_preset_mode() -> ModeConfig {
        ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector_layout: Some(ProjectorLayout::Auto),
            projector: Some(ModeProjector {
                widgets: hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
                    .iter()
                    .map(|name| super::widget(name))
                    .collect(),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    fn tall_preset_mode() -> ModeConfig {
        ModeConfig {
            size: Some("350x750".into()),
            virtual_output: None,
            projector_layout: Some(ProjectorLayout::LeftRight),
            projector: Some(ModeProjector {
                widgets: hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
                    .iter()
                    .map(|name| super::widget(name))
                    .collect(),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        }
    }

    fn boat_tall_profile() -> Profile {
        profile_with_modes(&[
            ("boat", boat_eye_preset_mode()),
            ("tall", tall_preset_mode()),
        ])
    }

    #[test]
    fn mode_edits_leave_the_other_mode_untouched() {
        let mut data = data_with(boat_tall_profile());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let effective = tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]);
        let (zone, row, col) = token_pos(&effective, "pie");

        let _ = update(
            &mut tab,
            Message::FlowLockSize { zone, row, col },
            &mut data,
            &mut shared,
        );
        assert!(tab.mode_drafts["boat"].flow.is_some());
        assert!(tab.mode_drafts["tall"].flow.is_none());
        assert!(!tab.mode_drafts["tall"].dirty);

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "pie".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["tall"]
                .widget_names()
                .contains(&"pie".to_string())
        );
        assert!(!tab.mode_drafts["tall"].dirty);
    }

    #[test]
    fn widget_checklist_syncs_flow_removals_and_auto_selection() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let (zone, row, col) = token_pos(
            &tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]),
            "pie",
        );
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: zone.clone(),
                row,
                col,
            },
            &mut data,
            &mut shared,
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "eCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"eCounter".to_string())
        );
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "eCounter" && token.kind != FlowTokenKind::Gap)
        );
        assert!(
            flow.zones
                .values()
                .all(|rows| !rows.is_empty() && rows.iter().all(|row| !row.is_empty()))
        );
        let (zone, row, col) = projector_flow::flow_token_location(flow, "pie").unwrap();
        assert!(flow.zones[&zone][row][col].locks.size);

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "eCounter".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"eCounter".to_string())
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "eCounter").unwrap();
        let token = &flow.zones[&zone][row][col];
        assert_eq!(token.kind, FlowTokenKind::Widget);
        assert_eq!(token.uid.as_deref(), Some("eCounter"));

        let _ = update(&mut tab, Message::FlowResetAuto, &mut data, &mut shared);
        assert!(tab.mode_drafts["boat"].flow.is_none());
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "pie".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"pie".to_string())
        );
        assert!(tab.mode_drafts["boat"].dirty);
        let auto = tab.effective_flow(&data, &monitors, &tab.mode_drafts["boat"]);
        assert!(
            auto.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "pie" && token.kind != FlowTokenKind::Gap)
        );
    }

    #[test]
    fn flow_preview_carries_token_size_for_widgets_and_gaps() {
        let mut flow = projector_flow::default_boat_flow();
        let (zone, row, col) = projector_flow::flow_token_location(&flow, "cCounter").unwrap();
        flow.zones.get_mut(&zone).unwrap()[row][col].size =
            Some(projector_flow::FlowSize { w: 470.0, h: 70.0 });
        {
            let token = &mut flow.zones.get_mut("right-middle").unwrap()[1][0];
            *token = FlowToken::gap("coords");
            token.uid = Some("coords".to_string());
            token.size = Some(projector_flow::FlowSize { w: 424.0, h: 38.0 });
        }
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let editor = tab.preview_editor(&data, &flow_monitors());
        let widget = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "cCounter")
            .expect("widget token box");
        let meta = widget.flow.as_ref().unwrap();
        assert_eq!(
            meta.size,
            Some(projector_flow::FlowSize { w: 470.0, h: 70.0 })
        );
        assert!(widget.is_flow_resizable());
        let gap = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "coords")
            .expect("gap token box");
        let gap_meta = gap.flow.as_ref().unwrap();
        assert_eq!(gap_meta.kind, FlowTokenKind::Gap);
        assert_eq!(
            gap_meta.size,
            Some(projector_flow::FlowSize { w: 424.0, h: 38.0 })
        );
        assert!(
            !gap.is_flow_resizable(),
            "gaps carry size but are not resizable"
        );
    }

    #[test]
    fn flow_resize_commit_resizes_selected_token_and_reflows_preview() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::PreviewSelect("cCounter".into()),
            &mut data,
            &mut shared,
        );
        let before_layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let before_counter = placement_rect(&before_layout, "cCounter");
        let before_e = placement_rect(&before_layout, "eCounter");
        assert_eq!(before_counter.to_array(), [1321, 152, 376, 56]);

        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "cCounter".into(),
                size: [470.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        assert!(tab.flow_drag_preview.is_none());
        let flow = tab.mode_drafts["boat"]
            .flow
            .as_ref()
            .expect("resize materializes the flow");
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert_eq!(
            flow.zones[&zone][row][col].size,
            Some(projector_flow::FlowSize { w: 470.0, h: 70.0 })
        );

        let editor = tab.preview_editor(&data, &monitors);
        let counter = editor
            .widgets
            .iter()
            .find(|widget| widget.name == "cCounter")
            .unwrap();
        assert_eq!(counter.size, [470.0, 70.0]);
        let aspect_before = 376.0 / 56.0;
        let aspect_after = counter.size[0] / counter.size[1];
        assert!((aspect_before - aspect_after).abs() < 1e-9);

        let after_layout = tab
            .preview_flow_layout(&data, &monitors, &tab.mode_drafts["boat"])
            .unwrap();
        let after_counter = placement_rect(&after_layout, "cCounter");
        let after_e = placement_rect(&after_layout, "eCounter");
        assert_eq!((after_counter.w, after_counter.h), (470, 70));
        assert_eq!(after_counter.x, before_counter.x);
        assert_eq!(
            after_e.to_array(),
            before_e.to_array(),
            "fixed side zones keep other areas stable"
        );
    }

    #[test]
    fn flow_resize_reset_restores_natural_size_and_clears_errors() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let monitors = flow_monitors();
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "cCounter".into(),
                size: [470.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());

        let _ = update(
            &mut tab,
            Message::FlowResizeReset {
                uid: "cCounter".into(),
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert_eq!(flow.zones[&zone][row][col].size, None);
        let counter = tab
            .preview_editor(&data, &monitors)
            .widgets
            .into_iter()
            .find(|widget| widget.name == "cCounter")
            .unwrap();
        assert_eq!(counter.size, [376.0, 56.0]);
        assert_eq!(counter.flow.as_ref().unwrap().size, None);

        // Resetting an already natural token is a no-op that still clears an
        // old error and leaves the draft flow untouched.
        let before = tab.mode_drafts["boat"].flow.clone();
        tab.flow_error = Some("old error".into());
        let _ = update(
            &mut tab,
            Message::FlowResizeReset {
                uid: "cCounter".into(),
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none());
        assert_eq!(tab.mode_drafts["boat"].flow, before);

        let _ = update(
            &mut tab,
            Message::FlowResizeReset {
                uid: "missing".into(),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.flow_error.as_deref(), Some("Token not found: missing"));
        assert_eq!(tab.mode_drafts["boat"].flow, before);
    }

    #[test]
    fn flow_resize_rejects_locked_tokens_missing_uids_and_gaps() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowLockSize {
                zone: "right-top".into(),
                row: 0,
                col: 0,
            },
            &mut data,
            &mut shared,
        );
        let before = tab.mode_drafts["boat"].flow.clone();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "cCounter".into(),
                size: [470.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_error.as_deref(),
            Some("Size is locked – unlock it first.")
        );
        assert_eq!(tab.mode_drafts["boat"].flow, before);

        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "missing".into(),
                size: [470.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.flow_error.as_deref(), Some("Token not found: missing"));
        assert!(tab.mode_drafts["boat"].flow.is_none());

        // A gap token is not a widget and cannot be resized.
        let mut flow = projector_flow::default_boat_flow();
        {
            let token = &mut flow.zones.get_mut("right-middle").unwrap()[1][0];
            *token = FlowToken::gap("coords");
            token.uid = Some("gap-slot".into());
        }
        let mut mode = flow_boat_mode();
        mode.projector.as_mut().unwrap().flow = Some(flow);
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "gap-slot".into(),
                size: [100.0, 100.0],
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.flow_error.as_deref(),
            Some("Only widgets can be resized.")
        );
    }

    #[test]
    fn flow_resize_stays_per_mode() {
        let mut data = data_with(boat_tall_profile());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "eCounter".into(),
                size: [230.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.flow_error.is_none(), "{:?}", tab.flow_error);
        let boat = tab.mode_drafts["boat"].flow.clone().expect("boat flow");
        assert!(tab.mode_drafts["tall"].flow.is_none());
        assert!(!tab.mode_drafts["tall"].dirty);
        let (zone, row, col) = projector_flow::flow_token_location(&boat, "eCounter").unwrap();
        assert_eq!(
            boat.zones[&zone][row][col].size,
            Some(projector_flow::FlowSize { w: 230.0, h: 70.0 })
        );

        let _ = update(
            &mut tab,
            Message::FlowResizeReset {
                uid: "eCounter".into(),
            },
            &mut data,
            &mut shared,
        );
        let boat = tab.mode_drafts["boat"].flow.clone().expect("boat flow");
        let (zone, row, col) = projector_flow::flow_token_location(&boat, "eCounter").unwrap();
        assert_eq!(boat.zones[&zone][row][col].size, None);
        assert!(tab.mode_drafts["tall"].flow.is_none());
    }

    #[test]
    fn flow_resize_persists_saves_reloads_and_reverts() {
        let mut data = data_with(profile_with_modes(&[("boat", flow_boat_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::FlowResizeCommit {
                uid: "cCounter".into(),
                size: [470.0, 70.0],
            },
            &mut data,
            &mut shared,
        );
        let resized = tab.mode_drafts["boat"].flow.clone().expect("resized flow");
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let persisted = data.config.as_ref().unwrap().mode_switch.modes["boat"]
            .projector
            .as_ref()
            .unwrap()
            .flow
            .clone()
            .expect("persisted flow");
        assert_eq!(persisted, resized);
        let (zone, row, col) = projector_flow::flow_token_location(&persisted, "cCounter").unwrap();
        assert_eq!(
            persisted.zones[&zone][row][col].size,
            Some(projector_flow::FlowSize { w: 470.0, h: 70.0 })
        );

        let mut reloaded = Tab::default();
        reloaded.sync(&data.config);
        assert_eq!(reloaded.mode_drafts["boat"].flow, Some(persisted.clone()));
        let mut shared = Shared::default();
        let _ = update(
            &mut reloaded,
            Message::FlowResizeReset {
                uid: "cCounter".into(),
            },
            &mut data,
            &mut shared,
        );
        assert!(reloaded.mode_drafts["boat"].dirty);
        let reloaded_flow = reloaded.mode_drafts["boat"].flow.as_ref().unwrap();
        let (zone, row, col) =
            projector_flow::flow_token_location(reloaded_flow, "cCounter").unwrap();
        assert_eq!(reloaded_flow.zones[&zone][row][col].size, None);

        let _ = update(&mut reloaded, Message::Revert, &mut data, &mut shared);
        assert_eq!(
            reloaded.mode_drafts["boat"].flow,
            Some(persisted),
            "revert restores the saved resized token"
        );
        assert!(!reloaded.mode_drafts["boat"].dirty);
    }

    #[test]
    fn selected_flow_resize_reset_condition_requires_matching_sized_widget() {
        let mut flow = projector_flow::default_boat_flow();
        assert_eq!(
            selected_flow_resize_reset_uid(&flow, Some("cCounter")),
            None,
            "natural tokens have no reset action"
        );
        let (zone, row, col) = projector_flow::flow_token_location(&flow, "cCounter").unwrap();
        flow.zones.get_mut(&zone).unwrap()[row][col].size =
            Some(projector_flow::FlowSize { w: 470.0, h: 70.0 });
        assert_eq!(
            selected_flow_resize_reset_uid(&flow, Some("cCounter")),
            Some("cCounter".to_string())
        );
        assert_eq!(
            selected_flow_resize_reset_uid(&flow, Some("pie")),
            None,
            "selection must match the sized token's widget"
        );
        assert_eq!(selected_flow_resize_reset_uid(&flow, None), None);

        let (zone, row, col) = projector_flow::flow_token_location(&flow, "coords").unwrap();
        flow.zones.get_mut(&zone).unwrap()[row][col].kind = FlowTokenKind::Gap;
        flow.zones.get_mut(&zone).unwrap()[row][col].size =
            Some(projector_flow::FlowSize { w: 424.0, h: 38.0 });
        assert_eq!(
            selected_flow_resize_reset_uid(&flow, Some("coords")),
            None,
            "gaps never offer reset"
        );
    }

    #[test]
    fn rechecking_widget_with_colliding_uid_assigns_unique_suffix_and_validates() {
        let mut flow = projector_flow::default_boat_flow();
        for rows in flow.zones.values_mut() {
            for row in rows.iter_mut() {
                row.retain(|token| token.widget != "cCounter");
            }
            rows.retain(|row| !row.is_empty());
        }
        flow.zones.retain(|_, rows| !rows.is_empty());
        let (zone, row, col) = projector_flow::flow_token_location(&flow, "coords").unwrap();
        flow.zones.get_mut(&zone).unwrap()[row][col].uid = Some("cCounter".to_string());
        let mut mode = flow_boat_mode();
        {
            let projector = mode.projector.as_mut().unwrap();
            projector.widgets = ["eyeZoom", "eCounter", "coords", "pie", "piePercent"]
                .iter()
                .map(|name| super::widget(name))
                .collect();
            projector.flow = Some(flow);
        }
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        projector_flow::validate_flow(flow).unwrap();
        let tokens: Vec<_> = flow
            .zones
            .values()
            .flat_map(|rows| rows.iter())
            .flatten()
            .collect();
        let mut uids: Vec<_> = tokens
            .iter()
            .map(|token| token.uid.as_deref().expect("every token has a uid"))
            .collect();
        let token_count = uids.len();
        uids.sort_unstable();
        uids.dedup();
        assert_eq!(uids.len(), token_count);
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter-2").unwrap();
        let added = &flow.zones[&zone][row][col];
        assert_eq!(zone, "right-top");
        assert_eq!(added.kind, FlowTokenKind::Widget);
        assert_eq!(added.widget, "cCounter");
        assert_eq!(added.uid.as_deref(), Some("cCounter-2"));
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert_eq!(flow.zones[&zone][row][col].widget, "coords");
        assert!(
            tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"cCounter".to_string())
        );
    }

    #[test]
    fn unchecking_legacy_gap_widget_removes_gap_row_and_zone_then_recheck_restores_home_zone() {
        let mut gap = FlowToken::gap("cCounter");
        gap.uid = Some("cCounter".to_string());
        gap.locks.position = true;
        gap.locks.size = true;
        gap.size = Some(projector_flow::FlowSize { w: 420.0, h: 64.0 });
        let flow = ProjectorFlow {
            zones: BTreeMap::from([
                ("left".to_string(), vec![vec![FlowToken::widget("eyeZoom")]]),
                ("right".to_string(), vec![vec![gap]]),
            ]),
            ..ProjectorFlow::default()
        };
        let mut mode = flow_boat_mode();
        {
            let projector = mode.projector.as_mut().unwrap();
            projector.widgets = vec![super::widget("eyeZoom"), super::widget("cCounter")];
            projector.flow = Some(flow);
        }
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        assert!(!flow.zones.contains_key("right"));
        assert!(flow.zones.contains_key("left"));
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.widget != "cCounter" && token.kind != FlowTokenKind::Gap)
        );
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"cCounter".to_string())
        );
        assert!(
            tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"eyeZoom".to_string())
        );

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        let flow = tab.mode_drafts["boat"].flow.as_ref().unwrap();
        projector_flow::validate_flow(flow).unwrap();
        assert_eq!(
            flow.zones["right-top"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["cCounter"]]
        );
        let (zone, row, col) = projector_flow::flow_token_location(flow, "cCounter").unwrap();
        assert_eq!((zone.as_str(), row, col), ("right-top", 0, 0));
        let token = &flow.zones[&zone][row][col];
        assert_eq!(token.kind, FlowTokenKind::Widget);
        assert_eq!(token.uid.as_deref(), Some("cCounter"));
        assert!(!token.locks.position);
        assert!(!token.locks.size);
        assert_eq!(token.size, None);
        assert!(
            flow.zones
                .values()
                .flat_map(|rows| rows.iter())
                .flatten()
                .all(|token| token.kind != FlowTokenKind::Gap)
        );
        assert!(
            tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"cCounter".to_string())
        );
    }

    #[test]
    fn last_widget_removal_clears_flow_and_widgets_in_active_mode_only() {
        let mut data = data_with(boat_tall_profile());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let flow = ProjectorFlow {
            zones: BTreeMap::from([(
                "right".to_string(),
                vec![vec![FlowToken::widget("cCounter")]],
            )]),
            ..ProjectorFlow::default()
        };
        for mode in ["boat", "tall"] {
            let draft = tab.mode_drafts.get_mut(mode).unwrap();
            draft.widgets = vec![super::widget("cCounter")];
            draft.flow = Some(flow.clone());
        }
        let _ = update(
            &mut tab,
            Message::ModeSelected("boat".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "cCounter".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        let boat = &tab.mode_drafts["boat"];
        assert!(boat.flow.is_none());
        assert!(boat.widgets.is_empty());
        assert!(boat.dirty);
        let tall = &tab.mode_drafts["tall"];
        assert_eq!(tall.flow.as_ref(), Some(&flow));
        assert_eq!(tall.widgets.len(), 1);
        assert!(!tall.dirty);
    }

    #[test]
    fn history_undo_redo_restores_a_drag_and_new_edit_clears_redo() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        assert!(!tab.can_undo());
        assert!(!tab.can_redo());

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::PreviewZoom(1.5), &mut data, &mut shared);
        assert!(!tab.can_undo(), "selection and zoom are not history edits");

        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::TopLeft,
                offset: [40, 50],
                zoom: Some([1, 2]),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").anchor,
            Some(ProjectorAnchor::TopLeft)
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").offset,
            Some([40, 50])
        );
        assert!(tab.can_undo());
        assert!(!tab.can_redo());

        let _ = update(&mut tab, Message::Undo, &mut data, &mut shared);
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").anchor, None);
        assert_eq!(widget(&tab.mode_drafts["boat"], "pie").offset, None);
        assert!(!tab.can_undo());
        assert!(tab.can_redo());

        let _ = update(&mut tab, Message::Redo, &mut data, &mut shared);
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").anchor,
            Some(ProjectorAnchor::TopLeft)
        );
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").offset,
            Some([40, 50])
        );
        assert!(tab.can_undo());
        assert!(!tab.can_redo());

        let _ = update(&mut tab, Message::Undo, &mut data, &mut shared);
        assert!(tab.can_redo());
        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        assert!(tab.can_undo());
        assert!(!tab.can_redo(), "a new edit must clear the redo stack");
    }

    #[test]
    fn history_restores_the_active_mode_draft_only() {
        let mut data = data_with(boat_tall_profile());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let boat_before = tab.mode_drafts["boat"].widget_names();
        let tall_before = tab.mode_drafts["tall"].widget_names();
        assert!(boat_before.contains(&"pie".to_string()));
        assert!(tall_before.contains(&"pie".to_string()));

        let _ = update(
            &mut tab,
            Message::ModeWidget {
                name: "pie".into(),
                selected: false,
            },
            &mut data,
            &mut shared,
        );
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"pie".into())
        );
        assert!(
            tab.mode_drafts["tall"]
                .widget_names()
                .contains(&"pie".into())
        );

        let _ = update(&mut tab, Message::Undo, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), boat_before);
        assert_eq!(tab.mode_drafts["tall"].widget_names(), tall_before);

        let _ = update(&mut tab, Message::Redo, &mut data, &mut shared);
        assert!(
            !tab.mode_drafts["boat"]
                .widget_names()
                .contains(&"pie".into())
        );
        assert!(
            tab.mode_drafts["tall"]
                .widget_names()
                .contains(&"pie".into())
        );
    }

    #[test]
    fn history_resets_on_editor_open_close_cancel_and_save() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::TopLeft,
                offset: [40, 50],
                zoom: None,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.can_undo());

        let _ = update(&mut tab, Message::EditorClose, &mut data, &mut shared);
        assert!(!tab.can_undo());
        assert!(!tab.can_redo());

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        assert!(!tab.can_undo());
        assert!(!tab.can_redo());
        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::TopLeft,
                offset: [60, 70],
                zoom: None,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.can_undo());
        let _ = update(&mut tab, Message::EditorCancel, &mut data, &mut shared);
        assert!(!tab.can_undo());
        assert!(!tab.can_redo());

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::TopLeft,
                offset: [80, 90],
                zoom: None,
            },
            &mut data,
            &mut shared,
        );
        assert!(tab.can_undo());
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert!(!tab.can_undo());
        assert!(!tab.can_redo());
    }

    #[test]
    fn projector_editor_notices_route_to_the_editor_when_open_and_fall_back_when_closed() {
        use crate::notice::{Level, Place};

        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let _ = update(&mut tab, Message::Fps("0".into()), &mut data, &mut shared);
        let _ = update(&mut tab, Message::Save, &mut data, &mut shared);

        let editor: Vec<_> = shared.notices.at(Place::ProjectorEditor).collect();
        assert_eq!(editor.len(), 2);
        assert!(
            editor
                .iter()
                .any(|notice| notice.action == "projector.editor" && notice.level == Level::Error)
        );
        assert!(
            editor
                .iter()
                .any(|notice| notice.action == "projector.save" && notice.level == Level::Error)
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Projector))
                .next()
                .is_none()
        );

        let _ = update(&mut tab, Message::EditorClose, &mut data, &mut shared);
        assert!(!tab.is_editor_open());
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let _ = update(&mut tab, Message::Save, &mut data, &mut shared);

        assert!(shared.notices.at(Place::ProjectorEditor).next().is_none());
        let settings_notices: Vec<_> = shared
            .notices
            .at(Place::SettingsTab(SettingsTab::Projector))
            .collect();
        assert!(
            settings_notices
                .iter()
                .any(|notice| notice.action == "projector.editor" && notice.level == Level::Error)
        );
        assert!(
            settings_notices
                .iter()
                .any(|notice| notice.action == "projector.save" && notice.level == Level::Error)
        );
    }

    #[test]
    fn projector_region_warnings_route_to_the_editor_when_open_and_settings_when_closed() {
        use crate::notice::{Level, Place};

        let mut narrow = region_mode();
        narrow.size = Some("300x750".into());
        let mut data = data_with(profile_with_modes(&[("narrow", narrow)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(&mut tab, Message::RegionOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::RegionSrc("1600, 300, 40, 40".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::RegionSourceAnchor(SourceAnchorChoice::RightBottom),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);

        let editor: Vec<_> = shared.notices.at(Place::ProjectorEditor).collect();
        assert_eq!(editor.len(), 1);
        assert_eq!(editor[0].action, "projector.region");
        assert_eq!(editor[0].level, Level::Warning);
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Projector))
                .next()
                .is_none()
        );

        let mut closed_narrow = region_mode();
        closed_narrow.size = Some("300x750".into());
        let mut closed_data = data_with(profile_with_modes(&[("narrow", closed_narrow)]));
        let mut closed_tab = Tab::default();
        closed_tab.sync(&closed_data.config);
        let mut closed_shared = Shared::default();
        let _ = update(
            &mut closed_tab,
            Message::RegionOpen,
            &mut closed_data,
            &mut closed_shared,
        );
        let _ = update(
            &mut closed_tab,
            Message::RegionSrc("1600, 300, 40, 40".into()),
            &mut closed_data,
            &mut closed_shared,
        );
        let _ = update(
            &mut closed_tab,
            Message::RegionSourceAnchor(SourceAnchorChoice::RightBottom),
            &mut closed_data,
            &mut closed_shared,
        );
        let _ = update(
            &mut closed_tab,
            Message::RegionApply,
            &mut closed_data,
            &mut closed_shared,
        );

        assert!(
            closed_shared
                .notices
                .at(Place::ProjectorEditor)
                .next()
                .is_none()
        );
        let settings_notices: Vec<_> = closed_shared
            .notices
            .at(Place::SettingsTab(SettingsTab::Projector))
            .collect();
        assert_eq!(settings_notices.len(), 1);
        assert_eq!(settings_notices[0].action, "projector.region");
        assert_eq!(settings_notices[0].level, Level::Warning);
    }

    #[test]
    fn revert_refreshes_manual_editor_fields_and_resets_flow_state() {
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            virtual_output: Some(true),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "pie".into(),
                    zoom: Some([1, 2]),
                    ..ProjectorWidget::default()
                }],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("boat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        for message in [
            Message::ManualX("1".into()),
            Message::ManualY("2".into()),
            Message::EditorWidth("50".into()),
            Message::EditorHeight("60".into()),
        ] {
            let _ = update(&mut tab, message, &mut data, &mut shared);
        }
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        assert_eq!(tab.editor_width, "50");
        assert_eq!(tab.editor_height, "60");
        tab.manual_pending_off = true;
        tab.flow_error = Some("stale".into());

        let _ = update(&mut tab, Message::Revert, &mut data, &mut shared);

        let restored = tab.preview_editor(&data, &[]);
        let pie = restored
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .expect("restored pie");
        assert_eq!(tab.editor_width, format!("{:.0}", pie.size[0]));
        assert_eq!(tab.editor_height, format!("{:.0}", pie.size[1]));
        assert_ne!(tab.editor_width, "50");
        assert_ne!(tab.editor_height, "60");
        assert!(!tab.mode_drafts["boat"].manual);
        assert!(!tab.manual_pending_off);
        assert!(tab.flow_error.is_none());
        let mode_name = tab.mode.clone();
        assert_eq!(
            tab.editor_snapshot,
            Some((mode_name, tab.mode_drafts["boat"].clone()))
        );
    }

    #[test]
    fn preview_drag_keeps_manual_size_without_freezing_zoom() {
        let auto_mode = ModeConfig {
            size: Some("1920x1080".into()),
            virtual_output: Some(true),
            projector: Some(ModeProjector {
                widgets: vec![super::widget("game"), super::widget("piePercent")],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("auto", auto_mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut tab,
            Message::PreviewDrag {
                name: "piePercent".into(),
                anchor: ProjectorAnchor::TopLeft,
                offset: [10, 20],
                zoom: Some([4, 4]),
            },
            &mut data,
            &mut shared,
        );
        let pie_percent = widget(&tab.mode_drafts["auto"], "piePercent");
        assert_eq!(pie_percent.size, None);
        assert_eq!(pie_percent.zoom, Some([4, 4]));

        let mut manual_data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut manual_tab = Tab::default();
        manual_tab.sync(&manual_data.config);
        let mut shared = Shared::default();
        let _ = update(
            &mut manual_tab,
            Message::PreviewSelect("pie".into()),
            &mut manual_data,
            &mut shared,
        );
        let _ = update(
            &mut manual_tab,
            Message::ManualMode(true),
            &mut manual_data,
            &mut shared,
        );
        let before = widget(&manual_tab.mode_drafts["boat"], "pie");
        assert!(before.size.is_some());
        assert_eq!(before.zoom, None);
        let size = before.size;
        let _ = update(
            &mut manual_tab,
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::BottomRight,
                offset: [20, 30],
                zoom: Some([8, 8]),
            },
            &mut manual_data,
            &mut shared,
        );
        let after = widget(&manual_tab.mode_drafts["boat"], "pie");
        assert_eq!(after.size, size);
        assert_eq!(after.zoom, None);
        assert_eq!(after.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(after.offset, Some([20, 30]));
    }

    #[test]
    fn region_picker_preserves_locked_manual_placement_and_ratio_in_every_mode() {
        let locked_manual_mode = || {
            let mut clock = ProjectorWidget {
                name: "clock".into(),
                src: Some([0, 0, 50, 20]),
                anchor: Some(ProjectorAnchor::TopLeft),
                offset: Some([10, 10]),
                zoom: Some([4, 4]),
                size: Some([200, 80]),
                cursor: Some(true),
                overlay_width: Some(7),
                ..ProjectorWidget::default()
            };
            clock
                .extra
                .insert(MANUAL_ASPECT_LOCK_KEY.to_string(), Value::Bool(true));
            clock.extra.insert(
                MANUAL_ASPECT_RATIO_KEY.to_string(),
                Value::Array(vec![Value::from(200.0), Value::from(80.0)]),
            );
            let mut custom = custom_widget("clock");
            custom.anchor = ProjectorAnchor::BottomRight;
            custom.offset = Some([19, 29]);
            custom.zoom = Some([2, 2]);
            custom.cursor = Some(true);
            custom.overlay_width = Some(7);
            ModeConfig {
                size: Some("1920x1080".into()),
                projector: Some(ModeProjector {
                    widgets: vec![clock],
                    custom: vec![custom],
                    extra: BTreeMap::from([(MANUAL_MODE_KEY.to_string(), Value::Bool(true))]),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            }
        };

        let mut data = data_with(profile_with_modes(&[
            ("a", locked_manual_mode()),
            ("b", locked_manual_mode()),
        ]));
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
        let _ = update(&mut tab, Message::RegionApply, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        for mode in ["a", "b"] {
            let clock = widget(&tab.mode_drafts[mode], "clock");
            assert_eq!(clock.src, Some([13, 27, 40, 53]), "{mode}");
            assert_eq!(clock.anchor, Some(ProjectorAnchor::TopLeft), "{mode}");
            assert_eq!(clock.offset, Some([10, 10]), "{mode}");
            assert_eq!(clock.zoom, Some([4, 4]), "{mode}");
            assert_eq!(clock.size, Some([200, 80]), "{mode}");
            assert_eq!(clock.cursor, Some(true), "{mode}");
            assert_eq!(clock.overlay_width, Some(7), "{mode}");
            assert!(widget_manual_aspect_locked(clock), "{mode}");
            assert_eq!(
                widget_manual_aspect_ratio(clock),
                Some([200.0, 80.0]),
                "{mode}"
            );
            let custom = tab.mode_drafts[mode]
                .custom
                .iter()
                .find(|custom| custom.name == "clock")
                .unwrap();
            assert_eq!(custom.src, [13, 27, 40, 53], "{mode}");
            assert_eq!(custom.anchor, ProjectorAnchor::BottomRight, "{mode}");
            assert_eq!(custom.offset, Some([19, 29]), "{mode}");
            assert_eq!(custom.zoom, Some([2, 2]), "{mode}");
            assert_eq!(custom.cursor, Some(true), "{mode}");
            assert_eq!(custom.overlay_width, Some(7), "{mode}");
        }
    }

    #[test]
    fn manual_aspect_lock_enter_validates_only_the_driving_field() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::PreviewSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::ManualMode(true), &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::EditorWidth("413".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight("257".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::EditorApplySize, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::ManualAspectLock(true),
            &mut data,
            &mut shared,
        );

        let _ = update(
            &mut tab,
            Message::EditorWidth("700".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorHeight(String::new()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Width),
            &mut data,
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([700, 436])
        );
        assert_eq!(tab.editor_width, "700");
        assert_eq!(tab.editor_height, "436");

        let _ = update(
            &mut tab,
            Message::EditorHeight("514".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorWidth("not a number".into()),
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::EditorSizeSubmit(SizeAxis::Height),
            &mut data,
            &mut shared,
        );
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(
            widget(&tab.mode_drafts["boat"], "pie").size,
            Some([826, 514])
        );
        assert_eq!(tab.editor_width, "826");
        assert_eq!(tab.editor_height, "514");
    }

    #[test]
    fn legacy_non_virtual_profile_without_game_gets_no_game_on_load_or_save() {
        let mode = sized_mode("1920x1080", "pie");
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        assert!(!tab.has_unsaved_changes(&data));
        let editor = tab.preview_editor(&data, &[]);
        assert!(editor.widgets.iter().all(|widget| widget.name != "game"));

        let _ = update(
            &mut tab,
            Message::Monitor("DP-2".into()),
            &mut data,
            &mut shared,
        );
        assert!(tab.has_saveable_changes(&data));
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data.config.as_ref().unwrap().mode_switch.modes["flat"]
            .projector
            .as_ref()
            .unwrap();
        assert_eq!(setup.widget_names(), ["pie"]);
    }

    #[test]
    fn legacy_non_virtual_stored_game_is_stripped_on_load_and_save() {
        let mut mode = sized_mode("1920x1080", "pie");
        mode.projector
            .as_mut()
            .unwrap()
            .widgets
            .insert(0, super::widget("game"));
        let mut data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert_eq!(tab.mode_drafts["flat"].widget_names(), ["pie"]);
        let _ = update(
            &mut tab,
            Message::ModeLayout(ProjectorLayout::LeftRight),
            &mut data,
            &mut shared,
        );
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data.config.as_ref().unwrap().mode_switch.modes["flat"]
            .projector
            .as_ref()
            .unwrap();
        assert_eq!(setup.widget_names(), ["pie"]);
    }

    #[test]
    fn legacy_non_virtual_tall_without_game_stays_matched_as_tall() {
        let mode = ModeConfig {
            size: Some("1920x1080".into()),
            projector: Some(ModeProjector {
                widgets: ["eCounter", "pie", "piePercent"]
                    .iter()
                    .map(|name| super::widget(name))
                    .collect(),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let data = data_with(profile_with_modes(&[("flat", mode)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        assert_eq!(
            tab.mode_drafts["flat"].widget_names(),
            ["eCounter", "pie", "piePercent"]
        );
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["flat"]),
            "Template: Tall"
        );
        assert!(!tab.has_unsaved_changes(&data));
    }

    #[test]
    fn legacy_old_default_and_tall_shapes_are_not_recognized_as_templates() {
        for widgets in [
            hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS.to_vec(),
            vec!["eyeZoom", "pie", "piePercent", "eCounter"],
        ] {
            let mode = ModeConfig {
                size: Some("1920x1080".into()),
                projector_layout: Some(ProjectorLayout::LeftRight),
                projector: Some(ModeProjector {
                    widgets: widgets.iter().map(|name| super::widget(name)).collect(),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            };
            let data = data_with(profile_with_modes(&[("legacy", mode)]));
            let mut tab = Tab::default();
            tab.sync(&data.config);
            assert_eq!(
                tab.mode_card_state(&tab.mode_drafts["legacy"]),
                "Custom",
                "{widgets:?}"
            );
        }
    }
    #[test]
    fn preview_view_updates_pan_and_slider_zoom_scales_pan_centred() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", setup_mode()),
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
            Message::PreviewView {
                zoom: 1.2,
                pan: [30.0, -15.0],
            },
            &mut data,
            &mut shared,
        );
        assert!((tab.preview_zoom - 1.2).abs() < f32::EPSILON);
        assert_eq!(tab.preview_pan, [30.0, -15.0]);
        assert_eq!(tab.preview_editor(&data, &[]).preview_pan, [30.0, -15.0]);

        let _ = update(&mut tab, Message::PreviewZoom(1.5), &mut data, &mut shared);
        assert!((tab.preview_zoom - 1.5).abs() < f32::EPSILON);
        assert!((tab.preview_pan[0] - 37.5).abs() < 1e-4);
        assert!((tab.preview_pan[1] + 18.75).abs() < 1e-4);

        let _ = update(
            &mut tab,
            Message::PreviewView {
                zoom: 2.0,
                pan: [12.0, -8.0],
            },
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::PreviewZoom(1.0), &mut data, &mut shared);
        assert_eq!(tab.preview_pan, [6.0, -4.0]);
        // Clamping still holds for the slider path.
        let _ = update(&mut tab, Message::PreviewZoom(9.0), &mut data, &mut shared);
        assert_eq!(tab.preview_zoom, 2.0);
        assert_eq!(tab.preview_pan, [12.0, -8.0]);

        let _ = update(
            &mut tab,
            Message::PreviewView {
                zoom: 1.2,
                pan: [30.0, -15.0],
            },
            &mut data,
            &mut shared,
        );
        let _ = update(
            &mut tab,
            Message::ModeSelected("tall".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.preview_pan, [0.0, 0.0]);
    }

    fn copy_test_flow() -> ProjectorFlow {
        let mut pie = FlowToken::widget("pie");
        pie.uid = Some("pie-1".into());
        pie.locks = hyprmcsr_core::projector_flow::FlowLocks {
            position: true,
            size: true,
        };
        pie.size = Some(hyprmcsr_core::projector_flow::FlowSize { w: 320.0, h: 338.0 });
        pie.lock_rect = Some(hyprmcsr_core::projector_flow::FlowLockRect {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 200.0,
        });
        pie.lock_output = Some(hyprmcsr_core::projector_flow::FlowLockOutput {
            w: 1920,
            h: 1080,
            rect: Some(hyprmcsr_core::projector_flow::FlowLockRect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
            }),
            anchor_frac_x: Some(0.25),
            offset_x_logical: Some(-12.0),
        });
        let mut clock = FlowToken::widget("clock");
        clock.uid = Some("clock-1".into());
        clock.locks.size = true;
        let mut flow = ProjectorFlow {
            center_y: 0.4,
            ..ProjectorFlow::default()
        };
        flow.zones.insert(
            "right-middle".into(),
            vec![vec![pie, FlowToken::gap("gap")], vec![clock]],
        );
        flow
    }

    fn layout_source_mode() -> ModeConfig {
        ModeConfig {
            size: Some("1920x1080".into()),
            virtual_output: Some(false),
            projector_layout: Some(ProjectorLayout::AboveBelow),
            projector: Some(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "pie".into(),
                        src: Some([1, 2, 3, 4]),
                        anchor: Some(ProjectorAnchor::BottomRight),
                        offset: Some([7, 8]),
                        zoom: Some([2, 3]),
                        size: Some([640, 338]),
                        overlay_width: Some(11),
                        cursor: Some(true),
                        reference: Some([10, 20, 30, 40]),
                        reference_mapping: Some(RegionMapping::for_widget("pie")),
                        extra: BTreeMap::from([
                            (MANUAL_ASPECT_LOCK_KEY.to_string(), Value::Bool(true)),
                            (
                                MANUAL_ASPECT_RATIO_KEY.to_string(),
                                Value::Array(vec![Value::from(2.0), Value::from(1.0)]),
                            ),
                        ]),
                    },
                    ProjectorWidget {
                        name: "clock".into(),
                        anchor: Some(ProjectorAnchor::TopLeft),
                        offset: Some([3, 4]),
                        zoom: Some([1, 2]),
                        size: Some([120, 60]),
                        ..ProjectorWidget::default()
                    },
                ],
                background: Some("/source/bg.png".into()),
                custom: vec![CustomWidget {
                    name: "clock".into(),
                    src: [5, 6, 7, 8],
                    anchor: ProjectorAnchor::TopRight,
                    offset: Some([9, 10]),
                    zoom: Some([2, 2]),
                    cursor: Some(false),
                    overlay_width: Some(4),
                    reference: Some([50, 60, 70, 80]),
                    reference_mapping: Some(RegionMapping::for_widget("clock")),
                    extra: BTreeMap::from([("sourceCustom".into(), Value::Bool(true))]),
                }],
                flow: Some(copy_test_flow()),
                extra: BTreeMap::new(),
            }),
            ..ModeConfig::default()
        }
    }

    fn layout_target_mode() -> ModeConfig {
        ModeConfig {
            size: Some("350x750".into()),
            virtual_output: Some(false),
            projector_layout: Some(ProjectorLayout::LeftRight),
            projector: Some(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "pie".into(),
                        src: Some([101, 102, 103, 104]),
                        anchor: Some(ProjectorAnchor::Center),
                        offset: Some([-1, -2]),
                        cursor: Some(false),
                        overlay_width: Some(22),
                        reference: Some([110, 120, 130, 140]),
                        reference_mapping: Some(RegionMapping::Centred),
                        extra: BTreeMap::from([
                            ("keep".into(), Value::Bool(true)),
                            (MANUAL_ASPECT_LOCK_KEY.to_string(), Value::Bool(true)),
                        ]),
                        ..ProjectorWidget::default()
                    },
                    ProjectorWidget {
                        name: "eCounter".into(),
                        anchor: Some(ProjectorAnchor::TopLeft),
                        ..ProjectorWidget::default()
                    },
                ],
                background: Some("/target/bg.png".into()),
                custom: vec![CustomWidget {
                    name: "clock".into(),
                    src: [201, 202, 203, 204],
                    anchor: ProjectorAnchor::BottomLeft,
                    offset: Some([-9, -8]),
                    zoom: Some([1, 1]),
                    cursor: Some(true),
                    overlay_width: Some(33),
                    reference: Some([210, 220, 230, 240]),
                    reference_mapping: Some(RegionMapping::Centred),
                    extra: BTreeMap::from([("keepCustom".into(), Value::Bool(true))]),
                }],
                flow: None,
                extra: BTreeMap::from([("projectorExtra".into(), Value::Bool(true))]),
            }),
            extra: BTreeMap::from([("modeExtra".into(), Value::Bool(true))]),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn copy_layout_copies_placement_flow_locks_layout_and_custom_placement() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", layout_source_mode()),
            ("tall", layout_target_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::CopyTargetSelected(CopyTarget::Mode("tall".into())),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);

        let draft = &tab.mode_drafts["tall"];
        assert_eq!(draft.layout, ProjectorLayout::AboveBelow);
        assert!(!draft.manual);
        assert!(draft.dirty);
        assert_eq!(draft.widget_names(), ["pie", "clock"]);
        let pie = draft
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(pie.offset, Some([7, 8]));
        assert_eq!(pie.zoom, Some([2, 3]));
        assert_eq!(pie.size, Some([640, 338]));
        assert_eq!(
            pie.extra.get(MANUAL_ASPECT_LOCK_KEY),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            pie.extra.get(MANUAL_ASPECT_RATIO_KEY),
            Some(&Value::Array(vec![Value::from(2.0), Value::from(1.0)]))
        );
        assert_eq!(pie.extra.get("keep"), Some(&Value::Bool(true)));
        assert_eq!(draft.flow, Some(copy_test_flow()));
        let flow = draft.flow.as_ref().unwrap();
        let pie_token = &flow.zones["right-middle"][0][0];
        assert_eq!(pie_token.uid.as_deref(), Some("pie-1"));
        assert!(pie_token.locks.position);
        assert!(pie_token.locks.size);
        assert_eq!(pie_token.size.unwrap().w, 320.0);
        assert!(pie_token.lock_rect.is_some());
        assert_eq!(
            pie_token.lock_output.as_ref().unwrap().anchor_frac_x,
            Some(0.25)
        );
        assert!(pie_token.lock_output.as_ref().unwrap().rect.is_some());
        let clock = draft
            .custom
            .iter()
            .find(|custom| custom.name == "clock")
            .unwrap();
        assert_eq!(clock.anchor, ProjectorAnchor::TopRight);
        assert_eq!(clock.offset, Some([9, 10]));
        assert_eq!(clock.zoom, Some([2, 2]));
    }

    #[test]
    fn copy_layout_preserves_target_regions_background_and_virtual_output() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", layout_source_mode()),
            ("tall", layout_target_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);

        let draft = &tab.mode_drafts["tall"];
        let pie = draft
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.src, Some([101, 102, 103, 104]));
        assert_eq!(pie.reference, Some([110, 120, 130, 140]));
        assert_eq!(pie.reference_mapping, Some(RegionMapping::Centred));
        assert_eq!(pie.cursor, Some(false));
        assert_eq!(pie.overlay_width, Some(22));
        let clock = draft
            .custom
            .iter()
            .find(|custom| custom.name == "clock")
            .unwrap();
        assert_eq!(clock.src, [201, 202, 203, 204]);
        assert_eq!(clock.reference, Some([210, 220, 230, 240]));
        assert_eq!(clock.reference_mapping, Some(RegionMapping::Centred));
        assert_eq!(clock.cursor, Some(true));
        assert_eq!(clock.overlay_width, Some(33));
        assert_eq!(
            clock.extra,
            BTreeMap::from([("keepCustom".into(), Value::Bool(true))])
        );
        assert_eq!(draft.background, "/target/bg.png");
        assert_eq!(draft.virtual_output, Some(false));
        assert_eq!(draft.extra.get("projectorExtra"), Some(&Value::Bool(true)));
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["tall"]
                .extra
                .get("modeExtra"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            draft.flow.as_ref().unwrap().zones["right-middle"][1][0].widget,
            "clock"
        );
        assert!(!tab.mode_drafts["boat"].dirty);
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["tall"]
                .projector
                .as_ref()
                .unwrap()
                .background
                .as_deref(),
            Some("/target/bg.png")
        );
    }

    #[test]
    fn copy_layout_adds_missing_widgets_custom_definitions_and_game_band() {
        let source = layout_source_mode();
        let target = ModeConfig {
            size: Some("350x750".into()),
            virtual_output: Some(true),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "eCounter".into(),
                    ..ProjectorWidget::default()
                }],
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let mut data = data_with(profile_with_modes(&[("boat", source), ("tall", target)]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::CopyTargetSelected(CopyTarget::Mode("tall".into())),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);

        let draft = &tab.mode_drafts["tall"];
        assert_eq!(draft.virtual_output, Some(true));
        assert_eq!(draft.widget_names(), ["game", "pie", "clock"]);
        assert_eq!(draft.widgets[1].anchor, Some(ProjectorAnchor::BottomRight));
        let clock = draft
            .custom
            .iter()
            .find(|custom| custom.name == "clock")
            .expect("missing custom definition copied from source");
        assert_eq!(clock.src, [5, 6, 7, 8]);
        assert_eq!(clock.reference, Some([50, 60, 70, 80]));
        assert_eq!(clock.extra.get("sourceCustom"), Some(&Value::Bool(true)));
    }

    #[test]
    fn copy_layout_to_all_other_modes_marks_only_changed_targets_dirty() {
        let mut source = layout_source_mode();
        source
            .projector
            .as_mut()
            .unwrap()
            .widgets
            .retain(|widget| widget.name == "pie");
        source.projector.as_mut().unwrap().custom = Vec::new();
        let mut flow = copy_test_flow();
        flow.zones.get_mut("right-middle").unwrap()[1].clear();
        source.projector.as_mut().unwrap().flow = Some(flow.clone());

        let same_layout = ModeConfig {
            size: Some("350x750".into()),
            virtual_output: Some(false),
            projector_layout: Some(ProjectorLayout::AboveBelow),
            projector: Some(ModeProjector {
                widgets: vec![ProjectorWidget {
                    name: "pie".into(),
                    src: Some([999, 999, 999, 999]),
                    anchor: Some(ProjectorAnchor::BottomRight),
                    offset: Some([7, 8]),
                    zoom: Some([2, 3]),
                    size: Some([640, 338]),
                    extra: BTreeMap::from([
                        (MANUAL_ASPECT_LOCK_KEY.to_string(), Value::Bool(true)),
                        (
                            MANUAL_ASPECT_RATIO_KEY.to_string(),
                            Value::Array(vec![Value::from(2.0), Value::from(1.0)]),
                        ),
                    ]),
                    ..ProjectorWidget::default()
                }],
                background: Some("/same/bg.png".into()),
                flow: Some(flow),
                ..ModeProjector::default()
            }),
            ..ModeConfig::default()
        };
        let changed = layout_target_mode();
        let mut data = data_with(profile_with_modes(&[
            ("boat", source),
            ("same", same_layout),
            ("hidden", changed),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert_eq!(tab.mode, "boat");

        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);

        assert!(!tab.mode_drafts["boat"].dirty);
        assert!(!tab.mode_drafts["same"].dirty);
        assert_eq!(
            tab.mode_drafts["same"].widgets[0].src,
            Some([999, 999, 999, 999])
        );
        assert!(tab.mode_drafts["hidden"].dirty);
        assert_eq!(
            tab.mode_drafts["hidden"].layout,
            ProjectorLayout::AboveBelow
        );
        assert_eq!(tab.mode_drafts["hidden"].widget_names(), ["pie"]);
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["hidden"].projector_layout,
            Some(ProjectorLayout::LeftRight)
        );
    }

    #[test]
    fn copy_layout_same_unknown_and_single_mode_are_noops() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", layout_source_mode()),
            ("tall", layout_target_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(
            &mut tab,
            Message::CopyTargetSelected(CopyTarget::Mode("boat".into())),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);
        let _ = update(
            &mut tab,
            Message::CopyTargetSelected(CopyTarget::Mode("missing".into())),
            &mut data,
            &mut shared,
        );
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);
        assert!(!tab.mode_drafts["boat"].dirty);
        assert!(!tab.mode_drafts["tall"].dirty);

        let mut single = data_with(profile_with_modes(&[("boat", layout_source_mode())]));
        let mut tab = Tab::default();
        tab.sync(&single.config);
        assert!(tab.copy_target_options().is_empty());
        let _ = update(&mut tab, Message::CopyLayout, &mut single, &mut shared);
        assert!(!tab.mode_drafts["boat"].dirty);
    }

    #[test]
    fn copy_layout_copies_manual_mode_and_clears_flow_consistently() {
        let mut source = layout_source_mode();
        source
            .projector
            .as_mut()
            .unwrap()
            .extra
            .insert(MANUAL_MODE_KEY.into(), Value::Bool(true));
        let mut data = data_with(profile_with_modes(&[
            ("boat", source),
            ("tall", layout_target_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);

        let draft = &tab.mode_drafts["tall"];
        assert!(draft.manual);
        assert_eq!(draft.extra.get(MANUAL_MODE_KEY), Some(&Value::Bool(true)));
        assert!(draft.flow.is_none());
        assert_eq!(draft.layout, ProjectorLayout::AboveBelow);

        let mut source_non_manual = layout_source_mode();
        source_non_manual.projector.as_mut().unwrap().flow = None;
        let mut target_manual = layout_target_mode();
        target_manual
            .projector
            .as_mut()
            .unwrap()
            .extra
            .insert(MANUAL_MODE_KEY.into(), Value::Bool(true));
        let mut data = data_with(profile_with_modes(&[
            ("boat", source_non_manual),
            ("tall", target_manual),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);
        let draft = &tab.mode_drafts["tall"];
        assert!(!draft.manual);
        assert!(!draft.extra.contains_key(MANUAL_MODE_KEY));
        assert!(draft.flow.is_none());
    }

    #[test]
    fn copy_layout_undo_and_redo_restore_target_drafts() {
        let mut data = data_with(profile_with_modes(&[
            ("boat", layout_source_mode()),
            ("tall", layout_target_mode()),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        let before = tab.mode_drafts["tall"].clone();
        let _ = update(&mut tab, Message::CopyLayout, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["tall"].layout, ProjectorLayout::AboveBelow);
        assert!(tab.mode_drafts["tall"].dirty);

        let _ = update(&mut tab, Message::Undo, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["tall"], before);
        assert!(!tab.mode_drafts["tall"].dirty);
        assert_eq!(tab.mode_drafts["tall"].layout, ProjectorLayout::LeftRight);

        let _ = update(&mut tab, Message::Redo, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["tall"].layout, ProjectorLayout::AboveBelow);
        assert!(tab.mode_drafts["tall"].dirty);
    }

    fn profile_entry(name: &str) -> ProfileEntry {
        ProfileEntry {
            name: name.to_string(),
            valid: true,
            ..ProfileEntry::default()
        }
    }

    fn source_copy_flow() -> ProjectorFlow {
        ProjectorFlow {
            left_x: 0.25,
            right_x: 0.75,
            center_y: 0.5,
            zones: BTreeMap::from([(
                "left-top".to_string(),
                vec![vec![FlowToken {
                    kind: FlowTokenKind::Widget,
                    widget: "pie".to_string(),
                    uid: Some("pie-source".to_string()),
                    locks: projector_flow::FlowLocks {
                        position: true,
                        size: true,
                    },
                    lock_rect: None,
                    lock_output: None,
                    size: Some(projector_flow::FlowSize { w: 12.0, h: 34.0 }),
                }]],
            )]),
        }
    }

    fn copy_source_profile() -> Profile {
        Profile {
            projector: Some(ProjectorConfig {
                monitor: Some("SOURCE".into()),
                fps: Some(30),
                ..ProjectorConfig::default()
            }),
            monitors: Some(Monitors {
                enabled: Some(true),
                game_monitor: Some("SRC".into()),
                ..Monitors::defaults()
            }),
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([
                    (
                        "boat".to_string(),
                        ModeConfig {
                            size: Some("999x999".into()),
                            sensitivity: Some(Sensitivity::Text("-0.5".into())),
                            on_enter: vec![Command::Simple("source enter".into())],
                            on_exit: vec![Command::Simple("source exit".into())],
                            virtual_output: Some(true),
                            projector_layout: Some(ProjectorLayout::AboveBelow),
                            projector: Some(ModeProjector {
                                widgets: vec![
                                    ProjectorWidget {
                                        name: "pie".into(),
                                        zoom: Some([2, 2]),
                                        anchor: Some(ProjectorAnchor::TopLeft),
                                        offset: Some([1, 2]),
                                        ..ProjectorWidget::default()
                                    },
                                    ProjectorWidget {
                                        name: "clock".into(),
                                        reference: Some([1, 2, 3, 4]),
                                        reference_mapping: Some(RegionMapping::Centred),
                                        ..ProjectorWidget::default()
                                    },
                                ],
                                custom: vec![custom_widget("clock")],
                                background: Some("/source/bg.png".into()),
                                flow: Some(source_copy_flow()),
                                extra: BTreeMap::from([
                                    (MANUAL_MODE_KEY.to_string(), Value::Bool(false)),
                                    ("sourceKey".to_string(), serde_json::json!(true)),
                                ]),
                            }),
                            extra: BTreeMap::from([(
                                "sourceModeKey".to_string(),
                                serde_json::json!("source"),
                            )]),
                        },
                    ),
                    (
                        "same".to_string(),
                        ModeConfig {
                            size: Some("111x222".into()),
                            ..ModeConfig::default()
                        },
                    ),
                    (
                        "only-source".to_string(),
                        ModeConfig {
                            size: Some("333x444".into()),
                            ..ModeConfig::default()
                        },
                    ),
                ]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        }
    }

    fn copy_target_profile() -> Profile {
        Profile {
            projector: Some(ProjectorConfig {
                monitor: Some("DP-2".into()),
                fps: Some(144),
                ..ProjectorConfig::default()
            }),
            monitors: Some(Monitors {
                enabled: Some(false),
                game_monitor: Some("DP-1".into()),
                ..Monitors::defaults()
            }),
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([
                    (
                        "boat".to_string(),
                        ModeConfig {
                            size: Some("384x16384".into()),
                            sensitivity: Some(Sensitivity::Text("-0.9375".into())),
                            on_enter: vec![Command::Simple("target enter".into())],
                            on_exit: vec![Command::Simple("target exit".into())],
                            virtual_output: Some(false),
                            projector_layout: Some(ProjectorLayout::LeftRight),
                            projector: Some(ModeProjector {
                                widgets: vec![super::widget("old")],
                                ..ModeProjector::default()
                            }),
                            extra: BTreeMap::from([(
                                "targetModeKey".to_string(),
                                serde_json::json!("keep"),
                            )]),
                        },
                    ),
                    (
                        "missing".to_string(),
                        ModeConfig {
                            size: Some("800x600".into()),
                            projector: Some(ModeProjector {
                                widgets: vec![super::widget("old")],
                                ..ModeProjector::default()
                            }),
                            ..ModeConfig::default()
                        },
                    ),
                    (
                        "same".to_string(),
                        ModeConfig {
                            size: Some("100x100".into()),
                            ..ModeConfig::default()
                        },
                    ),
                ]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        }
    }

    fn source_detail(source: Profile) -> Result<Box<ProfileDetail>, CallError> {
        Ok(Box::new(ProfileDetail {
            name: "source".into(),
            path: String::new(),
            config: source,
            warnings: Vec::new(),
        }))
    }

    #[test]
    fn copy_projector_layout_copies_matching_modes_and_preserves_everything_else() {
        use crate::notice::{Level, Place};

        let source = copy_source_profile();
        let source_json = serde_json::to_value(&source).unwrap();
        let target = copy_target_profile();
        let target_projector = target.projector.clone();
        let target_monitors = target.monitors.clone();
        let mut data = data_with(target);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        tab.detail_widget = "old".into();
        tab.preview_selected = Some("old".into());
        let mut shared = Shared {
            profile: "main".into(),
            profiles: vec![profile_entry("main"), profile_entry("source")],
            ..Shared::default()
        };
        tab.copy_source = Some("source".into());
        tab.copy_request = Some(("main".into(), "source".into()));

        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: source_detail(source.clone()),
            },
            &mut data,
            &mut shared,
        );

        assert_eq!(shared.profile, "main");
        let notice: Vec<_> = shared
            .notices
            .at(Place::SettingsTab(SettingsTab::Projector))
            .collect();
        assert_eq!(notice.len(), 1);
        assert_eq!(notice[0].level, Level::Warning);
        assert_eq!(notice[0].action, "projector.copy");
        assert!(notice[0].title.contains("for 2 mode(s)"));
        assert!(notice[0].title.contains("skipped 1 mode(s)"));
        assert!(notice[0].title.contains("missing"));
        assert!(notice[0].title.contains("Press Save"));

        let copied_widgets = vec![
            super::widget("game"),
            ProjectorWidget {
                name: "pie".into(),
                zoom: Some([2, 2]),
                anchor: Some(ProjectorAnchor::TopLeft),
                offset: Some([1, 2]),
                ..ProjectorWidget::default()
            },
            ProjectorWidget {
                name: "clock".into(),
                reference: Some([1, 2, 3, 4]),
                reference_mapping: Some(RegionMapping::Centred),
                ..ProjectorWidget::default()
            },
        ];
        let boat = &tab.mode_drafts["boat"];
        assert!(boat.dirty);
        assert_eq!(boat.widgets, copied_widgets);
        assert_eq!(boat.custom, vec![custom_widget("clock")]);
        assert_eq!(boat.background, "/source/bg.png");
        assert_eq!(boat.flow, Some(source_copy_flow()));
        assert_eq!(boat.extra.get("sourceKey"), Some(&serde_json::json!(true)));
        assert_eq!(boat.layout, ProjectorLayout::AboveBelow);
        assert_eq!(boat.virtual_output, Some(true));
        assert!(!boat.manual);
        assert!(!tab.mode_drafts["same"].dirty);
        assert!(!tab.mode_drafts["missing"].dirty);
        assert_eq!(tab.mode_drafts["missing"].widget_names(), ["old"]);
        assert_eq!(tab.detail_widget, "pie");
        assert!(tab.preview_selected.is_none());
        assert_eq!(serde_json::to_value(&source).unwrap(), source_json);

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let profile = data.config.as_ref().unwrap();
        let persisted = &profile.mode_switch.modes["boat"];
        assert_eq!(persisted.size.as_deref(), Some("384x16384"));
        assert_eq!(
            persisted
                .sensitivity
                .as_ref()
                .map(Sensitivity::as_hypr_value),
            Some("-0.9375".to_string())
        );
        assert_eq!(persisted.on_enter.len(), 1);
        assert_eq!(persisted.on_enter[0].exec(), "target enter");
        assert_eq!(persisted.on_exit.len(), 1);
        assert_eq!(persisted.on_exit[0].exec(), "target exit");
        assert_eq!(
            persisted.extra.get("targetModeKey"),
            Some(&serde_json::json!("keep"))
        );
        let setup = persisted.projector.as_ref().unwrap();
        assert_eq!(setup.widgets, copied_widgets);
        assert_eq!(setup.custom, vec![custom_widget("clock")]);
        assert_eq!(setup.background.as_deref(), Some("/source/bg.png"));
        assert_eq!(setup.flow, Some(source_copy_flow()));
        assert_eq!(setup.extra.get("sourceKey"), Some(&serde_json::json!(true)));
        assert_eq!(
            persisted.projector_layout,
            Some(ProjectorLayout::AboveBelow)
        );
        assert_eq!(persisted.virtual_output, Some(true));
        assert_eq!(profile.projector, target_projector);
        assert_eq!(profile.monitors, target_monitors);
        assert_eq!(
            profile.mode_switch.modes["missing"]
                .projector
                .as_ref()
                .unwrap()
                .widget_names(),
            ["old"]
        );
    }

    #[test]
    fn copy_layout_success_notice_routes_to_editor_and_loads_undo_history() {
        use crate::notice::{Level, Place};

        let source = Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([(
                    "boat".to_string(),
                    ModeConfig {
                        virtual_output: Some(false),
                        projector: Some(ModeProjector {
                            widgets: vec![super::widget("pie")],
                            ..ModeProjector::default()
                        }),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                projector: Some(ModeProjector {
                    widgets: vec![super::widget("old")],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared {
            profile: "main".into(),
            ..Shared::default()
        };
        let _ = update(&mut tab, Message::EditorOpen, &mut data, &mut shared);
        tab.copy_source = Some("source".into());
        tab.copy_request = Some(("main".into(), "source".into()));

        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: source_detail(source),
            },
            &mut data,
            &mut shared,
        );

        let notice: Vec<_> = shared.notices.at(Place::ProjectorEditor).collect();
        assert_eq!(notice.len(), 1);
        assert_eq!(notice[0].level, Level::Success);
        assert_eq!(notice[0].action, "projector.copy");
        assert!(notice[0].title.contains("for 1 mode(s)"));
        assert!(!notice[0].title.contains("skipped"));
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["pie"]);
        assert!(tab.can_undo());

        let _ = update(&mut tab, Message::Undo, &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["old"]);
        assert!(!tab.mode_drafts["boat"].dirty);
    }

    #[test]
    fn copy_projector_layout_no_other_profile_no_matching_modes_and_rpc_errors_are_safe() {
        use crate::notice::{Level, Place};

        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                projector: Some(ModeProjector {
                    widgets: vec![super::widget("old")],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared {
            profile: "main".into(),
            profiles: vec![profile_entry("main")],
            ..Shared::default()
        };
        tab.copy_source = Some("source".into());
        let _ = update(&mut tab, Message::CopyProfileLayout, &mut data, &mut shared);
        assert!(shared.error_text().contains("Choose another profile"));
        assert_eq!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Projector))
                .next()
                .map(|notice| notice.action.as_str()),
            Some("projector.copy")
        );
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["old"]);
        assert!(!tab.mode_drafts["boat"].dirty);

        let no_matching = Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([("other".to_string(), ModeConfig::default())]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        shared.profiles = vec![profile_entry("main"), profile_entry("source")];
        tab.copy_request = Some(("main".into(), "source".into()));
        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: source_detail(no_matching),
            },
            &mut data,
            &mut shared,
        );
        assert!(shared.error_text().contains("No matching modes"));
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["old"]);
        assert!(!tab.mode_drafts["boat"].dirty);

        tab.copy_request = Some(("main".into(), "source".into()));
        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: Err(CallError {
                    message: "boom".into(),
                    method: Some("profiles.get".into()),
                    code: Some(-32000),
                    kind: None,
                }),
            },
            &mut data,
            &mut shared,
        );
        let failed = shared
            .notices
            .at(Place::SettingsTab(SettingsTab::Projector))
            .find(|notice| notice.action == "projector.copy")
            .expect("copy error notice");
        assert_eq!(failed.level, Level::Error);
        assert!(failed.title.contains("Could not load profile"));
        assert!(
            failed
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("boom"))
        );
        assert!(!tab.mode_drafts["boat"].dirty);
    }

    #[test]
    fn stale_copy_results_are_ignored_when_profile_or_source_changes() {
        let source = copy_source_profile();
        let mut data = data_with(copy_target_profile());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared {
            profile: "main".into(),
            profiles: vec![profile_entry("main"), profile_entry("source")],
            ..Shared::default()
        };
        tab.copy_source = Some("source".into());
        tab.copy_request = Some(("main".into(), "source".into()));
        let _ = update(
            &mut tab,
            Message::CopySourceSelected("other".into()),
            &mut data,
            &mut shared,
        );
        assert!(tab.copy_request.is_none());
        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: source_detail(source.clone()),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["old"]);
        assert!(!tab.mode_drafts["boat"].dirty);
        assert!(shared.notices.items().is_empty());

        tab.copy_source = Some("source".into());
        tab.copy_request = Some(("main".into(), "source".into()));
        shared.profile = "different".into();
        let _ = update(
            &mut tab,
            Message::SourceProfileLoaded {
                profile: "main".into(),
                source: "source".into(),
                result: source_detail(source),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["old"]);
        assert!(!tab.mode_drafts["boat"].dirty);
        assert!(shared.notices.items().is_empty());
    }

    #[test]
    fn copy_source_options_exclude_the_current_profile() {
        let profiles = vec![
            profile_entry("main"),
            profile_entry("source"),
            profile_entry("other"),
        ];
        assert_eq!(
            copy_source_options(&profiles, "main"),
            vec!["source".to_string(), "other".to_string()]
        );
    }
}
