//! Computes where projector widgets come from and where they go, then turns
//! that into the viewer's control file (`$STATE_DIR/projector.json`): which
//! rectangle of the capture output goes where in the projector window. Pure
//! functions, so the mapping is tested without Hyprland or Wayland.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{
    AxisAnchor, AxisMapping, AxisScale, CustomWidget, ModeProjector, ProjectorAnchor,
    ProjectorLayout, ProjectorWidget, RegionMapping,
};

/// The control file the viewer polls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlFile {
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<String>,
    /// The capture output's current pixel size; a reconfigured headless output
    /// changes it, which restarts the viewer's capture threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_size: Option<[u32; 2]>,
    /// Optional PNG the viewer draws behind the panes, aspect-fit. Missing or
    /// unreadable files are ignored by the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default)]
    pub panes: Vec<ControlPane>,
}

impl ControlFile {
    /// Black: no capture, no panes. The initial file at session start and every
    /// mode that shows no widgets.
    pub fn hidden() -> Self {
        Self {
            visible: false,
            capture: None,
            capture_size: None,
            background: None,
            panes: Vec::new(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"visible\":false,\"panes\":[]}".into())
    }
}

/// One pane as the viewer reads it: `src` in capture-output pixels, `dst` in
/// projector-window pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlPane {
    pub name: String,
    pub src: [i32; 4],
    pub dst: [i32; 2],
    /// Integer magnification; exactly one of `scale` and `size` is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[u32; 2]>,
    /// Target size for non-integer magnification; exactly one of `scale` and
    /// `size` is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cursor: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_width: Option<u32>,
    /// EyeZoom box height in projector pixels (`50 * monitorH / 1080`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_box_height: Option<u32>,
}

/// Where the game window sits inside the capture output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Geometry {
    /// Game window size in pixels.
    pub window: (u32, u32),
    /// Capture output size in physical pixels.
    pub capture: (u32, u32),
    /// Game window top-left inside the capture output in pixels: `(0, 0)` on a
    /// virtual output, the centring offset on a monitor.
    pub origin: (i64, i64),
    /// Projector window (= its monitor) size in physical pixels.
    pub projector: (u32, u32),
}

/// A rectangle in game or capture pixels; `i64` so centring offsets (negative
/// when the window is larger than the monitor) cannot overflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Rect {
    pub fn new(x: i64, y: i64, w: i64, h: i64) -> Self {
        Self { x, y, w, h }
    }

    pub fn x(self) -> i64 {
        self.x
    }

    pub fn y(self) -> i64 {
        self.y
    }

    pub fn w(self) -> i64 {
        self.w
    }

    pub fn h(self) -> i64 {
        self.h
    }

    fn from_array([x, y, w, h]: [i32; 4]) -> Self {
        Self::new(x as i64, y as i64, w as i64, h as i64)
    }

    fn right(&self) -> i64 {
        self.x + self.w
    }

    fn bottom(&self) -> i64 {
        self.y + self.h
    }

    fn area(&self) -> i64 {
        self.w.max(0) * self.h.max(0)
    }

    /// `[x, y, w, h]` for read-only reporting (the geometry calculator).
    pub fn to_array(self) -> [i64; 4] {
        [self.x, self.y, self.w, self.h]
    }
}

/// Toolscreen's ruler box height at this monitor height: `fontSize * 1.2`
/// (50 px at 1080p, font size 42).
fn overlay_box_height(monitor_h: u32) -> u32 {
    ((50.0 * monitor_h as f64 / 1080.0).round() as u32).max(1)
}

/// The `"band"`: the part of the window the projector monitor would show with
/// the window centred on it. `min(window, projector, capture)` in both axes,
/// centred on the window.
fn band(geometry: &Geometry) -> Rect {
    let w = (geometry.window.0 as i64)
        .min(geometry.projector.0 as i64)
        .min(geometry.capture.0 as i64);
    let h = (geometry.window.1 as i64)
        .min(geometry.projector.1 as i64)
        .min(geometry.capture.1 as i64);
    Rect::new(
        (geometry.window.0 as i64 - w) / 2,
        (geometry.window.1 as i64 - h) / 2,
        w,
        h,
    )
}

/// The visible band's top-left corner in game-window pixels: the offset between
/// a screenshot of the content the user actually sees and the top-left of a
/// taller mode window. A reference screenshot of the visible band is drawn from
/// this corner, so a free selection needs it added before it becomes a crop of
/// the full framebuffer.
///
/// `(0, 0)` whenever the window fits the projector (an ordinary 1080p mode), so
/// those mappings are unchanged. Reuses [`band`] so the picker and the `game`
/// widget never disagree about where the band starts.
pub fn band_offset(geometry: &Geometry) -> [i64; 2] {
    let band = band(geometry);
    [band.x, band.y]
}

/// The game rect that reserves space on the projector: the band when a virtual
/// mode shows the game, the window rect when the projector is on the game's
/// monitor, otherwise `None` (the whole monitor is free).
pub(crate) fn game_rect(
    geometry: &Geometry,
    virtual_mode: bool,
    projector_on_game_monitor: bool,
) -> Option<Rect> {
    if virtual_mode {
        let source = band(geometry);
        Some(Rect::new(
            (geometry.projector.0 as i64 - source.w) / 2,
            (geometry.projector.1 as i64 - source.h) / 2,
            source.w,
            source.h,
        ))
    } else if projector_on_game_monitor {
        Some(Rect::new(
            geometry.origin.0,
            geometry.origin.1,
            geometry.window.0 as i64,
            geometry.window.1 as i64,
        ))
    } else {
        None
    }
}

/// The rect the `game` widget reserves on the projector, i.e. the middle the
/// automatic placement keeps free. This is the single source of the policy:
/// in a virtual mode it reserves the band only when the `game` widget is shown
/// (the game is on no monitor there); when the projector is on the game's own
/// monitor it reserves the window rect; otherwise the whole monitor is free.
pub fn reserved_game_rect(
    geometry: &Geometry,
    virtual_mode: bool,
    shows_game: bool,
    projector_on_game_monitor: bool,
) -> Option<Rect> {
    if virtual_mode && shows_game {
        game_rect(geometry, true, false)
    } else if !virtual_mode && projector_on_game_monitor {
        game_rect(geometry, false, true)
    } else {
        None
    }
}

/// Toolscreen's EyeZoom panel inside a free region: `w/10` in from the sides
/// and `h/8` from top and bottom.
fn eyezoom_panel(region: Rect) -> Rect {
    let margin_x = region.w / 10;
    let margin_y = region.h / 8;
    Rect::new(
        region.x + margin_x,
        region.y + margin_y,
        (region.w - 2 * margin_x).max(1),
        (region.h - 2 * margin_y).max(1),
    )
}

/// The client options the widget rects depend on: the configured GUI scale and
/// whether the Unicode font is forced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientOptions {
    /// `guiScale`, `0` = auto.
    pub gui_scale: u32,
    pub force_unicode_font: bool,
}

/// The largest GUI scale the window offers: `max(1, min(⌊W/320⌋, ⌊H/240⌋))`.
/// This is `calculateScaleFactor(0, …)` in 1.16.1, the cap the GUI-scale button
/// cycles up to.
pub fn max_gui_scale(window_w: u32, window_h: u32) -> u32 {
    (window_w / 320).min(window_h / 240).max(1)
}

/// The effective GUI scale: the configured ceiling, lowered while the
/// framebuffer is too small (1.16.1 counts down while `W/s >= 320` and
/// `H/s >= 240`). `0` (auto) starts at the window's maximum ([`max_gui_scale`]),
/// not at a fixed 4: Auto is the largest scale the window allows.
///
/// Like `calculateScaleFactor` in 1.16.1, `forceUnicodeFont` then raises an
/// odd scale to the next even one, because the Unicode glyphs are 2 px wide.
pub fn effective_gui_scale(window_w: u32, window_h: u32, options: ClientOptions) -> u32 {
    let mut scale = if options.gui_scale == 0 {
        max_gui_scale(window_w, window_h)
    } else {
        options.gui_scale.max(1)
    };
    while scale > 1 && (window_w / scale < 320 || window_h / scale < 240) {
        scale -= 1;
    }
    if options.force_unicode_font && scale % 2 == 1 {
        scale += 1;
    }
    scale.max(1)
}

/// Reads `guiScale` and `forceUnicodeFont` from
/// `<minecraft_root>/options.txt`; a missing file or line means the default
/// (auto, no Unicode font).
pub fn read_client_options(minecraft_root: Option<&Path>) -> ClientOptions {
    let Some(root) = minecraft_root else {
        return ClientOptions::default();
    };
    let Ok(text) = std::fs::read_to_string(root.join("options.txt")) else {
        return ClientOptions::default();
    };
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .map(|value| value.trim())
    };
    ClientOptions {
        gui_scale: value("guiScale:")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        force_unicode_font: value("forceUnicodeFont:") == Some("true"),
    }
}

/// The computed source rects in game-window pixels. The game band needs the
/// capture geometry and is added by [`widget_specs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sources {
    pub eye_zoom: Rect,
    pub pie: Rect,
    pub pie_percent: Rect,
    pub e_counter: Rect,
    pub c_counter: Rect,
    pub coords: Rect,
    pub chunk_coords: Rect,
    pub block_coords: Rect,
    pub facing: Rect,
}

/// The canonical 1920×1080 / GUI-scale-3 reference selection of a built-in
/// widget, or `None` for names without one.
pub fn default_reference(name: &str) -> Option<[i64; 4]> {
    Some(match name {
        "game" => [0, 0, 1920, 1080],
        "eyeZoom" => [945, 0, 30, 1080],
        "pie" => [1590, 680, 319, 169],
        "piePercent" => [1828, 860, 11, 31],
        "eCounter" => [42, 114, 69, 21],
        "cCounter" => [42, 87, 141, 21],
        "coords" => [72, 273, 566, 26],
        "chunkCoords" => [106, 327, 256, 28],
        "blockCoords" => [96, 300, 289, 27],
        "facing" => [111, 354, 684, 26],
        _ => return None,
    })
}

/// Maps a canonical reference selection with the GUI-scale start/start policy
/// into game-window pixels at effective GUI scale `s`.
fn gui_scaled_source(selection: [i64; 4], s: u32) -> Rect {
    let factor = s.max(1) as f64 / ReferenceFrame::GUI_SCALE as f64;
    Rect::new(
        (selection[0] as f64 * factor).round() as i64,
        (selection[1] as f64 * factor).round() as i64,
        (selection[2] as f64 * factor).round().max(1.0) as i64,
        (selection[3] as f64 * factor).round().max(1.0) as i64,
    )
}

/// The EyeZoom strip: a 30 px wide, centred column, at most 1300 px tall, in
/// game-window (framebuffer) pixels. The single source of the `30`/`1300`
/// constants used by [`sources`] and the centred branch of [`reference_to_mode`].
pub(crate) fn eye_zoom_rect(window_w: u32, window_h: u32) -> [i64; 4] {
    let eye_h = window_h.min(1300) as i64;
    [
        (window_w as i64 - 30) / 2,
        (window_h as i64 - eye_h) / 2,
        30,
        eye_h,
    ]
}

/// Computes the widget source rects for a window and effective GUI scale.
///
/// Verified on 1.16.1 screenshots at GUI scales 1-3 (384x16384, 350x750,
/// 1920x420, 1920x1080): the F3 text (and so the E counter) scales with `s`,
/// the profiler pie is drawn in framebuffer pixels and always sits 330 px from
/// the right and 400 px from the bottom edge, whatever the GUI scale.
pub fn sources(window_w: u32, window_h: u32, gui_scale: u32) -> Sources {
    let s = gui_scale.max(1);
    let source = |name: &str| {
        gui_scaled_source(
            default_reference(name).unwrap_or_else(|| panic!("missing reference for {name}")),
            s,
        )
    };
    let [eye_x, eye_y, eye_w, eye_h] = eye_zoom_rect(window_w, window_h);
    Sources {
        eye_zoom: Rect::new(eye_x, eye_y, eye_w, eye_h),
        pie: Rect::new(window_w as i64 - 330, window_h as i64 - 400, 319, 169),
        // The whole-number part of the first percentage column ("% of
        // parent", right-aligned at W - 81) in the first four legend lines,
        // 8 px apart: Toolscreen's `pieLeft` rows, without colour keying.
        pie_percent: Rect::new(window_w as i64 - 92, window_h as i64 - 220, 11, 31),
        // F3 lines are 9 GUI px apart from y = 2: C is line 3, E line 4, XYZ
        // line 10 (singleplayer: `ServerChunkCache` is line 7). x = 14 skips
        // the "C: "/"E: " prefix.
        e_counter: Rect::new(14 * s as i64, 38 * s as i64, 23 * s as i64, 7 * s as i64),
        c_counter: Rect::new(14 * s as i64, 29 * s as i64, 47 * s as i64, 7 * s as i64),
        // The reference-region widgets are canonical selections on the
        // 1920×1080 / GUI-scale-3 frame, mapped per axis with guiScale start.
        coords: source("coords"),
        chunk_coords: source("chunkCoords"),
        block_coords: source("blockCoords"),
        facing: source("facing"),
    }
}

/// A user-supplied reference frame for the region picker, e.g. a 1920×1080
/// screenshot captured at GUI scale 3. Selections are drawn in these pixels and
/// then converted to the current mode's `src`; the screenshot pixels are never
/// stored as coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceFrame {
    pub width: u32,
    pub height: u32,
    pub gui_scale: u32,
    /// Top-left of the visible band inside the mode window, in game-window
    /// pixels ([`band_offset`]). A screenshot of the content the user sees
    /// starts here, not at the framebuffer origin, whenever the mode is taller
    /// than the projector (e.g. Boat-Eye). `(0, 0)` for a reference that is the
    /// whole window, which keeps ordinary modes at the identity.
    pub band: [i64; 2],
}

impl ReferenceFrame {
    /// The one fixed picker frame: a 1920×1080 capture at GUI scale 3.
    pub const WIDTH: u32 = 1920;
    pub const HEIGHT: u32 = 1080;
    pub const GUI_SCALE: u32 = 3;

    /// The canonical reference for a mode; only `band` depends on the geometry.
    pub fn canonical(geometry: &Geometry) -> Self {
        Self {
            width: Self::WIDTH,
            height: Self::HEIGHT,
            gui_scale: Self::GUI_SCALE,
            band: band_offset(geometry),
        }
    }
}

/// How a selection made on the reference frame maps into a mode window.
///
/// This is the *source* anchor of the crop, not the placement anchor on the
/// projector monitor ([`crate::config::ProjectorAnchor`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceAnchor {
    /// A free, top-left-anchored pixel rect. It is drawn on the visible band,
    /// so the band offset is added for a taller mode; `(0, 0)` for ordinary
    /// modes keeps the same pixels.
    Fixed,
    /// GUI-scaled: the top-left text and counters, `rect2 = rect · s2/s1`.
    Scale,
    /// Framebuffer-anchored to the right/bottom edge: the margins to those
    /// edges are kept, the size never changes (the profiler pie).
    RightBottom,
    /// Recomputed from the mode size, ignoring the selection (the centred
    /// `eyeZoom` strip).
    Centered,
}

