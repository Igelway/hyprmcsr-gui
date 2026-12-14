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
    fn new(x: i64, y: i64, w: i64, h: i64) -> Self {
        Self { x, y, w, h }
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
    pub(crate) fn to_array(self) -> [i64; 4] {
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
    let s = gui_scale.max(1) as i64;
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
        e_counter: Rect::new(14 * s, 38 * s, 23 * s, 7 * s),
        c_counter: Rect::new(14 * s, 29 * s, 47 * s, 7 * s),
        // XYZ and Block lines, one pixel of padding on every side: the F3
        // lines are 9 px apart and a glyph is 8 px high, so a tight rect cuts
        // the top or bottom row, which shows at 2x. The padding is background
        // and disappears on the black projector. 212 px keeps clear of the
        // right F3 column ("Targeted Block", same line) in the 384 px Boat Eye
        // window.
        coords: Rect::new(s, 90 * s, 212 * s, 19 * s),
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
            "eCounter" | "cCounter" | "coords" => RegionMapping::Axes {
                x: axis(AxisScale::GuiScale, AxisAnchor::Start),
                y: axis(AxisScale::GuiScale, AxisAnchor::Start),
                band: false,
            },
            "pie" | "piePercent" => RegionMapping::Axes {
                x: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                y: axis(AxisScale::FramebufferPixels, AxisAnchor::End),
                band: false,
            },
            "game" => RegionMapping::Band,
            "eyeZoom" => RegionMapping::Centred,
            _ => RegionMapping::Axes {
                x: axis(AxisScale::FramebufferPixels, AxisAnchor::Start),
                y: axis(AxisScale::FramebufferPixels, AxisAnchor::Start),
                band: true,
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

/// Resolves a widget's canonical reference and its policy: the widget's own
/// fields win over the custom definition, and an absent mapping falls back to
/// [`RegionMapping::for_widget`]. A mapping without a reference is ignored.
pub fn resolve_reference(
    widget: &ProjectorWidget,
    custom: Option<&CustomWidget>,
) -> Option<([i64; 4], RegionMapping)> {
    let reference = widget
        .reference
        .or_else(|| custom.and_then(|custom| custom.reference))?;
    let mapping = widget
        .reference_mapping
        .or_else(|| custom.and_then(|custom| custom.reference_mapping))
        .unwrap_or_else(|| RegionMapping::for_widget(&widget.name));
    Some((reference, mapping))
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
}

/// The built-in widget names in their default order. The GUI offers this list
/// for the per-mode projector selection; keep it in sync with `Builtin`.
pub const BUILTIN_WIDGETS: [&str; 7] = [
    "game",
    "eyeZoom",
    "pie",
    "piePercent",
    "eCounter",
    "cCounter",
    "coords",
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
            _ => None,
        }
    }
}

/// One widget before placement: its computed or overridden source, plus the
/// optional explicit anchor/zoom that takes it out of the automatic layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetSpec {
    name: String,
    builtin: Option<Builtin>,
    src: Rect,
    defaults: Sources,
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
        if let Some((selection, mapping)) = resolve_reference(widget, custom) {
            let frame = ReferenceFrame::canonical(geometry);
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
        } else if let Some(value) = widget.src {
            src = Rect::from_array(value);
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
            defaults: computed,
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

/// Resolves `auto` to the side that matches the middle's shape: a middle
/// narrower than the monitor leaves room left and right, a flatter one above
/// and below. Without a reserved middle the monitor is split at its centre.
fn resolve_layout(
    monitor: (u32, u32),
    reserved: Option<Rect>,
    layout: ProjectorLayout,
) -> ProjectorLayout {
    match layout {
        ProjectorLayout::Auto => match reserved {
            Some(game) => {
                let (screen_w, screen_h) = (monitor.0 as i64, monitor.1 as i64);
                if game.w.max(0) * screen_h < game.h.max(0) * screen_w {
                    ProjectorLayout::LeftRight
                } else {
                    ProjectorLayout::AboveBelow
                }
            }
            None => ProjectorLayout::AboveBelow,
        },
        layout => layout,
    }
}

/// The two free regions of a resolved layout. `LeftRight` keeps the full
/// monitor height on both sides of the middle; `AboveBelow` gives both bands
/// the same height, adjacent to the middle (or split at the monitor centre
/// when there is no middle).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayoutRegions {
    LeftRight { left: Rect, right: Rect },
    AboveBelow { top: Rect, bottom: Rect },
}

impl LayoutRegions {
    fn all(self) -> [Rect; 2] {
        match self {
            Self::LeftRight { left, right } => [left, right],
            Self::AboveBelow { top, bottom } => [top, bottom],
        }
    }
}

fn layout_regions(
    monitor: (u32, u32),
    reserved: Option<Rect>,
    layout: ProjectorLayout,
) -> LayoutRegions {
    let (screen_w, screen_h) = (monitor.0 as i64, monitor.1 as i64);
    let resolved = resolve_layout(monitor, reserved, layout);
    match resolved {
        ProjectorLayout::LeftRight => {
            let Some(game) = reserved else {
                let middle = screen_w / 2;
                return LayoutRegions::LeftRight {
                    left: Rect::new(0, 0, middle, screen_h),
                    right: Rect::new(middle, 0, screen_w - middle, screen_h),
                };
            };
            let left = game.x.clamp(0, screen_w);
            let right = game.right().clamp(0, screen_w);
            LayoutRegions::LeftRight {
                left: Rect::new(0, 0, left, screen_h),
                right: Rect::new(right, 0, screen_w - right, screen_h),
            }
        }
        ProjectorLayout::AboveBelow => {
            let Some(game) = reserved else {
                let band_h = screen_h / 2;
                return LayoutRegions::AboveBelow {
                    top: Rect::new(0, 0, screen_w, band_h),
                    bottom: Rect::new(0, screen_h - band_h, screen_w, band_h),
                };
            };
            let top_free = game.y.clamp(0, screen_h);
            let bottom_start = game.bottom().clamp(0, screen_h);
            let bottom_free = (screen_h - bottom_start).max(0);
            let band_h = top_free.min(bottom_free);
            LayoutRegions::AboveBelow {
                top: Rect::new(0, top_free - band_h, screen_w, band_h),
                bottom: Rect::new(0, bottom_start, screen_w, band_h),
            }
        }
        ProjectorLayout::Auto => unreachable!("auto is resolved above"),
    }
}

pub(crate) fn free_regions(
    monitor: (u32, u32),
    reserved: Option<Rect>,
    layout: ProjectorLayout,
) -> Vec<Rect> {
    let mut regions = layout_regions(monitor, reserved, layout).all().to_vec();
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
        Some(Builtin::Coords) => [2 * k, 2 * k],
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

/// Smallest readable uniform scale for the fixed-slot fallback, relative to
/// the `k = 1` base slot size. Below half the base size the F3 text counters
/// (already drawn 8x at `k = 1`, so 56 px high at 1080p) shrink to ~28 px and
/// the pie to ~160x169 px, which is hard to read; instead of shrinking past
/// this floor, the fallback drops the affected slots and warns.
const MIN_SLOT_SCALE: f64 = 0.5;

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

const LEFT_RIGHT_SLOT_ROWS: &[&[Builtin]] = &[
    &[Builtin::CCounter],
    &[Builtin::ECounter],
    &[Builtin::Coords],
    &[Builtin::Pie, Builtin::PiePercent],
];

/// Fixed-slot table order, also used as the deterministic tie-breaker when
/// the minimum-scale fallback drops the largest slot first.
const FIXED_SLOT_ORDER: [Builtin; 5] = [
    Builtin::CCounter,
    Builtin::ECounter,
    Builtin::Coords,
    Builtin::Pie,
    Builtin::PiePercent,
];

struct SlotRow {
    slots: Vec<(Builtin, (i64, i64))>,
    sum_w: i64,
    height: i64,
}

struct AboveBelowBands {
    top: Rect,
    bottom: Rect,
    center_x: i64,
}

fn builtin_source(defaults: &Sources, builtin: Builtin) -> Option<Rect> {
    match builtin {
        Builtin::Game => None,
        Builtin::EyeZoom => Some(defaults.eye_zoom),
        Builtin::Pie => Some(defaults.pie),
        Builtin::PiePercent => Some(defaults.pie_percent),
        Builtin::ECounter => Some(defaults.e_counter),
        Builtin::CCounter => Some(defaults.c_counter),
        Builtin::Coords => Some(defaults.coords),
    }
}

fn default_slot_target(defaults: &Sources, builtin: Builtin, k: u32) -> (i64, i64) {
    let zoom = base_zoom(Some(builtin), k);
    let source = builtin_source(defaults, builtin).unwrap_or(Rect::new(0, 0, 1, 1));
    (source.w * zoom[0] as i64, source.h * zoom[1] as i64)
}

fn auto_builtin_index(widgets: &[WidgetSpec], builtin: Builtin) -> Option<usize> {
    widgets
        .iter()
        .position(|spec| spec.builtin == Some(builtin) && spec.anchor.is_none())
}

fn slot_fit_extent(dimension: i64, gap: i64) -> f64 {
    let fitted = dimension.max(0) as f64 * 0.8;
    let safe = (dimension - 2 * gap).max(0) as f64;
    fitted.min(safe)
}

fn fit_ratio(available: f64, needed: f64) -> f64 {
    if needed <= 0.0 {
        f64::INFINITY
    } else {
        available / needed
    }
}

fn column_fit_factor(
    rows: &[&[Builtin]],
    active: &[Builtin],
    size_of: impl Fn(Builtin) -> (i64, i64),
    gap: i64,
    region: Rect,
) -> f64 {
    let mut factor = f64::INFINITY;
    let mut total_heights = 0i64;
    let mut total_gaps = 0i64;
    let mut active_rows = 0i64;
    for row in rows {
        let slots: Vec<Builtin> = row
            .iter()
            .copied()
            .filter(|builtin| active.contains(builtin))
            .collect();
        if slots.is_empty() {
            continue;
        }
        let mut sum_w = 0i64;
        let mut max_h = 0i64;
        for builtin in &slots {
            let (w, h) = size_of(*builtin);
            sum_w += w;
            max_h = max_h.max(h);
        }
        let internal_gap = gap * (slots.len().saturating_sub(1) as i64);
        factor = factor.min(fit_ratio(
            slot_fit_extent(region.w, gap) - internal_gap as f64,
            sum_w as f64,
        ));
        total_heights += max_h;
        if active_rows > 0 {
            total_gaps += gap;
        }
        active_rows += 1;
    }
    factor = factor.min(fit_ratio(
        slot_fit_extent(region.h, gap) - total_gaps as f64,
        total_heights as f64,
    ));
    factor
}

fn above_below_fit_factor(
    active: &[Builtin],
    size_of: impl Fn(Builtin) -> (i64, i64),
    gap: i64,
    top: Rect,
    bottom: Rect,
    center_x: i64,
) -> f64 {
    let has = |builtin: Builtin| active.contains(&builtin);
    let size = |builtin: Builtin| {
        if has(builtin) {
            size_of(builtin)
        } else {
            (0, 0)
        }
    };
    let mut factor = f64::INFINITY;
    let has_left = has(Builtin::CCounter) || has(Builtin::ECounter);
    let has_coords = has(Builtin::Coords);
    let has_pie = has(Builtin::Pie);
    let has_percent = has(Builtin::PiePercent);
    let (cw, ch) = size(Builtin::CCounter);
    let (ew, eh) = size(Builtin::ECounter);
    let (xw, xh) = size(Builtin::Coords);
    let top_w = slot_fit_extent(top.w, gap);
    let top_h = slot_fit_extent(top.h, gap);
    let left_w = cw.max(ew) as f64;
    let left_h = (ch + eh) as f64;
    let left_gap = if has(Builtin::CCounter) && has(Builtin::ECounter) {
        gap as f64
    } else {
        0.0
    };
    factor = factor.min(fit_ratio(top_w, left_w));
    factor = factor.min(fit_ratio(top_h - left_gap, left_h));
    if has_coords {
        factor = factor.min(fit_ratio(top_w, xw as f64));
        factor = factor.min(fit_ratio(top_h, xh as f64));
        if has_left {
            factor = factor.min(fit_ratio(
                (center_x - top.x - 2 * gap) as f64,
                left_w + xw as f64 / 2.0,
            ));
        } else {
            factor = factor.min(fit_ratio((center_x - top.x - gap) as f64, xw as f64 / 2.0));
        }
        factor = factor.min(fit_ratio(
            (top.right() - gap - center_x) as f64,
            xw as f64 / 2.0,
        ));
    }

    let (pw, ph) = size(Builtin::Pie);
    let (qw, qh) = size(Builtin::PiePercent);
    let bottom_w = slot_fit_extent(bottom.w, gap);
    let bottom_h = slot_fit_extent(bottom.h, gap);
    if has_pie && has_percent {
        factor = factor.min(fit_ratio(bottom_w - gap as f64, (pw + qw) as f64));
    } else if has_pie {
        factor = factor.min(fit_ratio(bottom_w, pw as f64));
    } else if has_percent {
        factor = factor.min(fit_ratio(bottom_w, qw as f64));
    }
    factor = factor.min(fit_ratio(bottom_h, ph.max(qh) as f64));
    factor
}

fn scaled_slot_size((w, h): (i64, i64), factor: f64) -> (i64, i64) {
    if factor >= 1.0 {
        return (w, h);
    }
    (
        ((w as f64 * factor).round() as i64).max(1),
        ((h as f64 * factor).round() as i64).max(1),
    )
}

fn sized_pane(spec: &WidgetSpec, dst: [i64; 2], size: [i64; 2]) -> PlacedPane {
    PlacedPane {
        name: spec.name.clone(),
        src: spec.src,
        dst,
        scale: None,
        size: Some(size),
        cursor: spec.cursor,
        overlay: spec.overlay.clone(),
        overlay_width: spec.overlay_width,
        overlay_box_height: None,
    }
}

/// Drops the largest active fixed slot (by base area at `k`, ties keep the
/// earlier slot in [`FIXED_SLOT_ORDER`]) and warns for its widget.
fn drop_largest_slot(
    mode: &str,
    widgets: &[WidgetSpec],
    active: &mut Vec<Builtin>,
    slot_base: impl Fn(Builtin) -> (i64, i64),
    warnings: &mut Vec<String>,
) {
    let position = active
        .iter()
        .enumerate()
        .max_by_key(|(position, builtin)| {
            let (w, h) = slot_base(**builtin);
            (
                w.max(0).saturating_mul(h.max(0)),
                std::cmp::Reverse(*position),
            )
        })
        .map(|(position, _)| position);
    let Some(position) = position else {
        return;
    };
    let builtin = active.remove(position);
    if let Some(index) = auto_builtin_index(widgets, builtin) {
        warnings.push(format!(
            "{} does not fit in mode {mode}",
            widgets[index].name
        ));
    }
}

fn active_minimum_fallback(
    mode: &str,
    widgets: &[WidgetSpec],
    active: &mut Vec<Builtin>,
    slot_base: impl Fn(Builtin) -> (i64, i64) + Copy,
    fit: impl Fn(&[Builtin]) -> f64,
    warnings: &mut Vec<String>,
) -> Option<f64> {
    *active = FIXED_SLOT_ORDER
        .iter()
        .copied()
        .filter(|builtin| auto_builtin_index(widgets, *builtin).is_some())
        .collect();
    let mut factor = fit(active).min(1.0);
    while !active.is_empty() && factor < MIN_SLOT_SCALE {
        drop_largest_slot(mode, widgets, active, slot_base, warnings);
        factor = fit(active).min(1.0);
    }
    if active.is_empty() {
        return None;
    }
    Some(factor)
}

fn place_left_right_slots(
    mode: &str,
    widgets: &[WidgetSpec],
    defaults: &Sources,
    region: Rect,
    gap: i64,
    placed: &mut [Option<PlacedPane>],
    warnings: &mut Vec<String>,
) {
    let mut k = 1;
    for candidate in (1..=MAX_STACK_K).rev() {
        let factor = column_fit_factor(
            LEFT_RIGHT_SLOT_ROWS,
            &FIXED_SLOT_ORDER,
            |builtin| default_slot_target(defaults, builtin, candidate),
            gap,
            region,
        );
        if factor >= 1.0 {
            k = candidate;
            break;
        }
    }
    let slot_base = |builtin: Builtin| -> (i64, i64) {
        match auto_builtin_index(widgets, builtin) {
            Some(index) => {
                let spec = &widgets[index];
                spec.target(stack_zoom(spec, k))
            }
            None => default_slot_target(defaults, builtin, k),
        }
    };
    let fit = |active: &[Builtin]| {
        column_fit_factor(LEFT_RIGHT_SLOT_ROWS, active, slot_base, gap, region).min(1.0)
    };
    let mut active = FIXED_SLOT_ORDER.to_vec();
    let mut factor = fit(&active);
    if factor < MIN_SLOT_SCALE {
        let Some(fallback) =
            active_minimum_fallback(mode, widgets, &mut active, slot_base, fit, warnings)
        else {
            return;
        };
        factor = fallback;
    }
    let slot_size = |builtin: Builtin| scaled_slot_size(slot_base(builtin), factor);
    let rows: Vec<SlotRow> = LEFT_RIGHT_SLOT_ROWS
        .iter()
        .filter_map(|row| {
            let slots: Vec<_> = row
                .iter()
                .filter(|builtin| active.contains(builtin))
                .map(|builtin| (*builtin, slot_size(*builtin)))
                .collect();
            if slots.is_empty() {
                return None;
            }
            let sum_w: i64 = slots.iter().map(|(_, (w, _))| *w).sum();
            let height: i64 = slots.iter().map(|(_, (_, h))| *h).max().unwrap_or(0);
            Some(SlotRow {
                slots,
                sum_w,
                height,
            })
        })
        .collect();
    let column_width = rows
        .iter()
        .map(|row| row.sum_w + gap * row.slots.len().saturating_sub(1) as i64)
        .max()
        .unwrap_or(0);
    let column_height =
        rows.iter().map(|row| row.height).sum::<i64>() + gap * rows.len().saturating_sub(1) as i64;
    let column_x = region.x + (region.w - column_width).max(0) / 2;
    let column_bottom = region.bottom() - gap;
    let mut row_y = column_bottom - column_height;
    for row in rows {
        let mut x = column_x;
        for (builtin, (w, h)) in row.slots {
            let dst = [x, row_y + (row.height - h) / 2];
            if let Some(index) = auto_builtin_index(widgets, builtin) {
                let spec = &widgets[index];
                placed[index] = Some(if factor < 1.0 {
                    sized_pane(spec, dst, [w, h])
                } else {
                    stacked_pane(spec, dst, stack_zoom(spec, k))
                });
            }
            x += w + gap;
        }
        row_y += row.height + gap;
    }
}

fn place_above_below_slots(
    mode: &str,
    widgets: &[WidgetSpec],
    defaults: &Sources,
    bands: AboveBelowBands,
    gap: i64,
    placed: &mut [Option<PlacedPane>],
    warnings: &mut Vec<String>,
) {
    let AboveBelowBands {
        top,
        bottom,
        center_x,
    } = bands;
    let mut k = 1;
    for candidate in (1..=MAX_STACK_K).rev() {
        let factor = above_below_fit_factor(
            &FIXED_SLOT_ORDER,
            |builtin| default_slot_target(defaults, builtin, candidate),
            gap,
            top,
            bottom,
            center_x,
        );
        if factor >= 1.0 {
            k = candidate;
            break;
        }
    }
    let slot_base = |builtin: Builtin| -> (i64, i64) {
        match auto_builtin_index(widgets, builtin) {
            Some(index) => {
                let spec = &widgets[index];
                spec.target(stack_zoom(spec, k))
            }
            None => default_slot_target(defaults, builtin, k),
        }
    };
    let fit = |active: &[Builtin]| {
        above_below_fit_factor(active, slot_base, gap, top, bottom, center_x).min(1.0)
    };
    let mut active = FIXED_SLOT_ORDER.to_vec();
    let mut factor = fit(&active);
    if factor < MIN_SLOT_SCALE {
        let Some(fallback) =
            active_minimum_fallback(mode, widgets, &mut active, slot_base, fit, warnings)
        else {
            return;
        };
        factor = fallback;
    }
    let slot_size = |builtin: Builtin| scaled_slot_size(slot_base(builtin), factor);
    let place_slot = |builtin: Builtin, dst: [i64; 2], placed: &mut [Option<PlacedPane>]| {
        if !active.contains(&builtin) {
            return;
        }
        if let Some(index) = auto_builtin_index(widgets, builtin) {
            let spec = &widgets[index];
            let (w, h) = slot_size(builtin);
            placed[index] = Some(if factor < 1.0 {
                sized_pane(spec, dst, [w, h])
            } else {
                stacked_pane(spec, dst, stack_zoom(spec, k))
            });
        }
    };

    let has_c = active.contains(&Builtin::CCounter);
    let has_e = active.contains(&Builtin::ECounter);
    if has_c || has_e {
        let (_, ch) = if has_c {
            slot_size(Builtin::CCounter)
        } else {
            (0, 0)
        };
        let (_, eh) = if has_e {
            slot_size(Builtin::ECounter)
        } else {
            (0, 0)
        };
        let between_gap = if has_c && has_e { gap } else { 0 };
        let stack_h = ch + between_gap + eh;
        let stack_y = top.y + (top.h - stack_h) / 2;
        let stack_x = top.x + gap;
        place_slot(Builtin::CCounter, [stack_x, stack_y], placed);
        place_slot(
            Builtin::ECounter,
            [stack_x, stack_y + ch + between_gap],
            placed,
        );
    }

    if active.contains(&Builtin::Coords) {
        let (xw, xh) = slot_size(Builtin::Coords);
        place_slot(
            Builtin::Coords,
            [center_x - xw / 2, top.bottom() - gap - xh],
            placed,
        );
    }

    let has_pie = active.contains(&Builtin::Pie);
    let has_percent = active.contains(&Builtin::PiePercent);
    if has_pie || has_percent {
        let (pw, ph) = if has_pie {
            slot_size(Builtin::Pie)
        } else {
            (0, 0)
        };
        let (qw, qh) = if has_percent {
            slot_size(Builtin::PiePercent)
        } else {
            (0, 0)
        };
        let between_gap = if has_pie && has_percent { gap } else { 0 };
        let row_h = ph.max(qh);
        let group_w = pw + between_gap + qw;
        let group_x = bottom.right() - gap - group_w;
        let row_y = bottom.bottom() - gap - row_h;
        place_slot(Builtin::Pie, [group_x, row_y + (row_h - ph) / 2], placed);
        place_slot(
            Builtin::PiePercent,
            [group_x + pw + between_gap, row_y + (row_h - qh) / 2],
            placed,
        );
    }
}

/// Places the widgets on the projector. Deterministic and without I/O.
///
/// `game_rect` is the space the game window occupies (see `game_rect`); the
/// widgets use fixed slots in the free regions around it. Widgets with an
/// explicit anchor are placed exactly as configured and may overlap the
/// automatic ones. `layout` selects the slots (see [`ProjectorLayout`]). The
/// returned warnings are meant for the log (once per mode switch).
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

    let auto = |builtin: Builtin| auto_builtin_index(widgets, builtin);
    let game_index = auto(Builtin::Game);
    let anchored_eye_index = widgets.iter().position(|spec| {
        spec.builtin == Some(Builtin::EyeZoom)
            && spec.anchor.is_some()
            && spec.zoom.is_none()
            && spec.size.is_none()
    });
    let auto_eye_index = widgets
        .iter()
        .position(|spec| spec.builtin == Some(Builtin::EyeZoom) && spec.anchor.is_none());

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
    let split = layout_regions(monitor, reserved, layout);

    if let Some(index) = anchored_eye_index {
        let spec = &widgets[index];
        if let Some(region) = regions.first().copied() {
            let panel = eyezoom_panel(region);
            let anchor = spec.anchor.unwrap_or(ProjectorAnchor::Center);
            let dst = anchored_dst(monitor, (panel.w, panel.h), anchor, spec.offset);
            placed[index] = Some(PlacedPane {
                name: spec.name.clone(),
                src: spec.src,
                dst,
                scale: None,
                size: Some([panel.w, panel.h]),
                cursor: spec.cursor,
                overlay: spec.overlay.clone(),
                overlay_width: spec.overlay_width,
                overlay_box_height: Some(overlay_box_height(monitor.1)),
            });
        } else {
            warnings.push(format!("eyeZoom does not fit in mode {mode}"));
        }
    }

    if let Some(index) = auto_eye_index {
        let spec = &widgets[index];
        let region = match split {
            LayoutRegions::LeftRight { left, .. } => Some(left),
            LayoutRegions::AboveBelow { top, .. } => Some(top),
        }
        .filter(|region| region.w > 0 && region.h > 0);
        if let Some(region) = region {
            let panel = eyezoom_panel(region);
            let (dst, scale, size) = if spec.size.is_some() {
                let (scale, size) = spec.scale_or_size(spec.zoom.unwrap_or([1, 1]));
                ([panel.x, panel.y], scale, size)
            } else if let Some(zoom) = spec.zoom {
                ([panel.x, panel.y], Some(zoom), None)
            } else {
                ([panel.x, panel.y], None, Some([panel.w, panel.h]))
            };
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

    if let Some(defaults) = widgets.first().map(|spec| spec.defaults) {
        let gap = ((24.0 * monitor.1 as f64 / 1080.0).round() as i64).max(0);
        match split {
            LayoutRegions::LeftRight { right, .. } => place_left_right_slots(
                mode,
                widgets,
                &defaults,
                right,
                gap,
                &mut placed,
                &mut warnings,
            ),
            LayoutRegions::AboveBelow { top, bottom } => {
                let center_x = reserved
                    .map(|game| game.x + game.w / 2)
                    .unwrap_or(monitor.0 as i64 / 2);
                place_above_below_slots(
                    mode,
                    widgets,
                    &defaults,
                    AboveBelowBands {
                        top,
                        bottom,
                        center_x,
                    },
                    gap,
                    &mut placed,
                    &mut warnings,
                );
            }
        }
    }

    let custom_stack: Vec<usize> = widgets
        .iter()
        .enumerate()
        .filter(|(_, spec)| spec.builtin.is_none() && spec.anchor.is_none())
        .map(|(index, _)| index)
        .collect();
    if !custom_stack.is_empty() {
        let gap = ((24.0 * monitor.1 as f64 / 1080.0).round() as i64).max(0);
        let eye_present = auto_eye_index.is_some() || anchored_eye_index.is_some();
        let stack_index = if eye_present {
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
        let Some(region) = stack_index.map(|index| regions[index]) else {
            for index in &custom_stack {
                warnings.push(format!(
                    "{} does not fit in mode {mode}",
                    widgets[*index].name
                ));
            }
            let panes = placed.into_iter().flatten().collect();
            return (panes, warnings);
        };
        let mut stack = custom_stack;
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
        assert_eq!(full.coords, Rect::new(2, 180, 424, 38));
        assert_eq!(full.pie_percent, Rect::new(1828, 860, 11, 31));
        let wide = sources(1920, 420, scale(1920, 420, 3));
        assert_eq!(wide.pie, Rect::new(1590, 20, 319, 169));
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
        // Fixed right column anchored at the bottom: the pie sits at the
        // bottom slot with the percentages to its right.
        assert_eq!(pie.rect(), Rect::new(1320, 718, 319, 338));

        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.src, Rect::new(292, 16164, 11, 31));
        assert_eq!(percent.scale, Some([8, 8]));
        assert_eq!(percent.rect(), Rect::new(1663, 763, 88, 248));

        let e = by_name(&panes, "eCounter");
        assert_eq!(e.src, Rect::new(14, 38, 23, 7));
        assert_eq!(e.scale, Some([8, 8]));
        // cCounter and coords are not selected, but their slots stay reserved.
        assert_eq!(e.rect(), Rect::new(1320, 576, 184, 56));
    }

    #[test]
    fn all_widgets_on_1080p_fill_the_fixed_right_column() {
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

        let coords = by_name(&panes, "coords");
        assert_eq!(coords.src, Rect::new(1, 90, 212, 19));
        assert_eq!(coords.scale, Some([2, 2]));
        assert_eq!(coords.rect(), Rect::new(1320, 656, 424, 38));

        // Right column, top to bottom: cCounter, eCounter, coords, pie + %.
        assert_eq!(
            by_name(&panes, "cCounter").rect(),
            Rect::new(1320, 496, 376, 56)
        );
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(1320, 576, 184, 56)
        );
        assert_eq!(
            by_name(&panes, "pie").rect(),
            Rect::new(1320, 718, 319, 338)
        );
        assert_eq!(
            by_name(&panes, "piePercent").rect(),
            Rect::new(1663, 763, 88, 248)
        );
        let c = by_name(&panes, "cCounter");
        assert_eq!(c.src, Rect::new(14, 29, 47, 7));
    }

    #[test]
    fn without_the_eye_zoom_the_fixed_slots_do_not_move() {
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
        assert_eq!(e.dst, [1320, 576]);
        assert_eq!(coords.dst, [1320, 656]);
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
        assert_eq!(pie.rect(), Rect::new(1592, 732, 638, 676));
        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.rect(), Rect::new(2262, 822, 176, 496));
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.scale, Some([16, 16]));
        assert_eq!(e.rect(), Rect::new(1592, 480, 368, 112));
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
        // The right column keeps the same slots as Boat Eye.
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.scale, Some([8, 8]));
        assert_eq!(e.rect(), Rect::new(1312, 576, 184, 56));
        let pie = by_name(&panes, "pie");
        assert_eq!(pie.scale, Some([1, 2]));
        assert_eq!(pie.rect(), Rect::new(1312, 718, 319, 338));
        let percent = by_name(&panes, "piePercent");
        assert_eq!(percent.rect(), Rect::new(1655, 763, 88, 248));
    }

    #[test]
    fn the_layout_limits_where_the_widgets_go() {
        let settings = ModeProjector::default();
        let geometry = geometry((350, 750), (1920, 1080), (785, 180), (1920, 1080));
        let specs = build_specs(&settings, &["eCounter", "pie", "piePercent"], &geometry, 1);
        let tall = game_rect(&geometry, false, true);

        // Left and right: the same fixed slots as auto for a tall window.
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
            Rect::new(1312, 576, 184, 56)
        );

        // Above and below: both bands are 150 px high. The pie and its
        // percentages cannot fit at the minimum readable scale, so they are
        // dropped with warnings instead of shrinking to tiny sizes; the
        // E counter still fits and keeps its top-band slot.
        let (panes, warnings) = place(
            "tall",
            (1920, 1080),
            tall,
            &specs,
            ProjectorLayout::AboveBelow,
        );
        assert_eq!(
            warnings,
            [
                "pie does not fit in mode tall",
                "piePercent does not fit in mode tall"
            ]
        );
        assert_eq!(panes.len(), 1);
        let regions = free_regions((1920, 1080), tall, ProjectorLayout::AboveBelow);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].h, 150);
        assert_eq!(regions[1].h, 150);
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.rect(), Rect::new(24, 77, 184, 56));

        // Auto: a tall middle is narrower than the monitor, so the same slots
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

        // No middle: the monitor splits into equal above/below bands; missing
        // slots stay empty instead of moving the present widgets.
        let (panes, warnings) = place("tall", (1920, 1080), None, &specs, ProjectorLayout::Auto);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(24, 282, 184, 56)
        );
        assert_eq!(
            by_name(&panes, "pie").rect(),
            Rect::new(1465, 718, 319, 338)
        );
        assert_eq!(
            by_name(&panes, "piePercent").rect(),
            Rect::new(1808, 763, 88, 248)
        );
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
    fn a_wide_window_puts_the_pie_bottom_right_and_the_counter_top_left() {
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
        // Top band: the counter keeps its fixed left slot, shrunk with the
        // band. The cCounter and coords slots stay empty.
        let e = by_name(&panes, "eCounter");
        assert_eq!(e.rect(), Rect::new(24, 177, 144, 44));
        // Bottom band: pie + % anchored bottom right, shrunk to 80 % of it.
        let pie = by_name(&panes, "pie");
        assert_eq!(pie.size, Some([249, 264]));
        assert_eq!(pie.rect(), Rect::new(1554, 792, 249, 264));
    }

    #[test]
    fn a_wide_window_places_the_text_in_fixed_band_slots() {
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
        // Top band: cCounter over eCounter at the left, coords centred just
        // above the game window.
        assert_eq!(
            by_name(&panes, "cCounter").rect(),
            Rect::new(24, 109, 294, 44)
        );
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(24, 177, 144, 44)
        );
        assert_eq!(
            by_name(&panes, "coords").rect(),
            Rect::new(795, 276, 331, 30)
        );
    }

    #[test]
    fn left_right_missing_widgets_leave_their_slots_empty() {
        let settings = ModeProjector::default();
        let geometry = boat_eye_geometry((1920, 1080));
        let game = game_rect(&geometry, true, false);
        let all = ["cCounter", "eCounter", "coords", "pie", "piePercent"];
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &all, &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let baseline: Vec<[i64; 4]> = all
            .iter()
            .map(|name| by_name(&panes, name).rect().to_array())
            .collect();
        assert_eq!(baseline[0], [1320, 496, 376, 56]);
        assert_eq!(baseline[1], [1320, 576, 184, 56]);
        assert_eq!(baseline[2], [1320, 656, 424, 38]);
        assert_eq!(baseline[3], [1320, 718, 319, 338]);
        assert_eq!(baseline[4], [1663, 763, 88, 248]);

        // Missing the top slot (cCounter) and the bottom row (pie + %): the
        // remaining widgets stay at their slots.
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &["eCounter", "coords"], &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(by_name(&panes, "eCounter").rect().to_array(), baseline[1]);
        assert_eq!(by_name(&panes, "coords").rect().to_array(), baseline[2]);

        // Missing the E counter: cCounter and coords keep their slots too.
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &["cCounter", "coords"], &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(by_name(&panes, "cCounter").rect().to_array(), baseline[0]);
        assert_eq!(by_name(&panes, "coords").rect().to_array(), baseline[2]);
    }

    #[test]
    fn above_below_fixed_slots_and_equal_bands() {
        let settings = ModeProjector::default();
        let geometry = geometry((1920, 420), (1920, 1080), (0, 330), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        let all = ["cCounter", "eCounter", "coords", "pie", "piePercent"];
        let (panes, warnings) = place(
            "wide",
            geometry.projector,
            game,
            &build_specs(&settings, &all, &geometry, 1),
            ProjectorLayout::AboveBelow,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let baseline: Vec<[i64; 4]> = all
            .iter()
            .map(|name| by_name(&panes, name).rect().to_array())
            .collect();
        assert_eq!(baseline[0], [24, 109, 294, 44]);
        assert_eq!(baseline[1], [24, 177, 144, 44]);
        assert_eq!(baseline[2], [795, 276, 331, 30]);
        assert_eq!(baseline[3], [1554, 792, 249, 264]);
        assert_eq!(baseline[4], [1827, 827, 69, 194]);

        let regions = free_regions(geometry.projector, game, ProjectorLayout::AboveBelow);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].h, 330);
        assert_eq!(regions[1].h, 330);
        // coords sits just above the game, pie + % at the bottom right.
        assert_eq!(by_name(&panes, "coords").rect().bottom(), 330 - 24);
        assert_eq!(by_name(&panes, "pie").rect().bottom(), 1080 - 24);
        assert_eq!(by_name(&panes, "piePercent").rect().right(), 1920 - 24);

        // Missing slots stay empty: eCounter, coords and piePercent keep the
        // same fixed positions without cCounter and pie.
        let (panes, warnings) = place(
            "wide",
            geometry.projector,
            game,
            &build_specs(
                &settings,
                &["eCounter", "coords", "piePercent"],
                &geometry,
                1,
            ),
            ProjectorLayout::AboveBelow,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(by_name(&panes, "eCounter").rect().to_array(), baseline[1]);
        assert_eq!(by_name(&panes, "coords").rect().to_array(), baseline[2]);
        assert_eq!(by_name(&panes, "piePercent").rect().to_array(), baseline[4]);
    }

    #[test]
    fn above_below_bands_shrink_equally_when_the_game_is_off_centre() {
        // The game window is lower on the monitor: both bands take the smaller
        // free height instead of making the bottom band taller.
        let geometry = geometry((1920, 420), (1920, 1080), (0, 250), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        assert_eq!(game, Some(Rect::new(0, 250, 1920, 420)));
        let regions = free_regions(geometry.projector, game, ProjectorLayout::AboveBelow);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0], Rect::new(0, 0, 1920, 250));
        assert_eq!(regions[1], Rect::new(0, 670, 1920, 250));
    }

    #[test]
    fn fixed_slots_shrink_when_the_game_window_is_too_wide() {
        let settings = ModeProjector::default();
        let geometry = geometry((1200, 1080), (1200, 1080), (0, 0), (1920, 1080));
        let game = game_rect(&geometry, true, false);
        assert_eq!(game, Some(Rect::new(360, 0, 1200, 1080)));
        let names = [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
        ];
        let (panes, warnings) = place(
            "boat-eye",
            geometry.projector,
            game,
            &build_specs(&settings, &names, &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), names.len());

        let eye = by_name(&panes, "eyeZoom");
        assert_eq!(eye.dst, [36, 135]);
        assert_eq!(eye.size, Some([288, 810]));
        assert_eq!(eye.rect().y + eye.rect().h / 2, 540);

        let c = by_name(&panes, "cCounter");
        let e = by_name(&panes, "eCounter");
        let coords = by_name(&panes, "coords");
        let pie = by_name(&panes, "pie");
        let percent = by_name(&panes, "piePercent");
        assert_eq!(c.rect(), Rect::new(1596, 668, 244, 36));
        assert_eq!(e.rect(), Rect::new(1596, 728, 119, 36));
        assert_eq!(coords.rect(), Rect::new(1596, 788, 275, 25));
        assert_eq!(pie.rect(), Rect::new(1596, 837, 207, 219));
        assert_eq!(percent.rect(), Rect::new(1827, 866, 57, 161));
        assert!(c.dst[0] == e.dst[0] && e.dst[0] == coords.dst[0]);
        assert!(c.dst[1] < e.dst[1] && e.dst[1] < coords.dst[1] && coords.dst[1] < pie.dst[1]);
        assert_eq!(pie.rect().bottom(), 1080 - 24);

        // The uniform factor is ~0.65, above MIN_SLOT_SCALE, so nothing is
        // dropped and every pane stays at least half its base slot size.
        for (rect, base) in [
            (c.rect(), (376, 56)),
            (e.rect(), (184, 56)),
            (coords.rect(), (424, 38)),
            (pie.rect(), (319, 338)),
            (percent.rect(), (88, 248)),
        ] {
            assert!(
                rect.w as f64 / base.0 as f64 >= MIN_SLOT_SCALE
                    && rect.h as f64 / base.1 as f64 >= MIN_SLOT_SCALE,
                "{rect:?} below minimum scale of base {base:?}"
            );
        }
    }

    #[test]
    fn minimum_scale_shrinks_uniformly_just_above_the_floor() {
        let settings = ModeProjector::default();
        // A 1500 px virtual band on a 1920 px monitor leaves 210 px strips;
        // eCounter + pie fit at ~0.508, just above MIN_SLOT_SCALE (0.5).
        let geometry = geometry((1500, 1080), (1500, 1080), (0, 0), (1920, 1080));
        let game = game_rect(&geometry, true, false);
        assert_eq!(game, Some(Rect::new(210, 0, 1500, 1080)));
        let (panes, warnings) = place(
            "narrow",
            geometry.projector,
            game,
            &build_specs(&settings, &["eCounter", "pie"], &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(panes.len(), 2);
        let e = by_name(&panes, "eCounter");
        let pie = by_name(&panes, "pie");
        assert_eq!(e.rect(), Rect::new(1734, 832, 93, 28));
        assert_eq!(pie.rect(), Rect::new(1734, 884, 162, 172));
        // Both are scaled uniformly and remain at or above half their base.
        assert!(e.rect().w >= 184 / 2 && e.rect().h >= 56 / 2);
        assert!(pie.rect().w >= 319 / 2 && pie.rect().h >= 338 / 2);
    }

    #[test]
    fn left_right_fallback_drops_the_pie_but_keeps_the_percentages() {
        let settings = ModeProjector::default();
        let geometry = geometry((1500, 1080), (1500, 1080), (0, 0), (1920, 1080));
        let game = game_rect(&geometry, true, false);
        let (panes, warnings) = place(
            "narrow",
            geometry.projector,
            game,
            &build_specs(&settings, &["eCounter", "pie", "piePercent"], &geometry, 1),
            ProjectorLayout::LeftRight,
        );
        assert_eq!(warnings, ["pie does not fit in mode narrow"]);
        assert_eq!(panes.len(), 2);
        let e = by_name(&panes, "eCounter");
        let percent = by_name(&panes, "piePercent");
        assert_eq!(e.rect(), Rect::new(1734, 765, 162, 49));
        assert_eq!(percent.rect(), Rect::new(1734, 838, 77, 218));
        assert!(e.rect().w >= 184 / 2 && e.rect().h >= 56 / 2);
        assert!(percent.rect().w >= 88 / 2 && percent.rect().h >= 248 / 2);
    }

    #[test]
    fn fixed_slots_drop_largest_widgets_below_the_minimum_scale() {
        let settings = ModeProjector::default();
        let geometry = geometry((1920, 900), (1920, 1080), (0, 90), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        assert_eq!(game, Some(Rect::new(0, 90, 1920, 900)));
        let names = ["cCounter", "eCounter", "coords", "pie", "piePercent"];
        let (panes, warnings) = place(
            "wide",
            geometry.projector,
            game,
            &build_specs(&settings, &names, &geometry, 1),
            ProjectorLayout::AboveBelow,
        );
        // The 90 px bands force a factor far below 0.5. Slots are dropped
        // largest first until the rest fits at >= MIN_SLOT_SCALE: pie,
        // piePercent, then cCounter; eCounter and coords remain at 0.75.
        assert_eq!(
            warnings,
            [
                "pie does not fit in mode wide",
                "piePercent does not fit in mode wide",
                "cCounter does not fit in mode wide"
            ]
        );
        assert_eq!(panes.len(), 2);
        let regions = free_regions(geometry.projector, game, ProjectorLayout::AboveBelow);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].h, 90);
        assert_eq!(regions[1].h, 90);

        let e = by_name(&panes, "eCounter");
        let coords = by_name(&panes, "coords");
        assert_eq!(e.rect(), Rect::new(24, 24, 138, 42));
        assert_eq!(coords.rect(), Rect::new(801, 37, 318, 29));
        // Both survivors are at least half their base slot size.
        assert!(e.rect().w >= 184 / 2 && e.rect().h >= 56 / 2);
        assert!(coords.rect().w >= 424 / 2 && coords.rect().h >= 38 / 2);
        assert_eq!(coords.rect().bottom(), 90 - 24);
    }

    #[test]
    fn tall_mode_above_below_drops_widgets_below_the_minimum_scale() {
        let settings = ModeProjector::default();
        let geometry = geometry((350, 750), (1920, 1080), (785, 165), (1920, 1080));
        let game = game_rect(&geometry, false, true);
        assert_eq!(game, Some(Rect::new(785, 165, 350, 750)));
        let (panes, warnings) = place(
            "tall",
            geometry.projector,
            game,
            &build_specs(&settings, &["eCounter", "pie", "piePercent"], &geometry, 1),
            ProjectorLayout::AboveBelow,
        );
        assert_eq!(
            warnings,
            [
                "pie does not fit in mode tall",
                "piePercent does not fit in mode tall"
            ]
        );
        assert_eq!(panes.len(), 1);
        assert_eq!(
            by_name(&panes, "eCounter").rect(),
            Rect::new(24, 54, 184, 56)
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
        // The fixed bottom slot stays anchored at the bottom; the override
        // changes only the width/height.
        assert_eq!(pie.dst, [1320, 549]);
        assert_eq!(pie.scale, Some([1, 3]));
        assert_eq!(pie.rect(), Rect::new(1320, 549, 319, 507));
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
        let reference = |name: &str| -> Option<[i64; 4]> {
            Some(match name {
                "eCounter" => reference_sources.e_counter.to_array(),
                "cCounter" => reference_sources.c_counter.to_array(),
                "coords" => reference_sources.coords.to_array(),
                "pie" => reference_sources.pie.to_array(),
                "piePercent" => reference_sources.pie_percent.to_array(),
                "eyeZoom" => reference_sources.eye_zoom.to_array(),
                _ => return None,
            })
        };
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
                ("pie", expected.pie.to_array()),
                ("piePercent", expected.pie_percent.to_array()),
                ("eyeZoom", expected.eye_zoom.to_array()),
            ] {
                let selection = reference(name).unwrap();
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
            RegionMapping::for_widget("clock"),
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
            RegionMapping::for_widget("clock"),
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