impl RegionMapping {
    /// The built-in policy for a widget name. The single name table; the GUI's
    /// [`SourceAnchor`] presets are derived from it.
    pub fn for_widget(name: &str) -> Self {
        let axis = |scale, anchor| AxisMapping { scale, anchor };
        match name {
            "eCounter" | "cCounter" | "coords" | "chunkCoords" | "blockCoords" | "facing" => {
                RegionMapping::Axes {
                    x: axis(AxisScale::GuiScale, AxisAnchor::Start),
                    y: axis(AxisScale::GuiScale, AxisAnchor::Start),
                    band: false,
                }
            }
            "pie" | "piePercent" => RegionMapping::Axes {
                x: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                y: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                band: false,
            },
            "game" => RegionMapping::Band,
            "eyeZoom" => RegionMapping::Centred,
            _ => RegionMapping::Axes {
                x: axis(AxisScale::GuiScale, AxisAnchor::Start),
                y: axis(AxisScale::GuiScale, AxisAnchor::Start),
                band: false,
            },
        }
    }
}

impl SourceAnchor {
    /// The GUI-preset view of [`RegionMapping::for_widget`]; `game`'s `Band`
    /// policy has no separate preset and falls back to `Fixed`.
    pub fn for_widget(name: &str) -> Self {
        match RegionMapping::for_widget(name) {
            RegionMapping::Centred => Self::Centered,
            RegionMapping::Band => Self::Fixed,
            RegionMapping::Axes { x, .. } => match (x.scale, x.anchor) {
                (AxisScale::GuiScale, _) => Self::Scale,
                (_, AxisAnchor::End) => Self::RightBottom,
                _ => Self::Fixed,
            },
        }
    }

    /// The `Axes`/`Centred` mapping a GUI preset stores.
    pub fn mapping(self) -> RegionMapping {
        let axis = |scale, anchor| AxisMapping { scale, anchor };
        match self {
            SourceAnchor::Fixed => RegionMapping::Axes {
                x: axis(AxisScale::FramebufferPixels, AxisAnchor::Start),
                y: axis(AxisScale::FramebufferPixels, AxisAnchor::Start),
                band: true,
            },
            SourceAnchor::Scale => RegionMapping::Axes {
                x: axis(AxisScale::GuiScale, AxisAnchor::Start),
                y: axis(AxisScale::GuiScale, AxisAnchor::Start),
                band: false,
            },
            SourceAnchor::RightBottom => RegionMapping::Axes {
                x: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                y: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                band: false,
            },
            SourceAnchor::Centered => RegionMapping::Centred,
        }
    }
}

/// True when `selection` lies on the left F3 debug-line row grid of the
/// reference frame. Each line band is `9 * s` reference pixels tall (the
/// backdrop spans `y - 1` through `y + 8` in GUI pixels), starts at
/// `(1 + 9 * i) * s`, and stays in the left half of the frame.
pub fn is_f3_line_band(selection: [i64; 4], reference: ReferenceFrame) -> bool {
    let [x, y, w, h] = selection;
    let s = reference.gui_scale.max(1) as i64;
    let line_height = 9 * s;
    if w <= 0 || h != line_height {
        return false;
    }
    if x < 0 || x + w > reference.width as i64 / 2 {
        return false;
    }
    if y < s || (y - s) % line_height != 0 {
        return false;
    }
    y + h <= reference.height as i64
}

fn is_fixed_band_mapping(mapping: RegionMapping) -> bool {
    matches!(
        mapping,
        RegionMapping::Axes { x, y, band: true }
            if x.scale == AxisScale::FramebufferPixels
                && x.anchor == AxisAnchor::Start
                && y.scale == AxisScale::FramebufferPixels
                && y.anchor == AxisAnchor::Start
    )
}

fn effective_reference_mapping(
    selection: [i64; 4],
    mapping: RegionMapping,
    reference: ReferenceFrame,
) -> RegionMapping {
    if is_fixed_band_mapping(mapping) && is_f3_line_band(selection, reference) {
        return RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            y: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            band: false,
        };
    }
    mapping
}

/// Resolves a widget's canonical reference and its effective policy: the
/// widget's own fields win over the custom definition, and an absent mapping
/// falls back to [`RegionMapping::for_widget`]. A mapping without a reference is
/// ignored. An old/default custom fixed+band selection on the left F3 line grid
/// resolves to GUI-scale start without the band offset.
pub fn resolve_reference(
    widget: &ProjectorWidget,
    custom: Option<&CustomWidget>,
    reference: ReferenceFrame,
) -> Option<([i64; 4], RegionMapping)> {
    let selection = widget
        .reference
        .or_else(|| custom.and_then(|custom| custom.reference))?;
    let mapping = widget
        .reference_mapping
        .or_else(|| custom.and_then(|custom| custom.reference_mapping))
        .unwrap_or_else(|| RegionMapping::for_widget(&widget.name));
    Some((
        selection,
        effective_reference_mapping(selection, mapping, reference),
    ))
}

/// Like [`resolve_reference`] for a custom definition that is not in the mode's
/// widget list (the picker still lists it).
pub fn resolve_custom_reference(
    custom: &CustomWidget,
    reference: ReferenceFrame,
) -> Option<([i64; 4], RegionMapping)> {
    let selection = custom.reference?;
    let mapping = custom
        .reference_mapping
        .unwrap_or_else(|| RegionMapping::for_widget(&custom.name));
    Some((
        selection,
        effective_reference_mapping(selection, mapping, reference),
    ))
}

/// The result of mapping a reference selection into a mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    /// The rect in game-window pixels.
    pub rect: [i64; 4],
    /// Whether any part of `rect` lies inside the window and capture.
    pub visible: bool,
    /// `Some("open: …")` for an unresolved case, `Some("outside …")` for a
    /// skipped rect, `Some("clipped: …")` for a partly visible one.
    pub reason: Option<String>,
}

fn axis_factor(
    scale: AxisScale,
    mode: i64,
    reference: i64,
    mode_scale: u32,
    reference_scale: u32,
) -> f64 {
    match scale {
        AxisScale::GuiScale => mode_scale.max(1) as f64 / reference_scale.max(1) as f64,
        AxisScale::FramebufferPixels => 1.0,
        AxisScale::ModeFraction => mode as f64 / reference.max(1) as f64,
    }
}

/// One axis of the per-axis mapping (section 4 of the design doc).
fn map_axis(
    start: i64,
    len: i64,
    reference: i64,
    mode: i64,
    factor: f64,
    anchor: AxisAnchor,
) -> (i64, i64) {
    let length = ((len as f64 * factor).round() as i64).max(1);
    let position = match anchor {
        AxisAnchor::Start => (start as f64 * factor).round() as i64,
        AxisAnchor::End => {
            let distance = reference - (start + len);
            mode - (distance as f64 * factor).round() as i64 - length
        }
        AxisAnchor::Center => {
            let centre = start as f64 + len as f64 / 2.0;
            let offset = centre - reference as f64 / 2.0;
            (mode as f64 / 2.0 + offset * factor - length as f64 / 2.0).round() as i64
        }
    };
    (position, length)
}

fn unmap_axis(
    position: i64,
    length: i64,
    reference: i64,
    mode: i64,
    factor: f64,
    anchor: AxisAnchor,
) -> (i64, i64) {
    let factor = if factor.abs() < f64::EPSILON {
        1.0
    } else {
        factor
    };
    let len = ((length as f64 / factor).round() as i64).max(1);
    let start = match anchor {
        AxisAnchor::Start => (position as f64 / factor).round() as i64,
        AxisAnchor::End => {
            let distance = (mode - position - length) as f64 / factor;
            (reference as f64 - distance - len as f64).round() as i64
        }
        AxisAnchor::Center => {
            let centre = position as f64 + length as f64 / 2.0;
            let offset = (centre - mode as f64 / 2.0) / factor;
            (reference as f64 / 2.0 + offset - len as f64 / 2.0).round() as i64
        }
    };
    (start, len)
}

/// Maps a selection in reference pixels into a mode. This is the one mapping
/// formula (section 4 of `docs/projector-reference-mapping.md`); the visibility
/// decision comes from [`Mapped`].
pub fn map_reference_region(
    selection: [i64; 4],
    mapping: RegionMapping,
    reference: ReferenceFrame,
    geometry: &Geometry,
    mode_scale: u32,
) -> Mapped {
    let window = (geometry.window.0 as i64, geometry.window.1 as i64);
    let rect = match mapping {
        RegionMapping::Axes { x, y, band } => {
            let (px, w) = map_axis(
                selection[0],
                selection[2],
                reference.width as i64,
                window.0,
                axis_factor(
                    x.scale,
                    window.0,
                    reference.width as i64,
                    mode_scale,
                    reference.gui_scale,
                ),
                x.anchor,
            );
            let (py, h) = map_axis(
                selection[1],
                selection[3],
                reference.height as i64,
                window.1,
                axis_factor(
                    y.scale,
                    window.1,
                    reference.height as i64,
                    mode_scale,
                    reference.gui_scale,
                ),
                y.anchor,
            );
            let [band_x, band_y] = if band { reference.band } else { [0, 0] };
            [px + band_x, py + band_y, w, h]
        }
        RegionMapping::Band => {
            let band = band(geometry);
            [band.x, band.y, band.w, band.h]
        }
        RegionMapping::Centred => eye_zoom_rect(geometry.window.0, geometry.window.1),
    };
    let (visible, reason) = reference_visibility(mapping, rect, geometry);
    Mapped {
        rect,
        visible,
        reason,
    }
}

/// Window/capture overlap in game-window pixels (section 5 of the design doc).
fn reference_visibility(
    mapping: RegionMapping,
    rect: [i64; 4],
    geometry: &Geometry,
) -> (bool, Option<String>) {
    let (w, h) = (geometry.window.0 as i64, geometry.window.1 as i64);
    let (cw, ch) = (geometry.capture.0 as i64, geometry.capture.1 as i64);
    if w <= 0 || h <= 0 || cw <= 0 || ch <= 0 {
        return (false, Some("open: geometry unavailable".to_string()));
    }
    if matches!(mapping, RegionMapping::Centred) && geometry.window.0 < 30 {
        return (
            false,
            Some(format!(
                "window {}×{} is narrower than the 30 px centred strip",
                geometry.window.0, geometry.window.1
            )),
        );
    }
    let [x, y, rw, rh] = rect;
    let outside_window = x >= w || y >= h || x + rw <= 0 || y + rh <= 0;
    if outside_window {
        return (
            false,
            Some(format!(
                "outside the {}×{} window",
                geometry.window.0, geometry.window.1
            )),
        );
    }
    let (ox, oy) = geometry.origin;
    let (cx, cy) = (x + ox, y + oy);
    let outside_capture = cx >= cw || cy >= ch || cx + rw <= 0 || cy + rh <= 0;
    if outside_capture {
        return (
            false,
            Some(format!(
                "outside the {}×{} capture",
                geometry.capture.0, geometry.capture.1
            )),
        );
    }
    let inside_window = x >= 0 && y >= 0 && x + rw <= w && y + rh <= h;
    let inside_capture = cx >= 0 && cy >= 0 && cx + rw <= cw && cy + rh <= ch;
    if inside_window && inside_capture {
        (true, None)
    } else {
        (
            true,
            Some(format!(
                "clipped: window {}×{}, capture {}×{}",
                geometry.window.0, geometry.window.1, geometry.capture.0, geometry.capture.1
            )),
        )
    }
}

/// The inverse of [`map_reference_region`], used to draw guides and seed the
/// picker from an existing `src`. Approximate where rounding is involved.
pub fn mode_to_reference_region(
    rect: [i64; 4],
    mapping: RegionMapping,
    reference: ReferenceFrame,
    geometry: &Geometry,
    mode_scale: u32,
) -> [i64; 4] {
    let window = (geometry.window.0 as i64, geometry.window.1 as i64);
    match mapping {
        RegionMapping::Axes { x, y, band } => {
            let [band_x, band_y] = if band { reference.band } else { [0, 0] };
            let local = [rect[0] - band_x, rect[1] - band_y, rect[2], rect[3]];
            let (px, w) = unmap_axis(
                local[0],
                local[2],
                reference.width as i64,
                window.0,
                axis_factor(
                    x.scale,
                    window.0,
                    reference.width as i64,
                    mode_scale,
                    reference.gui_scale,
                ),
                x.anchor,
            );
            let (py, h) = unmap_axis(
                local[1],
                local[3],
                reference.height as i64,
                window.1,
                axis_factor(
                    y.scale,
                    window.1,
                    reference.height as i64,
                    mode_scale,
                    reference.gui_scale,
                ),
                y.anchor,
            );
            [px, py, w, h]
        }
        RegionMapping::Band => [0, 0, reference.width as i64, reference.height as i64],
        RegionMapping::Centred => eye_zoom_rect(reference.width, reference.height),
    }
}

fn mode_geometry(mode: (u32, u32)) -> Geometry {
    Geometry {
        window: mode,
        capture: mode,
        origin: (0, 0),
        projector: mode,
    }
}

/// Maps a selection in reference pixels to the current mode's `src` in
/// game-window pixels. Thin wrapper over [`map_reference_region`]; a clipped
/// rect is returned as-is (the caller warns and clips it with [`clip_to_mode`]).
pub fn reference_to_mode(
    selection: [i64; 4],
    anchor: SourceAnchor,
    reference: ReferenceFrame,
    mode: (u32, u32),
    mode_scale: u32,
) -> [i64; 4] {
    map_reference_region(
        selection,
        anchor.mapping(),
        reference,
        &mode_geometry(mode),
        mode_scale,
    )
    .rect
}

/// The inverse of [`reference_to_mode`], used only to show the computed mode
/// rects on the reference image.
pub fn mode_to_reference(
    rect: [i64; 4],
    anchor: SourceAnchor,
    reference: ReferenceFrame,
    mode: (u32, u32),
    mode_scale: u32,
) -> [i64; 4] {
    mode_to_reference_region(
        rect,
        anchor.mapping(),
        reference,
        &mode_geometry(mode),
        mode_scale,
    )
}

/// Clamps a mapped `src` rect to the mode window, keeping a positive size. The
/// caller compares the result with the input to warn when a framebuffer-anchored
/// selection had to be clipped.
pub fn clip_to_mode(mode: (u32, u32), rect: [i64; 4]) -> [i64; 4] {
    let (mode_w, mode_h) = (mode.0 as i64, mode.1 as i64);
    let x = rect[0].clamp(0, mode_w.max(0));
    let y = rect[1].clamp(0, mode_h.max(0));
    let w = rect[2].max(1).min((mode_w - x).max(1));
    let h = rect[3].max(1).min((mode_h - y).max(1));
    [x, y, w, h]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Builtin {
    Game,
    EyeZoom,
    Pie,
    PiePercent,
    ECounter,
    CCounter,
    Coords,
    ChunkCoords,
    BlockCoords,
    Facing,
}

/// The built-in widget names in their default order. The GUI offers this list
/// for the per-mode projector selection; keep it in sync with `Builtin`.
pub const BUILTIN_WIDGETS: [&str; 10] = [
    "game",
    "eyeZoom",
    "pie",
    "piePercent",
    "eCounter",
    "cCounter",
    "coords",
    "chunkCoords",
    "blockCoords",
    "facing",
];

impl Builtin {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "game" => Some(Self::Game),
            "eyeZoom" => Some(Self::EyeZoom),
            "pie" => Some(Self::Pie),
            "piePercent" => Some(Self::PiePercent),
            "eCounter" => Some(Self::ECounter),
            "cCounter" => Some(Self::CCounter),
            "coords" => Some(Self::Coords),
            "chunkCoords" => Some(Self::ChunkCoords),
            "blockCoords" => Some(Self::BlockCoords),
            "facing" => Some(Self::Facing),
            _ => None,
        }
    }

    fn uses_default_reference(self) -> bool {
        matches!(
            self,
            Self::Coords | Self::ChunkCoords | Self::BlockCoords | Self::Facing
        )
    }
}

/// One widget before placement: its computed or overridden source, plus the
/// optional explicit anchor/zoom that takes it out of the automatic layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetSpec {
    name: String,
    builtin: Option<Builtin>,
    src: Rect,
    /// The reference selection size for a custom reference-driven widget, at
    /// the 1080p reference baseline. The token flow uses this instead of the
    /// mode-window source crop size so the output size does not shrink with
    /// the mode's GUI scale.
    reference_size: Option<[i64; 2]>,
    cursor: bool,
    overlay: Option<String>,
    overlay_width: Option<u32>,
    anchor: Option<ProjectorAnchor>,
    offset: [i64; 2],
    zoom: Option<[u32; 2]>,
    size: Option<[u32; 2]>,
}

impl WidgetSpec {
    fn target(&self, zoom: [u32; 2]) -> (i64, i64) {
        if let Some([width, height]) = self.size {
            return (width.max(1) as i64, height.max(1) as i64);
        }
        (self.src.w * zoom[0] as i64, self.src.h * zoom[1] as i64)
    }

    /// The pane's `scale` and `size` fields: an explicit size replaces the
    /// integer zoom entirely.
    fn scale_or_size(&self, zoom: [u32; 2]) -> (Option<[u32; 2]>, Option<[i64; 2]>) {
        if self.size.is_some() {
            let (width, height) = self.target(zoom);
            (None, Some([width, height]))
        } else {
            (Some(zoom), None)
        }
    }

    /// The widget name, for read-only previews built from [`widget_specs`].
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The source-rect size in game-window pixels. The preview uses this to
    /// turn a dragged size into an integer `zoom` without touching `src`.
    pub fn source_size(&self) -> [i64; 2] {
        [self.src.w, self.src.h]
    }

    /// The full source rect `[x, y, w, h]` in game-window pixels, including the
    /// computed origin when the widget has no explicit `src` override. The
    /// region picker seeds its rectangle from this so it shows the real crop.
    pub fn source_rect(&self) -> [i64; 4] {
        [self.src.x, self.src.y, self.src.w, self.src.h]
    }

    /// The natural 1080p-baseline token size for the flow layout: the source
    /// rect at the widget's base zoom, so a GUI-scale change scales the text
    /// widgets' output size with their source crop. The flow layout scales the
    /// result with the projector height.
    pub(crate) fn flow_base_size(&self) -> (f64, f64) {
        let zoom = self.zoom.unwrap_or_else(|| base_zoom(self.builtin, 1));
        let [width, height] = self.reference_size.unwrap_or([self.src.w, self.src.h]);
        (
            (width * zoom[0] as i64).max(1) as f64,
            (height * zoom[1] as i64).max(1) as f64,
        )
    }

    pub(crate) fn is_game(&self) -> bool {
        self.builtin == Some(Builtin::Game)
    }

    pub(crate) fn flow_pane(&self, dst: [i64; 2], size: [i64; 2], monitor_h: u32) -> PlacedPane {
        let overlay_box_height = self
            .overlay
            .as_deref()
            .map(str::trim)
            .filter(|overlay| *overlay == "eyezoom")
            .map(|_| overlay_box_height(monitor_h));
        PlacedPane {
            name: self.name.clone(),
            src: self.src,
            dst,
            scale: None,
            size: Some(size),
            cursor: self.cursor,
            overlay: self.overlay.clone(),
            overlay_width: self.overlay_width,
            overlay_box_height,
        }
    }

    pub(crate) fn game_flow_pane(&self, monitor: (u32, u32)) -> PlacedPane {
        let zoom = self.zoom.unwrap_or([1, 1]);
        let target = self.target(zoom);
        let (scale, size) = self.scale_or_size(zoom);
        let dst = [
            (monitor.0 as i64 - target.0) / 2,
            (monitor.1 as i64 - target.1) / 2,
        ];
        PlacedPane {
            name: self.name.clone(),
            src: self.src,
            dst,
            scale,
            size,
            cursor: self.cursor,
            overlay: self.overlay.clone(),
            overlay_width: self.overlay_width,
            overlay_box_height: None,
        }
    }
}

/// Builds the widget list for a mode from its complete per-mode setup. Each
/// widget carries its own position and size fields; a source override replaces
/// the computed rect. A widget with a canonical `reference` is recomputed from
/// it instead.
pub fn widget_specs(setup: &ModeProjector, geometry: &Geometry, gui_scale: u32) -> Vec<WidgetSpec> {
    widget_specs_with_skips(setup, geometry, gui_scale).0
}

/// Like [`widget_specs`], but also returns the reference-driven widgets that
/// were dropped because they are not visible in this geometry, each as
/// `widget <name> skipped: <reason>`.
pub fn widget_specs_with_skips(
    setup: &ModeProjector,
    geometry: &Geometry,
    gui_scale: u32,
) -> (Vec<WidgetSpec>, Vec<String>) {
    let computed = sources(geometry.window.0, geometry.window.1, gui_scale);
    let mut specs = Vec::new();
    let mut skips = Vec::new();
    for widget in &setup.widgets {
        let name = &widget.name;
        let builtin = Builtin::from_name(name);
        let custom = setup.custom.iter().find(|custom| &custom.name == name);
        let (
            mut src,
            mut cursor,
            overlay,
            mut overlay_width,
            mut anchor,
            mut offset,
            mut zoom,
            mut size,
        ) = match (builtin, custom) {
            (Some(Builtin::Game), _) => {
                (band(geometry), true, None, None, None, [0, 0], None, None)
            }
            (Some(Builtin::EyeZoom), _) => (
                computed.eye_zoom,
                false,
                Some("eyezoom".to_string()),
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::Pie), _) => (computed.pie, false, None, None, None, [0, 0], None, None),
            (Some(Builtin::PiePercent), _) => (
                computed.pie_percent,
                false,
                None,
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::ECounter), _) => (
                computed.e_counter,
                false,
                None,
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::CCounter), _) => (
                computed.c_counter,
                false,
                None,
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::Coords), _) => {
                (computed.coords, false, None, None, None, [0, 0], None, None)
            }
            (Some(Builtin::ChunkCoords), _) => (
                computed.chunk_coords,
                false,
                None,
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::BlockCoords), _) => (
                computed.block_coords,
                false,
                None,
                None,
                None,
                [0, 0],
                None,
                None,
            ),
            (Some(Builtin::Facing), _) => {
                (computed.facing, false, None, None, None, [0, 0], None, None)
            }
            (None, Some(custom)) => (
                Rect::from_array(custom.src),
                custom.cursor.unwrap_or(false),
                None,
                custom.overlay_width,
                None,
                custom
                    .offset
                    .map(|o| [o[0] as i64, o[1] as i64])
                    .unwrap_or([0, 0]),
                custom.zoom,
                None,
            ),
            (None, None) => continue,
        };

        // A canonical reference wins over the explicit `src` cache: the field
        // is the source of truth whenever it is present.
        let mut reference_size = None;
        let frame = ReferenceFrame::canonical(geometry);
        if let Some((selection, mapping)) = resolve_reference(widget, custom, frame) {
            let mapped = map_reference_region(selection, mapping, frame, geometry, gui_scale);
            if !mapped.visible {
                let reason = mapped.reason.unwrap_or_else(|| "unknown".to_string());
                skips.push(format!("widget {name} skipped: {reason}"));
                continue;
            }
            src = Rect::new(
                mapped.rect[0],
                mapped.rect[1],
                mapped.rect[2],
                mapped.rect[3],
            );
            if builtin.is_none() || builtin.is_some_and(Builtin::uses_default_reference) {
                reference_size = Some([selection[2], selection[3]]);
            }
        } else if let Some(value) = widget.src {
            src = Rect::from_array(value);
        } else if builtin.is_some_and(Builtin::uses_default_reference) {
            if let Some(reference) = default_reference(name) {
                reference_size = Some([reference[2], reference[3]]);
            }
        }

        if let Some(value) = widget.cursor {
            cursor = value;
        }
        if let Some(value) = widget.overlay_width {
            overlay_width = Some(value);
        }
        if let Some(value) = widget.anchor {
            anchor = Some(value);
        }
        if let Some(value) = widget.offset {
            offset = [value[0] as i64, value[1] as i64];
        }
        if let Some(value) = widget.zoom {
            zoom = Some(value);
        }
        if let Some(value) = widget.size {
            size = Some(value);
        }
        specs.push(WidgetSpec {
            name: name.clone(),
            builtin,
            src,
            reference_size,
            cursor,
            overlay,
            overlay_width,
            anchor,
            offset,
            zoom,
            size,
        });
    }
    (specs, skips)
}

/// A pane after placement, still in game-window pixels; [`control`] applies the
/// capture offset and clips it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedPane {
    name: String,
    src: Rect,
    dst: [i64; 2],
    scale: Option<[u32; 2]>,
    size: Option<[i64; 2]>,
    cursor: bool,
    overlay: Option<String>,
    overlay_width: Option<u32>,
    overlay_box_height: Option<u32>,
}

impl PlacedPane {
    fn rect(&self) -> Rect {
        let (w, h) = match self.size {
            Some(size) => (size[0], size[1]),
            None => self
                .scale
                .map(|scale| (self.src.w * scale[0] as i64, self.src.h * scale[1] as i64))
                .unwrap_or((self.src.w, self.src.h)),
        };
        Rect::new(self.dst[0], self.dst[1], w, h)
    }

    /// The widget name, for read-only previews.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Top-left corner in projector-window pixels.
    pub fn dst(&self) -> [i64; 2] {
        self.dst
    }

    /// Target size in projector-window pixels: either the explicit `size` or
    /// the source size multiplied by `scale`.
    pub fn target_size(&self) -> [i64; 2] {
        let rect = self.rect();
        [rect.w, rect.h]
    }

    /// Source-rect size in game-window pixels.
    pub fn source_size(&self) -> [i64; 2] {
        [self.src.w, self.src.h]
    }
}

/// Scales a 1080p-pixel offset by `monitorH / 1080` and rounds it. Shared with
/// the GUI editor so the saved values and the preview agree.
pub fn scaled_offset(monitor_h: u32, offset: [i64; 2]) -> [i64; 2] {
    let factor = monitor_h as f64 / 1080.0;
    [
        (offset[0] as f64 * factor).round() as i64,
        (offset[1] as f64 * factor).round() as i64,
    ]
}

/// The top-left corner of a widget pinned to `anchor` with an offset in 1080p
/// pixels. Shared with the GUI editor so the saved values and the preview
/// agree.
pub fn anchored_dst(
    monitor: (u32, u32),
    target: (i64, i64),
    anchor: ProjectorAnchor,
    offset: [i64; 2],
) -> [i64; 2] {
    let (screen_w, screen_h) = (monitor.0 as i64, monitor.1 as i64);
    let offset = scaled_offset(monitor.1, offset);
    match anchor {
        ProjectorAnchor::Center => [
            (screen_w - target.0) / 2 + offset[0],
            (screen_h - target.1) / 2 + offset[1],
        ],
        ProjectorAnchor::TopLeft => [offset[0], offset[1]],
        ProjectorAnchor::TopRight => [screen_w - target.0 - offset[0], offset[1]],
        ProjectorAnchor::BottomLeft => [offset[0], screen_h - target.1 - offset[1]],
        ProjectorAnchor::BottomRight => [
            screen_w - target.0 - offset[0],
            screen_h - target.1 - offset[1],
        ],
    }
}

pub(crate) fn free_regions(
    monitor: (u32, u32),
    reserved: Option<Rect>,
    layout: ProjectorLayout,
) -> Vec<Rect> {
    let (screen_w, screen_h) = (monitor.0 as i64, monitor.1 as i64);
    let Some(game) = reserved else {
        return vec![Rect::new(0, 0, screen_w, screen_h)];
    };
    let left = game.x.clamp(0, screen_w);
    let right = game.right().clamp(0, screen_w);
    let top = game.y.clamp(0, screen_h);
    let bottom = game.bottom().clamp(0, screen_h);
    // `auto` picks the side that matches the middle's shape: a middle that is
    // narrower than the monitor leaves room left and right, a flatter one
    // above and below.
    let layout = match layout {
        ProjectorLayout::Auto => {
            if game.w.max(0) * screen_h < game.h.max(0) * screen_w {
                ProjectorLayout::LeftRight
            } else {
                ProjectorLayout::AboveBelow
            }
        }
        layout => layout,
    };
    let mut regions = match layout {
        ProjectorLayout::LeftRight => vec![
            Rect::new(0, 0, left, screen_h),
            Rect::new(right, 0, screen_w - right, screen_h),
        ],
        // Above and below take the full width: nothing goes beside the game.
        ProjectorLayout::AboveBelow => vec![
            Rect::new(0, 0, screen_w, top),
            Rect::new(0, bottom, screen_w, screen_h - bottom),
        ],
        // `auto` never gets here; it is resolved above.
        ProjectorLayout::Auto => Vec::new(),
    };
    regions.retain(|region| region.w >= 32 && region.h >= 32);
    // Stable sort: equal areas keep left, right, top, bottom.
    regions.sort_by_key(|region| std::cmp::Reverse(region.area()));
    regions
}

/// The zoom of a stacked widget at the shared factor `k`. The pie is a flat
/// ellipse, so it is stretched 1:2 like Toolscreen's 0.76x1.5; text is drawn
/// 8x as in Toolscreen.
fn base_zoom(widget: Option<Builtin>, k: u32) -> [u32; 2] {
    match widget {
        Some(Builtin::Pie) => [k, 2 * k],
        Some(Builtin::ECounter | Builtin::CCounter | Builtin::PiePercent) => [8 * k, 8 * k],
        _ => [k, k],
    }
}

/// The zoom a stacked widget uses: its override, or the base zoom at `k`.
fn stack_zoom(spec: &WidgetSpec, k: u32) -> [u32; 2] {
    spec.zoom.unwrap_or_else(|| base_zoom(spec.builtin, k))
}

fn spec_stack_size(spec: &WidgetSpec, k: u32) -> (i64, i64) {
    spec.target(stack_zoom(spec, k))
}

/// The stack's row of a widget, top to bottom, like Toolscreen: E counter,
/// C counter, the pie with its percentages to the right, coordinates.
fn stack_row(widget: Option<Builtin>) -> u8 {
    match widget {
        Some(Builtin::ECounter) => 0,
        Some(Builtin::CCounter) => 1,
        Some(Builtin::Pie | Builtin::PiePercent) => 2,
        Some(Builtin::Coords) => 3,
        Some(Builtin::ChunkCoords) => 4,
        Some(Builtin::BlockCoords) => 5,
        Some(Builtin::Facing) => 6,
        _ => 3,
    }
}

/// Groups stacked widgets into rows; inside the pie row the pie comes first.
fn stack_rows(widgets: &[WidgetSpec], stack: &[usize]) -> Vec<Vec<usize>> {
    let mut sorted = stack.to_vec();
    sorted.sort_by_key(|index| {
        let builtin = widgets[*index].builtin;
        (stack_row(builtin), builtin == Some(Builtin::PiePercent))
    });
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for index in sorted {
        let row = stack_row(widgets[index].builtin);
        match rows.last_mut() {
            Some(last) if stack_row(widgets[last[0]].builtin) == row => last.push(index),
            _ => rows.push(vec![index]),
        }
    }
    rows
}

/// Width and height of one row at `k`: side by side with `gap`, the height of
/// the tallest.
fn row_size(widgets: &[WidgetSpec], row: &[usize], gap: i64, k: u32) -> (i64, i64) {
    let mut width = 0;
    let mut height = 0;
    for (position, index) in row.iter().enumerate() {
        let (w, h) = spec_stack_size(&widgets[*index], k);
        width += w + if position > 0 { gap } else { 0 };
        height = height.max(h);
    }
    (width, height)
}

/// The largest shared factor `k >= 1` at which the stacked widgets fit into
/// 80 % of the region's width and height, with the stack size at that `k`.
/// Widgets with an explicit zoom keep it; if all of them have one, only
/// `k = 1` is tried. `k` is capped at 2: `k = 1` already draws the F3 text 8x,
/// so 16x (112 px high at 1080p) is plenty; without the cap a lone counter
/// grows until it fills the strip and becomes unreadable as text.
/// The largest shared zoom factor of a stack, see [`stack_layout`].
const MAX_STACK_K: u32 = 2;

fn stack_layout(
    widgets: &[WidgetSpec],
    stack: &[usize],
    region: Rect,
    gap: i64,
) -> Option<(u32, (i64, i64))> {
    if stack.is_empty() {
        return None;
    }
    let rows = stack_rows(widgets, stack);
    let size = |k: u32| {
        let mut width = 0;
        let mut height = 0;
        for (position, row) in rows.iter().enumerate() {
            let (w, h) = row_size(widgets, row, gap, k);
            width = width.max(w);
            height += h + if position > 0 { gap } else { 0 };
        }
        (width, height)
    };
    // 80 % of the region, without floating point.
    let fits =
        |(width, height): (i64, i64)| width * 5 <= region.w * 4 && height * 5 <= region.h * 4;
    let grows = stack.iter().any(|index| widgets[*index].zoom.is_none());
    let mut best = None;
    for k in 1..=MAX_STACK_K {
        let candidate = size(k);
        if !fits(candidate) {
            break;
        }
        best = Some((k, candidate));
        if !grows {
            break;
        }
    }
    best
}

/// The pie and, if shown, its legend in `region`: the pie at the fractional
/// size that fills 80 % of the region (at most 2x, so a chart never gets
/// absurd), the legend at the largest integer zoom that fits. `None` when not
/// even a small pie fits, so the caller can keep the usual drop warning.
fn place_pie_group(
    widgets: &[WidgetSpec],
    pie: usize,
    percent: Option<usize>,
    region: Rect,
    gap: i64,
) -> Option<Vec<(usize, PlacedPane)>> {
    let spec = &widgets[pie];
    let size = if let Some([width, height]) = spec.size {
        [width.max(1) as i64, height.max(1) as i64]
    } else {
        let (source_w, source_h) = (spec.src.w.max(1) as f64, (spec.src.h * 2).max(1) as f64);
        let factor = (region.w as f64 * 0.8 / source_w)
            .min(region.h as f64 * 0.8 / source_h)
            .min(2.0);
        // Below half size the chart is unreadable; the caller drops it with a
        // warning instead.
        if factor < 0.5 {
            return None;
        }
        [
            (source_w * factor).round().max(1.0) as i64,
            (source_h * factor).round().max(1.0) as i64,
        ]
    };
    let legend = percent.and_then(|index| {
        stack_layout(widgets, &[index], region, gap)
            .map(|(k, (w, h))| (index, stack_zoom(&widgets[index], k), w, h))
    });
    let width = size[0] + legend.map_or(0, |(_, _, w, _)| gap + w);
    let height = size[1].max(legend.map_or(0, |(_, _, _, h)| h));
    let left = region.x + (region.w - width) / 2;
    let top = region.y + (region.h - height) / 2;
    let mut panes = vec![(
        pie,
        PlacedPane {
            name: spec.name.clone(),
            src: spec.src,
            dst: [left, top + (height - size[1]) / 2],
            scale: None,
            size: Some(size),
            cursor: spec.cursor,
            overlay: spec.overlay.clone(),
            overlay_width: spec.overlay_width,
            overlay_box_height: None,
        },
    )];
    if let Some((index, zoom, _w, h)) = legend {
        panes.push((
            index,
            stacked_pane(
                &widgets[index],
                [left + size[0] + gap, top + (height - h) / 2],
                zoom,
            ),
        ));
    }
    Some(panes)
}

/// Places the text widgets across a wide, flat region (above or below the
/// game): coordinates at the left edge, the E counter in the middle, the C
/// counter at the right edge, all on the edge that faces the game. The E
/// counter gets the largest zoom that still fits between the others. `None`
/// when the region is not flat, a widget is not one of the three, or nothing
/// fits, so the caller falls back to the usual stack.
fn place_spread(
    widgets: &[WidgetSpec],
    stack: &[usize],
    region: Rect,
    game: Option<Rect>,
    gap: i64,
) -> Option<Vec<(usize, PlacedPane)>> {
    if stack.is_empty() || region.w < region.h * 3 {
        return None;
    }
    if stack.iter().any(|index| {
        !matches!(
            widgets[*index].builtin,
            Some(Builtin::Coords | Builtin::ECounter | Builtin::CCounter)
        )
    }) {
        return None;
    }
    let find = |builtin: Builtin| {
        stack
            .iter()
            .copied()
            .find(|index| widgets[*index].builtin == Some(builtin))
    };
    // The edge of the region that touches the game.
    let above = game.is_some_and(|game| region.bottom() <= game.y);
    let below = game.is_some_and(|game| region.y >= game.bottom());
    // Keep a gap to the window: the text should sit near it, not touch it.
    let margin = gap;
    let top = |h: i64| {
        if above {
            region.bottom() - h - margin
        } else if below {
            region.y + margin
        } else {
            region.y + (region.h - h) / 2
        }
    };
    let size = |index: usize, k: u32| {
        let spec = &widgets[index];
        let zoom = stack_zoom(spec, k);
        (spec.target(zoom), zoom)
    };

    // The coordinates get 3x here, one step above their 2x stack zoom: a flat
    // strip has the room beside the E counter, the 768 px Boat Eye panel strip
    // does not.
    let left = find(Builtin::Coords).map(|index| {
        let spec = &widgets[index];
        let zoom = spec.zoom.unwrap_or([3, 3]);
        let (w, h) = spec.target(zoom);
        (index, [region.x + gap, top(h)], w, zoom)
    });
    let right = find(Builtin::CCounter).map(|index| {
        let ((w, h), zoom) = size(index, 1);
        (index, [region.right() - gap - w, top(h)], w, zoom)
    });
    let left_edge = left.map_or(i64::MIN, |(_, [x, _], w, _)| x + w + gap);
    let right_edge = right.map_or(i64::MAX, |(_, [x, _], _, _)| x - gap);
    let middle = find(Builtin::ECounter).and_then(|index| {
        [2, 1].into_iter().find_map(|k| {
            let ((w, h), zoom) = size(index, k);
            let x = region.x + (region.w - w) / 2;
            (x >= left_edge && x + w <= right_edge).then(|| (index, [x, top(h)], w, zoom))
        })
    });

    let mut panes = Vec::new();
    for (index, dst, _w, zoom) in left.into_iter().chain(right).chain(middle) {
        panes.push((index, stacked_pane(&widgets[index], dst, zoom)));
    }
    Some(panes)
}

fn stacked_pane(spec: &WidgetSpec, dst: [i64; 2], zoom: [u32; 2]) -> PlacedPane {
    let (scale, size) = spec.scale_or_size(zoom);
    PlacedPane {
        name: spec.name.clone(),
        src: spec.src,
        dst,
        scale,
        size,
        cursor: spec.cursor,
        overlay: spec.overlay.clone(),
        overlay_width: spec.overlay_width,
        overlay_box_height: None,
    }
}

/// Places the widgets on the projector. Deterministic and without I/O.
///
/// `game_rect` is the space the game window occupies (see `game_rect`); the
/// widgets share the free regions around it. Widgets with an explicit anchor
/// are placed exactly as configured and may overlap the automatic ones.
/// `layout` limits the free regions (see [`ProjectorLayout`]). The returned
/// warnings are meant for the log (once per mode switch).
pub fn place(
    mode: &str,
    monitor: (u32, u32),
    game: Option<Rect>,
    widgets: &[WidgetSpec],
    layout: ProjectorLayout,
) -> (Vec<PlacedPane>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut placed: Vec<Option<PlacedPane>> = vec![None; widgets.len()];

    // Explicit anchors first. EyeZoom with an anchor but no explicit zoom is
    // deferred: it keeps its computed panel size and is placed below once the
    // free regions are known.
    for (index, spec) in widgets.iter().enumerate() {
        if spec.builtin == Some(Builtin::EyeZoom) && spec.zoom.is_none() && spec.size.is_none() {
            continue;
        }
        let Some(anchor) = spec.anchor else {
            continue;
        };
        let zoom = spec.zoom.unwrap_or([1, 1]);
        let target = spec.target(zoom);
        let (scale, size) = spec.scale_or_size(zoom);
        placed[index] = Some(PlacedPane {
            name: spec.name.clone(),
            src: spec.src,
            dst: anchored_dst(monitor, target, anchor, spec.offset),
            scale,
            size,
            cursor: spec.cursor,
            overlay: spec.overlay.clone(),
            overlay_width: spec.overlay_width,
            overlay_box_height: spec
                .overlay
                .as_deref()
                .map(str::trim)
                .filter(|overlay| *overlay == "eyezoom")
                .map(|_| overlay_box_height(monitor.1)),
        });
    }

    let auto = |builtin: Builtin| {
        widgets
            .iter()
            .position(|spec| spec.builtin == Some(builtin) && spec.anchor.is_none())
    };
    let game_index = auto(Builtin::Game);
    // EyeZoom keeps its computed panel size in both the automatic and the
    // manually anchored case; only an explicit zoom takes it out of this block.
    let eye_index = widgets.iter().position(|spec| {
        spec.builtin == Some(Builtin::EyeZoom)
            && (spec.anchor.is_none() || (spec.zoom.is_none() && spec.size.is_none()))
    });
    let coords_index = auto(Builtin::Coords);
    let stacked: Vec<usize> = [
        Builtin::Pie,
        Builtin::PiePercent,
        Builtin::ECounter,
        Builtin::CCounter,
        Builtin::ChunkCoords,
        Builtin::BlockCoords,
        Builtin::Facing,
    ]
    .into_iter()
    .filter_map(auto)
    .chain(
        widgets
            .iter()
            .enumerate()
            .filter(|(_, spec)| spec.builtin.is_none() && spec.anchor.is_none())
            .map(|(index, _)| index),
    )
    .collect();

    // The game widget is centred 1:1 (or with its override zoom) and reserves
    // the space the free regions are computed around.
    let mut reserved = game;
    if let Some(index) = game_index {
        let spec = &widgets[index];
        let zoom = spec.zoom.unwrap_or([1, 1]);
        let target = spec.target(zoom);
        let (scale, size) = spec.scale_or_size(zoom);
        let dst = [
            (monitor.0 as i64 - target.0) / 2,
            (monitor.1 as i64 - target.1) / 2,
        ];
        let pane = PlacedPane {
            name: spec.name.clone(),
            src: spec.src,
            dst,
            scale,
            size,
            cursor: spec.cursor,
            overlay: spec.overlay.clone(),
            overlay_width: spec.overlay_width,
            overlay_box_height: None,
        };
        reserved = Some(pane.rect());
        placed[index] = Some(pane);
    } else if let Some(index) = widgets
        .iter()
        .position(|spec| spec.builtin == Some(Builtin::Game))
    {
        if let Some(pane) = &placed[index] {
            reserved = Some(pane.rect());
        }
    }

    let regions = free_regions(monitor, reserved, layout);

    // EyeZoom takes the largest region with Toolscreen's panel formula.
    let mut below_eye = None;
    if let Some(index) = eye_index {
        let spec = &widgets[index];
        if let Some(region) = regions.first().copied() {
            let panel = eyezoom_panel(region);
            let (dst, scale, size) = if spec.size.is_some() {
                let (scale, size) = spec.scale_or_size(spec.zoom.unwrap_or([1, 1]));
                ([panel.x, panel.y], scale, size)
            } else if let Some(zoom) = spec.zoom {
                ([panel.x, panel.y], Some(zoom), None)
            } else if let Some(anchor) = spec.anchor {
                (
                    anchored_dst(monitor, (panel.w, panel.h), anchor, spec.offset),
                    None,
                    Some([panel.w, panel.h]),
                )
            } else {
                ([panel.x, panel.y], None, Some([panel.w, panel.h]))
            };
            // The margin strip under the automatic panel takes the
            // coordinates; a manually positioned panel does not reserve it.
            below_eye = spec.anchor.is_none().then(|| {
                Rect::new(
                    region.x,
                    panel.bottom(),
                    region.w,
                    region.bottom() - panel.bottom(),
                )
            });
            placed[index] = Some(PlacedPane {
                name: spec.name.clone(),
                src: spec.src,
                dst,
                scale,
                size,
                cursor: spec.cursor,
                overlay: spec.overlay.clone(),
                overlay_width: spec.overlay_width,
                overlay_box_height: Some(overlay_box_height(monitor.1)),
            });
        } else {
            warnings.push(format!("eyeZoom does not fit in mode {mode}"));
        }
    }

    // Coordinates go under the EyeZoom panel; without it they join the stack.
    let mut stack = stacked;
    if let Some(index) = coords_index {
        match below_eye {
            Some(strip) => {
                let spec = &widgets[index];
                match stack_layout(widgets, &[index], strip, 0) {
                    Some((k, _)) => {
                        let zoom = stack_zoom(spec, k);
                        let (w, h) = spec.target(zoom);
                        placed[index] = Some(stacked_pane(
                            spec,
                            [strip.x + (strip.w - w) / 2, strip.y + (strip.h - h) / 2],
                            zoom,
                        ));
                    }
                    None => warnings.push(format!("{} does not fit in mode {mode}", spec.name)),
                }
            }
            None => stack.push(index),
        }
    }

    let gap = ((24.0 * monitor.1 as f64 / 1080.0).round() as i64).max(0);
    let eye_region = eye_index.and_then(|_| (!regions.is_empty()).then_some(0));
    // The stack (E and C counter, pie with percentages) takes the next region,
    // or without EyeZoom the largest one; on a tie right before left (Toolscreen
    // keeps these right of the game) and top before bottom.
    let stack_index = if eye_index.is_some() {
        (!regions.is_empty()).then(|| 1.min(regions.len() - 1))
    } else {
        let largest = regions
            .iter()
            .map(|region| region.area())
            .max()
            .unwrap_or(0);
        regions
            .iter()
            .enumerate()
            .filter(|(_, region)| region.area() == largest)
            .min_by_key(|(_, region)| (std::cmp::Reverse(region.x), region.y))
            .map(|(index, _)| index)
    };

    // The pie is drawn 2x its source height (338 px at 1080p) and does not fit
    // a flat strip next to the counter rows. If it does not fit as part of the
    // stack, it moves to another free region and is drawn at a fractional
    // size: a chart does not need square pixels, unlike the F3 text.
    if let Some(pie) = auto(Builtin::Pie) {
        if let Some(index) = stack_index {
            if stack_layout(widgets, &stack, regions[index], gap).is_none() {
                let free = (0..regions.len()).find(|candidate| {
                    Some(*candidate) != stack_index && Some(*candidate) != eye_region
                });
                let percent = auto(Builtin::PiePercent);
                if let Some(panes) =
                    free.and_then(|free| place_pie_group(widgets, pie, percent, regions[free], gap))
                {
                    for (index, pane) in panes {
                        placed[index] = Some(pane);
                    }
                    stack.retain(|index| *index != pie && Some(*index) != percent);
                }
            }
        }
    }

    // A wide, flat region has room beside the text: coordinates left, the E
    // counter in the middle, the C counter right, all on the game's edge.
    if let Some(region) = stack_index.map(|index| regions[index]) {
        if let Some(panes) = place_spread(widgets, &stack, region, reserved, gap) {
            for (index, pane) in panes {
                placed[index] = Some(pane);
            }
            stack.clear();
        }
    }

    if !stack.is_empty() {
        let Some(region) = stack_index.map(|index| regions[index]) else {
            for index in stack {
                warnings.push(format!(
                    "{} does not fit in mode {mode}",
                    widgets[index].name
                ));
            }
            return (placed.into_iter().flatten().collect(), warnings);
        };
        // Even 1x does not fit: drop the widgets that are too large on their
        // own, then the largest ones until the rest fits.
        if stack_layout(widgets, &stack, region, gap).is_none() {
            stack.retain(|index| {
                let fits = stack_layout(widgets, &[*index], region, gap).is_some();
                if !fits {
                    warnings.push(format!(
                        "{} does not fit in mode {mode}",
                        widgets[*index].name
                    ));
                }
                fits
            });
            while !stack.is_empty() && stack_layout(widgets, &stack, region, gap).is_none() {
                let largest = (0..stack.len())
                    .max_by_key(|position| {
                        let (w, h) = spec_stack_size(&widgets[stack[*position]], 1);
                        (w * h, std::cmp::Reverse(*position))
                    })
                    .unwrap_or(0);
                let dropped = stack.remove(largest);
                warnings.push(format!(
                    "{} does not fit in mode {mode}",
                    widgets[dropped].name
                ));
            }
        }
        if let Some((k, (width, height))) = stack_layout(widgets, &stack, region, gap) {
            // Rows are left-aligned in the centred stack; inside a row the
            // widgets are centred vertically.
            let left = region.x + (region.w - width) / 2;
            let mut y = region.y + (region.h - height) / 2;
            for row in stack_rows(widgets, &stack) {
                let (_, row_h) = row_size(widgets, &row, gap, k);
                let mut x = left;
                for index in row {
                    let spec = &widgets[index];
                    let zoom = stack_zoom(spec, k);
                    let (w, h) = spec.target(zoom);
                    placed[index] = Some(stacked_pane(spec, [x, y + (row_h - h) / 2], zoom));
                    x += w + gap;
                }
                y += row_h + gap;
            }
        }
    }

    let panes = placed.into_iter().flatten().collect();
    (panes, warnings)
}

/// The control file for placed panes. Panes that lie completely outside the
/// capture output are skipped; partly visible ones are clipped and keep their
/// alignment. The returned warnings are meant for the log (one per switch).
pub fn control(
    placed: &[PlacedPane],
    geometry: &Geometry,
    capture_output: &str,
    background: Option<&str>,
) -> (ControlFile, Vec<String>) {
    let mut panes = Vec::new();
    let mut warnings = Vec::new();
    for pane in placed {
        let name = pane.name.as_str();
        let source = pane.src;
        // Game pixels → capture pixels.
        let capture = Rect::new(
            source.x + geometry.origin.0,
            source.y + geometry.origin.1,
            source.w,
            source.h,
        );

        let target = match pane.size {
            Some(size) => (size[0], size[1]),
            None => pane
                .scale
                .map(|scale| (source.w * scale[0] as i64, source.h * scale[1] as i64))
                .unwrap_or((source.w, source.h)),
        };

        // Clip to the capture output; the visible part keeps its position.
        let left = capture.x.max(0);
        let top = capture.y.max(0);
        let right = capture.right().min(geometry.capture.0 as i64);
        let bottom = capture.bottom().min(geometry.capture.1 as i64);
        if right <= left || bottom <= top {
            warnings.push(format!(
                "projector pane {name:?}: outside the capture output {capture_output:?}, skipped \
                 (virtual output needed for parts of the window a monitor does not show)"
            ));
            continue;
        }

        // Non-integer targets (`size`, `"eyezoom"`) scale the clipped part
        // proportionally; the factors are whole numbers for `scale`.
        let fx = target.0 as f64 / source.w.max(1) as f64;
        let fy = target.1 as f64 / source.h.max(1) as f64;
        let dst = [
            (pane.dst[0] as f64 + (left - capture.x) as f64 * fx).round() as i32,
            (pane.dst[1] as f64 + (top - capture.y) as f64 * fy).round() as i32,
        ];
        let size = [
            ((right - left) as f64 * fx).round().max(1.0) as i32,
            ((bottom - top) as f64 * fy).round().max(1.0) as i32,
        ];
        if dst[0] < 0
            || dst[1] < 0
            || dst[0] as i64 + size[0] as i64 > geometry.projector.0 as i64
            || dst[1] as i64 + size[1] as i64 > geometry.projector.1 as i64
        {
            warnings.push(format!(
                "projector pane {name:?}: extends past the {}x{} projector window and is clipped",
                geometry.projector.0, geometry.projector.1
            ));
        }
        if left != capture.x
            || top != capture.y
            || right != capture.right()
            || bottom != capture.bottom()
        {
            warnings.push(format!(
                "projector pane {name:?}: clipped to the capture output {capture_output:?}"
            ));
        }

        let (scale_field, size_field) = if pane.size.is_some() {
            (None, Some([size[0] as u32, size[1] as u32]))
        } else {
            (pane.scale, None)
        };
        let overlay_is_eyezoom = pane.overlay.as_deref().map(str::trim) == Some("eyezoom");
        panes.push(ControlPane {
            name: pane.name.clone(),
            src: [
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            ],
            dst,
            scale: scale_field,
            size: size_field,
            cursor: pane.cursor,
            overlay: pane.overlay.clone(),
            overlay_width: pane.overlay_width,
            overlay_box_height: pane
                .overlay_box_height
                .or_else(|| overlay_is_eyezoom.then(|| overlay_box_height(geometry.projector.1))),
        });
    }
    (
        ControlFile {
            visible: true,
            capture: Some(capture_output.to_string()),
            capture_size: Some([geometry.capture.0, geometry.capture.1]),
            background: background
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string),
            panes,
        },
        warnings,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_PROJECTOR_WIDGETS, ModeProjector, ProjectorWidget};

    fn geometry(
        window: (u32, u32),
        capture: (u32, u32),
        origin: (i64, i64),
        projector: (u32, u32),
    ) -> Geometry {
        Geometry {
            window,
            capture,
            origin,
            projector,
        }
    }

    fn settings(json: &str) -> ModeProjector {
        serde_json::from_str(json).unwrap()
    }

    /// The effective scale without a forced Unicode font.
    fn scale(window_w: u32, window_h: u32, gui_scale: u32) -> u32 {
        effective_gui_scale(
            window_w,
            window_h,
            ClientOptions {
                gui_scale,
                force_unicode_font: false,
            },
        )
    }

    fn build_specs(
        settings: &ModeProjector,
        widget_names: &[&str],
        geometry: &Geometry,
        gui_scale: u32,
    ) -> Vec<WidgetSpec> {
        let mut setup = settings.clone();
        setup.widgets = widget_names
            .iter()
            .map(|name| {
                settings
                    .widgets
                    .iter()
                    .find(|widget| widget.name == *name)
                    .cloned()
                    .unwrap_or_else(|| ProjectorWidget {
                        name: (*name).to_string(),
                        ..ProjectorWidget::default()
                    })
            })
            .collect();
        widget_specs(&setup, geometry, gui_scale)
    }

    fn by_name<'a>(panes: &'a [PlacedPane], name: &str) -> &'a PlacedPane {
        panes
            .iter()
            .find(|pane| pane.name == name)
            .unwrap_or_else(|| panic!("missing pane {name}: {panes:?}"))
    }

    fn boat_eye_geometry(projector: (u32, u32)) -> Geometry {
        geometry((384, 16384), (384, 16384), (0, 0), projector)
    }

    #[test]
    fn builtin_widget_names_all_parse() {
        for name in BUILTIN_WIDGETS {
            assert!(Builtin::from_name(name).is_some(), "unknown builtin {name}");
        }
        for name in DEFAULT_PROJECTOR_WIDGETS {
            assert!(
                BUILTIN_WIDGETS.contains(&name),
                "default widget {name} is not built in"
            );
        }
    }

    #[test]
    fn sources_assume_gui_scale_one_on_the_boat_eye_window() {
        let sources = sources(384, 16384, scale(384, 16384, 0));
        assert_eq!(sources.eye_zoom, Rect::new(177, 7542, 30, 1300));
        assert_eq!(sources.e_counter, Rect::new(14, 38, 23, 7));
        assert_eq!(sources.pie, Rect::new(54, 15984, 319, 169));
    }

    #[test]
    fn sources_for_the_tall_window() {
        let sources = sources(350, 750, scale(350, 750, 3));
        assert_eq!(sources.eye_zoom, Rect::new(160, 0, 30, 750));
        assert_eq!(sources.e_counter, Rect::new(14, 38, 23, 7));
        assert_eq!(sources.pie, Rect::new(20, 350, 319, 169));
    }

    #[test]
    fn only_the_e_counter_scales_with_the_gui() {
        let full = sources(1920, 1080, scale(1920, 1080, 2));
        assert_eq!(full.e_counter, Rect::new(28, 76, 46, 14));
        assert_eq!(full.pie, Rect::new(1590, 680, 319, 169));
        assert_eq!(full.c_counter, Rect::new(28, 58, 94, 14));
        assert_eq!(full.coords, Rect::new(48, 182, 377, 17));
        assert_eq!(full.chunk_coords, Rect::new(71, 218, 171, 19));
        assert_eq!(full.block_coords, Rect::new(64, 200, 193, 18));
        assert_eq!(full.facing, Rect::new(74, 236, 456, 17));
        assert_eq!(full.pie_percent, Rect::new(1828, 860, 11, 31));
        let wide = sources(1920, 420, scale(1920, 420, 3));
        assert_eq!(wide.pie, Rect::new(1590, 20, 319, 169));
    }

    #[test]
    fn reference_region_builtins_map_to_expected_sources_at_gui_scales() {
        let cases = [
            ("coords", [72, 273, 566, 26], [24, 91, 189, 9]),
            ("chunkCoords", [106, 327, 256, 28], [35, 109, 85, 9]),
            ("blockCoords", [96, 300, 289, 27], [32, 100, 96, 9]),
            ("facing", [111, 354, 684, 26], [37, 118, 228, 9]),
        ];
        for (name, reference, scale_one) in cases {
            assert_eq!(default_reference(name), Some(reference));
            let mapping = RegionMapping::for_widget(name);
            assert_eq!(mapping, f3_gui_scale_mapping(), "{name}");
            for (scale, expected) in [
                (1, scale_one),
                (
                    2,
                    [
                        (reference[0] as f64 * 2.0 / 3.0).round() as i64,
                        (reference[1] as f64 * 2.0 / 3.0).round() as i64,
                        (reference[2] as f64 * 2.0 / 3.0).round() as i64,
                        (reference[3] as f64 * 2.0 / 3.0).round() as i64,
                    ],
                ),
                (3, reference),
            ] {
                let sources = sources(1920, 1080, scale);
                let actual = match name {
                    "coords" => sources.coords,
                    "chunkCoords" => sources.chunk_coords,
                    "blockCoords" => sources.block_coords,
                    "facing" => sources.facing,
                    _ => unreachable!(),
                };
                assert_eq!(actual.to_array(), expected, "{name} s{scale}");
                assert_eq!(
                    map_builtin(name, reference, (1920, 1080), scale),
                    expected,
                    "{name} s{scale} reference mapping"
                );
            }
        }
    }

    #[test]
    fn the_effective_gui_scale_is_clamped_by_the_window() {
        assert_eq!(scale(384, 16384, 0), 1);
        assert_eq!(scale(384, 16384, 4), 1);
        assert_eq!(scale(350, 750, 0), 1);
        assert_eq!(scale(1920, 1080, 3), 3);
        assert_eq!(scale(1920, 1080, 0), 4);
    }

    #[test]
    fn the_unicode_font_rounds_an_odd_scale_up() {
        let unicode = |gui_scale| ClientOptions {
            gui_scale,
            force_unicode_font: true,
        };
        // 3 becomes 4, 2 stays 2, and auto (4) stays 4.
        assert_eq!(effective_gui_scale(1920, 1080, unicode(3)), 4);
        assert_eq!(effective_gui_scale(1920, 1080, unicode(2)), 2);
        assert_eq!(effective_gui_scale(1920, 1080, unicode(0)), 4);
        // A scale the window clamps down to 1 is still odd, so it also doubles:
        // that is what 1.16.1 does with the Unicode font.
        assert_eq!(effective_gui_scale(350, 750, unicode(3)), 2);
    }

    #[test]
    fn the_auto_scale_is_the_window_maximum() {
        // Auto is `max(1, min(W/320, H/240))`, not a fixed 4.
        assert_eq!(scale(2560, 1440, 0), 6);
        assert_eq!(scale(3840, 2160, 0), 9);
        assert_eq!(scale(1920, 1080, 0), 4);
        assert_eq!(scale(350, 750, 0), 1);
        assert_eq!(scale(384, 16384, 0), 1);
        // A selected value still clamps down to what the window allows.
        assert_eq!(scale(1920, 1080, 6), 4);
        assert_eq!(scale(2560, 1440, 3), 3);
        // The Unicode bump happens after the clamp.
        let unicode = |gui_scale| ClientOptions {
            gui_scale,
            force_unicode_font: true,
        };
        assert_eq!(effective_gui_scale(3840, 2160, unicode(0)), 10);
    }

    fn reference() -> ReferenceFrame {
        ReferenceFrame {
            width: 1920,
            height: 1080,
            gui_scale: 3,
            band: [0, 0],
        }
    }

    /// The 1080p screenshot placed on the visible band of a Boat-Eye window,
    /// i.e. what the projector's `game` pane shows. The band offset comes from
    /// the same geometry the runtime uses.
    fn banded_reference(projector: (u32, u32)) -> ReferenceFrame {
        ReferenceFrame {
            band: band_offset(&boat_eye_geometry(projector)),
            ..reference()
        }
    }

    #[test]
    fn a_gui_selection_scales_with_the_gui_scale() {
        // E counter on the 1080p/s3 reference → GUI (14,38,23,7); independent
        // of the mode window size.
        let selection = [42, 114, 69, 21];
        for mode in [(384, 16384), (350, 750), (1920, 420)] {
            assert_eq!(
                reference_to_mode(selection, SourceAnchor::Scale, reference(), mode, 1),
                [14, 38, 23, 7],
                "mode {mode:?}"
            );
        }
        assert_eq!(
            reference_to_mode(selection, SourceAnchor::Scale, reference(), (1920, 1080), 2),
            [28, 76, 46, 14]
        );
    }

    #[test]
    fn a_right_bottom_selection_keeps_its_margins_and_size() {
        // Pie on the reference: margins 11 to the right, 231 to the bottom.
        let selection = [1590, 680, 319, 169];
        assert_eq!(
            reference_to_mode(
                selection,
                SourceAnchor::RightBottom,
                reference(),
                (384, 16384),
                1
            ),
            [54, 15984, 319, 169]
        );
        assert_eq!(
            reference_to_mode(
                selection,
                SourceAnchor::RightBottom,
                reference(),
                (350, 750),
                1
            ),
            [20, 350, 319, 169]
        );
        assert_eq!(
            reference_to_mode(
                selection,
                SourceAnchor::RightBottom,
                reference(),
                (1920, 420),
                1
            ),
            [1590, 20, 319, 169]
        );
    }

    #[test]
    fn a_centred_selection_is_recomputed_from_the_mode() {
        let eye = |mode, scale| {
            reference_to_mode(
                [0, 0, 1, 1],
                SourceAnchor::Centered,
                reference(),
                mode,
                scale,
            )
        };
        assert_eq!(eye((384, 16384), 1), [177, 7542, 30, 1300]);
        assert_eq!(eye((350, 750), 1), [160, 0, 30, 750]);
        assert_eq!(eye((1920, 420), 1), [945, 0, 30, 420]);
    }

    #[test]
    fn eye_zoom_rect_is_the_one_source_of_the_centred_strip() {
        let rect = |[x, y, w, h]: [i64; 4]| Rect::new(x, y, w, h);
        let reference_rect = eye_zoom_rect(reference().width, reference().height);
        for (w, h) in [(384, 16384), (350, 750), (1920, 420), (1920, 1080)] {
            let eye = eye_zoom_rect(w, h);
            assert_eq!(rect(eye), sources(w, h, 1).eye_zoom, "sources {w}x{h}");
            assert_eq!(
                reference_to_mode([0, 0, 1, 1], SourceAnchor::Centered, reference(), (w, h), 1),
                eye,
                "reference_to_mode {w}x{h}"
            );
            assert_eq!(
                mode_to_reference(eye, SourceAnchor::Centered, reference(), (w, h), 1),
                reference_rect,
                "mode_to_reference {w}x{h}"
            );
        }
    }

    #[test]
    fn a_fixed_selection_of_the_whole_window_keeps_its_pixels() {
        // No band offset: this is the synthetic session reference, whose
        // coordinates already are full framebuffer pixels.
        assert_eq!(
            reference_to_mode(
                [42, 114, 69, 21],
                SourceAnchor::Fixed,
                reference(),
                (384, 16384),
                2
            ),
            [42, 114, 69, 21]
        );
    }

    #[test]
    fn a_band_reference_selection_moves_into_the_visible_band() {
        // A 1920x1080 screenshot of the visible Boat-Eye content sits at the
        // centred band, offset 7652 px down from the tall framebuffer top. The
        // selected feature must land there, not at the framebuffer top.
        let reference = banded_reference((1920, 1080));
        assert_eq!(reference.band, [0, 7652]);
        let selection = [42, 114, 69, 21];
        let mode = reference_to_mode(selection, SourceAnchor::Fixed, reference, (384, 16384), 2);
        assert_eq!(mode, [42, 7766, 69, 21]);
        // The feature lies inside the visible band (y 7652..8732).
        assert!(mode[1] >= 7652 && mode[1] + mode[3] <= 8732, "{mode:?}");
    }

    #[test]
    fn a_band_reference_selection_round_trips() {
        let reference = banded_reference((1920, 1080));
        for selection in [[42, 114, 69, 21], [0, 0, 1, 1], [960, 540, 200, 200]] {
            let mode_rect =
                reference_to_mode(selection, SourceAnchor::Fixed, reference, (384, 16384), 1);
            assert_eq!(
                mode_to_reference(mode_rect, SourceAnchor::Fixed, reference, (384, 16384), 1),
                selection,
                "selection {selection:?}"
            );
        }
    }

    #[test]
    fn a_whole_window_reference_is_the_identity_in_both_directions() {
        // 1080p reference -> 1080p mode: band offset is zero, so the mapping is
        // the identity for every anchor that uses the band.
        let reference = ReferenceFrame {
            band: band_offset(&geometry((1920, 1080), (1920, 1080), (0, 0), (1920, 1080))),
            ..reference()
        };
        assert_eq!(reference.band, [0, 0]);
        let selection = [42, 114, 69, 21];
        let mapped = reference_to_mode(selection, SourceAnchor::Fixed, reference, (1920, 1080), 3);
        assert_eq!(mapped, selection);
        assert_eq!(
            mode_to_reference(mapped, SourceAnchor::Fixed, reference, (1920, 1080), 3),
            selection
        );
    }

    #[test]
    fn a_wide_band_reference_also_shifts_horizontally() {
        // A 3840 px window on a 1920 px projector shows a centred 1920 px band,
        // so a band screenshot starts 960 px in.
        let wide = geometry((3840, 1080), (3840, 1080), (0, 0), (1920, 1080));
        assert_eq!(band_offset(&wide), [960, 0]);
        let reference = ReferenceFrame {
            band: band_offset(&wide),
            ..reference()
        };
        assert_eq!(
            reference_to_mode(
                [100, 10, 40, 40],
                SourceAnchor::Fixed,
                reference,
                (3840, 1080),
                1
            ),
            [1060, 10, 40, 40]
        );
    }

    #[test]
    fn a_narrow_mode_can_push_a_right_bottom_selection_negative() {
        let rect = reference_to_mode(
            [1590, 680, 319, 169],
            SourceAnchor::RightBottom,
            reference(),
            (300, 750),
            1,
        );
        assert!(rect[0] < 0, "{rect:?}");
        let clipped = clip_to_mode((300, 750), rect);
        assert!(
            clipped[0] >= 0 && clipped[0] + clipped[2] <= 300,
            "{clipped:?}"
        );
    }

    #[test]
    fn the_display_mapping_round_trips_the_modes() {
        // The inverse is only for drawing the computed rects on the reference.
        let selection = [42, 114, 69, 21];
        for mode in [(384, 16384), (350, 750), (1920, 420)] {
            let mode_rect = reference_to_mode(selection, SourceAnchor::Scale, reference(), mode, 1);
            assert_eq!(
                mode_to_reference(mode_rect, SourceAnchor::Scale, reference(), mode, 1),
                selection,
                "mode {mode:?}"
            );
        }
        let pie = [1590, 680, 319, 169];
        let mode_rect =
            reference_to_mode(pie, SourceAnchor::RightBottom, reference(), (350, 750), 1);
        assert_eq!(
            mode_to_reference(
                mode_rect,
                SourceAnchor::RightBottom,
                reference(),
                (350, 750),
                1
            ),
            pie
        );

        // Non-integer scale (reference s3 → mode s2, factor 2/3): the forward
        // mapping rounds to whole pixels, so the inverse, which is only used to
        // draw the computed rects on the reference, is approximate rather than
        // an exact round-trip.
        let scaled = reference_to_mode(
            [43, 115, 70, 22],
            SourceAnchor::Scale,
            reference(),
            (1920, 1080),
            2,
        );
        assert_eq!(scaled, [29, 77, 47, 15]);
        let back = mode_to_reference(scaled, SourceAnchor::Scale, reference(), (1920, 1080), 2);
        assert_eq!(back, [44, 116, 71, 23]);
    }

    #[test]
    fn reserved_game_rect_is_the_single_reserve_policy() {
        // Virtual mode with the game widget: the band, centred on the projector.
        let boat_eye = boat_eye_geometry((1920, 1080));
        assert_eq!(
            reserved_game_rect(&boat_eye, true, true, false),
            Some(Rect::new(768, 0, 384, 1080))
        );
        // The first branch ignores projector_on_game_monitor, so a virtual mode
        // that shows the game reserves the band even when the projector is
        // reported on the game monitor.
        assert_eq!(
            reserved_game_rect(&boat_eye, true, true, true),
            Some(Rect::new(768, 0, 384, 1080))
        );
        // A virtual mode reserves nothing without the game widget, even when
        // the projector is reported on the game monitor.
        assert_eq!(reserved_game_rect(&boat_eye, true, false, false), None);
        assert_eq!(reserved_game_rect(&boat_eye, true, false, true), None);

        // Projector on the game's monitor: the real window rect.
        let tall = geometry((350, 750), (1920, 1080), (785, 165), (1920, 1080));
        assert_eq!(
            reserved_game_rect(&tall, false, true, true),
            Some(Rect::new(785, 165, 350, 750))
        );
        // The game widget does not matter there; the window always reserves.
        assert_eq!(
            reserved_game_rect(&tall, false, false, true),
            Some(Rect::new(785, 165, 350, 750))
        );

        // Free: neither virtual nor on the game monitor, the whole monitor is free.
        assert_eq!(reserved_game_rect(&tall, false, true, false), None);
        assert_eq!(reserved_game_rect(&tall, false, false, false), None);
    }

    #[test]
    fn a_missing_options_file_means_auto_scale() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            read_client_options(Some(root.path())),
            ClientOptions::default()
        );
        assert_eq!(read_client_options(None), ClientOptions::default());

        std::fs::write(root.path().join("options.txt"), "fov:70\nguiScale:3\n").unwrap();
        assert_eq!(
            read_client_options(Some(root.path())),
            ClientOptions {
                gui_scale: 3,
                force_unicode_font: false
            }
        );
        std::fs::write(
            root.path().join("options.txt"),
            "guiScale:0\nforceUnicodeFont:true\n",
        )
        .unwrap();
        assert_eq!(
            read_client_options(Some(root.path())),
            ClientOptions {
                gui_scale: 0,
                force_unicode_font: true
            }
        );
    }

    #[test]
    fn an_override_source_replaces_the_computed_rect() {
        let settings = settings(r#"{"widgets": [{"name": "eCounter", "src": [20, 40, 30, 8]}]}"#);
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["eCounter"], &geometry, 1);
        assert_eq!(specs[0].src, Rect::new(20, 40, 30, 8));
        // The pie keeps its computed rect.
        let specs = build_specs(&settings, &["pie"], &geometry, 1);
        assert_eq!(specs[0].src, Rect::new(54, 15984, 319, 169));
    }

    #[test]
    fn boat_eye_default_layout_on_1080p() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &DEFAULT_PROJECTOR_WIDGETS, &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), 5);

        let game = by_name(&panes, "game");
        assert_eq!(game.src, Rect::new(0, 7652, 384, 1080));
        assert_eq!(game.dst, [768, 0]);
        assert_eq!(game.scale, Some([1, 1]));

        let eye = by_name(&panes, "eyeZoom");
        assert_eq!(eye.src, Rect::new(177, 7542, 30, 1300));
        assert_eq!(eye.dst, [76, 135]);
        assert_eq!(eye.size, Some([616, 810]));
        assert_eq!(eye.overlay.as_deref(), Some("eyezoom"));
        assert_eq!(eye.overlay_box_height, Some(50));

        let pie = by_name(&panes, "pie");
        assert_eq!(pie.src, Rect::new(54, 15984, 319, 169));
        assert_eq!(pie.scale, Some([1, 2]));
        // Like Toolscreen: E counter on top, the pie below with the
        // percentages to its right, the stack centred right of the band.
        assert_eq!(pie.rect(), Rect::new(1320, 411, 319, 338));

        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.src, Rect::new(292, 16164, 11, 31));
        assert_eq!(percent.scale, Some([8, 8]));
        assert_eq!(percent.rect(), Rect::new(1663, 456, 88, 248));

        let e = by_name(&panes, "eCounter");
        assert_eq!(e.src, Rect::new(14, 38, 23, 7));
        assert_eq!(e.scale, Some([8, 8]));
        assert_eq!(e.rect(), Rect::new(1320, 331, 184, 56));
    }

    #[test]
    fn all_widgets_on_1080p_put_the_coordinates_under_the_eye_zoom() {
        let settings = settings(
            r#"{"widgets": [
                {"name": "game"}, {"name": "eyeZoom"}, {"name": "pie"},
                {"name": "piePercent"}, {"name": "eCounter"},
                {"name": "cCounter"}, {"name": "coords"}
            ]}"#,
        );
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &widget_specs(&settings, &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), 7);

        // The strip under the 616x810 panel is (0, 945, 768, 135).
        let coords = by_name(&panes, "coords");
        assert_eq!(coords.src, Rect::new(24, 91, 189, 9));
        assert_eq!(coords.scale, Some([2, 2]));
        assert_eq!(coords.rect(), Rect::new(195, 1003, 378, 18));

        // Rows E, C, pie + percentages: 498 px high, 431 px wide.
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(1320, 291, 184, 56)
        );
        assert_eq!(
            by_name(&panes, "pie").rect(),
            Rect::new(1320, 451, 319, 338)
        );
        assert_eq!(
            by_name(&panes, "piePercent").rect(),
            Rect::new(1663, 496, 88, 248)
        );
        let c = by_name(&panes, "cCounter");
        assert_eq!(c.src, Rect::new(14, 29, 47, 7));
        assert_eq!(c.rect(), Rect::new(1320, 371, 376, 56));
    }

    #[test]
    fn new_reference_builtins_are_placed_in_the_legacy_layout() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let names = [
            "game",
            "eyeZoom",
            "coords",
            "chunkCoords",
            "blockCoords",
            "facing",
        ];
        let specs = build_specs(&settings, &names, &geometry, 1);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), names.len());
        assert_eq!(
            by_name(&panes, "coords").rect(),
            Rect::new(195, 1003, 378, 18)
        );
        assert_eq!(
            by_name(&panes, "chunkCoords").src,
            Rect::new(35, 109, 85, 9)
        );
        assert_eq!(
            by_name(&panes, "blockCoords").src,
            Rect::new(32, 100, 96, 9)
        );
        assert_eq!(by_name(&panes, "facing").src, Rect::new(37, 118, 228, 9));
        let chunk = by_name(&panes, "chunkCoords").dst();
        let block = by_name(&panes, "blockCoords").dst();
        let facing = by_name(&panes, "facing").dst();
        assert!(chunk[1] < block[1] && block[1] < facing[1]);

        let (stacked, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &names[1..], &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(stacked.len(), names.len() - 1);
        for name in &names[2..] {
            by_name(&stacked, name);
        }
    }

    #[test]
    fn without_the_eye_zoom_the_coordinates_join_the_stack() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &["game", "eCounter", "coords"], &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let e = by_name(&panes, "eCounter");
        let coords = by_name(&panes, "coords");
        assert_eq!(e.dst[0], coords.dst[0]);
        assert!(coords.dst[1] > e.dst[1], "coordinates below the E counter");
    }

    #[test]
    fn boat_eye_default_layout_on_1440p() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((2560, 1440));
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &DEFAULT_PROJECTOR_WIDGETS, &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(by_name(&panes, "game").dst, [1088, 0]);
        let eye = by_name(&panes, "eyeZoom");
        assert_eq!(eye.dst, [108, 180]);
        assert_eq!(eye.size, Some([872, 1080]));
        assert_eq!(eye.overlay_box_height, Some(67));

        let pie = by_name(&panes, "pie");
        assert_eq!(pie.scale, Some([2, 4]));
        assert_eq!(pie.rect(), Rect::new(1593, 454, 638, 676));
        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.rect(), Rect::new(2263, 544, 176, 496));
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.scale, Some([16, 16]));
        assert_eq!(e.rect(), Rect::new(1593, 310, 368, 112));
    }

    #[test]
    fn tall_with_pie_and_e_counter_right_of_the_window() {
        let settings = ModeProjector::default();
        let geometry = geometry((350, 750), (1920, 1080), (785, 165), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        let (panes, warnings) = place(
            "tall",
            geometry.projector,
            game,
            &build_specs(&settings, &["eCounter", "pie", "piePercent"], &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), 3);
        // Left and right of the 350 px window are equal: the right one wins.
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.scale, Some([8, 8]));
        assert_eq!(e.rect(), Rect::new(1312, 331, 184, 56));
        let pie = by_name(&panes, "pie");
        assert_eq!(pie.scale, Some([1, 2]));
        assert_eq!(pie.rect(), Rect::new(1312, 411, 319, 338));
        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.rect(), Rect::new(1655, 456, 88, 248));
    }

    #[test]
    fn the_layout_limits_where_the_widgets_go() {
        let settings = ModeProjector::default();
        let geometry = geometry((350, 750), (1920, 1080), (785, 180), (1920, 1080));
        let specs = build_specs(&settings, &["eCounter", "pie", "piePercent"], &geometry, 1);
        let tall = game_rect(&geometry, false, true);

        // Left and right: the same as auto for a tall window.
        let (panes, warnings) = place(
            "tall",
            (1920, 1080),
            tall,
            &specs,
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(1312, 331, 184, 56)
        );

        // Above and below: only 180 and 150 px high strips; the pie would be
        // smaller than half its size there, so it is dropped.
        let (panes, warnings) = place(
            "tall",
            (1920, 1080),
            tall,
            &specs,
            ProjectorLayout::AboveBelow,
        );
        assert!(
            warnings.contains(&"pie does not fit in mode tall".to_string()),
            "{warnings:?}"
        );
        assert!(panes.iter().all(|pane| pane.name != "pie"));
        let e = by_name(&panes, "eCounter");
        assert!(e.rect().bottom() <= 180, "{:?}", e.rect());

        // Auto: a tall middle is narrower than the monitor, so the same regions
        // as left and right.
        let (auto, _) = place("tall", (1920, 1080), tall, &specs, ProjectorLayout::Auto);
        let (left_right, _) = place(
            "tall",
            (1920, 1080),
            tall,
            &specs,
            ProjectorLayout::LeftRight,
        );
        assert_eq!(auto, left_right);

        // No middle: the game is not on this monitor and there is no band, so
        // the whole monitor is free and the stack is centred at twice the size.
        let (panes, warnings) = place("tall", (1920, 1080), None, &specs, ProjectorLayout::Auto);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(541, 134, 368, 112)
        );
        assert_eq!(by_name(&panes, "pie").rect(), Rect::new(541, 270, 638, 676));
    }

    #[test]
    fn auto_picks_the_side_from_the_middle() {
        let settings = ModeProjector::default();
        // Boat Eye: the 384 px band is narrower than the 1920 px monitor, so
        // the widgets go left and right of it.
        let eye = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &DEFAULT_PROJECTOR_WIDGETS, &eye, 1);
        let band = game_rect(&eye, true, false);
        let (auto, _) = place(
            "boat-eye",
            eye.projector,
            band,
            &specs,
            ProjectorLayout::Auto,
        );
        let (left_right, _) = place(
            "boat-eye",
            eye.projector,
            band,
            &specs,
            ProjectorLayout::LeftRight,
        );
        assert_eq!(auto, left_right);
        assert_eq!(by_name(&auto, "game").dst, [768, 0]);

        // A planar window is flatter than the monitor, so above and below.
        let wide = geometry((1920, 420), (1920, 1080), (0, 330), (1920, 1080));
        let specs = build_specs(&settings, &["eCounter", "pie"], &wide, 1);
        let game = game_rect(&wide, false, true);
        let (auto, _) = place("wide", wide.projector, game, &specs, ProjectorLayout::Auto);
        let (above_below, _) = place(
            "wide",
            wide.projector,
            game,
            &specs,
            ProjectorLayout::AboveBelow,
        );
        assert_eq!(auto, above_below);
        // The pie no longer fits beside the counter and gets the other strip
        // at a fractional size instead of being dropped.
        assert!(by_name(&auto, "pie").size.is_some());
    }

    #[test]
    fn a_wide_window_puts_the_pie_below_and_the_counter_on_the_game_edge() {
        let settings = ModeProjector::default();
        let geometry = geometry((1920, 420), (1920, 1080), (0, 330), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        let (panes, warnings) = place(
            "wide",
            geometry.projector,
            game,
            &build_specs(&settings, &["pie", "eCounter"], &geometry, 1),
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), 2);
        // The counter sits on the window's edge, centred, at 2x.
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.rect(), Rect::new(776, 194, 368, 112));
        // The pie is 338 px high at 1:1 and does not fit the 330 px strip with
        // the counters, so it moves to the other one at a fractional size.
        let pie = by_name(&panes, "pie");
        assert_eq!(pie.size, Some([249, 264]));
        assert_eq!(pie.rect(), Rect::new(835, 783, 249, 264));
    }

    #[test]
    fn a_wide_window_spreads_the_text_on_the_game_edge() {
        let settings = ModeProjector::default();
        let geometry = geometry((1920, 420), (1920, 1080), (0, 330), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        let specs = build_specs(&settings, &["eCounter", "cCounter", "coords"], &geometry, 1);
        let (panes, warnings) = place(
            "wide",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        // Above the window: coordinates left, E in the middle (2x), C right,
        // all a gap above the window's top edge.
        assert_eq!(
            by_name(&panes, "coords").rect(),
            Rect::new(24, 279, 567, 27)
        );
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(776, 194, 368, 112)
        );
        assert_eq!(
            by_name(&panes, "cCounter").rect(),
            Rect::new(1520, 250, 376, 56)
        );
    }

    #[test]
    fn anchors_and_custom_widgets_are_placed_exactly() {
        let settings = settings(
            r#"{
              "widgets": [
                {"name": "pie", "anchor": "center", "offset": [360, 0], "zoom": [1, 2]},
                {"name": "clock", "anchor": "topLeft", "offset": [10, 10], "zoom": [4, 4]}
              ],
              "custom": [
                {"name": "clock", "src": [0, 0, 50, 20], "anchor": "topLeft",
                 "offset": [10, 10], "zoom": [4, 4]}
              ]
            }"#,
        );
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["pie", "clock"], &geometry, 1);
        let (panes, warnings) = place(
            "boat-eye",
            (1920, 1080),
            None,
            &specs,
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let pie = by_name(&panes, "pie");
        // 319x338, centred + (360, 0).
        assert_eq!(pie.rect(), Rect::new(1160, 371, 319, 338));
        let clock = by_name(&panes, "clock");
        assert_eq!(clock.rect(), Rect::new(10, 10, 200, 80));
        assert_eq!(clock.scale, Some([4, 4]));
    }

    #[test]
    fn an_unanchored_custom_widget_joins_the_automatic_layout() {
        let settings = settings(
            r#"{
              "widgets": [
                {"name": "eyeZoom"},
                {"name": "clock"}
              ],
              "custom": [
                {"name": "clock", "src": [0, 0, 50, 20], "anchor": "center"}
              ]
            }"#,
        );
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["eyeZoom", "clock"], &geometry, 1);
        let clock_spec = specs
            .iter()
            .find(|spec| spec.name() == "clock")
            .expect("clock spec");
        assert_eq!(clock_spec.anchor, None);
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let clock = by_name(&panes, "clock");
        // The automatic stack takes the right-hand region, not the monitor
        // centre the custom definition's anchor names.
        assert_eq!(clock.rect(), Rect::new(1486, 520, 100, 40));
    }

    #[test]
    fn offsets_scale_with_the_monitor_but_zoom_does_not() {
        let settings = settings(
            r#"{
              "widgets": [
                {"name": "clock", "anchor": "bottomRight", "offset": [10, 5], "zoom": [4, 4]}
              ],
              "custom": [
                {"name": "clock", "src": [0, 0, 50, 20], "anchor": "bottomRight",
                 "offset": [10, 5], "zoom": [4, 4]}
              ]
            }"#,
        );
        let geometry = boat_eye_geometry((2560, 1440));
        let specs = build_specs(&settings, &["clock"], &geometry, 1);
        let (panes, _) = place(
            "boat-eye",
            (2560, 1440),
            None,
            &specs,
            ProjectorLayout::Auto,
        );
        let clock = by_name(&panes, "clock");
        // offset (13, 7), target 200x80.
        assert_eq!(clock.rect(), Rect::new(2347, 1353, 200, 80));
    }

    #[test]
    fn an_override_zoom_without_anchor_keeps_the_automatic_place() {
        let settings = settings(r#"{"widgets": [{"name": "pie", "zoom": [1, 3]}]}"#);
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &["eyeZoom", "pie"], &geometry, 1),
            ProjectorLayout::Auto,
        );
        let pie = by_name(&panes, "pie");
        // The automatic stack place stays; the override changes width/height.
        assert_eq!(pie.dst, [1376, 286]);
        assert_eq!(pie.scale, Some([1, 3]));
        assert_eq!(pie.rect(), Rect::new(1376, 286, 319, 507));
    }

    #[test]
    fn an_explicit_size_overrides_the_integer_zoom() {
        let settings =
            settings(r#"{"widgets": [{"name": "pie", "zoom": [1, 2], "size": [400, 300]}]}"#);
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &["eyeZoom", "pie"], &geometry, 1),
            ProjectorLayout::Auto,
        );
        let pie = by_name(&panes, "pie");
        // The explicit size wins over the integer zoom and is emitted as a
        // fractional `size` pane, not a `scale`.
        assert_eq!(pie.target_size(), [400, 300]);
        assert_eq!(pie.size, Some([400, 300]));
        assert_eq!(pie.scale, None);
    }

    #[test]
    fn a_centred_source_and_eyezoom_destination_are_kept() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["eyeZoom"], &geometry, 1);
        assert_eq!(specs[0].src, Rect::new(177, 7542, 30, 1300));
        let game = game_rect(&geometry, true, false);
        let (placed, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let (control, warnings) = control(&placed, &geometry, "HEADLESS-1", None);
        assert!(warnings.is_empty(), "{warnings:?}");
        let eye = &control.panes[0];
        assert_eq!(eye.src, [177, 7542, 30, 1300]);
        assert_eq!(eye.dst, [76, 135]);
        assert_eq!(eye.size, Some([616, 810]));
        assert_eq!(eye.scale, None);
        assert_eq!(eye.overlay.as_deref(), Some("eyezoom"));
        assert_eq!(eye.overlay_box_height, Some(50));
    }

    #[test]
    fn an_anchored_eye_zoom_moves_the_computed_panel() {
        // An explicit anchor/offset moves the computed 616x810 panel instead
        // of shrinking EyeZoom to its raw 30x1300 source strip.
        let settings = settings(
            r#"{"widgets": [{"name": "eyeZoom", "anchor": "bottomLeft", "offset": [0, 182]}]}"#,
        );
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["eyeZoom"], &geometry, 1);
        assert_eq!(specs[0].anchor, Some(ProjectorAnchor::BottomLeft));
        let game = game_rect(&geometry, true, false);
        let (placed, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let eye = by_name(&placed, "eyeZoom");
        // 616x810, pinned to the bottom-left corner with an offset of 182.
        assert_eq!(eye.dst, [0, 88]);
        assert_eq!(eye.size, Some([616, 810]));
        assert_eq!(eye.target_size(), [616, 810]);
        assert_eq!(eye.scale, None);
    }

    #[test]
    fn an_explicit_eye_zoom_override_keeps_its_anchored_placement() {
        let settings = settings(
            r#"{"widgets": [{"name": "eyeZoom", "anchor": "bottomLeft", "offset": [0, 182], "zoom": [2, 2]}]}"#,
        );
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["eyeZoom"], &geometry, 1);
        assert_eq!(specs[0].anchor, Some(ProjectorAnchor::BottomLeft));
        let game = game_rect(&geometry, true, false);
        let (placed, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let eye = by_name(&placed, "eyeZoom");
        // src 30x1300 at 2x2, anchored bottom-left with offset [0, 182].
        assert_eq!(eye.target_size(), [60, 2600]);
        assert_eq!(eye.scale, Some([2, 2]));
    }

    #[test]
    fn panes_are_clipped_to_the_capture_output() {
        let settings = ModeProjector::default();
        let geometry = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let specs = build_specs(&settings, &["game", "eyeZoom"], &geometry, 1);
        let game = game_rect(&geometry, false, true);
        let (placed, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let (control, warnings) = control(&placed, &geometry, "DP-9", None);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("clipped to the capture")),
            "{warnings:?}"
        );
        let game = control
            .panes
            .iter()
            .find(|pane| pane.name == "game")
            .unwrap();
        assert_eq!(game.src, [768, 0, 384, 1080]);
        assert_eq!(game.dst, [768, 0]);
        let eye = control
            .panes
            .iter()
            .find(|pane| pane.name == "eyeZoom")
            .unwrap();
        // The strip starts 110 px above the monitor; the visible part stays
        // proportional inside the 616x810 panel.
        assert_eq!(eye.src, [945, 0, 30, 1080]);
        assert_eq!(eye.dst, [76, 204]);
        assert_eq!(eye.size, Some([616, 673]));
    }

    #[test]
    fn panes_outside_the_capture_output_are_skipped() {
        let geometry = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let placed = vec![PlacedPane {
            name: "e".into(),
            src: Rect::new(0, 0, 384, 100),
            dst: [0, 0],
            scale: Some([1, 1]),
            size: None,
            cursor: false,
            overlay: None,
            overlay_width: None,
            overlay_box_height: None,
        }];
        let (control, warnings) = control(&placed, &geometry, "DP-9", None);
        assert!(control.panes.is_empty());
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("\"e\"") && w.contains("skipped")),
            "{warnings:?}"
        );
    }

    #[test]
    fn the_control_file_carries_an_optional_background() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &["game"], &geometry, 1);
        let game = game_rect(&geometry, true, false);
        let (placed, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );

        let (file, _) = control(
            &placed,
            &geometry,
            "HEADLESS-1",
            Some("/home/player/pictures/projector.png"),
        );
        let json = file.to_json();
        assert!(
            json.contains("\"background\":\"/home/player/pictures/projector.png\""),
            "{json}"
        );
        let back: ControlFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, file);

        let (file, _) = control(&placed, &geometry, "HEADLESS-1", None);
        let json = file.to_json();
        assert!(!json.contains("background"), "{json}");
        let back: ControlFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, file);

        // Older files without the field still load.
        let old: ControlFile =
            serde_json::from_str(r#"{"visible":true,"capture":"DP-9","panes":[]}"#).unwrap();
        assert_eq!(old.background, None);
        // A blank path is treated as no background.
        let (blank, _) = control(&placed, &geometry, "HEADLESS-1", Some("   "));
        assert_eq!(blank.background, None);
    }

    #[test]
    fn the_hidden_state_serializes_without_capture() {
        let json = ControlFile::hidden().to_json();
        assert_eq!(json, r#"{"visible":false,"panes":[]}"#);
    }

    #[test]
    fn the_control_file_round_trips_into_the_viewer_schema() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let specs = build_specs(&settings, &DEFAULT_PROJECTOR_WIDGETS, &geometry, 1);
        let game = game_rect(&geometry, true, false);
        let (placed, _) = place(
            "boat-eye",
            geometry.projector,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let (control, _) = control(&placed, &geometry, "HEADLESS-1", None);
        let json = control.to_json();
        assert!(!json.contains("\"cursor\":false"), "{json}");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["captureSize"], serde_json::json!([384, 16384]));
        assert_eq!(value["panes"][0]["scale"], serde_json::json!([1, 1]));
        assert_eq!(value["panes"][1]["size"], serde_json::json!([616, 810]));
    }

    #[test]
    fn a_mode_setup_and_a_custom_widget_parse() {
        let raw = r#"{
          "widgets": [{"name": "game"}, {"name": "eyeZoom"}],
          "custom": [
            {"name": "clock", "src": [0, 0, 50, 20], "anchor": "topLeft",
             "offset": [10, 10], "zoom": [4, 4]}
          ]
        }"#;
        let setup: ModeProjector = serde_json::from_str(raw).unwrap();
        assert_eq!(setup.widget_names(), ["game", "eyeZoom"]);
        assert_eq!(setup.custom.len(), 1);
        assert_eq!(setup.custom[0].name, "clock");
    }

    // --- Canonical reference mapping (docs/projector-reference-mapping.md) ---

    fn normal_geometry(mode: (u32, u32)) -> Geometry {
        geometry(mode, mode, (0, 0), (1920, 1080))
    }

    fn map_builtin(name: &str, selection: [i64; 4], mode: (u32, u32), scale: u32) -> [i64; 4] {
        let reference = ReferenceFrame::canonical(&normal_geometry(mode));
        map_reference_region(
            selection,
            RegionMapping::for_widget(name),
            reference,
            &normal_geometry(mode),
            scale,
        )
        .rect
    }

    #[test]
    fn the_reference_mapping_drifts_against_sources_for_every_builtin() {
        let reference_sources = sources(1920, 1080, 3);
        for name in BUILTIN_WIDGETS {
            let expected = match name {
                "eCounter" => Some(reference_sources.e_counter.to_array()),
                "cCounter" => Some(reference_sources.c_counter.to_array()),
                "coords" => Some(reference_sources.coords.to_array()),
                "chunkCoords" => Some(reference_sources.chunk_coords.to_array()),
                "blockCoords" => Some(reference_sources.block_coords.to_array()),
                "facing" => Some(reference_sources.facing.to_array()),
                "pie" => Some(reference_sources.pie.to_array()),
                "piePercent" => Some(reference_sources.pie_percent.to_array()),
                "eyeZoom" => Some(reference_sources.eye_zoom.to_array()),
                "game" => None,
                _ => panic!("unhandled builtin {name}"),
            };
            if let Some(expected) = expected {
                assert_eq!(
                    default_reference(name),
                    Some(expected),
                    "{name} default reference"
                );
            }
        }
        for (mode, scale) in [
            ((1920, 1080), 1),
            ((1920, 1080), 2),
            ((384, 16384), 1),
            ((350, 750), 1),
            ((1920, 420), 1),
        ] {
            let expected = sources(mode.0, mode.1, scale);
            for (name, want) in [
                ("eCounter", expected.e_counter.to_array()),
                ("cCounter", expected.c_counter.to_array()),
                ("coords", expected.coords.to_array()),
                ("chunkCoords", expected.chunk_coords.to_array()),
                ("blockCoords", expected.block_coords.to_array()),
                ("facing", expected.facing.to_array()),
                ("pie", expected.pie.to_array()),
                ("piePercent", expected.pie_percent.to_array()),
                ("eyeZoom", expected.eye_zoom.to_array()),
            ] {
                let selection = default_reference(name).unwrap();
                assert_eq!(
                    map_builtin(name, selection, mode, scale),
                    want,
                    "{name} in {mode:?} s{scale}"
                );
            }
        }
        // `game` has no `Sources` field; its Band policy must equal `band`.
        let game = map_builtin("game", [0, 0, 1920, 1080], (384, 16384), 1);
        assert_eq!(
            game,
            band(&normal_geometry((384, 16384))).to_array(),
            "game is the visible band"
        );
    }

    #[test]
    fn start_end_and_center_round_for_every_scale() {
        // factor 1/3 (GUI scale 3 -> 1), lengths round up to at least 1.
        assert_eq!(
            map_axis(42, 69, 1920, 1920, 1.0 / 3.0, AxisAnchor::Start),
            (14, 23)
        );
        assert_eq!(
            map_axis(1590, 319, 1920, 1920, 1.0 / 3.0, AxisAnchor::End),
            (1810, 106)
        );
        // A negative frame-anchored offset stays negative.
        let (end, _) = map_axis(1590, 319, 1920, 300, 1.0, AxisAnchor::End);
        assert_eq!(end, -30);
        // Rounding: 1/3 of 5 is 1.67 -> 2.
        assert_eq!(
            map_axis(5, 5, 1920, 1920, 1.0 / 3.0, AxisAnchor::Start),
            (2, 2)
        );
        // ModeFraction: M/R scales position and length together.
        assert_eq!(
            map_axis(960, 100, 1920, 384, 384.0 / 1920.0, AxisAnchor::Center),
            (192, 20)
        );
    }

    #[test]
    fn a_custom_selection_lands_in_the_boat_eye_band() {
        let geometry = boat_eye_geometry((1920, 1080));
        let reference = ReferenceFrame::canonical(&geometry);
        assert_eq!(reference.band, [0, 7652]);
        let mapped = map_reference_region(
            [100, 300, 80, 40],
            SourceAnchor::Fixed.mapping(),
            reference,
            &geometry,
            1,
        );
        assert_eq!(mapped.rect, [100, 7952, 80, 40]);
        assert!(mapped.visible, "{mapped:?}");
    }

    #[test]
    fn a_wide_band_selection_shifts_horizontally() {
        let wide = geometry((3840, 1080), (3840, 1080), (0, 0), (1920, 1080));
        let reference = ReferenceFrame::canonical(&wide);
        assert_eq!(reference.band, [960, 0]);
        let mapped = map_reference_region(
            [100, 10, 40, 40],
            SourceAnchor::Fixed.mapping(),
            reference,
            &wide,
            1,
        );
        assert_eq!(mapped.rect, [1060, 10, 40, 40]);
    }

    #[test]
    fn the_right_f3_column_is_skipped_in_a_narrow_window() {
        let mapping = RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            y: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            band: false,
        };
        let geometry = normal_geometry((384, 16384));
        let reference = ReferenceFrame::canonical(&geometry);
        let mapped = map_reference_region([1600, 60, 40, 20], mapping, reference, &geometry, 1);
        assert_eq!(mapped.rect, [533, 20, 13, 7]);
        assert!(!mapped.visible, "{mapped:?}");
        assert!(
            mapped
                .reason
                .unwrap()
                .contains("outside the 384×16384 window")
        );
    }

    #[test]
    fn the_pie_follows_the_capture_not_just_the_window() {
        let selection = sources(1920, 1080, 3).pie.to_array();
        let mapping = RegionMapping::for_widget("pie");
        let reference = ReferenceFrame::canonical(&normal_geometry((384, 16384)));
        // Virtual output: capture == window, the pie is visible.
        let virtual_geometry = normal_geometry((384, 16384));
        let visible = map_reference_region(selection, mapping, reference, &virtual_geometry, 1);
        assert_eq!(visible.rect, [54, 15984, 319, 169]);
        assert!(visible.visible, "{visible:?}");
        assert!(visible.reason.is_none());

        // Physical monitor: the capture is the 1080-row band, so the pie at the
        // framebuffer bottom is outside it and skipped.
        let physical = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let hidden = map_reference_region(selection, mapping, reference, &physical, 1);
        assert!(!hidden.visible, "{hidden:?}");
        assert!(
            hidden
                .reason
                .unwrap()
                .contains("outside the 1920×1080 capture")
        );
    }

    #[test]
    fn a_partly_visible_eye_zoom_is_kept_and_clipped() {
        let geometry = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let reference = ReferenceFrame::canonical(&geometry);
        let mapped = map_reference_region(
            sources(1920, 1080, 3).eye_zoom.to_array(),
            RegionMapping::for_widget("eyeZoom"),
            reference,
            &geometry,
            1,
        );
        assert!(mapped.visible, "{mapped:?}");
        assert!(mapped.reason.unwrap().starts_with("clipped:"));
    }

    #[test]
    fn a_centred_strip_needs_a_thirty_pixel_window() {
        let geometry = normal_geometry((20, 1080));
        let reference = ReferenceFrame::canonical(&geometry);
        let mapped = map_reference_region(
            [0, 0, 30, 1080],
            RegionMapping::for_widget("eyeZoom"),
            reference,
            &geometry,
            1,
        );
        assert!(!mapped.visible, "{mapped:?}");
    }

    #[test]
    fn an_unusable_geometry_is_open() {
        let geometry = normal_geometry((0, 0));
        let reference = ReferenceFrame::canonical(&geometry);
        let mapped = map_reference_region(
            [0, 0, 10, 10],
            RegionMapping::for_widget("pie"),
            reference,
            &geometry,
            1,
        );
        assert!(!mapped.visible, "{mapped:?}");
        assert!(
            mapped
                .reason
                .unwrap()
                .contains("open: geometry unavailable")
        );
    }

    #[test]
    fn a_reference_widget_recomputes_without_touching_the_profile() {
        let setup = settings(
            r#"{
              "widgets": [
                {"name": "pie", "reference": [1590, 680, 319, 169]},
                {"name": "eCounter", "reference": [42, 114, 69, 21]}
              ]
            }"#,
        );
        let src = |geometry: &Geometry, scale| {
            let specs = widget_specs(&setup, geometry, scale);
            let get = |name: &str| {
                specs
                    .iter()
                    .find(|spec| spec.name() == name)
                    .map(WidgetSpec::source_rect)
                    .unwrap()
            };
            (get("pie"), get("eCounter"))
        };
        let first = src(&normal_geometry((1920, 1080)), 3);
        assert_eq!(first.0, [1590, 680, 319, 169]);
        assert_eq!(first.1, [42, 114, 69, 21]);
        // Shrink the mode and change the GUI scale: the same profile follows.
        let second = src(&normal_geometry((1920, 420)), 2);
        assert_eq!(second.0, [1590, 20, 319, 169]);
        assert_eq!(second.1, [28, 76, 46, 14]);
    }

    fn old_fixed_band_mapping() -> RegionMapping {
        RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::FramebufferPixels,
                anchor: AxisAnchor::Start,
            },
            y: AxisMapping {
                scale: AxisScale::FramebufferPixels,
                anchor: AxisAnchor::Start,
            },
            band: true,
        }
    }

    fn f3_gui_scale_mapping() -> RegionMapping {
        RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            y: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::Start,
            },
            band: false,
        }
    }

    fn chunk_coords_setup(selection: [i64; 4]) -> ModeProjector {
        settings(&format!(
            r#"{{
              "widgets": [
                {{"name": "ChunkCoords",
                  "reference": {selection:?},
                  "referenceMapping": {{"kind": "axes",
                    "x": {{"scale": "framebufferPixels", "anchor": "start"}},
                    "y": {{"scale": "framebufferPixels", "anchor": "start"}},
                    "band": true}}}}
              ],
              "custom": [
                {{"name": "ChunkCoords", "src": {selection:?}, "anchor": "topLeft",
                  "reference": {selection:?},
                  "referenceMapping": {{"kind": "axes",
                    "x": {{"scale": "framebufferPixels", "anchor": "start"}},
                    "y": {{"scale": "framebufferPixels", "anchor": "start"}},
                    "band": true}}}}
              ]
            }}"#
        ))
    }

    #[test]
    fn f3_line_band_detection_uses_the_reference_gui_scale_and_left_half() {
        let reference = ReferenceFrame::canonical(&normal_geometry((350, 1080)));
        assert!(is_f3_line_band([107, 327, 278, 27], reference));
        assert!(is_f3_line_band([98, 327, 277, 27], reference));
        // Height is not one F3 line band.
        assert!(!is_f3_line_band([100, 300, 80, 40], reference));
        // Row grid is off by one pixel.
        assert!(!is_f3_line_band([107, 328, 278, 27], reference));
        // Right half of the reference is not the left F3 column.
        assert!(!is_f3_line_band([1000, 327, 277, 27], reference));
    }

    #[test]
    fn default_custom_mapping_is_gui_scale_start_without_band() {
        let geometry = normal_geometry((350, 1080));
        let selection = [107, 327, 278, 27];
        let setup = settings(&format!(
            r#"{{
              "widgets": [{{"name": "ChunkCoords", "reference": {selection:?}}}],
              "custom": [{{"name": "ChunkCoords", "src": {selection:?},
                "anchor": "topLeft", "reference": {selection:?}}}]
            }}"#
        ));
        let reference = ReferenceFrame::canonical(&geometry);
        let custom = setup.custom.first();
        assert_eq!(
            RegionMapping::for_widget("ChunkCoords"),
            f3_gui_scale_mapping()
        );
        assert_eq!(SourceAnchor::for_widget("ChunkCoords"), SourceAnchor::Scale);
        let (resolved_selection, mapping) =
            resolve_reference(setup.widgets.first().unwrap(), custom, reference).unwrap();
        assert_eq!(resolved_selection, selection);
        assert_eq!(mapping, f3_gui_scale_mapping());
        let specs = widget_specs(&setup, &geometry, 1);
        let spec = specs
            .iter()
            .find(|spec| spec.name() == "ChunkCoords")
            .unwrap();
        assert_eq!(spec.source_rect(), [36, 109, 93, 9]);
    }

    #[test]
    fn old_custom_f3_reference_crops_resolve_to_gui_scale_mapping() {
        let cases = [
            ((384, 16384), 1, [98, 327, 277, 27], [33, 109, 92, 9]),
            ((350, 1080), 1, [107, 327, 278, 27], [36, 109, 93, 9]),
            ((1920, 1080), 3, [98, 327, 277, 27], [98, 327, 277, 27]),
        ];
        for (window, scale, selection, expected) in cases {
            let geometry = normal_geometry(window);
            let setup = chunk_coords_setup(selection);
            let reference = ReferenceFrame::canonical(&geometry);
            let custom = setup.custom.first();
            let (resolved_selection, mapping) =
                resolve_reference(setup.widgets.first().unwrap(), custom, reference).unwrap();
            assert_eq!(resolved_selection, selection);
            assert_eq!(mapping, f3_gui_scale_mapping(), "window {window:?}");
            let specs = widget_specs(&setup, &geometry, scale);
            let spec = specs
                .iter()
                .find(|spec| spec.name() == "ChunkCoords")
                .unwrap();
            assert_eq!(spec.source_rect(), expected, "window {window:?}");
            assert_eq!(
                spec.flow_base_size(),
                (selection[2] as f64, selection[3] as f64)
            );
        }
    }

    #[test]
    fn non_f3_custom_selection_keeps_fixed_band_mapping() {
        let geometry = normal_geometry((384, 16384));
        let setup = chunk_coords_setup([100, 300, 80, 40]);
        let reference = ReferenceFrame::canonical(&geometry);
        let custom = setup.custom.first();
        let (_, mapping) =
            resolve_reference(setup.widgets.first().unwrap(), custom, reference).unwrap();
        assert_eq!(mapping, old_fixed_band_mapping());
        let specs = widget_specs(&setup, &geometry, 1);
        let spec = specs
            .iter()
            .find(|spec| spec.name() == "ChunkCoords")
            .unwrap();
        assert_eq!(spec.source_rect(), [100, 7952, 80, 40]);
    }

    #[test]
    fn builtin_reference_policies_stay_gui_scale_and_framebuffer() {
        let reference = ReferenceFrame::canonical(&normal_geometry((384, 16384)));
        for (name, selection, expected) in [
            (
                "eCounter",
                [42, 114, 69, 21],
                RegionMapping::for_widget("eCounter"),
            ),
            (
                "coords",
                [3, 270, 636, 57],
                RegionMapping::for_widget("coords"),
            ),
            (
                "pie",
                [1590, 680, 319, 169],
                RegionMapping::for_widget("pie"),
            ),
        ] {
            let setup = settings(&format!(
                r#"{{"widgets": [{{"name": "{name}", "reference": {selection:?}}}]}}"#
            ));
            let (resolved_selection, mapping) =
                resolve_reference(setup.widgets.first().unwrap(), None, reference).unwrap();
            assert_eq!(resolved_selection, selection);
            assert_eq!(mapping, expected, "{name}");
        }
    }

    #[test]
    fn a_widget_without_a_reference_keeps_its_explicit_src() {
        let setup = settings(r#"{"widgets": [{"name": "pie", "src": [1, 2, 3, 4]}]}"#);
        let specs = widget_specs(&setup, &normal_geometry((1920, 1080)), 3);
        assert_eq!(specs[0].source_rect(), [1, 2, 3, 4]);
    }

    #[test]
    fn a_skipped_reference_widget_is_reported() {
        let setup =
            settings(r#"{"widgets": [{"name": "pie", "reference": [1590, 680, 319, 169]}]}"#);
        let physical = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let (specs, skips) = widget_specs_with_skips(&setup, &physical, 1);
        assert!(specs.is_empty(), "{specs:?}");
        assert_eq!(skips.len(), 1);
        assert!(skips[0].starts_with("widget pie skipped:"));
    }
}
