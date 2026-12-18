//! The drag canvas behind the projector widget preview.
//!
//! The preview is an approximation: it draws one box per active widget on a
//! scaled picture of the projector monitor and turns a drag into that mode's
//! `projector.widgets[].{anchor, offset}`. The real geometry lives in
//! `crates/core/src/projector.rs`; this module calls its `anchored_dst`/
//! `scaled_offset` so the preview and the saved values agree.

use std::collections::BTreeMap;

use iced::alignment;
use iced::keyboard;
use iced::mouse;
use iced::widget::Action;
use iced::widget::canvas::{self, Event, Frame, Geometry, LineDash, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Size};

use crate::settings::projector_tab::Message;
use crate::style;
use hyprmcsr_core::config::{FlowSize, ProjectorAnchor};
use hyprmcsr_core::projector_flow::{
    FlowDropSide, FlowDropTarget, FlowLockOutput, FlowLockRect, FlowLocks, FlowRect, FlowTokenKind,
    MIN_FLOW_TOKEN_OUTPUT_PX, is_side_zone,
};

/// Resize-handle hit radius in screen pixels; converted to monitor pixels with
/// the canvas scale so the handles stay grabbable at every preview size.
const HANDLE_PX: f64 = 10.0;
/// Flow resize handles are fixed 10x10 screen-pixel squares centered on the
/// selected token's corners.
const FLOW_HANDLE_PX: f64 = 10.0;

/// Snap grid in 1080p pixels; scaled by `monitorH / 1080` like the offsets.
const GRID_1080: f64 = 10.0;
/// Distance in 1080p pixels within which a box snaps to a monitor edge.
const EDGE_SNAP_1080: f64 = 24.0;
/// Distance in 1080p pixels within which a resized edge or size snaps to a
/// nearby widget edge, size, monitor edge or flow guide.
const ALIGN_SNAP_1080: f64 = 10.0;

/// Compact lock chrome thresholds in output pixels (independent of canvas scale).
pub const LOCK_TINY_WIDTH: f64 = 140.0;
pub const LOCK_TINY_HEIGHT: f64 = 72.0;
/// Lock buttons are always 24x24 screen pixels.
pub const LOCK_BUTTON_PX: f64 = 24.0;
const LOCK_STANDARD_PADDING: f64 = 2.0;
const LOCK_STANDARD_GAP: f64 = 2.0;
const LOCK_COMPACT_PADDING: f64 = 3.0;
const LOCK_COMPACT_GAP: f64 = 3.0;
const LOCK_TOOLBAR_GAP: f64 = 8.0;
const LOCK_VIEWPORT_EDGE: f64 = 4.0;
/// Mockup-compatible toolbar footprints for the collision planner.
pub const LOCK_STANDARD_CHIP_W: f64 = 54.0;
pub const LOCK_STANDARD_CHIP_H: f64 = 28.0;
pub const LOCK_COMPACT_TOOLBAR_W: f64 = 57.0;
pub const LOCK_COMPACT_TOOLBAR_H: f64 = 30.0;
/// Pointer movement in screen pixels before a press becomes a flow drag.
pub const DRAG_THRESHOLD_PX: f32 = 3.0;
/// Explicit insertion bars keep a fixed 24 screen-pixel height.
pub const FLOW_INSERTION_BAR_PX: f64 = 24.0;
pub const FLOW_INSERTION_TOP_LABEL: &str = "＋ Row above";
pub const FLOW_INSERTION_BOTTOM_LABEL: &str = "＋ Row below";
static DASH_SEGMENTS: [f32; 2] = [5.0, 4.0];

/// Metadata carried by a token box drawn from the core flow layout.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowTokenMeta {
    pub uid: String,
    pub zone: String,
    pub row: usize,
    pub col: usize,
    pub kind: FlowTokenKind,
    pub locks: FlowLocks,
    pub position_locked: bool,
    pub fixed: bool,
    pub lock_rect: Option<FlowLockRect>,
    pub lock_output: Option<FlowLockOutput>,
    pub size: Option<FlowSize>,
}

impl FlowTokenMeta {
    pub fn is_flow_resizable(&self) -> bool {
        self.kind == FlowTokenKind::Widget
            && !self.position_locked
            && !self.fixed
            && !self.locks.position
            && !self.locks.size
    }
}

/// One zone or field boundary from the core flow metrics.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowZoneOverlay {
    pub key: String,
    pub label: String,
    pub rect: [f64; 4],
}

/// Resolved flow guides in output pixels, drawn subtly on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowGuidesOverlay {
    pub left_x: f64,
    pub right_x: f64,
    pub center_y: f64,
}

/// Alignment guide coordinates in projector-monitor pixels while a resize is
/// snapped. `x` draws a vertical guide, `y` a horizontal guide.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AlignmentGuides {
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// One core conflict rect and its message.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowConflictOverlay {
    pub rect: [f64; 4],
    pub message: String,
}

/// The live drag/drop preview computed by the tab from the core drop API.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowDragPreview {
    pub uid: String,
    pub pointer: [f64; 2],
    pub target: FlowDropTarget,
    /// Proposed token rects from applying `target` to a clone of the flow.
    /// Empty for `NoOp`, `Blocked` and rejected proposals.
    pub proposal: BTreeMap<String, FlowRect>,
}

/// Flow-only canvas overlay data from the core layout and the tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlowCanvasInfo {
    pub zones: Vec<FlowZoneOverlay>,
    pub game: Option<[f64; 4]>,
    pub guides: Option<FlowGuidesOverlay>,
    pub conflicts: Vec<FlowConflictOverlay>,
    pub drop: Option<FlowDragPreview>,
}

/// Which explicit insertion bar of a zone a bar represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowInsertionEdge {
    Top,
    Bottom,
}

/// One explicit insertion bar computed from committed zone/token geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowInsertionBar {
    pub zone: String,
    pub edge: FlowInsertionEdge,
    /// Rect in projector-monitor pixels: `[x, y, width, height]`.
    pub rect: [f64; 4],
    pub label: &'static str,
    pub active: bool,
    /// Drop row index represented by this bar (0 for top, row count for bottom).
    pub row_index: usize,
    pub row_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockButtonKind {
    Position,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockButtonHit {
    pub kind: LockButtonKind,
    pub rect: [f64; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockChromeMode {
    Standard,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockToolbarPlacement {
    Corner,
    Right,
    Above,
    Below,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompactToolbarPlan {
    pub placement: LockToolbarPlacement,
    pub rect: [f64; 4],
    pub token_overlap: f64,
    pub game_overlap: f64,
    pub clamped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LockChromeLayout {
    pub mode: LockChromeMode,
    pub placement: LockToolbarPlacement,
    pub toolbar: [f64; 4],
    pub buttons: [LockButtonHit; 2],
}

/// One widget box on the preview, in projector-monitor pixels.
#[derive(Debug, Clone)]
pub struct WidgetBox {
    pub name: String,
    /// Top-left corner in projector-monitor pixels.
    pub dst: [f64; 2],
    /// Target size in projector-monitor pixels, from the core placement.
    pub size: [f64; 2],
    /// Source-rect size in game-window pixels. Resizing maps the dragged
    /// target size back to an integer `zoom` through this, never through the
    /// source rect itself.
    pub source_size: [f64; 2],
    /// The widget's configured anchor, when it already has one.
    pub anchor: Option<ProjectorAnchor>,
    /// `game` is centred automatically and cannot be moved or resized. Every
    /// other widget, EyeZoom included, can be moved and resized; a resize is
    /// stored as an explicit output size in the mode draft.
    pub movable: bool,
    pub resizable: bool,
    /// Manual mode aspect-ratio lock: corner resizing keeps the current
    /// width:height ratio instead of resizing both axes freely.
    pub aspect_locked: bool,
    /// The exact width:height ratio stored in the widget's manual aspect-lock
    /// metadata. `None` falls back to the current box size.
    pub aspect_ratio: Option<[f64; 2]>,
    /// Flow token metadata; `None` for the game pane and legacy layout boxes.
    pub flow: Option<FlowTokenMeta>,
}

impl WidgetBox {
    pub fn is_flow_gap(&self) -> bool {
        self.flow
            .as_ref()
            .is_some_and(|flow| flow.kind == FlowTokenKind::Gap)
    }

    pub fn is_flow_draggable(&self) -> bool {
        self.flow
            .as_ref()
            .is_some_and(|flow| !flow.position_locked && !flow.fixed && !flow.locks.position)
    }

    pub fn is_flow_resizable(&self) -> bool {
        self.flow
            .as_ref()
            .is_some_and(FlowTokenMeta::is_flow_resizable)
    }
}

/// User-facing label for a preview token.
pub fn token_label(widget: &WidgetBox) -> String {
    match &widget.flow {
        Some(flow) if flow.kind == FlowTokenKind::Gap => format!("{} (gap)", widget.name),
        Some(_) => widget.name.clone(),
        None if !widget.resizable => format!("{} (fixed)", widget.name),
        None => widget.name.clone(),
    }
}

/// The interactive canvas program behind the widget preview.
pub struct ProjectorEditor {
    /// Projector-monitor size in physical pixels.
    pub monitor: (f64, f64),
    pub widgets: Vec<WidgetBox>,
    /// Widgets the core did not place in this mode (dropped because they do
    /// not fit). They are listed but never drawn at a fabricated rect and
    /// cannot be moved or resized.
    pub not_placed: Vec<String>,
    pub selected: Option<String>,
    pub snap: bool,
    /// Flow-mode overlays and drop preview; `None` keeps legacy drag/resize.
    pub flow: Option<FlowCanvasInfo>,
    /// Cancellation epoch mirrored from the tab. A higher epoch clears a
    /// stale canvas drag even when the canvas itself never got the key event.
    pub flow_cancel_epoch: u64,
    /// Current preview zoom from the tab, used as the base for wheel zoom.
    pub preview_zoom: f32,
    /// Current preview pan in canvas-local pixels, shared with the fixed canvas.
    pub preview_pan: [f32; 2],
}

#[derive(Debug, Default)]
pub struct EditorState {
    drag: Option<DragState>,
    pan: Option<PanDrag>,
    hovered: Option<String>,
    flow_drag: Option<FlowDragState>,
    flow_resize: Option<FlowResizeState>,
    flow_cancel_epoch_seen: u64,
    alignment_guides: AlignmentGuides,
}

#[derive(Debug, Clone, Copy)]
struct PanDrag {
    screen_start: Point,
    pan_start: [f32; 2],
}

impl EditorState {
    fn sync_flow_cancel_epoch(&mut self, epoch: u64) -> bool {
        if self.flow_cancel_epoch_seen == epoch {
            return false;
        }
        self.flow_cancel_epoch_seen = epoch;
        self.flow_drag = None;
        self.flow_resize = None;
        self.hovered = None;
        self.alignment_guides = AlignmentGuides::default();
        true
    }
}

#[derive(Debug)]
struct FlowResizeState {
    uid: String,
    widget_name: String,
    corner: Corner,
    mapping: Mapping,
    orig_dst: [f64; 2],
    orig_size: [f64; 2],
    start_local: Point,
    last_pointer: [f64; 2],
    preview_dst: [f64; 2],
    preview_size: [f64; 2],
    activated: bool,
}

#[derive(Debug)]
struct FlowDragState {
    uid: String,
    widget_name: String,
    kind: FlowTokenKind,
    start_local: Point,
    grab_offset: [f64; 2],
    last_pointer: [f64; 2],
    activated: bool,
    box_size: [f64; 2],
}

/// A corner a resize drag starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy)]
enum DragKind {
    Move,
    Resize(Corner),
}

#[derive(Debug, Clone)]
struct DragState {
    name: String,
    kind: DragKind,
    start: (f64, f64),
    orig_dst: [f64; 2],
    size: [f64; 2],
    source_size: [f64; 2],
    anchor: Option<ProjectorAnchor>,
    aspect_locked: bool,
    aspect_ratio: Option<[f64; 2]>,
    mapping: Mapping,
}

#[derive(Debug, Clone, Copy)]
struct Mapping {
    scale: f32,
    origin: Point,
}

impl Mapping {
    fn project(&self, x: f64, y: f64) -> Point {
        Point::new(
            self.origin.x + x as f32 * self.scale,
            self.origin.y + y as f32 * self.scale,
        )
    }

    fn unproject(&self, point: Point) -> (f64, f64) {
        (
            ((point.x - self.origin.x) / self.scale) as f64,
            ((point.y - self.origin.y) / self.scale) as f64,
        )
    }

    fn size(&self, width: f64, height: f64) -> Size {
        Size::new(width as f32 * self.scale, height as f32 * self.scale)
    }

    fn rect(&self, dst: [f64; 2], size: [f64; 2]) -> [f64; 4] {
        let top_left = self.project(dst[0], dst[1]);
        let box_size = self.size(size[0], size[1]);
        [
            top_left.x as f64,
            top_left.y as f64,
            box_size.width as f64,
            box_size.height as f64,
        ]
    }

    fn output_rect(&self, rect: [f64; 4]) -> [f64; 4] {
        self.rect([rect[0], rect[1]], [rect[2], rect[3]])
    }
}

/// Compact lock chrome threshold: either dimension below the fixed output-px
/// limit puts the token into compact mode.
pub fn is_compact_lock_token(rect: [f64; 4]) -> bool {
    rect[2] < LOCK_TINY_WIDTH || rect[3] < LOCK_TINY_HEIGHT
}

/// Whether the lock toolbar for a token is visible. Gaps never show lock
/// chrome; standard tokens show it on hover/selection, compact tokens only on
/// selection (hover shows only an outline). A locked token keeps its lock
/// border/inset but does not keep the toolbar on screen permanently.
pub fn lock_chrome_visible(
    kind: FlowTokenKind,
    compact: bool,
    hovered: bool,
    selected: bool,
) -> bool {
    if kind != FlowTokenKind::Widget {
        return false;
    }
    if compact {
        selected
    } else {
        hovered || selected
    }
}

pub fn rect_overlap_area(a: [f64; 4], b: [f64; 4]) -> f64 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

pub fn rect_contains(rect: [f64; 4], x: f64, y: f64) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn clamp_num(value: f64, min: f64, max: f64) -> f64 {
    if max < min {
        min
    } else {
        value.clamp(min, max)
    }
}

/// Plan the outside toolbar for compact tokens: right, above or below the
/// token, clamped 4 screen px inside the viewport and scored by overlap
/// (token x100, game x10) so content is never hidden when another candidate
/// fits.
pub fn plan_compact_lock_toolbar(
    token: [f64; 4],
    game: Option<[f64; 4]>,
    viewport: [f64; 2],
) -> CompactToolbarPlan {
    let tw = LOCK_COMPACT_TOOLBAR_W;
    let th = LOCK_COMPACT_TOOLBAR_H;
    let pad = LOCK_TOOLBAR_GAP;
    let edge = LOCK_VIEWPORT_EDGE;
    let cx = token[0] + token[2] / 2.0;
    let cy = token[1] + token[3] / 2.0;
    let candidates = [
        (
            LockToolbarPlacement::Right,
            [token[0] + token[2] + pad, cy - th / 2.0, tw, th],
        ),
        (
            LockToolbarPlacement::Above,
            [cx - tw / 2.0, token[1] - pad - th, tw, th],
        ),
        (
            LockToolbarPlacement::Below,
            [cx - tw / 2.0, token[1] + token[3] + pad, tw, th],
        ),
    ];
    let mut chosen: Option<(f64, CompactToolbarPlan)> = None;
    for (index, (placement, raw)) in candidates.into_iter().enumerate() {
        let x = clamp_num(raw[0], edge, (viewport[0] - tw - edge).max(edge));
        let y = clamp_num(raw[1], edge, (viewport[1] - th - edge).max(edge));
        let clamped = (x - raw[0]).abs() > 1e-9 || (y - raw[1]).abs() > 1e-9;
        let rect = [x, y, tw, th];
        let token_overlap = rect_overlap_area(rect, token);
        let game_overlap = game.map_or(0.0, |game| rect_overlap_area(rect, game));
        let score = token_overlap * 100.0
            + game_overlap * 10.0
            + if clamped { 1.0 } else { 0.0 }
            + index as f64 * 0.001;
        if chosen
            .as_ref()
            .is_none_or(|(best_score, _)| score < *best_score)
        {
            chosen = Some((
                score,
                CompactToolbarPlan {
                    placement,
                    rect,
                    token_overlap,
                    game_overlap,
                    clamped,
                },
            ));
        }
    }
    chosen.map(|(_, plan)| plan).unwrap_or(CompactToolbarPlan {
        placement: LockToolbarPlacement::Right,
        rect: [edge, edge, tw, th],
        token_overlap: 0.0,
        game_overlap: 0.0,
        clamped: true,
    })
}

/// The corner chip fixed to a standard token's top-right edge.
pub fn plan_standard_lock_chip(token: [f64; 4], viewport: [f64; 2]) -> [f64; 4] {
    let w = LOCK_STANDARD_CHIP_W;
    let h = LOCK_STANDARD_CHIP_H;
    let x = token[0] + token[2] - w - 2.0;
    let y = token[1] + 2.0;
    let x = clamp_num(x, 0.0, (viewport[0] - w).max(0.0));
    let y = clamp_num(y, 0.0, (viewport[1] - h).max(0.0));
    [x, y, w, h]
}

/// Compute the complete lock chrome geometry (toolbar plus two 24x24 buttons)
/// for a widget token, in canvas-local screen pixels.
#[allow(clippy::too_many_arguments)]
pub fn lock_chrome_layout(
    token_output: [f64; 4],
    token_local: [f64; 4],
    kind: FlowTokenKind,
    hovered: bool,
    selected: bool,
    game_local: Option<[f64; 4]>,
    viewport: [f64; 2],
) -> Option<LockChromeLayout> {
    if kind != FlowTokenKind::Widget {
        return None;
    }
    let compact = is_compact_lock_token(token_output);
    if !lock_chrome_visible(kind, compact, hovered, selected) {
        return None;
    }
    let (mode, placement, toolbar) = if compact {
        let plan = plan_compact_lock_toolbar(token_local, game_local, viewport);
        (LockChromeMode::Compact, plan.placement, plan.rect)
    } else {
        (
            LockChromeMode::Standard,
            LockToolbarPlacement::Corner,
            plan_standard_lock_chip(token_local, viewport),
        )
    };
    let (padding, gap) = match mode {
        LockChromeMode::Standard => (LOCK_STANDARD_PADDING, LOCK_STANDARD_GAP),
        LockChromeMode::Compact => (LOCK_COMPACT_PADDING, LOCK_COMPACT_GAP),
    };
    let position = [
        toolbar[0] + padding,
        toolbar[1] + padding,
        LOCK_BUTTON_PX,
        LOCK_BUTTON_PX,
    ];
    let size = [
        position[0] + LOCK_BUTTON_PX + gap,
        position[1],
        LOCK_BUTTON_PX,
        LOCK_BUTTON_PX,
    ];
    Some(LockChromeLayout {
        mode,
        placement,
        toolbar,
        buttons: [
            LockButtonHit {
                kind: LockButtonKind::Position,
                rect: position,
            },
            LockButtonHit {
                kind: LockButtonKind::Size,
                rect: size,
            },
        ],
    })
}

/// Whether pointer movement from `start` to `current` (screen pixels) crosses
/// the flow drag threshold.
pub fn drag_threshold_exceeded(start: Point, current: Point) -> bool {
    let dx = current.x - start.x;
    let dy = current.y - start.y;
    dx * dx + dy * dy >= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX
}

/// The largest size that fits `monitor` into `available` while keeping the
/// monitor's aspect ratio. A degenerate monitor or box keeps the box (at least
/// 1x1) instead of dividing by zero.
pub fn fit_size(monitor: (f64, f64), available: (f32, f32)) -> Size {
    let (w, h) = monitor;
    if w <= 0.0 || h <= 0.0 || available.0 <= 0.0 || available.1 <= 0.0 {
        return Size::new(available.0.max(1.0), available.1.max(1.0));
    }
    let scale = (available.0 as f64 / w).min(available.1 as f64 / h);
    Size::new((w * scale) as f32, (h * scale) as f32)
}

pub const PREVIEW_MIN_ZOOM: f32 = 0.5;
pub const PREVIEW_MAX_ZOOM: f32 = 2.0;
const WHEEL_ZOOM_FACTOR: f32 = 1.1;

/// Converts a mouse-wheel delta into line-like zoom steps (40 scroll pixels
/// count as one line), matching the region picker canvas.
pub fn wheel_zoom_delta(delta: &mouse::ScrollDelta) -> f32 {
    match delta {
        mouse::ScrollDelta::Lines { y, .. } => *y,
        mouse::ScrollDelta::Pixels { y, .. } => *y / 40.0,
    }
}

pub fn wheel_zoom_factor(delta_y: f32) -> f32 {
    WHEEL_ZOOM_FACTOR.powf(delta_y)
}

/// Keeps the viewport centre fixed when the slider changes zoom. Pan is
/// measured in canvas-local pixels from the centred picture, so scaling it by
/// the zoom ratio keeps the same monitor point under the viewport centre.
pub fn centered_preview_pan(current_zoom: f32, next_zoom: f32, pan: [f32; 2]) -> [f32; 2] {
    if current_zoom <= 0.0 {
        return [0.0, 0.0];
    }
    let ratio = next_zoom / current_zoom;
    [pan[0] * ratio, pan[1] * ratio]
}

/// The canvas size at `zoom`, relative to the fitted size. Both axes are
/// multiplied by the same zoom, so the monitor's aspect ratio stays exact and
/// EyeZoom's non-square destination is never squared off.
pub fn canvas_size(monitor: (f64, f64), available: (f32, f32), zoom: f32) -> Size {
    let base = fit_size(monitor, available);
    let zoom = zoom.max(0.01);
    Size::new((base.width * zoom).max(1.0), (base.height * zoom).max(1.0))
}

/// The uniform scale and top-left origin that center `monitor` inside `size`.
/// The leftover letterbox space is split evenly, so the picture cannot drift to
/// one side as the canvas changes.
pub fn centered_mapping(monitor: (f64, f64), size: Size) -> (f32, Point) {
    let (w, h) = monitor;
    if w <= 0.0 || h <= 0.0 || size.width <= 0.0 || size.height <= 0.0 {
        return (1.0, Point::new(0.0, 0.0));
    }
    let scale = (size.width / w as f32)
        .min(size.height / h as f32)
        .max(0.0001);
    let origin = Point::new(
        (size.width - w as f32 * scale) / 2.0,
        (size.height - h as f32 * scale) / 2.0,
    );
    (scale, origin)
}

/// The shared projection of the monitor into a fixed canvas of `size` at the
/// given zoom and pan. This matches the region picker's `mapping_for`: zoom
/// scales around the monitor centre and pan shifts the view in local pixels.
fn mapping_for(monitor: (f64, f64), size: Size, zoom: f32, pan: Point) -> Mapping {
    let (base_scale, base_origin) = centered_mapping(monitor, size);
    let scale = (base_scale * zoom).max(0.0001);
    let grow = scale - base_scale;
    Mapping {
        scale,
        origin: Point::new(
            base_origin.x - monitor.0 as f32 * grow / 2.0 + pan.x,
            base_origin.y - monitor.1 as f32 * grow / 2.0 + pan.y,
        ),
    }
}

/// Zooms by `factor` while keeping the monitor point under `local` fixed.
/// Returns the new `(zoom, pan)`.
pub fn zoomed_preview_view(
    monitor: (f64, f64),
    size: Size,
    zoom: f32,
    pan: [f32; 2],
    local: Point,
    factor: f32,
) -> (f32, [f32; 2]) {
    let point = Point::new(pan[0], pan[1]);
    let before = mapping_for(monitor, size, zoom, point).unproject(local);
    let next_zoom = (zoom * factor).clamp(PREVIEW_MIN_ZOOM, PREVIEW_MAX_ZOOM);
    let projected = mapping_for(monitor, size, next_zoom, point).project(before.0, before.1);
    (
        next_zoom,
        [
            pan[0] + local.x - projected.x,
            pan[1] + local.y - projected.y,
        ],
    )
}

impl ProjectorEditor {
    fn mapping(&self, size: Size) -> Mapping {
        mapping_for(
            self.monitor,
            size,
            self.preview_zoom,
            Point::new(self.preview_pan[0], self.preview_pan[1]),
        )
    }

    fn hit(&self, x: f64, y: f64) -> Option<&WidgetBox> {
        self.widgets.iter().rev().find(|widget| {
            // The game reserve band (the virtual output's game area) is a
            // read-only reference, not a widget: clicking it selects nothing.
            widget.name != "game"
                && x >= widget.dst[0]
                && x <= widget.dst[0] + widget.size[0]
                && y >= widget.dst[1]
                && y <= widget.dst[1] + widget.size[1]
        })
    }

    fn resize_snap_candidates(&self, active: &str) -> ResizeSnapCandidates {
        let mut candidates = ResizeSnapCandidates {
            x_edges: vec![0.0, self.monitor.0 / 2.0, self.monitor.0],
            y_edges: vec![0.0, self.monitor.1 / 2.0, self.monitor.1],
            widths: Vec::new(),
            heights: Vec::new(),
        };
        if let Some(guides) = self.flow.as_ref().and_then(|flow| flow.guides) {
            candidates.x_edges.extend([guides.left_x, guides.right_x]);
            candidates.y_edges.push(guides.center_y);
        }
        for widget in self.widgets.iter().filter(|widget| widget.name != active) {
            let right = widget.dst[0] + widget.size[0];
            let bottom = widget.dst[1] + widget.size[1];
            candidates
                .x_edges
                .extend([widget.dst[0], right, widget.dst[0] + widget.size[0] / 2.0]);
            candidates.y_edges.extend([
                widget.dst[1],
                bottom,
                widget.dst[1] + widget.size[1] / 2.0,
            ]);
            candidates.widths.push(widget.size[0]);
            candidates.heights.push(widget.size[1]);
        }
        candidates
    }

    /// The resize handle under the pointer, if any. `threshold` is in
    /// projector-monitor pixels (convert from [`HANDLE_PX`] with the mapping).
    fn handle_at(&self, x: f64, y: f64, threshold: f64) -> Option<(&WidgetBox, Corner)> {
        self.widgets.iter().rev().find_map(|widget| {
            if !widget.resizable {
                return None;
            }
            nearest_corner(widget.dst, widget.size, x, y, threshold).map(|corner| (widget, corner))
        })
    }

    /// The selected flow widget token, if selection still names a widget flow
    /// token (not a gap, game pane or legacy box).
    fn selected_flow_widget(&self) -> Option<&WidgetBox> {
        let selected = self.selected.as_deref()?;
        self.widgets.iter().rev().find(|widget| {
            widget.name == selected
                && widget
                    .flow
                    .as_ref()
                    .is_some_and(|flow| flow.kind == FlowTokenKind::Widget)
        })
    }

    /// Corner resize handle of the selected flow widget under the pointer.
    ///
    /// This is checked before lock chrome and token dragging. The capture radius
    /// is `HANDLE_PX` screen pixels around a corner (10px); a 24px lock button
    /// starts 4px in from the token edge, so its centre sits 16px diagonally
    /// from a corner and stays outside this corner region and clickable.
    fn flow_resize_handle_at(
        &self,
        x: f64,
        y: f64,
        threshold: f64,
    ) -> Option<(&WidgetBox, Corner)> {
        let widget = self.selected_flow_widget()?;
        nearest_corner(widget.dst, widget.size, x, y, threshold).map(|corner| (widget, corner))
    }

    fn chrome_at(
        &self,
        state: &EditorState,
        mapping: &Mapping,
        viewport: [f64; 2],
        local: Point,
        output: (f64, f64),
    ) -> Option<(String, FlowTokenMeta, LockButtonKind)> {
        let game_local = self
            .flow
            .as_ref()
            .and_then(|flow| flow.game)
            .map(|rect| mapping.output_rect(rect));
        for widget in self.widgets.iter().rev() {
            let Some(flow) = &widget.flow else {
                continue;
            };
            let token_output = [widget.dst[0], widget.dst[1], widget.size[0], widget.size[1]];
            let hovered = state.hovered.as_deref() == Some(flow.uid.as_str())
                || rect_contains(token_output, output.0, output.1);
            let selected = flow.kind == FlowTokenKind::Widget
                && self.selected.as_deref() == Some(widget.name.as_str());
            let token_local = mapping.rect(widget.dst, widget.size);
            let Some(layout) = lock_chrome_layout(
                token_output,
                token_local,
                flow.kind,
                hovered,
                selected,
                game_local,
                viewport,
            ) else {
                continue;
            };
            for button in layout.buttons {
                if rect_contains(button.rect, local.x as f64, local.y as f64) {
                    return Some((widget.name.clone(), flow.clone(), button.kind));
                }
            }
        }
        None
    }

    fn update_flow(
        &self,
        state: &mut EditorState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let mapping = self.mapping(bounds.size());
        let viewport = [bounds.width as f64, bounds.height as f64];
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let local = cursor.position_in(bounds)?;
                let (world_x, world_y) = mapping.unproject(local);
                let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
                if let Some((widget, corner)) =
                    self.flow_resize_handle_at(world_x, world_y, threshold)
                {
                    let flow = widget.flow.as_ref()?;
                    if !widget.is_flow_resizable() {
                        state.flow_drag = None;
                        state.flow_resize = None;
                        return Some(
                            Action::publish(Message::FlowReject(
                                flow_resize_locked_reason(flow).to_string(),
                            ))
                            .and_capture(),
                        );
                    }
                    let uid = flow.uid.clone();
                    let widget_name = widget.name.clone();
                    let orig_dst = widget.dst;
                    let orig_size = widget.size;
                    state.drag = None;
                    state.flow_drag = None;
                    state.hovered = Some(uid.clone());
                    state.alignment_guides = AlignmentGuides::default();
                    state.flow_resize = Some(FlowResizeState {
                        uid,
                        widget_name,
                        corner,
                        mapping,
                        orig_dst,
                        orig_size,
                        start_local: local,
                        last_pointer: [world_x, world_y],
                        preview_dst: orig_dst,
                        preview_size: orig_size,
                        activated: false,
                    });
                    return Some(Action::capture());
                }
                if let Some((_, meta, kind)) =
                    self.chrome_at(state, &mapping, viewport, local, (world_x, world_y))
                {
                    let message = match kind {
                        LockButtonKind::Position => Message::FlowLockPosition {
                            zone: meta.zone,
                            row: meta.row,
                            col: meta.col,
                        },
                        LockButtonKind::Size => Message::FlowLockSize {
                            zone: meta.zone,
                            row: meta.row,
                            col: meta.col,
                        },
                    };
                    return Some(Action::publish(message).and_capture());
                }
                let Some(hit) = self.hit(world_x, world_y) else {
                    return Some(Action::publish(Message::PreviewClear).and_capture());
                };
                let Some(flow) = hit.flow.clone() else {
                    let name = hit.name.clone();
                    return Some(Action::publish(Message::PreviewSelect(name)).and_capture());
                };
                let widget_name = hit.name.clone();
                let dst = hit.dst;
                let size = hit.size;
                if !hit.is_flow_draggable() {
                    let already_selected = flow.kind == FlowTokenKind::Widget
                        && self.selected.as_deref() == Some(widget_name.as_str());
                    if flow.kind == FlowTokenKind::Widget && !already_selected {
                        return Some(
                            Action::publish(Message::PreviewSelect(widget_name)).and_capture(),
                        );
                    }
                    return Some(
                        Action::publish(Message::FlowReject(
                            "Position is locked – unlock it first.".to_string(),
                        ))
                        .and_capture(),
                    );
                }
                state.drag = None;
                state.flow_resize = None;
                state.hovered = Some(flow.uid.clone());
                state.alignment_guides = AlignmentGuides::default();
                state.flow_drag = Some(FlowDragState {
                    uid: flow.uid.clone(),
                    widget_name: widget_name.clone(),
                    kind: flow.kind,
                    start_local: local,
                    grab_offset: [world_x - dst[0], world_y - dst[1]],
                    last_pointer: [world_x, world_y],
                    activated: false,
                    box_size: size,
                });
                if flow.kind == FlowTokenKind::Widget {
                    Some(Action::publish(Message::PreviewSelect(widget_name)).and_capture())
                } else {
                    Some(Action::capture())
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.flow_resize.is_some() {
                    let Some(local) = cursor.position_in(bounds) else {
                        state.alignment_guides = AlignmentGuides::default();
                        return Some(Action::request_redraw().and_capture());
                    };
                    let candidates = state
                        .flow_resize
                        .as_ref()
                        .map(|resize| self.resize_snap_candidates(&resize.widget_name))
                        .unwrap_or_default();
                    let resize = state.flow_resize.as_mut()?;
                    let (world_x, world_y) = resize.mapping.unproject(local);
                    let preview = compute_flow_resize_preview_snapped(
                        resize.orig_dst,
                        resize.orig_size,
                        resize.corner,
                        [world_x, world_y],
                        self.monitor,
                        self.snap,
                        &candidates,
                    );
                    resize.preview_dst = preview.dst;
                    resize.preview_size = preview.size;
                    resize.last_pointer = [world_x, world_y];
                    if !resize.activated && drag_threshold_exceeded(resize.start_local, local) {
                        resize.activated = true;
                    }
                    state.alignment_guides = preview.guides;
                    return Some(Action::request_redraw().and_capture());
                }
                if state.flow_drag.is_some() {
                    let Some(local) = cursor.position_in(bounds) else {
                        state.flow_drag = None;
                        state.hovered = None;
                        state.alignment_guides = AlignmentGuides::default();
                        return Some(Action::publish(Message::FlowDragCancel).and_capture());
                    };
                    let (world_x, world_y) = mapping.unproject(local);
                    let drag = state.flow_drag.as_mut()?;
                    drag.last_pointer = [world_x, world_y];
                    if !drag.activated && drag_threshold_exceeded(drag.start_local, local) {
                        drag.activated = true;
                    }
                    if drag.activated {
                        let uid = drag.uid.clone();
                        return Some(
                            Action::publish(Message::FlowDragHover {
                                uid,
                                pointer: [world_x, world_y],
                            })
                            .and_capture(),
                        );
                    }
                    return Some(Action::capture());
                }
                let next = cursor.position_in(bounds).and_then(|local| {
                    let (world_x, world_y) = mapping.unproject(local);
                    self.hit(world_x, world_y)
                        .and_then(|widget| widget.flow.as_ref().map(|flow| flow.uid.clone()))
                });
                if state.hovered != next {
                    state.hovered = next;
                    Some(Action::request_redraw())
                } else {
                    None
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(resize) = state.flow_resize.take() {
                    state.alignment_guides = AlignmentGuides::default();
                    if cursor.position_in(bounds).is_none() {
                        return Some(Action::request_redraw().and_capture());
                    }
                    let changed = (resize.preview_size[0] - resize.orig_size[0]).abs() > 0.5
                        || (resize.preview_size[1] - resize.orig_size[1]).abs() > 0.5;
                    if resize.activated && changed {
                        return Some(
                            Action::publish(Message::FlowResizeCommit {
                                uid: resize.uid,
                                size: [resize.preview_size[0], resize.preview_size[1]],
                            })
                            .and_capture(),
                        );
                    }
                    return Some(Action::request_redraw().and_capture());
                }
                let drag = state.flow_drag.take()?;
                state.alignment_guides = AlignmentGuides::default();
                if cursor.position_in(bounds).is_none() {
                    return Some(Action::publish(Message::FlowDragCancel).and_capture());
                }
                if drag.activated {
                    Some(
                        Action::publish(Message::FlowTokenDrop {
                            uid: drag.uid,
                            pointer: drag.last_pointer,
                        })
                        .and_capture(),
                    )
                } else if drag.kind == FlowTokenKind::Gap {
                    Some(Action::publish(Message::PreviewClear).and_capture())
                } else {
                    Some(Action::capture())
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                if state.flow_drag.take().is_some() || state.flow_resize.take().is_some() {
                    state.hovered = None;
                    state.alignment_guides = AlignmentGuides::default();
                    Some(Action::publish(Message::FlowDragCancel).and_capture())
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

fn nearest_corner(dst: [f64; 2], size: [f64; 2], x: f64, y: f64, threshold: f64) -> Option<Corner> {
    corner_positions(dst, size)
        .into_iter()
        .filter_map(|(corner, position)| {
            let dx = x - position[0];
            let dy = y - position[1];
            (dx.abs() <= threshold && dy.abs() <= threshold).then_some((corner, dx * dx + dy * dy))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(corner, _)| corner)
}

/// The four corner positions of a widget, in projector-monitor pixels.
fn corner_positions(dst: [f64; 2], size: [f64; 2]) -> [(Corner, [f64; 2]); 4] {
    [
        (Corner::TopLeft, dst),
        (Corner::TopRight, [dst[0] + size[0], dst[1]]),
        (Corner::BottomLeft, [dst[0], dst[1] + size[1]]),
        (Corner::BottomRight, [dst[0] + size[0], dst[1] + size[1]]),
    ]
}

/// Error shown when pressing a locked token's resize handle. Position locks
/// block resizing too because the box cannot move.
fn flow_resize_locked_reason(flow: &FlowTokenMeta) -> &'static str {
    if flow.position_locked || flow.fixed || flow.locks.position {
        "Position is locked – unlock it first."
    } else {
        "Size is locked – unlock it first."
    }
}

fn resize_interaction(corner: Corner) -> mouse::Interaction {
    match corner {
        Corner::TopLeft | Corner::BottomRight => mouse::Interaction::ResizingDiagonallyDown,
        Corner::TopRight | Corner::BottomLeft => mouse::Interaction::ResizingDiagonallyUp,
    }
}

impl canvas::Program<Message> for ProjectorEditor {
    type State = EditorState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event {
            let dy = wheel_zoom_delta(delta);
            if dy == 0.0 {
                return None;
            }
            let local = cursor.position_in(bounds)?;
            let (zoom, pan) = zoomed_preview_view(
                self.monitor,
                bounds.size(),
                self.preview_zoom,
                self.preview_pan,
                local,
                wheel_zoom_factor(dy),
            );
            return Some(Action::publish(Message::PreviewView { zoom, pan }).and_capture());
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if state.drag.is_some() || state.flow_drag.is_some() || state.flow_resize.is_some()
                {
                    return None;
                }
                let local = cursor.position_in(bounds)?;
                state.pan = Some(PanDrag {
                    screen_start: local,
                    pan_start: self.preview_pan,
                });
                return Some(Action::capture());
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.pan.is_some() => {
                let local = cursor.position_in(bounds)?;
                let drag = state.pan?;
                let pan = [
                    drag.pan_start[0] + local.x - drag.screen_start.x,
                    drag.pan_start[1] + local.y - drag.screen_start.y,
                ];
                return Some(
                    Action::publish(Message::PreviewView {
                        zoom: self.preview_zoom,
                        pan,
                    })
                    .and_capture(),
                );
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle)) => {
                if state.pan.take().is_some() {
                    return Some(Action::request_redraw().and_capture());
                }
                return None;
            }
            _ => {}
        }
        if self.flow.is_some() {
            if state.sync_flow_cancel_epoch(self.flow_cancel_epoch) {
                return Some(Action::request_redraw());
            }
            return self.update_flow(state, event, bounds, cursor);
        }
        let mapping = self.mapping(bounds.size());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let local = cursor.position_in(bounds)?;
                let (world_x, world_y) = mapping.unproject(local);
                let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
                if let Some((widget, corner)) = self.handle_at(world_x, world_y, threshold) {
                    let name = widget.name.clone();
                    state.alignment_guides = AlignmentGuides::default();
                    state.drag = Some(DragState {
                        name: name.clone(),
                        kind: DragKind::Resize(corner),
                        start: (world_x, world_y),
                        orig_dst: widget.dst,
                        size: widget.size,
                        source_size: widget.source_size,
                        anchor: widget.anchor,
                        aspect_locked: widget.aspect_locked,
                        aspect_ratio: widget.aspect_ratio,
                        mapping,
                    });
                    return Some(Action::publish(Message::PreviewSelect(name)).and_capture());
                }
                let hit = self.hit(world_x, world_y)?;
                let name = hit.name.clone();
                if hit.movable {
                    state.alignment_guides = AlignmentGuides::default();
                    state.drag = Some(DragState {
                        name: name.clone(),
                        kind: DragKind::Move,
                        start: (world_x, world_y),
                        orig_dst: hit.dst,
                        size: hit.size,
                        source_size: hit.source_size,
                        anchor: hit.anchor,
                        aspect_locked: hit.aspect_locked,
                        aspect_ratio: hit.aspect_ratio,
                        mapping,
                    });
                    Some(Action::publish(Message::PreviewSelect(name)).and_capture())
                } else {
                    Some(Action::publish(Message::PreviewSelect(name)))
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let drag = state.drag.clone()?;
                let Some(local) = cursor.position_in(bounds) else {
                    state.alignment_guides = AlignmentGuides::default();
                    return Some(Action::capture());
                };
                let (world_x, world_y) = drag.mapping.unproject(local);
                match drag.kind {
                    DragKind::Move => {
                        state.alignment_guides = AlignmentGuides::default();
                        let raw = [
                            drag.orig_dst[0] + (world_x - drag.start.0),
                            drag.orig_dst[1] + (world_y - drag.start.1),
                        ];
                        let target = (drag.size[0].round() as i64, drag.size[1].round() as i64);
                        let (anchor, offset) =
                            drag_to_override(self.monitor, target, raw, self.snap);
                        // Freeze the current effective zoom when moving a widget
                        // that the automatic layout had sized for us, so pinning
                        // it does not silently shrink it to 1x.
                        let zoom = freeze_zoom(drag.source_size, drag.size);
                        Some(
                            Action::publish(Message::PreviewDrag {
                                name: drag.name.clone(),
                                anchor,
                                offset,
                                zoom,
                            })
                            .and_capture(),
                        )
                    }
                    DragKind::Resize(corner) => {
                        let target =
                            resize_target(corner, drag.orig_dst, drag.size, [world_x, world_y]);
                        let candidates = self.resize_snap_candidates(&drag.name);
                        let result = resize_manual_size_snapped(
                            drag.orig_dst,
                            drag.size,
                            corner,
                            target,
                            drag.aspect_locked,
                            drag.aspect_ratio,
                            self.monitor,
                            self.snap,
                            &candidates,
                        );
                        let size = result.size;
                        state.alignment_guides = result.guides;
                        let dst = resize_dst(
                            corner,
                            drag.orig_dst,
                            drag.size,
                            [size[0] as f64, size[1] as f64],
                        );
                        let monitor_px = (
                            self.monitor.0.round().max(1.0) as u32,
                            self.monitor.1.round().max(1.0) as u32,
                        );
                        let target = (size[0] as i64, size[1] as i64);
                        let dst = [dst[0].round() as i64, dst[1].round() as i64];
                        let anchor = drag
                            .anchor
                            .unwrap_or_else(|| anchor_for_dst(monitor_px, target, dst));
                        let offset = to_1080p(
                            monitor_px.1,
                            offset_for_anchor(monitor_px, target, anchor, dst),
                        );
                        Some(
                            Action::publish(Message::PreviewResizePlaced {
                                name: drag.name.clone(),
                                size,
                                anchor,
                                offset,
                            })
                            .and_capture(),
                        )
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.drag.take().is_some() {
                    state.alignment_guides = AlignmentGuides::default();
                    Some(Action::request_redraw().and_capture())
                } else {
                    None
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                if state.drag.take().is_some() {
                    state.alignment_guides = AlignmentGuides::default();
                    Some(Action::request_redraw().and_capture())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let epoch_matches = state.flow_cancel_epoch_seen == self.flow_cancel_epoch;
        let active_resize = epoch_matches
            .then_some(state.flow_resize.as_ref())
            .flatten();
        // Keep the mapping stable while dragging so the picture does not
        // rescale underneath the pointer.
        let mapping = state
            .drag
            .as_ref()
            .map(|drag| drag.mapping)
            .or_else(|| active_resize.map(|resize| resize.mapping))
            .unwrap_or_else(|| self.mapping(bounds.size()));

        let origin = mapping.project(0.0, 0.0);
        let size = mapping.size(self.monitor.0, self.monitor.1);
        frame.fill_rectangle(origin, size, style::bg());
        frame.stroke_rectangle(
            origin,
            size,
            Stroke::default().with_color(style::border_strong()),
        );

        let flow_info = self.flow.as_ref();
        let drop_zone = flow_info
            .and_then(|info| info.drop.as_ref())
            .and_then(|drop| match &drop.target {
                FlowDropTarget::NewRow { zone, .. } => Some(zone.as_str()),
                _ => None,
            });
        if let Some(info) = flow_info {
            draw_flow_prelude(&mut frame, &mapping, self.monitor, info, drop_zone);
        }

        let flow_drag_active = epoch_matches && state.flow_drag.is_some();
        let active_drag = epoch_matches
            .then_some(state.flow_drag.as_ref())
            .flatten()
            .filter(|drag| drag.activated);
        let active_drag_uid = active_drag.map(|drag| drag.uid.as_str());
        let drop_preview = flow_info.and_then(|info| info.drop.as_ref());
        let drop_is_gap = drop_preview
            .is_some_and(|preview| matches!(preview.target, FlowDropTarget::Gap { .. }));
        let proposal = drop_preview
            .map(|preview| &preview.proposal)
            .filter(|proposal| !proposal.is_empty());

        for widget in &self.widgets {
            if let Some(flow) = &widget.flow {
                let mut display_dst = widget.dst;
                let mut display_size = widget.size;
                let mut muted_drag_source = false;
                let mut gap_source = false;
                if let Some(drag_uid) = active_drag_uid {
                    if flow.uid == drag_uid {
                        if drop_is_gap {
                            gap_source = true;
                        } else {
                            muted_drag_source = true;
                        }
                    } else if let Some(proposal) = proposal {
                        let Some(rect) = proposal.get(&flow.uid) else {
                            continue;
                        };
                        display_dst = [rect.x as f64, rect.y as f64];
                        display_size = [rect.w as f64, rect.h as f64];
                    }
                }
                let top_left = mapping.project(display_dst[0], display_dst[1]);
                let box_size = mapping.size(display_size[0], display_size[1]);
                if muted_drag_source {
                    frame.fill_rectangle(top_left, box_size, with_alpha(style::muted(), 0.06));
                    frame.stroke_rectangle(
                        top_left,
                        box_size,
                        dashed_stroke(with_alpha(style::muted(), 0.55), 1.5),
                    );
                    continue;
                }
                let selected = flow.kind == FlowTokenKind::Widget
                    && self.selected.as_deref() == Some(widget.name.as_str());
                let hovered = epoch_matches && state.hovered.as_deref() == Some(flow.uid.as_str());
                let resize_source = active_resize.is_some_and(|resize| resize.uid == flow.uid);
                if widget.is_flow_gap() || gap_source {
                    let fill = Color {
                        a: if hovered || gap_source { 0.18 } else { 0.10 },
                        ..style::muted()
                    };
                    frame.fill_rectangle(top_left, box_size, fill);
                    frame.stroke_rectangle(
                        top_left,
                        box_size,
                        dashed_stroke(with_alpha(style::muted(), 0.9), 1.5),
                    );
                } else {
                    let widget_rect = [
                        display_dst[0],
                        display_dst[1],
                        display_size[0],
                        display_size[1],
                    ];
                    let conflict = flow_info.is_some_and(|info| {
                        info.conflicts
                            .iter()
                            .any(|conflict| rect_overlap_area(conflict.rect, widget_rect) > 0.0)
                    });
                    let fill = Color {
                        a: if resize_source {
                            0.10
                        } else if selected {
                            0.32
                        } else {
                            0.18
                        },
                        ..style::accent()
                    };
                    frame.fill_rectangle(top_left, box_size, fill);
                    let position_locked = flow.position_locked || flow.fixed || flow.locks.position;
                    let border = if conflict {
                        style::danger()
                    } else if selected || hovered || position_locked {
                        style::accent_strong()
                    } else {
                        style::accent()
                    };
                    frame.stroke_rectangle(
                        top_left,
                        box_size,
                        Stroke::default().with_color(border).with_width(
                            if (selected || hovered || conflict) && !resize_source {
                                2.0
                            } else {
                                1.0
                            },
                        ),
                    );
                    if position_locked {
                        let inset = 2.5_f32;
                        if box_size.width > inset * 2.0 && box_size.height > inset * 2.0 {
                            frame.stroke_rectangle(
                                Point::new(top_left.x + inset, top_left.y + inset),
                                Size::new(
                                    box_size.width - inset * 2.0,
                                    box_size.height - inset * 2.0,
                                ),
                                Stroke::default()
                                    .with_color(style::accent_strong())
                                    .with_width(1.5),
                            );
                        }
                    }
                    if flow.locks.size {
                        let expand = 2.0_f32;
                        frame.stroke_rectangle(
                            Point::new(top_left.x - expand, top_left.y - expand),
                            Size::new(
                                box_size.width + expand * 2.0,
                                box_size.height + expand * 2.0,
                            ),
                            Stroke::default().with_color(style::warn()).with_width(1.5),
                        );
                    }
                }
                let drawn = box_size.width.min(box_size.height);
                if drawn >= 10.0 {
                    let font = (drawn * 0.22).clamp(8.0, 16.0);
                    let label = if gap_source && !widget.is_flow_gap() {
                        format!("{} (gap)", widget.name)
                    } else {
                        token_label(widget)
                    };
                    frame.fill_text(Text {
                        content: label,
                        position: Point::new(
                            top_left.x + box_size.width / 2.0,
                            top_left.y + box_size.height / 2.0,
                        ),
                        color: style::text_color(),
                        size: Pixels(font),
                        align_x: alignment::Horizontal::Center.into(),
                        align_y: alignment::Vertical::Center,
                        ..Text::default()
                    });
                }
                if selected
                    && flow.kind == FlowTokenKind::Widget
                    && !flow_drag_active
                    && active_resize.is_none()
                {
                    let screen_rect = mapping.rect(widget.dst, widget.size);
                    draw_flow_handles(&mut frame, screen_rect, flow.is_flow_resizable());
                }
                continue;
            }

            let top_left = mapping.project(widget.dst[0], widget.dst[1]);
            let box_size = mapping.size(widget.size[0], widget.size[1]);
            let selected = self.selected.as_deref() == Some(widget.name.as_str());
            // The game widget is centred and size-derived; draw it muted so
            // the fixed special case is visible at a glance.
            let fill = if !widget.resizable {
                Color {
                    a: 0.10,
                    ..style::muted()
                }
            } else if selected {
                Color {
                    a: 0.32,
                    ..style::accent()
                }
            } else {
                Color {
                    a: 0.18,
                    ..style::accent()
                }
            };
            let border = if !widget.resizable {
                style::border_strong()
            } else if selected {
                style::accent_strong()
            } else {
                style::accent()
            };
            frame.fill_rectangle(top_left, box_size, fill);
            frame.stroke_rectangle(
                top_left,
                box_size,
                Stroke::default()
                    .with_color(border)
                    .with_width(if selected && widget.resizable {
                        2.0
                    } else {
                        1.0
                    }),
            );

            if selected && widget.resizable {
                let handle = (box_size.width.min(box_size.height) * 0.10).clamp(4.0, 10.0);
                for position in [
                    top_left,
                    Point::new(top_left.x + box_size.width, top_left.y),
                    Point::new(top_left.x, top_left.y + box_size.height),
                    Point::new(top_left.x + box_size.width, top_left.y + box_size.height),
                ] {
                    let corner = Point::new(position.x - handle / 2.0, position.y - handle / 2.0);
                    frame.fill_rectangle(corner, Size::new(handle, handle), style::accent_strong());
                    frame.stroke_rectangle(
                        corner,
                        Size::new(handle, handle),
                        Stroke::default().with_color(style::text_color()),
                    );
                }
            }

            let drawn = box_size.width.min(box_size.height);
            if drawn >= 14.0 {
                let font = (drawn * 0.22).clamp(9.0, 16.0);
                frame.fill_text(Text {
                    content: token_label(widget),
                    position: Point::new(
                        top_left.x + box_size.width / 2.0,
                        top_left.y + box_size.height / 2.0,
                    ),
                    color: style::text_color(),
                    size: Pixels(font),
                    align_x: alignment::Horizontal::Center.into(),
                    align_y: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }

        if let Some(info) = flow_info {
            draw_flow_conflicts(&mut frame, &mapping, info);
            if epoch_matches {
                draw_flow_insertion_bars(&mut frame, self, state, &mapping, info);
                draw_flow_drop(&mut frame, self, state, &mapping, bounds, info);
            }
            draw_flow_lock_chrome(&mut frame, self, state, &mapping, bounds, info);
            if epoch_matches {
                draw_flow_ghost(&mut frame, state, &mapping, info);
            }
            if let Some(resize) = active_resize {
                draw_flow_resize_preview(&mut frame, resize, &mapping, bounds);
            }
        }

        let guides = if flow_info.is_some() && !epoch_matches {
            AlignmentGuides::default()
        } else {
            state.alignment_guides
        };
        draw_alignment_guides(&mut frame, &mapping, self.monitor, guides);

        // Widgets the core dropped are shown as a muted list, not as boxes:
        // there is no real dst/size to draw, and drawing one would invent
        // geometry the runtime never produced.
        if !self.not_placed.is_empty() {
            let mut y = 6.0_f32;
            frame.fill_text(Text {
                content: "Not placed by the core:".to_string(),
                position: Point::new(6.0, y),
                color: style::muted(),
                size: Pixels(11.0),
                ..Text::default()
            });
            y += 14.0;
            for name in &self.not_placed {
                frame.fill_text(Text {
                    content: name.clone(),
                    position: Point::new(16.0, y),
                    color: style::text_color(),
                    size: Pixels(11.0),
                    ..Text::default()
                });
                y += 13.0;
            }
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.pan.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if self.flow.is_some() {
            let epoch_matches = state.flow_cancel_epoch_seen == self.flow_cancel_epoch;
            if state.flow_drag.is_some() && epoch_matches {
                let blocked = self
                    .flow
                    .as_ref()
                    .and_then(|info| info.drop.as_ref())
                    .is_some_and(|drop| matches!(drop.target, FlowDropTarget::Blocked { .. }));
                return if blocked {
                    mouse::Interaction::NotAllowed
                } else {
                    mouse::Interaction::Grabbing
                };
            }
            if let Some(resize) = state.flow_resize.as_ref().filter(|_| epoch_matches) {
                return resize_interaction(resize.corner);
            }
            let mapping = self.mapping(bounds.size());
            if let Some(point) = cursor.position_in(bounds) {
                let (x, y) = mapping.unproject(point);
                let viewport = [bounds.width as f64, bounds.height as f64];
                let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
                if let Some((widget, corner)) = self.flow_resize_handle_at(x, y, threshold) {
                    return if widget.is_flow_resizable() {
                        resize_interaction(corner)
                    } else {
                        mouse::Interaction::NotAllowed
                    };
                }
                if self
                    .chrome_at(state, &mapping, viewport, point, (x, y))
                    .is_some()
                {
                    return mouse::Interaction::Pointer;
                }
                if let Some(widget) = self.hit(x, y) {
                    if widget.flow.is_some() {
                        return if widget.is_flow_draggable() {
                            mouse::Interaction::Grab
                        } else {
                            mouse::Interaction::NotAllowed
                        };
                    }
                    return mouse::Interaction::NotAllowed;
                }
            }
            return mouse::Interaction::default();
        }
        if let Some(drag) = &state.drag {
            return match drag.kind {
                DragKind::Move => mouse::Interaction::Grabbing,
                DragKind::Resize(corner) => resize_interaction(corner),
            };
        }
        let mapping = self.mapping(bounds.size());
        if let Some(point) = cursor.position_in(bounds) {
            let (x, y) = mapping.unproject(point);
            let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
            if let Some((_, corner)) = self.handle_at(x, y, threshold) {
                return resize_interaction(corner);
            }
            if let Some(widget) = self.hit(x, y) {
                return if widget.movable {
                    mouse::Interaction::Grab
                } else {
                    mouse::Interaction::NotAllowed
                };
            }
        }
        mouse::Interaction::default()
    }
}

fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

fn dashed_stroke(color: Color, width: f32) -> Stroke<'static> {
    let mut stroke = Stroke::default().with_color(color).with_width(width);
    stroke.line_dash = LineDash {
        segments: &DASH_SEGMENTS,
        offset: 0,
    };
    stroke
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn draw_flow_prelude(
    frame: &mut Frame,
    mapping: &Mapping,
    monitor: (f64, f64),
    info: &FlowCanvasInfo,
    active_zone: Option<&str>,
) {
    if let Some(guides) = info.guides {
        let origin = mapping.project(0.0, 0.0);
        let span = mapping.size(monitor.0, monitor.1);
        let span_w = span.width;
        let span_h = span.height;
        let left_x = mapping.project(guides.left_x, 0.0).x;
        let right_x = mapping.project(guides.right_x, 0.0).x;
        let center_y = mapping.project(0.0, guides.center_y).y;
        for x in [left_x, right_x] {
            if x >= origin.x && x <= origin.x + span_w {
                frame.fill_rectangle(
                    Point::new(x, origin.y),
                    Size::new(1.0, span_h),
                    with_alpha(style::accent(), 0.20),
                );
            }
        }
        if center_y >= origin.y && center_y <= origin.y + span_h {
            frame.fill_rectangle(
                Point::new(origin.x, center_y),
                Size::new(span_w, 1.0),
                with_alpha(style::accent(), 0.12),
            );
        }
    }
    for zone in &info.zones {
        let rect = mapping.output_rect(zone.rect);
        let top_left = Point::new(rect[0] as f32, rect[1] as f32);
        let size = Size::new(rect[2] as f32, rect[3] as f32);
        if size.width <= 0.0 || size.height <= 0.0 {
            continue;
        }
        let active = active_zone == Some(zone.key.as_str());
        if active {
            frame.fill_rectangle(top_left, size, with_alpha(style::accent(), 0.07));
        }
        frame.stroke_rectangle(
            top_left,
            size,
            if active {
                Stroke::default()
                    .with_color(with_alpha(style::accent_strong(), 0.9))
                    .with_width(2.0)
            } else {
                dashed_stroke(with_alpha(style::muted(), 0.35), 1.0)
            },
        );
        if size.width > 40.0 && size.height > 16.0 {
            frame.fill_text(Text {
                content: zone.label.clone(),
                position: Point::new(top_left.x + 4.0, top_left.y + 3.0),
                color: with_alpha(style::muted(), 0.95),
                size: Pixels(10.0),
                ..Text::default()
            });
        }
    }
    if let Some(game) = info.game {
        let rect = mapping.output_rect(game);
        let top_left = Point::new(rect[0] as f32, rect[1] as f32);
        let size = Size::new(rect[2] as f32, rect[3] as f32);
        frame.fill_rectangle(top_left, size, with_alpha(style::accent(), 0.06));
        frame.stroke_rectangle(
            top_left,
            size,
            dashed_stroke(with_alpha(style::accent(), 0.55), 1.0),
        );
        if size.width > 40.0 && size.height > 16.0 {
            frame.fill_text(Text {
                content: "game".to_string(),
                position: Point::new(
                    top_left.x + size.width / 2.0,
                    top_left.y + size.height / 2.0,
                ),
                color: with_alpha(style::accent(), 0.85),
                size: Pixels(11.0),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

fn draw_flow_conflicts(frame: &mut Frame, mapping: &Mapping, info: &FlowCanvasInfo) {
    for conflict in &info.conflicts {
        let rect = mapping.output_rect(conflict.rect);
        let top_left = Point::new(rect[0] as f32, rect[1] as f32);
        let size = Size::new(rect[2] as f32, rect[3] as f32);
        frame.fill_rectangle(top_left, size, with_alpha(style::danger(), 0.14));
        frame.stroke_rectangle(
            top_left,
            size,
            Stroke::default()
                .with_color(style::danger())
                .with_width(2.0),
        );
        if size.width > 24.0 && size.height > 12.0 {
            frame.fill_text(Text {
                content: format!("⚠ {}", truncate_label(&conflict.message, 48)),
                position: Point::new(top_left.x + 2.0, top_left.y + 2.0),
                color: style::danger(),
                size: Pixels(9.0),
                ..Text::default()
            });
        }
    }
}

/// Computes the explicit top/bottom insertion bars for every non-empty zone.
/// All geometry comes from committed zones and flow token boxes; the 24-px
/// bar height is a screen measure converted with the canvas mapping scale.
pub fn flow_insertion_bars(
    info: &FlowCanvasInfo,
    widgets: &[WidgetBox],
    scale: f64,
) -> Vec<FlowInsertionBar> {
    let Some(drop) = info.drop.as_ref() else {
        return Vec::new();
    };
    if !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let bar_height = FLOW_INSERTION_BAR_PX / scale;
    let target = match &drop.target {
        FlowDropTarget::NewRow { zone, row_index } => Some((zone.as_str(), *row_index)),
        _ => None,
    };
    let mut bars = Vec::new();
    for zone in &info.zones {
        let zone_rect = zone.rect;
        if zone_rect[2] <= 0.0 || zone_rect[3] <= 0.0 {
            continue;
        }
        let mut rows: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
        for widget in widgets {
            let Some(flow) = &widget.flow else {
                continue;
            };
            if flow.zone != zone.key {
                continue;
            }
            let top = widget.dst[1];
            let bottom = top + widget.size[1];
            let entry = rows.entry(flow.row).or_insert((top, bottom));
            entry.0 = entry.0.min(top);
            entry.1 = entry.1.max(bottom);
        }
        if rows.is_empty() {
            continue;
        }
        let row_count = rows.len();
        let first_row_top = rows
            .values()
            .map(|(top, _)| *top)
            .fold(f64::INFINITY, f64::min);
        let last_row_bottom = rows
            .values()
            .map(|(_, bottom)| *bottom)
            .fold(f64::NEG_INFINITY, f64::max);
        let height = bar_height.min(zone_rect[3]);
        if height <= 0.0 {
            continue;
        }
        let max_y = zone_rect[1] + zone_rect[3] - height;
        let top_y = (first_row_top - height).clamp(zone_rect[1], max_y);
        let bottom_y = last_row_bottom.clamp(zone_rect[1], max_y);
        let (bar_x, bar_width) = if info.guides.is_some() && is_side_zone(&zone.key) {
            let content_left = widgets
                .iter()
                .filter(|widget| {
                    widget
                        .flow
                        .as_ref()
                        .is_some_and(|flow| flow.zone == zone.key)
                })
                .map(|widget| widget.dst[0])
                .fold(f64::INFINITY, f64::min);
            let content_right = widgets
                .iter()
                .filter(|widget| {
                    widget
                        .flow
                        .as_ref()
                        .is_some_and(|flow| flow.zone == zone.key)
                })
                .map(|widget| widget.dst[0] + widget.size[0])
                .fold(f64::NEG_INFINITY, f64::max);
            let zone_left = zone_rect[0];
            let zone_right = zone_rect[0] + zone_rect[2];
            let x0 = content_left.clamp(zone_left, zone_right);
            let x1 = content_right.clamp(x0, zone_right);
            if x1 > x0 {
                (x0, x1 - x0)
            } else {
                (zone_rect[0], zone_rect[2])
            }
        } else {
            (zone_rect[0], zone_rect[2])
        };
        let active_top = target == Some((zone.key.as_str(), 0));
        let active_bottom = target.is_some_and(|(target_zone, row_index)| {
            target_zone == zone.key && row_index >= row_count
        });
        for (edge, y, label, active, row_index) in [
            (
                FlowInsertionEdge::Top,
                top_y,
                FLOW_INSERTION_TOP_LABEL,
                active_top,
                0,
            ),
            (
                FlowInsertionEdge::Bottom,
                bottom_y,
                FLOW_INSERTION_BOTTOM_LABEL,
                active_bottom,
                row_count,
            ),
        ] {
            bars.push(FlowInsertionBar {
                zone: zone.key.clone(),
                edge,
                rect: [bar_x, y, bar_width, height],
                label,
                active,
                row_index,
                row_count,
            });
        }
    }
    bars
}

fn new_row_boundary_y(
    widgets: &[WidgetBox],
    zone: &str,
    row_index: usize,
    zone_rect: [f64; 4],
) -> f64 {
    let mut rows: std::collections::BTreeMap<usize, (f64, f64)> = std::collections::BTreeMap::new();
    for widget in widgets {
        let Some(flow) = &widget.flow else {
            continue;
        };
        if flow.zone != zone {
            continue;
        }
        let top = widget.dst[1];
        let bottom = widget.dst[1] + widget.size[1];
        let entry = rows.entry(flow.row).or_insert((top, bottom));
        entry.0 = entry.0.min(top);
        entry.1 = entry.1.max(bottom);
    }
    if let Some((top, _)) = rows.get(&row_index) {
        return *top;
    }
    if let Some((_, (_, bottom))) = rows.iter().next_back() {
        return *bottom;
    }
    zone_rect[1] + zone_rect[3]
}

fn draw_flow_insertion_bars(
    frame: &mut Frame,
    editor: &ProjectorEditor,
    state: &EditorState,
    mapping: &Mapping,
    info: &FlowCanvasInfo,
) {
    let Some(drag) = state.flow_drag.as_ref().filter(|drag| drag.activated) else {
        return;
    };
    let Some(preview) = info.drop.as_ref() else {
        return;
    };
    if drag.uid != preview.uid || state.flow_cancel_epoch_seen != editor.flow_cancel_epoch {
        return;
    }
    for bar in flow_insertion_bars(info, &editor.widgets, mapping.scale as f64) {
        let rect = mapping.output_rect(bar.rect);
        let top_left = Point::new(rect[0] as f32, rect[1] as f32);
        let size = Size::new(rect[2] as f32, rect[3] as f32);
        if size.width <= 0.0 || size.height <= 0.0 {
            continue;
        }
        if bar.active {
            frame.fill_rectangle(top_left, size, with_alpha(style::ok(), 0.24));
            frame.stroke_rectangle(
                top_left,
                size,
                Stroke::default().with_color(style::ok()).with_width(1.5),
            );
        } else {
            frame.fill_rectangle(top_left, size, with_alpha(style::accent(), 0.10));
            frame.stroke_rectangle(
                top_left,
                size,
                dashed_stroke(with_alpha(style::accent(), 0.55), 1.0),
            );
        }
        if size.width >= 96.0 && size.height >= 14.0 {
            frame.fill_text(Text {
                content: bar.label.to_string(),
                position: Point::new(
                    top_left.x + size.width / 2.0,
                    top_left.y + size.height / 2.0,
                ),
                color: if bar.active {
                    style::ok()
                } else {
                    with_alpha(style::text_color(), 0.85)
                },
                size: Pixels(11.0),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

fn draw_flow_drop(
    frame: &mut Frame,
    editor: &ProjectorEditor,
    state: &EditorState,
    mapping: &Mapping,
    bounds: Rectangle,
    info: &FlowCanvasInfo,
) {
    let Some(preview) = &info.drop else {
        return;
    };
    let indicator = style::accent();
    match &preview.target {
        FlowDropTarget::Dock {
            target_uid, side, ..
        } => {
            let Some(target) = editor.widgets.iter().find(|widget| {
                widget
                    .flow
                    .as_ref()
                    .is_some_and(|flow| flow.uid == *target_uid)
            }) else {
                return;
            };
            let rect = mapping.rect(target.dst, target.size);
            let top_left = Point::new(rect[0] as f32, rect[1] as f32);
            let size = Size::new(rect[2] as f32, rect[3] as f32);
            frame.fill_rectangle(top_left, size, with_alpha(style::ok(), 0.08));
            frame.stroke_rectangle(
                top_left,
                size,
                Stroke::default().with_color(style::ok()).with_width(2.0),
            );
            let edge = match side {
                FlowDropSide::Before => rect[0],
                FlowDropSide::After => rect[0] + rect[2],
            };
            let bar = [edge - 2.0, rect[1], 4.0, rect[3]];
            frame.fill_rectangle(
                Point::new((bar[0] - 5.0) as f32, bar[1] as f32),
                Size::new(14.0, bar[3] as f32),
                with_alpha(style::ok(), 0.22),
            );
            frame.fill_rectangle(
                Point::new(bar[0] as f32, bar[1] as f32),
                Size::new(bar[2] as f32, bar[3] as f32),
                style::ok(),
            );
            if rect[3] >= 18.0 {
                let glyph = match side {
                    FlowDropSide::Before => "◀",
                    FlowDropSide::After => "▶",
                };
                frame.fill_text(Text {
                    content: glyph.to_string(),
                    position: Point::new(
                        (bar[0] + bar[2] / 2.0) as f32,
                        (bar[1] + bar[3] / 2.0) as f32,
                    ),
                    color: style::bg(),
                    size: Pixels(11.0),
                    align_x: alignment::Horizontal::Center.into(),
                    align_y: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }
        FlowDropTarget::Gap { target_uid, .. } => {
            let Some(target) = editor.widgets.iter().find(|widget| {
                widget
                    .flow
                    .as_ref()
                    .is_some_and(|flow| flow.uid == *target_uid)
            }) else {
                return;
            };
            let rect = mapping.rect(target.dst, target.size);
            let top_left = Point::new(rect[0] as f32, rect[1] as f32);
            let size = Size::new(rect[2] as f32, rect[3] as f32);
            frame.fill_rectangle(top_left, size, with_alpha(style::ok(), 0.24));
            frame.stroke_rectangle(
                top_left,
                size,
                Stroke::default().with_color(style::ok()).with_width(2.5),
            );
            if size.width > 40.0 && size.height > 16.0 {
                frame.fill_text(Text {
                    content: format!("Fill gap · {}", truncate_label(&target.name, 20)),
                    position: Point::new(
                        top_left.x + size.width / 2.0,
                        top_left.y + size.height / 2.0,
                    ),
                    color: style::ok(),
                    size: Pixels(11.0),
                    align_x: alignment::Horizontal::Center.into(),
                    align_y: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }
        FlowDropTarget::Swap { target_uid } => {
            let target = editor.widgets.iter().find(|widget| {
                widget
                    .flow
                    .as_ref()
                    .is_some_and(|flow| flow.uid == *target_uid)
            });
            let source = editor.widgets.iter().find(|widget| {
                widget
                    .flow
                    .as_ref()
                    .is_some_and(|flow| flow.uid == preview.uid)
            });
            if let Some(target) = target {
                let rect = mapping.rect(target.dst, target.size);
                let top_left = Point::new(rect[0] as f32, rect[1] as f32);
                let size = Size::new(rect[2] as f32, rect[3] as f32);
                frame.fill_rectangle(top_left, size, with_alpha(style::ok(), 0.16));
                frame.stroke_rectangle(
                    top_left,
                    size,
                    Stroke::default().with_color(style::ok()).with_width(2.5),
                );
            }
            if let Some(source) = source {
                let rect = mapping.rect(source.dst, source.size);
                frame.stroke_rectangle(
                    Point::new(rect[0] as f32, rect[1] as f32),
                    Size::new(rect[2] as f32, rect[3] as f32),
                    Stroke::default()
                        .with_color(style::accent_strong())
                        .with_width(2.0),
                );
            }
            let pointer = mapping.project(preview.pointer[0], preview.pointer[1]);
            frame.fill_text(Text {
                content: "⇄ Swap".to_string(),
                position: Point::new(
                    (pointer.x + 10.0).clamp(6.0, (bounds.width - 100.0).max(6.0)),
                    (pointer.y + 8.0).clamp(6.0, (bounds.height - 16.0).max(6.0)),
                ),
                color: style::ok(),
                size: Pixels(11.0),
                ..Text::default()
            });
        }
        FlowDropTarget::NewRow { zone, row_index } => {
            let Some(zone_overlay) = info.zones.iter().find(|overlay| overlay.key == *zone) else {
                return;
            };
            let zone_rect = mapping.output_rect(zone_overlay.rect);
            frame.fill_rectangle(
                Point::new(zone_rect[0] as f32, zone_rect[1] as f32),
                Size::new(zone_rect[2] as f32, zone_rect[3] as f32),
                with_alpha(style::accent(), 0.06),
            );
            frame.stroke_rectangle(
                Point::new(zone_rect[0] as f32, zone_rect[1] as f32),
                Size::new(zone_rect[2] as f32, zone_rect[3] as f32),
                Stroke::default()
                    .with_color(style::accent_strong())
                    .with_width(2.0),
            );
            let y_output = new_row_boundary_y(&editor.widgets, zone, *row_index, zone_overlay.rect);
            let y_local = mapping.project(0.0, y_output).y;
            let bar = [zone_rect[0], y_local as f64 - 2.0, zone_rect[2], 4.0];
            frame.fill_rectangle(
                Point::new(bar[0] as f32, (bar[1] - 4.0) as f32),
                Size::new(bar[2] as f32, 12.0),
                with_alpha(indicator, 0.20),
            );
            frame.fill_rectangle(
                Point::new(bar[0] as f32, bar[1] as f32),
                Size::new(bar[2] as f32, bar[3] as f32),
                indicator,
            );
        }
        FlowDropTarget::Blocked { reason } => {
            let origin = mapping.project(0.0, 0.0);
            let size = mapping.size(editor.monitor.0, editor.monitor.1);
            frame.stroke_rectangle(
                origin,
                size,
                Stroke::default()
                    .with_color(style::danger())
                    .with_width(3.0),
            );
            let pointer = mapping.project(preview.pointer[0], preview.pointer[1]);
            let ghost = state
                .flow_drag
                .as_ref()
                .filter(|drag| drag.activated)
                .map(|drag| {
                    let top_left = [
                        drag.last_pointer[0] - drag.grab_offset[0],
                        drag.last_pointer[1] - drag.grab_offset[1],
                    ];
                    let rect = mapping.rect(top_left, drag.box_size);
                    Point::new(rect[0] as f32, rect[1] as f32)
                });
            let hint_at = ghost.unwrap_or(pointer);
            let label = format!("⛔ Blocked: {}", truncate_label(reason, 40));
            frame.fill_text(Text {
                content: label,
                position: Point::new(
                    (hint_at.x + 10.0).clamp(6.0, (bounds.width - 230.0).max(6.0)),
                    (hint_at.y + 8.0).clamp(6.0, (bounds.height - 16.0).max(6.0)),
                ),
                color: style::danger(),
                size: Pixels(11.0),
                ..Text::default()
            });
        }
        FlowDropTarget::NoOp => {}
    }
}

fn draw_flow_lock_chrome(
    frame: &mut Frame,
    editor: &ProjectorEditor,
    state: &EditorState,
    mapping: &Mapping,
    bounds: Rectangle,
    info: &FlowCanvasInfo,
) {
    let viewport = [bounds.width as f64, bounds.height as f64];
    let game_local = info.game.map(|game| mapping.output_rect(game));
    for widget in &editor.widgets {
        let Some(flow) = &widget.flow else {
            continue;
        };
        let token_output = [widget.dst[0], widget.dst[1], widget.size[0], widget.size[1]];
        let token_local = mapping.rect(widget.dst, widget.size);
        let selected = flow.kind == FlowTokenKind::Widget
            && editor.selected.as_deref() == Some(widget.name.as_str());
        let hovered = state.flow_cancel_epoch_seen == editor.flow_cancel_epoch
            && state.hovered.as_deref() == Some(flow.uid.as_str());
        let Some(layout) = lock_chrome_layout(
            token_output,
            token_local,
            flow.kind,
            hovered,
            selected,
            game_local,
            viewport,
        ) else {
            continue;
        };
        frame.fill_rectangle(
            Point::new(layout.toolbar[0] as f32, layout.toolbar[1] as f32),
            Size::new(layout.toolbar[2] as f32, layout.toolbar[3] as f32),
            Color {
                a: 0.94,
                ..style::panel()
            },
        );
        frame.stroke_rectangle(
            Point::new(layout.toolbar[0] as f32, layout.toolbar[1] as f32),
            Size::new(layout.toolbar[2] as f32, layout.toolbar[3] as f32),
            Stroke::default().with_color(style::border_strong()),
        );
        for button in layout.buttons {
            let active = match button.kind {
                LockButtonKind::Position => flow.locks.position,
                LockButtonKind::Size => flow.locks.size,
            };
            let point = Point::new(button.rect[0] as f32, button.rect[1] as f32);
            let size = Size::new(button.rect[2] as f32, button.rect[3] as f32);
            let fill = if active {
                Color {
                    a: 0.35,
                    ..style::warn()
                }
            } else {
                style::panel_alt()
            };
            let border = if active {
                style::warn()
            } else {
                style::border_strong()
            };
            frame.fill_rectangle(point, size, fill);
            frame.stroke_rectangle(point, size, Stroke::default().with_color(border));
            let glyph = match button.kind {
                LockButtonKind::Position => "✥",
                LockButtonKind::Size => "⤢",
            };
            frame.fill_text(Text {
                content: glyph.to_string(),
                position: Point::new(point.x + size.width / 2.0, point.y + size.height / 2.0),
                color: if active {
                    Color::from_rgb8(0xff, 0xe2, 0xa8)
                } else {
                    style::text_color()
                },
                size: Pixels(14.0),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

fn draw_flow_handles(frame: &mut Frame, screen_rect: [f64; 4], resizable: bool) {
    let (fill, border) = if resizable {
        (style::accent_strong(), style::text_color())
    } else {
        (with_alpha(style::warn(), 0.35), style::warn())
    };
    for handle in flow_handle_rects(screen_rect) {
        let point = Point::new(handle[0] as f32, handle[1] as f32);
        let size = Size::new(handle[2] as f32, handle[3] as f32);
        frame.fill_rectangle(point, size, fill);
        frame.stroke_rectangle(
            point,
            size,
            Stroke::default()
                .with_color(border)
                .with_width(if resizable { 1.0 } else { 1.5 }),
        );
    }
}

fn draw_flow_resize_preview(
    frame: &mut Frame,
    resize: &FlowResizeState,
    mapping: &Mapping,
    bounds: Rectangle,
) {
    let rect = mapping.rect(resize.preview_dst, resize.preview_size);
    let point = Point::new(rect[0] as f32, rect[1] as f32);
    let size = Size::new(rect[2].max(1.0) as f32, rect[3].max(1.0) as f32);
    frame.fill_rectangle(point, size, with_alpha(style::accent(), 0.12));
    frame.stroke_rectangle(point, size, dashed_stroke(style::accent_strong(), 2.0));
    draw_flow_handles(frame, rect, true);
    let pointer = mapping.project(resize.last_pointer[0], resize.last_pointer[1]);
    frame.fill_text(Text {
        content: format!(
            "{} · {:.0} × {:.0}",
            truncate_label(&resize.widget_name, 14),
            resize.preview_size[0],
            resize.preview_size[1]
        ),
        position: Point::new(
            (pointer.x + 12.0).clamp(6.0, (bounds.width - 100.0).max(6.0)),
            (pointer.y + 10.0).clamp(6.0, (bounds.height - 16.0).max(6.0)),
        ),
        color: style::text_color(),
        size: Pixels(11.0),
        ..Text::default()
    });
}

fn draw_alignment_guides(
    frame: &mut Frame,
    mapping: &Mapping,
    monitor: (f64, f64),
    guides: AlignmentGuides,
) {
    let origin = mapping.project(0.0, 0.0);
    let span = mapping.size(monitor.0, monitor.1);
    if let Some(x) = guides.x {
        let line_x = mapping.project(x, 0.0).x;
        if line_x >= origin.x && line_x <= origin.x + span.width {
            frame.fill_rectangle(
                Point::new(line_x - 0.75, origin.y),
                Size::new(1.5, span.height),
                style::accent_strong(),
            );
        }
    }
    if let Some(y) = guides.y {
        let line_y = mapping.project(0.0, y).y;
        if line_y >= origin.y && line_y <= origin.y + span.height {
            frame.fill_rectangle(
                Point::new(origin.x, line_y - 0.75),
                Size::new(span.width, 1.5),
                style::accent_strong(),
            );
        }
    }
}

fn draw_flow_ghost(
    frame: &mut Frame,
    state: &EditorState,
    mapping: &Mapping,
    info: &FlowCanvasInfo,
) {
    let Some(drag) = &state.flow_drag else {
        return;
    };
    if !drag.activated {
        return;
    }
    let blocked = info
        .drop
        .as_ref()
        .is_some_and(|drop| matches!(drop.target, FlowDropTarget::Blocked { .. }));
    let color = if blocked {
        style::danger()
    } else {
        style::accent()
    };
    let top_left = [
        drag.last_pointer[0] - drag.grab_offset[0],
        drag.last_pointer[1] - drag.grab_offset[1],
    ];
    let rect = mapping.rect(top_left, drag.box_size);
    let point = Point::new(rect[0] as f32, rect[1] as f32);
    let size = Size::new(rect[2] as f32, rect[3] as f32);
    frame.fill_rectangle(point, size, with_alpha(color, 0.16));
    frame.stroke_rectangle(point, size, dashed_stroke(color, 2.0));
    if size.width > 40.0 && size.height > 16.0 {
        frame.fill_text(Text {
            content: drag.widget_name.clone(),
            position: Point::new(point.x + size.width / 2.0, point.y + size.height / 2.0),
            color: style::text_color(),
            size: Pixels(11.0),
            align_x: alignment::Horizontal::Center.into(),
            align_y: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// The uniform scale for a resize: the axis with the larger relative change
/// drives both axes, so the widget keeps its current width:height ratio.
pub fn resize_scale(current: [f64; 2], raw: [f64; 2]) -> f64 {
    let ratio = |current: f64, raw: f64| {
        if current > 0.0 { raw / current } else { 1.0 }
    };
    let sx = ratio(current[0], raw[0]);
    let sy = ratio(current[1], raw[1]);
    if (sx - 1.0).abs() >= (sy - 1.0).abs() {
        sx
    } else {
        sy
    }
}

/// Scales the current pixel size by one factor and rounds to whole pixels.
/// Both axes use the same factor, so the widget keeps its width:height ratio
/// (within one pixel) while the size can be adjusted in fine steps.
#[cfg(test)]
pub fn scale_size(current: [f64; 2], scale: f64) -> [u32; 2] {
    let axis = |value: f64| (value.max(1.0) * scale.max(0.0)).round().clamp(1.0, 4096.0) as u32;
    [axis(current[0]), axis(current[1])]
}

/// Rounds a dragged target size to an integer zoom. `zoom` is the only size
/// knob in the per-mode schema; `src` stays the source crop, so a resize must
/// never rewrite it.
#[cfg(test)]
pub fn zoom_for_target(source: [f64; 2], target: [f64; 2]) -> [u32; 2] {
    let axis = |source: f64, target: f64| {
        if source <= 0.0 {
            return 1;
        }
        (target / source).round().clamp(1.0, 4096.0) as u32
    };
    [axis(source[0], target[0]), axis(source[1], target[1])]
}

/// The zoom to freeze when a drag pins an automatically sized widget, if its
/// current size is a whole multiple of the source. EyeZoom's panel and the
/// fractional pie have no representable integer zoom; they stay as they are.
pub fn freeze_zoom(source: [f64; 2], size: [f64; 2]) -> Option<[u32; 2]> {
    let axis = |source: f64, size: f64| -> Option<u32> {
        if source <= 0.0 {
            return None;
        }
        let ratio = size / source;
        let rounded = ratio.round();
        (rounded >= 1.0 && (ratio - rounded).abs() <= 0.05).then_some(rounded as u32)
    };
    Some([axis(source[0], size[0])?, axis(source[1], size[1])?])
}

fn opposite_corner(corner: Corner, dst: [f64; 2], size: [f64; 2]) -> [f64; 2] {
    match corner {
        Corner::TopLeft => [dst[0] + size[0], dst[1] + size[1]],
        Corner::TopRight => [dst[0], dst[1] + size[1]],
        Corner::BottomLeft => [dst[0] + size[0], dst[1]],
        Corner::BottomRight => dst,
    }
}

/// The target size for a resize, keeping the corner opposite `corner` fixed.
pub fn resize_target(corner: Corner, dst: [f64; 2], size: [f64; 2], pointer: [f64; 2]) -> [f64; 2] {
    let fixed = opposite_corner(corner, dst, size);
    [(pointer[0] - fixed[0]).abs(), (pointer[1] - fixed[1]).abs()]
}

/// The new top-left corner that keeps the corner opposite `corner` fixed.
pub fn resize_dst(corner: Corner, dst: [f64; 2], size: [f64; 2], new_size: [f64; 2]) -> [f64; 2] {
    let fixed = opposite_corner(corner, dst, size);
    match corner {
        Corner::TopLeft => [fixed[0] - new_size[0], fixed[1] - new_size[1]],
        Corner::TopRight => [fixed[0], fixed[1] - new_size[1]],
        Corner::BottomLeft => [fixed[0] - new_size[0], fixed[1]],
        Corner::BottomRight => fixed,
    }
}

/// Snap grid and edge threshold in projector pixels for the monitor height.
fn snap_metrics(monitor_h: f64) -> (f64, f64) {
    (
        (GRID_1080 * monitor_h / 1080.0).max(1.0),
        (EDGE_SNAP_1080 * monitor_h / 1080.0).max(4.0),
    )
}

fn resize_max_axis(corner: Corner, fixed: [f64; 2], monitor: (f64, f64)) -> [f64; 2] {
    let width = match corner {
        Corner::TopLeft | Corner::BottomLeft => fixed[0],
        Corner::TopRight | Corner::BottomRight => monitor.0 - fixed[0],
    };
    let height = match corner {
        Corner::TopLeft | Corner::TopRight => fixed[1],
        Corner::BottomLeft | Corner::BottomRight => monitor.1 - fixed[1],
    };
    [width.clamp(1.0, 4096.0), height.clamp(1.0, 4096.0)]
}

fn snap_size_axis(raw: f64, max: f64, grid: f64, threshold: f64, snap: bool) -> f64 {
    let raw = raw.clamp(1.0, max.max(1.0));
    if !snap {
        return raw.round();
    }
    snap_axis(raw, max.max(1.0), grid, threshold)
        .round()
        .max(1.0)
}

fn aspect_locked_axis(current: [f64; 2], target: [f64; 2]) -> SizeAxis {
    let sx = if current[0] > 0.0 {
        target[0] / current[0]
    } else {
        1.0
    };
    let sy = if current[1] > 0.0 {
        target[1] / current[1]
    } else {
        1.0
    };
    if (sx - 1.0).abs() >= (sy - 1.0).abs() {
        SizeAxis::Width
    } else {
        SizeAxis::Height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeAxis {
    Width,
    Height,
}

/// Snap candidates for one resize drag, in projector-monitor pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResizeSnapCandidates {
    /// Vertical guide coordinates (x) for the moving vertical edge.
    pub x_edges: Vec<f64>,
    /// Horizontal guide coordinates (y) for the moving horizontal edge.
    pub y_edges: Vec<f64>,
    /// Other widget widths to match.
    pub widths: Vec<f64>,
    /// Other widget heights to match.
    pub heights: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct AxisSnap {
    size: f64,
    guide: f64,
}

/// A manual resize result plus the alignment guides active while snapped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ManualResizeResult {
    pub size: [u32; 2],
    pub guides: AlignmentGuides,
}

/// A flow resize preview plus the alignment guides active while snapped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowResizeOutput {
    pub dst: [f64; 2],
    pub size: [f64; 2],
    pub guides: AlignmentGuides,
}

fn align_snap_threshold(monitor_h: f64) -> f64 {
    (ALIGN_SNAP_1080 * monitor_h / 1080.0).max(4.0)
}

fn corner_directions(corner: Corner) -> [f64; 2] {
    match corner {
        Corner::TopLeft => [-1.0, -1.0],
        Corner::TopRight => [1.0, -1.0],
        Corner::BottomLeft => [-1.0, 1.0],
        Corner::BottomRight => [1.0, 1.0],
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_axis_snap(
    raw: f64,
    fixed: f64,
    dir: f64,
    min_size: f64,
    max_size: f64,
    edge_candidates: &[f64],
    size_candidates: &[f64],
    threshold: f64,
) -> Option<AxisSnap> {
    let min = min_size.max(0.0001);
    let max = max_size.max(min);
    let raw = raw.clamp(min, max);
    let mut best: Option<(f64, f64, f64)> = None;
    for &edge in edge_candidates {
        let size = (edge - fixed) * dir;
        if size.is_finite() && size >= min - 1e-6 && size <= max + 1e-6 {
            let distance = (size - raw).abs();
            if distance <= threshold + 1e-9
                && best.is_none_or(|(best_distance, _, _)| distance < best_distance)
            {
                best = Some((distance, size, edge));
            }
        }
    }
    for &candidate_size in size_candidates {
        if candidate_size.is_finite()
            && candidate_size >= min - 1e-6
            && candidate_size <= max + 1e-6
        {
            let distance = (candidate_size - raw).abs();
            if distance <= threshold + 1e-9
                && best.is_none_or(|(best_distance, _, _)| distance < best_distance)
            {
                best = Some((distance, candidate_size, fixed + dir * candidate_size));
            }
        }
    }
    best.map(|(_, size, guide)| AxisSnap { size, guide })
}

/// Computes the new size and alignment guides for a manual-mode corner resize.
/// With the aspect lock the stored exact ratio derives the other axis from the
/// driver axis; snapping snaps that driver axis before deriving. Without the
/// lock both axes follow the pointer and snap independently.
#[allow(clippy::too_many_arguments)]
pub fn resize_manual_size_snapped(
    orig_dst: [f64; 2],
    orig_size: [f64; 2],
    corner: Corner,
    target: [f64; 2],
    aspect_locked: bool,
    aspect_ratio: Option<[f64; 2]>,
    monitor: (f64, f64),
    snap: bool,
    candidates: &ResizeSnapCandidates,
) -> ManualResizeResult {
    let fixed = opposite_corner(corner, orig_dst, orig_size);
    let directions = corner_directions(corner);
    let max = resize_max_axis(corner, fixed, monitor);
    let (grid, threshold) = snap_metrics(monitor.1);
    let align_threshold = align_snap_threshold(monitor.1);
    if !aspect_locked {
        let mut size = [0_u32; 2];
        let mut guides = AlignmentGuides::default();
        for axis in 0..2 {
            let limit = max[axis].max(1.0);
            let raw = target[axis].clamp(1.0, limit);
            let snapped = if snap {
                let edges = if axis == 0 {
                    &candidates.x_edges
                } else {
                    &candidates.y_edges
                };
                let sizes = if axis == 0 {
                    &candidates.widths
                } else {
                    &candidates.heights
                };
                resolve_axis_snap(
                    raw,
                    fixed[axis],
                    directions[axis],
                    1.0,
                    limit,
                    edges,
                    sizes,
                    align_threshold,
                )
            } else {
                None
            };
            let value = match snapped {
                Some(hit) => hit.size.round().max(1.0),
                None => snap_size_axis(raw, max[axis], grid, threshold, snap),
            };
            size[axis] = value as u32;
            if let Some(hit) = snapped {
                if axis == 0 {
                    guides.x = Some(hit.guide);
                } else {
                    guides.y = Some(hit.guide);
                }
            }
        }
        return ManualResizeResult { size, guides };
    }
    let ratio = aspect_ratio
        .filter(|ratio| ratio[0] > 0.0 && ratio[1] > 0.0)
        .unwrap_or(orig_size);
    let (ratio_w, ratio_h) = (ratio[0].max(0.0001), ratio[1].max(0.0001));
    let driver = aspect_locked_axis(orig_size, target);
    let (axis, max_axis) = match driver {
        SizeAxis::Width => (0, max[0].min(max[1] * ratio_w / ratio_h).max(1.0)),
        SizeAxis::Height => (1, max[1].min(max[0] * ratio_h / ratio_w).max(1.0)),
    };
    let raw = target[axis].clamp(1.0, max_axis);
    let snapped = if snap {
        let edges = if axis == 0 {
            &candidates.x_edges
        } else {
            &candidates.y_edges
        };
        let sizes = if axis == 0 {
            &candidates.widths
        } else {
            &candidates.heights
        };
        resolve_axis_snap(
            raw,
            fixed[axis],
            directions[axis],
            1.0,
            max_axis,
            edges,
            sizes,
            align_threshold,
        )
    } else {
        None
    };
    let driven = match snapped {
        Some(hit) => hit.size.round().max(1.0),
        None => snap_size_axis(raw, max_axis, grid, threshold, snap),
    };
    let (width, height) = match driver {
        SizeAxis::Width => (
            driven,
            (driven * ratio_h / ratio_w).round().clamp(1.0, 4096.0),
        ),
        SizeAxis::Height => (
            (driven * ratio_w / ratio_h).round().clamp(1.0, 4096.0),
            driven,
        ),
    };
    let guides = match snapped {
        Some(hit) => match driver {
            SizeAxis::Width => AlignmentGuides {
                x: Some(hit.guide),
                y: None,
            },
            SizeAxis::Height => AlignmentGuides {
                x: None,
                y: Some(hit.guide),
            },
        },
        None => AlignmentGuides::default(),
    };
    ManualResizeResult {
        size: [width as u32, height as u32],
        guides,
    }
}

/// Computes the new size for a manual-mode corner resize.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn resize_manual_size(
    orig_dst: [f64; 2],
    orig_size: [f64; 2],
    corner: Corner,
    target: [f64; 2],
    aspect_locked: bool,
    aspect_ratio: Option<[f64; 2]>,
    monitor: (f64, f64),
    snap: bool,
) -> [u32; 2] {
    resize_manual_size_snapped(
        orig_dst,
        orig_size,
        corner,
        target,
        aspect_locked,
        aspect_ratio,
        monitor,
        snap,
        &ResizeSnapCandidates::default(),
    )
    .size
}

/// Computes the deferred flow-resize preview in output pixels. The dragged
/// axis with the larger relative change drives one uniform scale so the
/// current aspect ratio is kept, both dimensions stay at least
/// [`MIN_FLOW_TOKEN_OUTPUT_PX`], and the largest fitting monitor dimension is
/// never exceeded. When snapping is enabled, the moving edge or matched size
/// snaps within the alignment threshold and the other axis follows the same
/// uniform scale. The opposite corner stays fixed through [`resize_dst`].
pub fn compute_flow_resize_preview_snapped(
    orig_dst: [f64; 2],
    orig_size: [f64; 2],
    corner: Corner,
    pointer: [f64; 2],
    monitor: (f64, f64),
    snap: bool,
    candidates: &ResizeSnapCandidates,
) -> FlowResizeOutput {
    if orig_size[0] <= 0.0 || orig_size[1] <= 0.0 {
        return FlowResizeOutput {
            dst: orig_dst,
            size: orig_size,
            guides: AlignmentGuides::default(),
        };
    }
    let target = resize_target(corner, orig_dst, orig_size, pointer);
    let raw_scale = resize_scale(orig_size, target);
    let raw_scale = if raw_scale.is_finite() {
        raw_scale.max(0.0)
    } else {
        1.0
    };
    let min_scale =
        (MIN_FLOW_TOKEN_OUTPUT_PX / orig_size[0]).max(MIN_FLOW_TOKEN_OUTPUT_PX / orig_size[1]);
    let max_scale = if monitor.0 > 0.0 && monitor.1 > 0.0 {
        (monitor.0 / orig_size[0]).min(monitor.1 / orig_size[1])
    } else {
        f64::INFINITY
    };
    let factor = raw_scale.max(min_scale).min(max_scale);
    let raw_size = [orig_size[0] * factor, orig_size[1] * factor];
    let fixed = opposite_corner(corner, orig_dst, orig_size);
    let directions = corner_directions(corner);
    let mut guides = AlignmentGuides::default();
    let mut snapped_size = None;
    if snap && max_scale >= min_scale {
        let threshold = align_snap_threshold(monitor.1);
        let width_snap = resolve_axis_snap(
            raw_size[0],
            fixed[0],
            directions[0],
            orig_size[0] * min_scale,
            orig_size[0] * max_scale,
            &candidates.x_edges,
            &candidates.widths,
            threshold,
        );
        let height_snap = resolve_axis_snap(
            raw_size[1],
            fixed[1],
            directions[1],
            orig_size[1] * min_scale,
            orig_size[1] * max_scale,
            &candidates.y_edges,
            &candidates.heights,
            threshold,
        );
        let mut best: Option<(f64, usize, AxisSnap)> = None;
        for (axis, candidate) in [(0, width_snap), (1, height_snap)] {
            let Some(hit) = candidate else {
                continue;
            };
            let distance = (hit.size - raw_size[axis]).abs();
            if best.is_none_or(|(best_distance, _, _)| distance < best_distance) {
                best = Some((distance, axis, hit));
            }
        }
        if let Some((_, axis, hit)) = best {
            let candidate_factor = (hit.size / orig_size[axis]).clamp(min_scale, max_scale);
            let size = [
                orig_size[0] * candidate_factor,
                orig_size[1] * candidate_factor,
            ];
            if axis == 0 {
                guides.x = Some(hit.guide);
            } else {
                guides.y = Some(hit.guide);
            }
            snapped_size = Some(size);
        }
    }
    let preview_size = snapped_size.unwrap_or(raw_size);
    let preview_dst = resize_dst(corner, orig_dst, orig_size, preview_size);
    FlowResizeOutput {
        dst: preview_dst,
        size: preview_size,
        guides,
    }
}

/// Computes the deferred flow-resize preview in output pixels without
/// alignment snapping.
#[cfg(test)]
pub fn compute_flow_resize_preview(
    orig_dst: [f64; 2],
    orig_size: [f64; 2],
    corner: Corner,
    pointer: [f64; 2],
    monitor: (f64, f64),
) -> ([f64; 2], [f64; 2]) {
    let output = compute_flow_resize_preview_snapped(
        orig_dst,
        orig_size,
        corner,
        pointer,
        monitor,
        false,
        &ResizeSnapCandidates::default(),
    );
    (output.dst, output.size)
}

/// The four 10x10 screen-pixel resize handle squares centered on a screen
/// rectangle's corners.
pub fn flow_handle_rects(rect: [f64; 4]) -> [[f64; 4]; 4] {
    let half = FLOW_HANDLE_PX / 2.0;
    let corners = [
        [rect[0], rect[1]],
        [rect[0] + rect[2], rect[1]],
        [rect[0], rect[1] + rect[3]],
        [rect[0] + rect[2], rect[1] + rect[3]],
    ];
    corners.map(|[x, y]| [x - half, y - half, FLOW_HANDLE_PX, FLOW_HANDLE_PX])
}

/// The offset in monitor pixels that puts `target` at `dst` for `anchor`.
pub fn offset_for_anchor(
    monitor: (u32, u32),
    target: (i64, i64),
    anchor: ProjectorAnchor,
    dst: [i64; 2],
) -> [i64; 2] {
    let (screen_w, screen_h) = (monitor.0 as i64, monitor.1 as i64);
    match anchor {
        ProjectorAnchor::Center => [
            dst[0] - (screen_w - target.0) / 2,
            dst[1] - (screen_h - target.1) / 2,
        ],
        ProjectorAnchor::TopLeft => dst,
        ProjectorAnchor::TopRight => [screen_w - target.0 - dst[0], dst[1]],
        ProjectorAnchor::BottomLeft => [dst[0], screen_h - target.1 - dst[1]],
        ProjectorAnchor::BottomRight => {
            [screen_w - target.0 - dst[0], screen_h - target.1 - dst[1]]
        }
    }
}

/// Converts an offset in monitor pixels back to the stored 1080p pixels,
/// rounding like the core's `scaled_offset`.
pub fn to_1080p(monitor_h: u32, offset: [i64; 2]) -> [i32; 2] {
    let factor = monitor_h as f64 / 1080.0;
    [
        (offset[0] as f64 / factor).round() as i32,
        (offset[1] as f64 / factor).round() as i32,
    ]
}

/// Picks the anchor whose reference point (a monitor corner or the centre) is
/// closest to the box centre. Dragging near a corner pins the widget there;
/// dragging into the middle pins it to the centre.
pub fn anchor_for_dst(monitor: (u32, u32), target: (i64, i64), dst: [i64; 2]) -> ProjectorAnchor {
    let (w, h) = (monitor.0 as f64, monitor.1 as f64);
    let center = (
        dst[0] as f64 + target.0 as f64 / 2.0,
        dst[1] as f64 + target.1 as f64 / 2.0,
    );
    let candidates = [
        (ProjectorAnchor::Center, (w / 2.0, h / 2.0)),
        (ProjectorAnchor::TopLeft, (0.0, 0.0)),
        (ProjectorAnchor::TopRight, (w, 0.0)),
        (ProjectorAnchor::BottomLeft, (0.0, h)),
        (ProjectorAnchor::BottomRight, (w, h)),
    ];
    let distance = |point: (f64, f64)| {
        let dx = center.0 - point.0;
        let dy = center.1 - point.1;
        dx * dx + dy * dy
    };
    candidates
        .into_iter()
        .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)))
        .map(|(anchor, _)| anchor)
        .unwrap_or(ProjectorAnchor::Center)
}

/// Rounds `raw` to the snap grid, preferring a monitor edge when the box is
/// within the snap threshold.
fn snap_axis(raw: f64, max: f64, grid: f64, threshold: f64) -> f64 {
    let max = max.max(0.0);
    let mut edge: Option<(f64, f64)> = None;
    for target in [0.0, max] {
        let distance = (target - raw).abs();
        if distance <= threshold && edge.is_none_or(|(_, best)| distance < best) {
            edge = Some((target, distance));
        }
    }
    match edge {
        Some((target, _)) => target.clamp(0.0, max),
        None => ((raw / grid).round() * grid).clamp(0.0, max),
    }
}

/// Snaps a raw top-left corner in monitor pixels to the grid and the monitor
/// edges, keeping the box inside the monitor.
pub fn snap_dst(
    monitor: (u32, u32),
    target: (i64, i64),
    raw: [f64; 2],
    grid: f64,
    threshold: f64,
) -> [i64; 2] {
    let max_x = (monitor.0 as f64 - target.0 as f64).max(0.0);
    let max_y = (monitor.1 as f64 - target.1 as f64).max(0.0);
    [
        snap_axis(raw[0], max_x, grid, threshold).round() as i64,
        snap_axis(raw[1], max_y, grid, threshold).round() as i64,
    ]
}

/// Turns a dropped top-left corner into the anchor and 1080p offset that the
/// core would place at the same spot. Pure, so the drag mapping is tested
/// without a renderer.
pub fn drag_to_override(
    monitor: (f64, f64),
    target: (i64, i64),
    raw: [f64; 2],
    snap: bool,
) -> (ProjectorAnchor, [i32; 2]) {
    let monitor_px = (
        monitor.0.round().max(1.0) as u32,
        monitor.1.round().max(1.0) as u32,
    );
    let (grid, threshold) = snap_metrics(monitor.1);
    let dst = if snap {
        snap_dst(monitor_px, target, raw, grid, threshold)
    } else {
        let max_x = (monitor.0 - target.0 as f64).max(0.0);
        let max_y = (monitor.1 - target.1 as f64).max(0.0);
        [
            raw[0].round().clamp(0.0, max_x) as i64,
            raw[1].round().clamp(0.0, max_y) as i64,
        ]
    };
    let anchor = anchor_for_dst(monitor_px, target, dst);
    let offset = offset_for_anchor(monitor_px, target, anchor, dst);
    (anchor, to_1080p(monitor_px.1, offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyprmcsr_core::projector;

    fn monitor() -> (u32, u32) {
        (1920, 1080)
    }

    #[test]
    fn the_scaled_offset_scales_by_the_monitor_height() {
        assert_eq!(projector::scaled_offset(1080, [100, -50]), [100, -50]);
        assert_eq!(projector::scaled_offset(2160, [100, -50]), [200, -100]);
        assert_eq!(projector::scaled_offset(1440, [100, -50]), [133, -67]);
    }

    #[test]
    fn anchoring_matches_the_documented_core_example() {
        // CONFIG.md: pie, anchor center, offset [360, 0], target 319x338 on a
        // 1920x1080 projector.
        assert_eq!(
            projector::anchored_dst(monitor(), (319, 338), ProjectorAnchor::Center, [360, 0]),
            [1160, 371]
        );
        // The four corners pin flush with the offset as the gap.
        assert_eq!(
            projector::anchored_dst(monitor(), (184, 56), ProjectorAnchor::TopRight, [10, 20]),
            [1920 - 184 - 10, 20]
        );
        assert_eq!(
            projector::anchored_dst(monitor(), (184, 56), ProjectorAnchor::BottomRight, [10, 20]),
            [1920 - 184 - 10, 1080 - 56 - 20]
        );
    }

    #[test]
    fn offset_and_anchor_round_trip() {
        let target = (184, 56);
        for anchor in [
            ProjectorAnchor::Center,
            ProjectorAnchor::TopLeft,
            ProjectorAnchor::TopRight,
            ProjectorAnchor::BottomLeft,
            ProjectorAnchor::BottomRight,
        ] {
            let original = [37_i32, -19];
            let dst = projector::anchored_dst(
                monitor(),
                target,
                anchor,
                [original[0] as i64, original[1] as i64],
            );
            let offset = offset_for_anchor(monitor(), target, anchor, dst);
            assert_eq!(to_1080p(1080, offset), original);
        }
    }

    #[test]
    fn offset_for_anchor_then_anchored_dst_returns_the_same_dst() {
        let target = (184, 56);
        for anchor in [
            ProjectorAnchor::Center,
            ProjectorAnchor::TopLeft,
            ProjectorAnchor::TopRight,
            ProjectorAnchor::BottomLeft,
            ProjectorAnchor::BottomRight,
        ] {
            for dst in [[0, 0], [1320, 331], [1736, 1024], [960, 512]] {
                let offset = offset_for_anchor(monitor(), target, anchor, dst);
                assert_eq!(
                    projector::anchored_dst(monitor(), target, anchor, offset),
                    dst,
                    "anchor {anchor:?}, dst {dst:?}"
                );
            }
        }
    }

    #[test]
    fn a_drag_near_the_center_pins_to_the_center() {
        let (anchor, offset) =
            drag_to_override((1920.0, 1080.0), (184, 56), [1320.0, 331.0], false);
        assert_eq!(anchor, ProjectorAnchor::Center);
        assert_eq!(offset, [452, -181]);
        assert_eq!(
            projector::anchored_dst(
                monitor(),
                (184, 56),
                anchor,
                [offset[0] as i64, offset[1] as i64]
            ),
            [1320, 331]
        );
    }

    #[test]
    fn a_drag_on_a_4k_monitor_scales_the_offset_back_to_1080p() {
        let (anchor, offset) =
            drag_to_override((3840.0, 2160.0), (184, 56), [2000.0, 1000.0], false);
        assert_eq!(anchor, ProjectorAnchor::Center);
        assert_eq!(offset, [86, -26]);
        assert_eq!(
            projector::anchored_dst(
                (3840, 2160),
                (184, 56),
                anchor,
                [offset[0] as i64, offset[1] as i64]
            ),
            [2000, 1000]
        );
    }

    #[test]
    fn a_drag_near_the_bottom_right_corner_snaps_flush() {
        let (anchor, offset) =
            drag_to_override((1920.0, 1080.0), (184, 56), [1738.0, 1026.0], true);
        assert_eq!(anchor, ProjectorAnchor::BottomRight);
        assert_eq!(offset, [0, 0]);
    }

    #[test]
    fn a_drag_near_the_left_edge_snaps_to_it() {
        let (anchor, offset) = drag_to_override((1920.0, 1080.0), (184, 56), [3.0, 500.0], true);
        assert_eq!(anchor, ProjectorAnchor::TopLeft);
        assert_eq!(offset, [0, 500]);
    }

    #[test]
    fn without_snap_the_grid_is_ignored() {
        let (_, offset) = drag_to_override((1920.0, 1080.0), (184, 56), [301.0, 404.0], false);
        assert_eq!(offset, [-567, -108]);
        let (_, snapped) = drag_to_override((1920.0, 1080.0), (184, 56), [301.0, 404.0], true);
        assert_eq!(snapped, [-568, -112]);
    }

    #[test]
    fn snapping_keeps_the_box_inside_the_monitor() {
        let dst = snap_dst(monitor(), (184, 56), [-40.0, 5000.0], 10.0, 24.0);
        assert_eq!(dst, [0, 1024]);
    }

    #[test]
    fn zoom_is_rounded_and_never_below_one() {
        assert_eq!(zoom_for_target([23.0, 7.0], [184.0, 56.0]), [8, 8]);
        assert_eq!(zoom_for_target([319.0, 169.0], [319.0, 338.0]), [1, 2]);
        assert_eq!(zoom_for_target([30.0, 1300.0], [10.0, 100.0]), [1, 1]);
        assert_eq!(zoom_for_target([30.0, 1300.0], [616.0, 810.0]), [21, 1]);
    }

    #[test]
    fn scale_size_keeps_the_current_widget_aspect_in_fine_steps() {
        // Square widgets stay square.
        for factor in [0.5_f64, 1.0, 1.25, 2.0, 3.5] {
            let size = scale_size([800.0, 800.0], factor);
            assert_eq!(size[0], size[1], "square size became {size:?}");
        }
        // The pie's current 319x338 box scales proportionally in 1-px steps.
        assert_eq!(scale_size([319.0, 338.0], 1.25), [399, 423]);
        assert_eq!(scale_size([319.0, 338.0], 2.0), [638, 676]);
        // A 1:2 box stays 1:2.
        assert_eq!(scale_size([800.0, 1600.0], 1.25), [1000, 2000]);
        // Shrinking never goes below one pixel.
        assert_eq!(scale_size([400.0, 400.0], 0.0), [1, 1]);
    }

    #[test]
    fn resize_scale_is_driven_by_the_axis_that_changed_most() {
        // Only the width changes: it drives the scale.
        assert!(close(
            resize_scale([200.0, 80.0], [400.0, 80.0]) as f32,
            2.0
        ));
        // Only the height changes: it drives the scale.
        assert!(close(
            resize_scale([200.0, 80.0], [200.0, 160.0]) as f32,
            2.0
        ));
        // Both change: the larger relative change wins.
        assert!(close(
            resize_scale([200.0, 80.0], [300.0, 240.0]) as f32,
            3.0
        ));
    }

    #[test]
    fn freeze_zoom_only_freezes_whole_multiples() {
        assert_eq!(freeze_zoom([23.0, 7.0], [184.0, 56.0]), Some([8, 8]));
        assert_eq!(freeze_zoom([319.0, 169.0], [319.0, 338.0]), Some([1, 2]));
        // EyeZoom's panel is 20.5x wide and 0.62x high: no integer zoom.
        assert_eq!(freeze_zoom([30.0, 1300.0], [616.0, 810.0]), None);
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn fit_size_keeps_the_monitor_aspect_and_fills_one_axis() {
        let fitted = fit_size((1920.0, 1080.0), (800.0, 600.0));
        assert!(close(fitted.width, 800.0));
        assert!(close(fitted.height, 450.0));
        // A taller box keeps the width-limiting scale and letterboxes the height.
        let fitted = fit_size((1920.0, 1080.0), (400.0, 600.0));
        assert!(close(fitted.width, 400.0));
        assert!(close(fitted.height, 225.0));
    }

    #[test]
    fn canvas_size_scales_both_axes_by_the_same_zoom() {
        let base = fit_size((1920.0, 1080.0), (800.0, 600.0));
        for zoom in [0.5_f32, 1.0, 1.5, 2.0] {
            let canvas = canvas_size((1920.0, 1080.0), (800.0, 600.0), zoom);
            assert!(close(canvas.width, base.width * zoom));
            assert!(close(canvas.height, base.height * zoom));
            // Aspect ratio is fixed at every zoom.
            assert!(close(
                canvas.width / canvas.height,
                base.width / base.height
            ));
        }
    }

    #[test]
    fn resizing_the_canvas_keeps_the_monitor_aspect() {
        let monitor = (1920.0, 1080.0);
        for available in [
            (800.0, 600.0),
            (400.0, 600.0),
            (1200.0, 300.0),
            (320.0, 240.0),
        ] {
            let fitted = fit_size(monitor, available);
            assert!(close(fitted.width / fitted.height, 1920.0 / 1080.0));
            assert!(fitted.width <= available.0 + 0.01);
            assert!(fitted.height <= available.1 + 0.01);
            for zoom in [0.5_f32, 1.0, 1.5, 2.0] {
                let canvas = canvas_size(monitor, available, zoom);
                assert!(close(canvas.width / canvas.height, 1920.0 / 1080.0));
            }
        }
    }

    #[test]
    fn centered_mapping_letterboxes_both_axes_evenly() {
        // Wider canvas than the monitor: the bars are on the left and right.
        let (scale, origin) = centered_mapping((1920.0, 1080.0), Size::new(1000.0, 400.0));
        assert!(close(scale, 400.0 / 1080.0));
        assert!(close(origin.x, (1000.0 - 1920.0 * scale) / 2.0));
        assert!(close(origin.y, 0.0));
        // Taller canvas than the monitor: the bars are on the top and bottom.
        let (scale, origin) = centered_mapping((1920.0, 1080.0), Size::new(800.0, 600.0));
        assert!(close(scale, 800.0 / 1920.0));
        assert!(close(origin.x, 0.0));
        assert!(close(origin.y, (600.0 - 1080.0 * scale) / 2.0));
    }

    #[test]
    fn centered_mapping_splits_the_letterbox_evenly() {
        // Taller canvas than the monitor ratio: horizontal origin stays 0,
        // vertical letterbox is halved.
        let (scale, origin) = centered_mapping((1920.0, 1080.0), Size::new(800.0, 600.0));
        assert!(close(scale, 800.0 / 1920.0));
        assert!(close(origin.x, 0.0));
        assert!(close(origin.y, 75.0));
        let (_, origin) = centered_mapping((1920.0, 1080.0), Size::new(800.0, 450.0));
        assert!(close(origin.x, 0.0));
        assert!(close(origin.y, 0.0));
    }

    #[test]
    fn resize_keeps_the_opposite_corner_fixed() {
        let dst = [100.0, 100.0];
        let size = [200.0, 100.0];
        assert_eq!(
            resize_target(Corner::BottomRight, dst, size, [400.0, 350.0]),
            [300.0, 250.0]
        );
        assert_eq!(
            resize_target(Corner::TopLeft, dst, size, [50.0, 60.0]),
            [250.0, 140.0]
        );
        assert_eq!(
            resize_target(Corner::TopRight, dst, size, [400.0, 60.0]),
            [300.0, 140.0]
        );
        assert_eq!(
            resize_target(Corner::BottomLeft, dst, size, [50.0, 350.0]),
            [250.0, 250.0]
        );
    }

    #[test]
    fn resize_dst_keeps_the_opposite_corner_in_place() {
        let dst = [100.0, 100.0];
        let size = [200.0, 100.0];
        let new_size = [300.0, 150.0];
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            let fixed = opposite_corner(corner, dst, size);
            let next = resize_dst(corner, dst, size, new_size);
            assert_eq!(opposite_corner(corner, next, new_size), fixed, "{corner:?}");
        }
    }

    #[test]
    fn locked_manual_resize_derives_the_other_axis_from_the_exact_ratio() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let ratio = [413.0, 257.0];
        let size = [413.0, 257.0];

        let wider = resize_manual_size(
            dst,
            size,
            Corner::BottomRight,
            [700.0, 257.0],
            true,
            Some(ratio),
            monitor,
            false,
        );
        assert_eq!(wider, [700, 436]);
        let taller = resize_manual_size(
            dst,
            size,
            Corner::BottomRight,
            [413.0, 800.0],
            true,
            Some(ratio),
            monitor,
            false,
        );
        assert_eq!(taller, [1286, 800]);
        // Going back to the original driver width returns the original height,
        // not a value derived from the rounded intermediate box.
        let back = resize_manual_size(
            dst,
            [700.0, 436.0],
            Corner::BottomRight,
            [413.0, 436.0],
            true,
            Some(ratio),
            monitor,
            false,
        );
        assert_eq!(back, [413, 257]);

        // Snapping moves the driver axis to the grid, then derives the other
        // axis from the same stored ratio.
        let snapped = resize_manual_size(
            dst,
            size,
            Corner::BottomRight,
            [704.0, 300.0],
            true,
            Some(ratio),
            monitor,
            true,
        );
        assert_eq!(snapped, [700, 436]);
    }

    #[test]
    fn manual_resize_snaps_grid_and_edges_only_when_enabled() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let size = [300.0, 200.0];
        let target = [417.3, 256.7];
        assert_eq!(
            resize_manual_size(
                dst,
                size,
                Corner::BottomRight,
                target,
                false,
                None,
                monitor,
                false,
            ),
            [417, 257]
        );
        assert_eq!(
            resize_manual_size(
                dst,
                size,
                Corner::BottomRight,
                target,
                false,
                None,
                monitor,
                true,
            ),
            [420, 260]
        );
        // Near the monitor edge the moving corner snaps flush, keeping the
        // opposite corner fixed.
        assert_eq!(
            resize_manual_size(
                dst,
                size,
                Corner::BottomRight,
                [1815.0, 975.0],
                false,
                None,
                monitor,
                true,
            ),
            [1820, 980]
        );
    }

    fn manual_editor(widget: WidgetBox, snap: bool) -> ProjectorEditor {
        ProjectorEditor {
            monitor: (1920.0, 1080.0),
            widgets: vec![widget],
            not_placed: Vec::new(),
            selected: None,
            snap,
            flow: None,
            flow_cancel_epoch: 0,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
        }
    }

    fn manual_box(
        size: [f64; 2],
        aspect_locked: bool,
        aspect_ratio: Option<[f64; 2]>,
    ) -> WidgetBox {
        WidgetBox {
            name: "pie".into(),
            dst: [100.0, 100.0],
            size,
            source_size: size,
            anchor: None,
            movable: true,
            resizable: true,
            aspect_locked,
            aspect_ratio,
            flow: None,
        }
    }

    fn canvas_drag(editor: &ProjectorEditor, from: Point, to: Point) -> Message {
        let mut state = EditorState::default();
        let _ = update_at(editor, &mut state, &press_left(), from)
            .unwrap()
            .into_inner();
        let action = update_at(editor, &mut state, &move_cursor(to), to).unwrap();
        let (message, _, _) = action.into_inner();
        message.expect("drag publishes a message")
    }

    #[test]
    fn manual_canvas_move_snap_changes_the_dropped_position() {
        let from = Point::new(150.0, 150.0);
        let to = Point::new(253.0, 307.0);
        let free = canvas_drag(
            &manual_editor(manual_box([200.0, 100.0], false, None), false),
            from,
            to,
        );
        let snapped = canvas_drag(
            &manual_editor(manual_box([200.0, 100.0], false, None), true),
            from,
            to,
        );
        let dst = |message: Message| match message {
            Message::PreviewDrag { anchor, offset, .. } => projector::anchored_dst(
                monitor(),
                (200, 100),
                anchor,
                [offset[0] as i64, offset[1] as i64],
            ),
            other => panic!("expected drag message, got {other:?}"),
        };
        assert_eq!(dst(free), [203, 257]);
        assert_eq!(dst(snapped), [200, 260]);
    }

    #[test]
    fn manual_canvas_resize_snap_and_aspect_lock_keep_the_opposite_corner() {
        let unlocked = |message: Message| match message {
            Message::PreviewResizePlaced {
                size,
                anchor,
                offset,
                name,
            } => {
                let dst = projector::anchored_dst(
                    monitor(),
                    (size[0] as i64, size[1] as i64),
                    anchor,
                    [offset[0] as i64, offset[1] as i64],
                );
                assert_eq!(name, "pie");
                (size, dst)
            }
            other => panic!("expected resize message, got {other:?}"),
        };
        // With dst [100, 100] and size [300, 200], the bottom-right corner is
        // at [400, 300]; moving to [517, 357] targets [417, 257].
        let press = Point::new(400.0, 300.0);
        let to = Point::new(517.0, 357.0);
        let free = canvas_drag(
            &manual_editor(manual_box([300.0, 200.0], false, None), false),
            press,
            to,
        );
        let snapped = canvas_drag(
            &manual_editor(manual_box([300.0, 200.0], false, None), true),
            press,
            to,
        );
        assert_eq!(unlocked(free), ([417, 257], [100, 100]));
        assert_eq!(unlocked(snapped), ([420, 260], [100, 100]));

        let ratio = [413.0, 257.0];
        let locked_press = Point::new(513.0, 357.0);
        let locked_to = Point::new(803.0, 400.0);
        let locked_free = canvas_drag(
            &manual_editor(manual_box(ratio, true, Some(ratio)), false),
            locked_press,
            locked_to,
        );
        let locked_snap = canvas_drag(
            &manual_editor(manual_box(ratio, true, Some(ratio)), true),
            locked_press,
            locked_to,
        );
        assert_eq!(unlocked(locked_free), ([703, 437], [100, 100]));
        assert_eq!(unlocked(locked_snap), ([700, 436], [100, 100]));
    }

    #[test]
    fn small_widgets_grab_the_nearest_corner() {
        let editor = ProjectorEditor {
            monitor: (1920.0, 1080.0),
            widgets: vec![WidgetBox {
                name: "pie".into(),
                dst: [10.0, 20.0],
                size: [4.0, 4.0],
                source_size: [4.0, 4.0],
                anchor: None,
                movable: true,
                resizable: true,
                aspect_locked: false,
                aspect_ratio: None,
                flow: None,
            }],
            not_placed: Vec::new(),
            selected: None,
            snap: false,
            flow: None,
            flow_cancel_epoch: 0,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
        };
        let positions = [
            (Corner::TopLeft, [10.0, 20.0]),
            (Corner::TopRight, [14.0, 20.0]),
            (Corner::BottomLeft, [10.0, 24.0]),
            (Corner::BottomRight, [14.0, 24.0]),
        ];
        for (corner, position) in positions {
            let hit = editor
                .handle_at(position[0], position[1], 10.0)
                .map(|(_, corner)| corner);
            assert_eq!(hit, Some(corner), "{corner:?} at {position:?}");
        }
        let hit = editor.handle_at(13.0, 20.5, 10.0).map(|(_, corner)| corner);
        assert_eq!(hit, Some(Corner::TopRight));
    }

    #[test]
    fn compact_lock_threshold_uses_output_pixels() {
        assert!(is_compact_lock_token([0.0, 0.0, 139.0, 72.0]));
        assert!(is_compact_lock_token([0.0, 0.0, 140.0, 71.9]));
        assert!(!is_compact_lock_token([0.0, 0.0, 140.0, 72.0]));
        assert!(!is_compact_lock_token([0.0, 0.0, 319.0, 338.0]));
    }

    #[test]
    fn lock_chrome_visibility_is_adaptive() {
        assert!(lock_chrome_visible(
            FlowTokenKind::Widget,
            false,
            true,
            false
        ));
        assert!(lock_chrome_visible(
            FlowTokenKind::Widget,
            false,
            false,
            true
        ));
        assert!(!lock_chrome_visible(
            FlowTokenKind::Widget,
            true,
            true,
            false
        ));
        assert!(lock_chrome_visible(
            FlowTokenKind::Widget,
            true,
            false,
            true
        ));
        assert!(!lock_chrome_visible(FlowTokenKind::Gap, false, true, true));
        // A lock keeps its border/inset, not the toolbar.
        let locked_layout = lock_chrome_layout(
            [0.0, 0.0, 376.0, 120.0],
            [0.0, 0.0, 376.0, 120.0],
            FlowTokenKind::Widget,
            false,
            false,
            None,
            [1000.0, 800.0],
        );
        assert!(locked_layout.is_none());
    }

    #[test]
    fn standard_lock_chip_sits_at_the_token_top_right_with_24px_buttons() {
        let token = [100.0, 50.0, 376.0, 120.0];
        let chip = plan_standard_lock_chip(token, [1000.0, 800.0]);
        assert_eq!(
            chip,
            [
                100.0 + 376.0 - LOCK_STANDARD_CHIP_W - 2.0,
                52.0,
                LOCK_STANDARD_CHIP_W,
                LOCK_STANDARD_CHIP_H
            ]
        );
        let layout = lock_chrome_layout(
            token,
            token,
            FlowTokenKind::Widget,
            true,
            false,
            None,
            [1000.0, 800.0],
        )
        .unwrap();
        assert_eq!(layout.mode, LockChromeMode::Standard);
        assert_eq!(layout.placement, LockToolbarPlacement::Corner);
        assert_eq!(layout.buttons[0].kind, LockButtonKind::Position);
        assert_eq!(layout.buttons[1].kind, LockButtonKind::Size);
        for button in layout.buttons {
            assert_eq!(button.rect[2], LOCK_BUTTON_PX);
            assert_eq!(button.rect[3], LOCK_BUTTON_PX);
        }
        assert!(layout.buttons[0].rect[0] >= layout.toolbar[0]);
        assert!(
            layout.buttons[1].rect[0] + LOCK_BUTTON_PX <= layout.toolbar[0] + layout.toolbar[2]
        );
    }

    #[test]
    fn compact_toolbar_prefers_right_then_above_then_below_and_clamps() {
        let token = [100.0, 100.0, 80.0, 50.0];
        let viewport = [1000.0, 800.0];
        let right = plan_compact_lock_toolbar(token, None, viewport);
        assert_eq!(right.placement, LockToolbarPlacement::Right);
        assert_eq!(right.token_overlap, 0.0);
        assert!(right.rect[0] >= token[0] + token[2]);

        // At the right edge "right" would clamp back over the token, so the
        // overlap-free candidate above wins and stays clamped in the viewport.
        let edge_token = [900.0, 100.0, 80.0, 50.0];
        let plan = plan_compact_lock_toolbar(edge_token, None, viewport);
        assert_eq!(plan.placement, LockToolbarPlacement::Above);
        assert_eq!(plan.token_overlap, 0.0);
        assert!(plan.rect[0] + plan.rect[2] <= viewport[0] - LOCK_VIEWPORT_EDGE + 1e-9);
        assert!(plan.rect[0] >= LOCK_VIEWPORT_EDGE - 1e-9);
        assert!(plan.rect[1] >= LOCK_VIEWPORT_EDGE - 1e-9);
        // A token glued to the top edge either clamps an above/below box into
        // the viewport or picks the right side; every box stays clamped.
        let top_edge = [100.0, 0.0, 80.0, 30.0];
        let plan = plan_compact_lock_toolbar(top_edge, None, viewport);
        assert!(plan.rect[0] >= LOCK_VIEWPORT_EDGE - 1e-9);
        assert!(plan.rect[1] >= LOCK_VIEWPORT_EDGE - 1e-9);
        assert!(plan.rect[1] + plan.rect[3] <= viewport[1] - LOCK_VIEWPORT_EDGE + 1e-9);

        // A game band on the right makes the candidate above/below score lower
        // than overlapping the game.
        let game = Some([200.0, 60.0, 500.0, 200.0]);
        let plan = plan_compact_lock_toolbar(token, game, viewport);
        assert_ne!(plan.placement, LockToolbarPlacement::Right);
        assert_eq!(plan.token_overlap, 0.0);
    }

    #[test]
    fn compact_toolbar_avoids_token_overlap_when_another_candidate_fits() {
        let token = [0.0, 0.0, 60.0, 40.0];
        let viewport = [400.0, 300.0];
        let plan = plan_compact_lock_toolbar(token, None, viewport);
        assert_eq!(plan.placement, LockToolbarPlacement::Right);
        assert_eq!(plan.token_overlap, 0.0);
        // A token touching the top-left corner cannot place above/right-left
        // without clamping; the planner still keeps the box inside the viewport.
        assert!(plan.rect[0] >= LOCK_VIEWPORT_EDGE - 1e-9);
        assert!(plan.rect[1] >= LOCK_VIEWPORT_EDGE - 1e-9);
        assert!(plan.rect[0] + plan.rect[2] <= viewport[0] - LOCK_VIEWPORT_EDGE + 1e-9);
        assert!(plan.rect[1] + plan.rect[3] <= viewport[1] - LOCK_VIEWPORT_EDGE + 1e-9);
    }

    #[test]
    fn drag_threshold_is_three_screen_pixels() {
        let start = Point::new(10.0, 10.0);
        assert!(!drag_threshold_exceeded(start, Point::new(12.5, 10.0)));
        assert!(drag_threshold_exceeded(start, Point::new(13.0, 10.0)));
        assert!(drag_threshold_exceeded(start, Point::new(10.0, 14.0)));
    }

    #[test]
    fn cancel_epoch_clears_stale_flow_drag_and_hover_state() {
        let mut state = EditorState {
            flow_drag: Some(FlowDragState {
                uid: "coords".into(),
                widget_name: "coords".into(),
                kind: FlowTokenKind::Widget,
                start_local: Point::new(0.0, 0.0),
                grab_offset: [0.0, 0.0],
                last_pointer: [10.0, 10.0],
                activated: true,
                box_size: [100.0, 20.0],
            }),
            hovered: Some("coords".into()),
            ..EditorState::default()
        };
        assert!(state.sync_flow_cancel_epoch(1));
        assert!(state.flow_drag.is_none());
        assert!(state.hovered.is_none());
        assert!(!state.sync_flow_cancel_epoch(1));
    }

    #[test]
    fn canvas_keyboard_escape_cancels_the_active_flow_drag() {
        let editor = ProjectorEditor {
            monitor: (1920.0, 1080.0),
            widgets: Vec::new(),
            not_placed: Vec::new(),
            selected: None,
            snap: false,
            flow: Some(FlowCanvasInfo::default()),
            flow_cancel_epoch: 0,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
        };
        let mut state = EditorState {
            flow_drag: Some(FlowDragState {
                uid: "coords".into(),
                widget_name: "coords".into(),
                kind: FlowTokenKind::Widget,
                start_local: Point::new(0.0, 0.0),
                grab_offset: [0.0, 0.0],
                last_pointer: [10.0, 10.0],
                activated: true,
                box_size: [100.0, 20.0],
            }),
            hovered: Some("coords".into()),
            ..EditorState::default()
        };
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        });
        let action = canvas::Program::update(
            &editor,
            &mut state,
            &event,
            Rectangle::new(Point::ORIGIN, Size::new(100.0, 100.0)),
            mouse::Cursor::Available(Point::new(10.0, 10.0)),
        )
        .expect("escape publishes a cancel action");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::FlowDragCancel)));
        assert!(state.flow_drag.is_none());
        assert!(state.hovered.is_none());
    }

    fn flow_widget(name: &str, zone: &str, row: usize, dst: [f64; 2], size: [f64; 2]) -> WidgetBox {
        WidgetBox {
            name: name.into(),
            dst,
            size,
            source_size: size,
            anchor: None,
            movable: false,
            resizable: false,
            aspect_locked: false,
            aspect_ratio: None,
            flow: Some(FlowTokenMeta {
                uid: format!("{zone}:{row}:{name}"),
                zone: zone.into(),
                row,
                col: 0,
                kind: FlowTokenKind::Widget,
                locks: FlowLocks::default(),
                position_locked: false,
                fixed: false,
                lock_rect: None,
                lock_output: None,
                size: None,
            }),
        }
    }

    fn flow_canvas_info(
        zones: Vec<(&str, &str, [f64; 4])>,
        target: FlowDropTarget,
    ) -> FlowCanvasInfo {
        FlowCanvasInfo {
            zones: zones
                .into_iter()
                .map(|(key, label, rect)| FlowZoneOverlay {
                    key: key.into(),
                    label: label.into(),
                    rect,
                })
                .collect(),
            drop: Some(FlowDragPreview {
                uid: "coords".into(),
                pointer: [0.0, 0.0],
                target,
                proposal: BTreeMap::new(),
            }),
            ..FlowCanvasInfo::default()
        }
    }

    fn insertion_bar<'a>(
        bars: &'a [FlowInsertionBar],
        zone: &str,
        edge: FlowInsertionEdge,
    ) -> &'a FlowInsertionBar {
        bars.iter()
            .find(|bar| bar.zone == zone && bar.edge == edge)
            .unwrap_or_else(|| panic!("missing {edge:?} bar for {zone}"))
    }

    #[test]
    fn insertion_bars_match_shared_guide_geometry_and_active_edges() {
        let zones = vec![
            ("left", "Left", [77.0, 24.0, 616.0, 1032.0]),
            ("right", "Right", [1321.0, 24.0, 431.0, 1032.0]),
        ];
        let widgets = vec![
            flow_widget("eyeZoom", "left", 0, [77.0, 135.0], [616.0, 810.0]),
            flow_widget("cCounter", "right", 0, [1321.0, 260.0], [376.0, 56.0]),
            flow_widget("eCounter", "right", 1, [1321.0, 340.0], [184.0, 56.0]),
            flow_widget("coords", "right", 2, [1321.0, 420.0], [424.0, 38.0]),
            flow_widget("pie", "right", 3, [1321.0, 482.0], [319.0, 338.0]),
            flow_widget("piePercent", "right", 3, [1664.0, 527.0], [88.0, 248.0]),
        ];
        let top_info = flow_canvas_info(
            zones.clone(),
            FlowDropTarget::NewRow {
                zone: "right".into(),
                row_index: 0,
            },
        );
        let bars = flow_insertion_bars(&top_info, &widgets, 1.0);
        assert_eq!(bars.len(), 4);
        let right_top = insertion_bar(&bars, "right", FlowInsertionEdge::Top);
        let right_bottom = insertion_bar(&bars, "right", FlowInsertionEdge::Bottom);
        let left_top = insertion_bar(&bars, "left", FlowInsertionEdge::Top);
        let left_bottom = insertion_bar(&bars, "left", FlowInsertionEdge::Bottom);
        assert_eq!(right_top.rect, [1321.0, 236.0, 431.0, 24.0]);
        assert_eq!(right_bottom.rect, [1321.0, 820.0, 431.0, 24.0]);
        assert_eq!(left_top.rect, [77.0, 111.0, 616.0, 24.0]);
        assert_eq!(left_bottom.rect, [77.0, 945.0, 616.0, 24.0]);
        assert_eq!(right_top.label, "＋ Row above");
        assert_eq!(right_bottom.label, "＋ Row below");
        assert!(right_top.active);
        assert!(!right_bottom.active);
        assert!(!left_top.active && !left_bottom.active);
        assert_eq!(right_top.row_index, 0);
        assert_eq!(right_bottom.row_index, 4);
        assert_eq!(right_top.row_count, 4);

        let bottom_info = flow_canvas_info(
            zones,
            FlowDropTarget::NewRow {
                zone: "right".into(),
                row_index: 4,
            },
        );
        let bars = flow_insertion_bars(&bottom_info, &widgets, 1.0);
        assert!(!insertion_bar(&bars, "right", FlowInsertionEdge::Top).active);
        assert!(insertion_bar(&bars, "right", FlowInsertionEdge::Bottom).active);
        assert!(!insertion_bar(&bars, "left", FlowInsertionEdge::Top).active);
        assert!(!insertion_bar(&bars, "left", FlowInsertionEdge::Bottom).active);
    }

    #[test]
    fn insertion_bars_clamp_to_shared_guides_fields_and_scale() {
        let zones = vec![
            ("right", "Right", [1321.0, 24.0, 431.0, 1032.0]),
            ("top-left", "Top left", [24.0, 24.0, 608.0, 400.0]),
        ];
        let widgets = vec![
            flow_widget("cCounter", "right", 0, [1321.0, 30.0], [376.0, 56.0]),
            flow_widget("eCounter", "right", 1, [1321.0, 1090.0], [184.0, 10.0]),
            flow_widget("coords", "top-left", 0, [24.0, 24.0], [100.0, 10.0]),
            flow_widget("pie", "top-left", 1, [24.0, 420.0], [100.0, 20.0]),
        ];
        let target = FlowDropTarget::NewRow {
            zone: "top-left".into(),
            row_index: 2,
        };
        let info = flow_canvas_info(zones.clone(), target);
        let bars = flow_insertion_bars(&info, &widgets, 1.0);
        assert_eq!(
            insertion_bar(&bars, "right", FlowInsertionEdge::Top).rect,
            [1321.0, 24.0, 431.0, 24.0]
        );
        assert_eq!(
            insertion_bar(&bars, "right", FlowInsertionEdge::Bottom).rect,
            [1321.0, 1032.0, 431.0, 24.0]
        );
        assert_eq!(
            insertion_bar(&bars, "top-left", FlowInsertionEdge::Top).rect,
            [24.0, 24.0, 608.0, 24.0]
        );
        assert_eq!(
            insertion_bar(&bars, "top-left", FlowInsertionEdge::Bottom).rect,
            [24.0, 400.0, 608.0, 24.0]
        );
        for bar in &bars {
            let zone = zones
                .iter()
                .find(|(key, _, _)| *key == bar.zone)
                .map(|(_, _, rect)| *rect)
                .unwrap();
            assert!(bar.rect[0] >= zone[0]);
            assert!(bar.rect[1] >= zone[1]);
            assert!(bar.rect[0] + bar.rect[2] <= zone[0] + zone[2]);
            assert!(bar.rect[1] + bar.rect[3] <= zone[1] + zone[3]);
        }
        assert!(insertion_bar(&bars, "top-left", FlowInsertionEdge::Bottom).active);
        assert!(!insertion_bar(&bars, "top-left", FlowInsertionEdge::Top).active);

        let scaled_info = flow_canvas_info(
            zones,
            FlowDropTarget::NewRow {
                zone: "right".into(),
                row_index: 0,
            },
        );
        let scaled_widgets = vec![
            flow_widget("cCounter", "right", 0, [1321.0, 260.0], [376.0, 56.0]),
            flow_widget("eCounter", "right", 1, [1321.0, 900.0], [184.0, 100.0]),
        ];
        let bars = flow_insertion_bars(&scaled_info, &scaled_widgets, 2.0);
        let top = insertion_bar(&bars, "right", FlowInsertionEdge::Top);
        let bottom = insertion_bar(&bars, "right", FlowInsertionEdge::Bottom);
        assert_eq!(top.rect, [1321.0, 248.0, 431.0, 12.0]);
        assert_eq!(bottom.rect, [1321.0, 1000.0, 431.0, 12.0]);
        assert!(top.active);
    }

    #[test]
    fn insertion_bars_require_drag_and_skip_empty_zones() {
        let zones = vec![
            ("left", "Left", [77.0, 24.0, 616.0, 1032.0]),
            ("right", "Right", [1321.0, 24.0, 431.0, 1032.0]),
        ];
        let widgets = vec![flow_widget(
            "cCounter",
            "right",
            0,
            [1321.0, 260.0],
            [376.0, 56.0],
        )];
        let mut info = flow_canvas_info(
            zones.clone(),
            FlowDropTarget::NewRow {
                zone: "left".into(),
                row_index: 0,
            },
        );
        let bars = flow_insertion_bars(&info, &widgets, 1.0);
        assert_eq!(bars.len(), 2);
        assert!(bars.iter().all(|bar| bar.zone == "right"));
        assert!(bars.iter().all(|bar| !bar.active));

        info.drop = None;
        assert!(flow_insertion_bars(&info, &widgets, 1.0).is_empty());

        let dock_info = flow_canvas_info(
            zones,
            FlowDropTarget::Dock {
                zone: "right".into(),
                target_uid: "right:0:cCounter".into(),
                side: FlowDropSide::After,
            },
        );
        let bars = flow_insertion_bars(&dock_info, &widgets, 1.0);
        assert_eq!(bars.len(), 2);
        assert!(bars.iter().all(|bar| !bar.active));
    }

    #[test]
    fn insertion_bars_use_real_boat_layout_and_core_target_resolves_them() {
        use hyprmcsr_core::config::{ModeProjector, ProjectorLayout, ProjectorWidget};
        use hyprmcsr_core::projector::{Geometry, Rect};
        use hyprmcsr_core::projector_flow;

        let setup = ModeProjector {
            widgets: [
                "eyeZoom",
                "cCounter",
                "eCounter",
                "coords",
                "pie",
                "piePercent",
            ]
            .into_iter()
            .map(|name| ProjectorWidget {
                name: name.into(),
                ..ProjectorWidget::default()
            })
            .collect(),
            ..ModeProjector::default()
        };
        let geometry = Geometry {
            window: (384, 16384),
            capture: (384, 16384),
            origin: (0, 0),
            projector: (1920, 1080),
        };
        let specs = projector::widget_specs(&setup, &geometry, 1);
        let mut flow = projector_flow::default_boat_flow();
        let pie_row = flow.zones.get_mut("right-middle").unwrap().pop().unwrap();
        flow.zones.insert("right-bottom".to_string(), vec![pie_row]);
        let layout = projector_flow::compute_flow_layout(
            "boat",
            (1920, 1080),
            Some(Rect::new(768, 0, 384, 1080)),
            &specs,
            &flow,
            ProjectorLayout::LeftRight,
        );
        let zones = projector_flow::SIDE_ZONE_KEYS
            .into_iter()
            .filter_map(|key| {
                layout.metrics.zones.get(key).map(|rect| FlowZoneOverlay {
                    key: key.into(),
                    label: key.into(),
                    rect: [rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64],
                })
            })
            .collect();
        let widgets: Vec<WidgetBox> = layout
            .placements
            .iter()
            .filter(|placement| !placement.unplaced)
            .map(|placement| {
                let mut widget = flow_widget(
                    &placement.widget,
                    &placement.zone,
                    placement.row_index,
                    [placement.rect.x as f64, placement.rect.y as f64],
                    [placement.rect.w as f64, placement.rect.h as f64],
                );
                if let Some(uid) = placement.uid.as_deref() {
                    widget.flow.as_mut().unwrap().uid = uid.into();
                }
                widget
            })
            .collect();
        let info = FlowCanvasInfo {
            zones,
            game: layout
                .metrics
                .game
                .map(|rect| [rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64]),
            guides: Some(FlowGuidesOverlay {
                left_x: layout.metrics.guides.left_x as f64,
                right_x: layout.metrics.guides.right_x as f64,
                center_y: layout.metrics.guides.center_y as f64,
            }),
            conflicts: Vec::new(),
            drop: Some(FlowDragPreview {
                uid: "coords".into(),
                pointer: [0.0, 0.0],
                target: FlowDropTarget::NewRow {
                    zone: "right-middle".into(),
                    row_index: 0,
                },
                proposal: BTreeMap::new(),
            }),
        };
        let bars = flow_insertion_bars(&info, &widgets, 1.0);
        let right_top_top = insertion_bar(&bars, "right-top", FlowInsertionEdge::Top);
        let right_top_bottom = insertion_bar(&bars, "right-top", FlowInsertionEdge::Bottom);
        let right_middle_top = insertion_bar(&bars, "right-middle", FlowInsertionEdge::Top);
        let right_middle_bottom = insertion_bar(&bars, "right-middle", FlowInsertionEdge::Bottom);
        let right_bottom_top = insertion_bar(&bars, "right-bottom", FlowInsertionEdge::Top);
        let right_bottom_bottom = insertion_bar(&bars, "right-bottom", FlowInsertionEdge::Bottom);
        let left_middle_top = insertion_bar(&bars, "left-middle", FlowInsertionEdge::Top);
        let left_middle_bottom = insertion_bar(&bars, "left-middle", FlowInsertionEdge::Bottom);
        assert_eq!(right_top_top.rect, [1321.0, 128.0, 376.0, 24.0]);
        assert_eq!(right_top_bottom.rect, [1321.0, 208.0, 376.0, 24.0]);
        assert_eq!(right_middle_top.rect, [1321.0, 463.0, 566.0, 24.0]);
        assert_eq!(right_middle_bottom.rect, [1321.0, 593.0, 566.0, 24.0]);
        assert_eq!(right_bottom_top.rect, [1321.0, 720.0, 431.0, 24.0]);
        assert_eq!(right_bottom_bottom.rect, [1321.0, 1056.0, 431.0, 24.0]);
        assert_eq!(left_middle_top.rect, [77.0, 360.0, 616.0, 24.0]);
        assert_eq!(left_middle_bottom.rect, [77.0, 696.0, 616.0, 24.0]);
        assert!(right_middle_top.active);
        assert!(!right_middle_bottom.active);
        assert!(!right_top_top.active && !right_bottom_top.active);

        let bar_point = |bar: &FlowInsertionBar| {
            let fraction = match bar.edge {
                FlowInsertionEdge::Top => 0.25,
                FlowInsertionEdge::Bottom => 0.75,
            };
            (
                bar.rect[0] + bar.rect[2] / 2.0,
                bar.rect[1] + bar.rect[3] * fraction,
            )
        };
        for (bar, zone, row_index) in [
            (&right_top_top, "right-top", 0),
            (&right_top_bottom, "right-top", right_top_bottom.row_count),
            (&right_middle_top, "right-middle", 0),
            (
                &right_middle_bottom,
                "right-middle",
                right_middle_bottom.row_count,
            ),
            (&right_bottom_top, "right-bottom", 0),
            (
                &right_bottom_bottom,
                "right-bottom",
                right_bottom_bottom.row_count,
            ),
        ] {
            assert_eq!(
                projector_flow::flow_drop_target(&flow, &layout, "coords", bar_point(bar)),
                FlowDropTarget::NewRow {
                    zone: zone.into(),
                    row_index,
                },
                "{zone} {row_index}"
            );
        }
    }

    #[test]
    fn token_label_marks_gaps_and_fixed_boxes() {
        let gap = WidgetBox {
            name: "coords".into(),
            dst: [0.0, 0.0],
            size: [10.0, 10.0],
            source_size: [10.0, 10.0],
            anchor: None,
            movable: false,
            resizable: false,
            aspect_locked: false,
            aspect_ratio: None,
            flow: Some(FlowTokenMeta {
                uid: "coords".into(),
                zone: "right".into(),
                row: 0,
                col: 0,
                kind: FlowTokenKind::Gap,
                locks: FlowLocks::default(),
                position_locked: false,
                fixed: false,
                lock_rect: None,
                lock_output: None,
                size: None,
            }),
        };
        assert_eq!(token_label(&gap), "coords (gap)");
        assert!(gap.is_flow_gap());
        assert!(gap.is_flow_draggable());
        let fixed = WidgetBox {
            name: "game".into(),
            dst: [0.0, 0.0],
            size: [10.0, 10.0],
            source_size: [10.0, 10.0],
            anchor: None,
            movable: false,
            resizable: false,
            aspect_locked: false,
            aspect_ratio: None,
            flow: None,
        };
        assert_eq!(token_label(&fixed), "game (fixed)");
    }

    #[test]
    fn the_game_reference_band_is_not_clickable() {
        let mut editor = resize_test_editor(Some("cCounter"), [100.0, 100.0]);
        editor.widgets.push(WidgetBox {
            name: "game".into(),
            dst: [768.0, 0.0],
            size: [384.0, 1080.0],
            source_size: [384.0, 1080.0],
            anchor: None,
            movable: false,
            resizable: false,
            aspect_locked: false,
            aspect_ratio: None,
            flow: None,
        });
        assert!(editor.hit(900.0, 500.0).is_none());
        assert_eq!(
            editor.hit(1340.0, 280.0).map(|widget| widget.name.as_str()),
            Some("cCounter")
        );
    }

    fn resize_test_bounds() -> Rectangle {
        Rectangle::new(Point::ORIGIN, Size::new(1920.0, 1080.0))
    }

    fn resize_test_editor(selected: Option<&str>, size: [f64; 2]) -> ProjectorEditor {
        ProjectorEditor {
            monitor: (1920.0, 1080.0),
            widgets: vec![WidgetBox {
                name: "cCounter".into(),
                dst: [1321.0, 260.0],
                size,
                source_size: size,
                anchor: None,
                movable: false,
                resizable: false,
                aspect_locked: false,
                aspect_ratio: None,
                flow: Some(FlowTokenMeta {
                    uid: "cCounter".into(),
                    zone: "right".into(),
                    row: 0,
                    col: 0,
                    kind: FlowTokenKind::Widget,
                    locks: FlowLocks::default(),
                    position_locked: false,
                    fixed: false,
                    lock_rect: None,
                    lock_output: None,
                    size: None,
                }),
            }],
            not_placed: Vec::new(),
            selected: selected.map(str::to_string),
            snap: false,
            flow: Some(FlowCanvasInfo::default()),
            flow_cancel_epoch: 0,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
        }
    }

    fn press_left() -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }

    fn release_left() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    fn move_cursor(position: Point) -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position })
    }

    fn escape_event() -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        })
    }

    fn update_at(
        editor: &ProjectorEditor,
        state: &mut EditorState,
        event: &Event,
        point: Point,
    ) -> Option<Action<Message>> {
        canvas::Program::update(
            editor,
            state,
            event,
            resize_test_bounds(),
            mouse::Cursor::Available(point),
        )
    }

    #[test]
    fn flow_token_meta_resizable_helper_respects_kind_and_locks() {
        let mut widget = flow_widget("cCounter", "right", 0, [1321.0, 260.0], [376.0, 56.0]);
        assert!(widget.is_flow_resizable());
        widget.flow.as_mut().unwrap().locks.size = true;
        assert!(!widget.is_flow_resizable());
        widget.flow.as_mut().unwrap().locks.size = false;
        widget.flow.as_mut().unwrap().locks.position = true;
        assert!(!widget.is_flow_resizable());
        widget.flow.as_mut().unwrap().locks.position = false;
        widget.flow.as_mut().unwrap().fixed = true;
        assert!(!widget.is_flow_resizable());
        widget.flow.as_mut().unwrap().fixed = false;
        widget.flow.as_mut().unwrap().position_locked = true;
        assert!(!widget.is_flow_resizable());

        let mut gap = flow_widget("coords", "right", 1, [1321.0, 340.0], [424.0, 38.0]);
        let flow = gap.flow.as_mut().unwrap();
        flow.kind = FlowTokenKind::Gap;
        flow.size = Some(FlowSize { w: 424.0, h: 38.0 });
        assert!(!gap.is_flow_resizable(), "gaps carry a size but stay fixed");
    }

    #[test]
    fn flow_resize_preview_keeps_aspect_clamps_and_fixes_opposite_corner() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let size = [200.0, 100.0];

        let (preview_dst, preview_size) =
            compute_flow_resize_preview(dst, size, Corner::BottomRight, [400.0, 350.0], monitor);
        assert_eq!(preview_dst, [100.0, 100.0]);
        assert_eq!(preview_size, [500.0, 250.0]);
        assert!((preview_size[0] / preview_size[1] - 2.0).abs() < 1e-9);
        assert_eq!(
            opposite_corner(Corner::BottomRight, preview_dst, preview_size),
            opposite_corner(Corner::BottomRight, dst, size)
        );

        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            let pointer = match corner {
                Corner::BottomRight => [700.0, 500.0],
                Corner::TopLeft => [10.0, 10.0],
                Corner::TopRight => [700.0, 10.0],
                Corner::BottomLeft => [10.0, 500.0],
            };
            let (preview_dst, preview_size) =
                compute_flow_resize_preview(dst, size, corner, pointer, monitor);
            assert!(
                (preview_size[0] / preview_size[1] - 2.0).abs() < 1e-9,
                "{corner:?}: aspect changed for {preview_size:?}"
            );
            assert_eq!(
                opposite_corner(corner, preview_dst, preview_size),
                opposite_corner(corner, dst, size),
                "{corner:?}: opposite corner moved"
            );
        }

        // Dragging into the fixed corner clamps both axes up to the minimum
        // output size while preserving the 2:1 aspect ratio.
        let (_, min_size) =
            compute_flow_resize_preview(dst, size, Corner::BottomRight, [100.0, 100.0], monitor);
        assert_eq!(min_size, [32.0, 16.0]);
        assert!(min_size[0] >= MIN_FLOW_TOKEN_OUTPUT_PX);
        assert!(min_size[1] >= MIN_FLOW_TOKEN_OUTPUT_PX);

        // A huge drag clamps to the monitor dimensions preserving aspect.
        let (_, max_size) = compute_flow_resize_preview(
            dst,
            size,
            Corner::BottomRight,
            [10_000.0, 10_000.0],
            (800.0, 400.0),
        );
        assert_eq!(max_size, [800.0, 400.0]);
        assert!((max_size[0] / max_size[1] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn flow_handle_rects_are_ten_pixel_squares_at_the_corners() {
        let handles = flow_handle_rects([10.0, 20.0, 100.0, 50.0]);
        assert_eq!(
            handles,
            [
                [5.0, 15.0, 10.0, 10.0],
                [105.0, 15.0, 10.0, 10.0],
                [5.0, 65.0, 10.0, 10.0],
                [105.0, 65.0, 10.0, 10.0],
            ]
        );
    }

    #[test]
    fn selected_flow_handle_hit_precedes_lock_chrome_and_token_drag() {
        let editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        let bounds = resize_test_bounds();
        let token = [1321.0, 260.0, 376.0, 120.0];
        let chrome = lock_chrome_layout(
            token,
            token,
            FlowTokenKind::Widget,
            true,
            true,
            None,
            [bounds.width as f64, bounds.height as f64],
        )
        .expect("selected token shows lock chrome");
        let size_button = chrome.buttons[1];
        assert_eq!(size_button.kind, LockButtonKind::Size);
        let overlap = Point::new(1689.0, 268.0);
        assert!(
            rect_contains(size_button.rect, overlap.x as f64, overlap.y as f64),
            "test point must also be inside the lock size button"
        );

        // Near the corner the resize handle wins even inside the button rect.
        let mut state = EditorState::default();
        let action = update_at(&editor, &mut state, &press_left(), overlap)
            .expect("corner press is captured");
        let (message, _, status) = action.into_inner();
        assert!(
            message.is_none(),
            "resize handle must not publish a Tab message"
        );
        assert_eq!(status, iced::event::Status::Captured);
        assert!(state.flow_resize.is_some());
        assert!(state.flow_drag.is_none());

        // Lock button centres stay outside the 10px corner capture and click.
        let center = Point::new(
            size_button.rect[0] as f32 + size_button.rect[2] as f32 / 2.0,
            size_button.rect[1] as f32 + size_button.rect[3] as f32 / 2.0,
        );
        assert!(
            editor
                .flow_resize_handle_at(center.x as f64, center.y as f64, HANDLE_PX)
                .is_none()
        );
        let mut state = EditorState::default();
        let action = update_at(&editor, &mut state, &press_left(), center)
            .expect("lock button press is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(
            message,
            Some(Message::FlowLockSize {
                zone,
                row: 0,
                col: 0
            }) if zone == "right"
        ));
        assert!(state.flow_resize.is_none());
        assert!(state.flow_drag.is_none());

        // Hovering the handle shows the diagonal resize cursor; body shows Grab.
        let corner_cursor = mouse::Cursor::Available(overlap);
        assert_eq!(
            canvas::Program::mouse_interaction(&editor, &state, bounds, corner_cursor),
            mouse::Interaction::ResizingDiagonallyUp
        );
        assert_eq!(
            canvas::Program::mouse_interaction(
                &editor,
                &state,
                bounds,
                mouse::Cursor::Available(Point::new(1500.0, 320.0)),
            ),
            mouse::Interaction::Grab
        );

        // An unselected token's first click selects it instead of resizing.
        let unselected = resize_test_editor(None, [376.0, 120.0]);
        let mut state = EditorState::default();
        let action = update_at(
            &unselected,
            &mut state,
            &press_left(),
            Point::new(1500.0, 320.0),
        )
        .expect("token body click is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::PreviewSelect(name)) if name == "cCounter"));
        assert!(state.flow_resize.is_none());
    }

    #[test]
    fn locked_flow_handle_rejects_with_reason_and_not_allowed_cursor() {
        let mut editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        editor.widgets[0].flow.as_mut().unwrap().locks.size = true;
        let corner = Point::new(1697.0, 260.0);
        let mut state = EditorState::default();
        let action = update_at(&editor, &mut state, &press_left(), corner)
            .expect("locked handle press is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(
            message,
            Some(Message::FlowReject(reason))
                if reason == "Size is locked – unlock it first."
        ));
        assert!(state.flow_resize.is_none());
        assert!(state.flow_drag.is_none());
        assert_eq!(
            canvas::Program::mouse_interaction(
                &editor,
                &state,
                resize_test_bounds(),
                mouse::Cursor::Available(corner),
            ),
            mouse::Interaction::NotAllowed
        );

        let mut editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        editor.widgets[0].flow.as_mut().unwrap().position_locked = true;
        let mut state = EditorState::default();
        let action = update_at(&editor, &mut state, &press_left(), corner)
            .expect("position-locked handle press is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(
            message,
            Some(Message::FlowReject(reason))
                if reason == "Position is locked – unlock it first."
        ));
        assert!(state.flow_resize.is_none());
    }

    #[test]
    fn locked_compact_flow_token_can_be_selected_and_unlocked_via_chrome() {
        let mut editor = resize_test_editor(None, [100.0, 30.0]);
        editor.widgets[0].name = "coords".into();
        let flow = editor.widgets[0].flow.as_mut().unwrap();
        flow.uid = "coords".into();
        flow.position_locked = true;
        flow.locks.position = true;
        let body = Point::new(1371.0, 275.0);
        let mut state = EditorState::default();
        let action = update_at(&editor, &mut state, &press_left(), body)
            .expect("locked compact token body click is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::PreviewSelect(name)) if name == "coords"));

        editor.selected = Some("coords".into());
        let layout = lock_chrome_layout(
            [1321.0, 260.0, 100.0, 30.0],
            [1321.0, 260.0, 100.0, 30.0],
            FlowTokenKind::Widget,
            false,
            true,
            None,
            [1920.0, 1080.0],
        )
        .expect("selected compact locked token shows lock chrome");
        let position = layout.buttons[0];
        let center = Point::new(
            position.rect[0] as f32 + position.rect[2] as f32 / 2.0,
            position.rect[1] as f32 + position.rect[3] as f32 / 2.0,
        );
        let action = update_at(&editor, &mut state, &press_left(), center)
            .expect("lock position button press is captured");
        let (message, _, _) = action.into_inner();
        assert!(matches!(
            message,
            Some(Message::FlowLockPosition { zone, row: 0, col: 0 }) if zone == "right"
        ));
    }

    #[test]
    fn deferred_flow_resize_only_commits_on_release() {
        let editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        let corner = Point::new(1697.0, 260.0);
        let moved = Point::new(1791.0, 230.0);
        let mut state = EditorState::default();

        let action = update_at(&editor, &mut state, &press_left(), corner)
            .expect("handle press starts resize");
        let (message, _, status) = action.into_inner();
        assert!(message.is_none());
        assert_eq!(status, iced::event::Status::Captured);
        let resize = state.flow_resize.as_ref().expect("resize state");
        assert_eq!(resize.corner, Corner::TopRight);
        assert_eq!(resize.orig_dst, [1321.0, 260.0]);
        assert_eq!(resize.orig_size, [376.0, 120.0]);
        assert!(!resize.activated);

        let action = update_at(&editor, &mut state, &move_cursor(moved), moved)
            .expect("move is captured and redraws");
        let (message, _, status) = action.into_inner();
        assert!(
            message.is_none(),
            "pointer move must not publish a Tab message"
        );
        assert_eq!(status, iced::event::Status::Captured);
        let resize = state.flow_resize.as_ref().expect("resize state");
        assert!(resize.activated);
        assert!((resize.preview_size[0] - 470.0).abs() < 1e-6);
        assert!((resize.preview_size[1] - 150.0).abs() < 1e-6);
        assert!((resize.preview_dst[0] - 1321.0).abs() < 1e-6);
        assert!((resize.preview_dst[1] - 230.0).abs() < 1e-6);
        assert!(state.flow_drag.is_none());

        let action = update_at(&editor, &mut state, &release_left(), moved)
            .expect("release publishes the commit");
        let (message, _, _) = action.into_inner();
        match message {
            Some(Message::FlowResizeCommit { uid, size }) => {
                assert_eq!(uid, "cCounter");
                assert!((size[0] - 470.0).abs() < 1e-6);
                assert!((size[1] - 150.0).abs() < 1e-6);
            }
            other => panic!("expected flow resize commit, got {other:?}"),
        }
        assert!(state.flow_resize.is_none());
    }

    #[test]
    fn flow_resize_release_without_movement_or_outside_bounds_does_not_commit() {
        let editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        let corner = Point::new(1697.0, 260.0);
        let moved = Point::new(1791.0, 230.0);

        // Press and release without moving: no commit.
        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), corner).unwrap();
        let action = update_at(&editor, &mut state, &release_left(), corner).unwrap();
        let (message, _, _) = action.into_inner();
        assert!(message.is_none());
        assert!(state.flow_resize.is_none());

        // Move then release outside the canvas: no commit either.
        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), corner).unwrap();
        let _ = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let action = canvas::Program::update(
            &editor,
            &mut state,
            &release_left(),
            resize_test_bounds(),
            mouse::Cursor::Unavailable,
        )
        .unwrap();
        let (message, _, _) = action.into_inner();
        assert!(message.is_none());
        assert!(state.flow_resize.is_none());
    }

    #[test]
    fn cancel_epoch_and_escape_clear_flow_resize() {
        let editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        let corner = Point::new(1697.0, 260.0);
        let moved = Point::new(1791.0, 230.0);

        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), corner).unwrap();
        let _ = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        assert!(state.flow_resize.is_some());
        let mut cancelled_editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        cancelled_editor.flow_cancel_epoch = 1;
        let action = update_at(&cancelled_editor, &mut state, &move_cursor(moved), moved)
            .expect("epoch change requests a redraw");
        let (message, _, _) = action.into_inner();
        assert!(message.is_none());
        assert!(state.flow_resize.is_none());
        assert!(state.flow_drag.is_none());
        assert!(state.hovered.is_none());

        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), corner).unwrap();
        let _ = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let action = update_at(&editor, &mut state, &escape_event(), moved)
            .expect("escape publishes a cancel action");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::FlowDragCancel)));
        assert!(state.flow_resize.is_none());
        assert!(state.hovered.is_none());
    }

    #[test]
    fn wheel_over_preview_zooms_anchored_at_pointer_and_captures() {
        let wheel_lines = |y: f32| {
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y },
            })
        };
        let point = Point::new(420.0, 310.0);

        let editor = manual_editor(manual_box([100.0, 100.0], false, None), false);
        let action = update_at(
            &editor,
            &mut EditorState::default(),
            &wheel_lines(1.0),
            point,
        )
        .expect("wheel publishes zoom");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        let (zoom, pan) = match message {
            Some(Message::PreviewView { zoom, pan }) => (zoom, pan),
            other => panic!("expected preview view, got {other:?}"),
        };
        assert!((zoom - wheel_zoom_factor(1.0)).abs() < 1e-6);
        let bounds = resize_test_bounds().size();
        let before = mapping_for(
            editor.monitor,
            bounds,
            editor.preview_zoom,
            Point::new(editor.preview_pan[0], editor.preview_pan[1]),
        )
        .unproject(point);
        let after =
            mapping_for(editor.monitor, bounds, zoom, Point::new(pan[0], pan[1])).unproject(point);
        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);
        assert!(pan[0].abs() > 1.0 || pan[1].abs() > 1.0);

        let flow_editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        let action = update_at(
            &flow_editor,
            &mut EditorState::default(),
            &wheel_lines(1.0),
            point,
        )
        .expect("flow preview also zooms on wheel");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        assert!(matches!(message, Some(Message::PreviewView { .. })));

        let mut high = manual_editor(manual_box([100.0, 100.0], false, None), false);
        high.preview_zoom = 2.0;
        let action = update_at(&high, &mut EditorState::default(), &wheel_lines(5.0), point)
            .expect("wheel clamps at the upper bound");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::PreviewView { zoom, .. }) if zoom == 2.0));

        let mut low = manual_editor(manual_box([100.0, 100.0], false, None), false);
        low.preview_zoom = 0.5;
        let action = update_at(&low, &mut EditorState::default(), &wheel_lines(-5.0), point)
            .expect("wheel clamps at the lower bound");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::PreviewView { zoom, .. }) if zoom == 0.5));

        let pixels = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 40.0 },
        });
        let lines = update_at(
            &editor,
            &mut EditorState::default(),
            &wheel_lines(1.0),
            point,
        )
        .unwrap()
        .into_inner()
        .0;
        let pixel_message = update_at(&editor, &mut EditorState::default(), &pixels, point)
            .unwrap()
            .into_inner()
            .0;
        match (lines, pixel_message) {
            (
                Some(Message::PreviewView {
                    zoom: zoom_a,
                    pan: pan_a,
                }),
                Some(Message::PreviewView {
                    zoom: zoom_b,
                    pan: pan_b,
                }),
            ) => {
                assert!((zoom_a - zoom_b).abs() < 1e-6);
                assert!((pan_a[0] - pan_b[0]).abs() < 1e-4);
                assert!((pan_a[1] - pan_b[1]).abs() < 1e-4);
            }
            other => panic!("expected matching view messages, got {other:?}"),
        }

        assert!(
            canvas::Program::update(
                &editor,
                &mut EditorState::default(),
                &wheel_lines(1.0),
                resize_test_bounds(),
                mouse::Cursor::Unavailable,
            )
            .is_none()
        );
    }

    #[test]
    fn middle_mouse_drags_pan_without_conflicting_with_left_interactions() {
        let middle_press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle));
        let middle_release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle));
        let editor = manual_editor(manual_box([300.0, 200.0], false, None), false);
        let start = Point::new(200.0, 180.0);
        let end = Point::new(260.0, 220.0);
        let mut state = EditorState::default();

        let action = update_at(&editor, &mut state, &middle_press, start)
            .expect("middle press starts panning");
        let (message, _, status) = action.into_inner();
        assert!(message.is_none());
        assert_eq!(status, iced::event::Status::Captured);
        assert!(state.pan.is_some());
        assert!(state.drag.is_none());

        let action = update_at(&editor, &mut state, &move_cursor(end), end)
            .expect("pan move publishes a view");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        match message {
            Some(Message::PreviewView { zoom, pan }) => {
                assert_eq!(zoom, editor.preview_zoom);
                assert!((pan[0] - 60.0).abs() < 1e-4);
                assert!((pan[1] - 40.0).abs() < 1e-4);
            }
            other => panic!("expected preview view, got {other:?}"),
        }
        assert_eq!(
            canvas::Program::mouse_interaction(
                &editor,
                &state,
                resize_test_bounds(),
                mouse::Cursor::Available(end),
            ),
            mouse::Interaction::Grabbing
        );

        let action = update_at(&editor, &mut state, &middle_release, end)
            .expect("middle release clears panning");
        let (message, _, status) = action.into_inner();
        assert!(message.is_none());
        assert_eq!(status, iced::event::Status::Captured);
        assert!(state.pan.is_none());

        // A left drag still moves a widget when not panning.
        let drag = canvas_drag(&editor, Point::new(150.0, 150.0), Point::new(250.0, 250.0));
        assert!(matches!(drag, Message::PreviewDrag { .. }));
    }

    #[test]
    fn slider_zoom_scales_pan_to_keep_the_viewport_centre_fixed() {
        assert_eq!(centered_preview_pan(1.0, 2.0, [20.0, -10.0]), [40.0, -20.0]);
        assert_eq!(centered_preview_pan(2.0, 1.0, [40.0, -20.0]), [20.0, -10.0]);
        assert_eq!(centered_preview_pan(1.0, 1.5, [0.0, 0.0]), [0.0, 0.0]);

        let mut editor = manual_editor(manual_box([100.0, 100.0], false, None), false);
        editor.preview_zoom = 1.0;
        editor.preview_pan = [20.0, -10.0];
        let bounds = resize_test_bounds().size();
        let centre = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let before = mapping_for(
            editor.monitor,
            bounds,
            editor.preview_zoom,
            Point::new(editor.preview_pan[0], editor.preview_pan[1]),
        )
        .unproject(centre);
        let next = 1.5_f32;
        let pan = centered_preview_pan(editor.preview_zoom, next, editor.preview_pan);
        let after =
            mapping_for(editor.monitor, bounds, next, Point::new(pan[0], pan[1])).unproject(centre);
        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);
    }

    #[test]
    fn preview_canvas_stays_fixed_while_zoom_changes_the_mapping() {
        let monitor = (1920.0, 1080.0);
        let viewport = (800.0, 600.0);
        let canvas = canvas_size(monitor, viewport, 1.0);
        let fitted = fit_size(monitor, viewport);
        assert!(close(canvas.width, fitted.width));
        assert!(close(canvas.height, fitted.height));

        let mut editor = manual_editor(manual_box([100.0, 100.0], false, None), false);
        let one = editor.mapping(canvas);
        editor.preview_zoom = 2.0;
        let two = editor.mapping(canvas);
        // The canvas bounds stay fixed; only the internal projection scales.
        assert!(close(two.scale, one.scale * 2.0));
        assert!(close(
            two.size(monitor.0, monitor.1).width,
            one.size(monitor.0, monitor.1).width * 2.0
        ));
    }

    #[test]
    fn resize_snap_threshold_scales_with_the_monitor_height() {
        assert_eq!(align_snap_threshold(1080.0), 10.0);
        assert_eq!(align_snap_threshold(2160.0), 20.0);
        assert_eq!(align_snap_threshold(100.0), 4.0);

        let inside = resolve_axis_snap(205.0, 100.0, 1.0, 1.0, 1000.0, &[310.0], &[], 10.0)
            .expect("5 px from the edge snaps");
        assert_eq!(
            inside,
            AxisSnap {
                size: 210.0,
                guide: 310.0
            }
        );
        assert!(
            resolve_axis_snap(195.0, 100.0, 1.0, 1.0, 1000.0, &[310.0], &[], 10.0).is_none(),
            "15 px from the edge stays free"
        );
    }

    #[test]
    fn edge_and_size_candidates_pick_the_nearest_and_report_the_guide() {
        let size_match =
            resolve_axis_snap(203.0, 100.0, 1.0, 1.0, 1000.0, &[310.0], &[200.0], 10.0)
                .expect("size candidate is nearer than the edge");
        assert_eq!(
            size_match,
            AxisSnap {
                size: 200.0,
                guide: 300.0
            }
        );

        let edge_match =
            resolve_axis_snap(203.0, 100.0, 1.0, 1.0, 1000.0, &[305.0], &[200.0], 10.0)
                .expect("edge candidate is nearer than the size");
        assert_eq!(
            edge_match,
            AxisSnap {
                size: 205.0,
                guide: 305.0
            }
        );

        // A top-left resize moves the left/top edges in the negative direction.
        let left_edge = resolve_axis_snap(203.0, 500.0, -1.0, 1.0, 1000.0, &[298.0], &[], 10.0)
            .expect("left edge snaps");
        assert_eq!(
            left_edge,
            AxisSnap {
                size: 202.0,
                guide: 298.0
            }
        );
    }

    #[test]
    fn manual_snap_respects_aspect_lock_and_derives_the_other_axis() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let size = [200.0, 100.0];
        let ratio = Some([200.0, 100.0]);

        let wider = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            [297.0, 100.0],
            true,
            ratio,
            monitor,
            true,
            &ResizeSnapCandidates {
                widths: vec![300.0],
                ..ResizeSnapCandidates::default()
            },
        );
        assert_eq!(wider.size, [300, 150]);
        assert_eq!(wider.guides.x, Some(400.0));
        assert_eq!(wider.guides.y, None);
        let wider_dst = resize_dst(
            Corner::BottomRight,
            dst,
            size,
            [wider.size[0] as f64, wider.size[1] as f64],
        );
        assert_eq!(
            opposite_corner(Corner::BottomRight, wider_dst, [300.0, 150.0]),
            opposite_corner(Corner::BottomRight, dst, size)
        );

        let taller = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            [200.0, 297.0],
            true,
            ratio,
            monitor,
            true,
            &ResizeSnapCandidates {
                heights: vec![300.0],
                ..ResizeSnapCandidates::default()
            },
        );
        assert_eq!(taller.size, [600, 300]);
        assert_eq!(taller.guides.x, None);
        assert_eq!(taller.guides.y, Some(400.0));
    }

    #[test]
    fn flow_snap_keeps_uniform_scale_and_the_opposite_corner() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let size = [200.0, 100.0];

        let width_snap = compute_flow_resize_preview_snapped(
            dst,
            size,
            Corner::BottomRight,
            [497.0, 198.0],
            monitor,
            true,
            &ResizeSnapCandidates {
                widths: vec![400.0],
                ..ResizeSnapCandidates::default()
            },
        );
        assert!((width_snap.size[0] - 400.0).abs() < 1e-6);
        assert!((width_snap.size[1] - 200.0).abs() < 1e-6);
        assert_eq!(width_snap.dst, [100.0, 100.0]);
        assert_eq!(width_snap.guides.x, Some(500.0));
        assert_eq!(width_snap.guides.y, None);
        assert_eq!(
            opposite_corner(Corner::BottomRight, width_snap.dst, width_snap.size),
            opposite_corner(Corner::BottomRight, dst, size)
        );

        let height_snap = compute_flow_resize_preview_snapped(
            dst,
            size,
            Corner::BottomRight,
            [497.0, 208.0],
            monitor,
            true,
            &ResizeSnapCandidates {
                heights: vec![205.0],
                ..ResizeSnapCandidates::default()
            },
        );
        assert!((height_snap.size[0] - 410.0).abs() < 1e-6);
        assert!((height_snap.size[1] - 205.0).abs() < 1e-6);
        assert_eq!(height_snap.guides.x, None);
        assert_eq!(height_snap.guides.y, Some(305.0));
        assert_eq!(
            opposite_corner(Corner::BottomRight, height_snap.dst, height_snap.size),
            opposite_corner(Corner::BottomRight, dst, size)
        );
    }

    #[test]
    fn snap_disabled_and_no_candidates_keep_existing_resize_behavior() {
        let monitor = (1920.0, 1080.0);
        let dst = [100.0, 100.0];
        let size = [300.0, 200.0];
        let target = [417.3, 256.7];
        let candidates = ResizeSnapCandidates {
            widths: vec![417.0],
            ..ResizeSnapCandidates::default()
        };

        let disabled = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            target,
            false,
            None,
            monitor,
            false,
            &candidates,
        );
        assert_eq!(disabled.size, [417, 257]);
        assert_eq!(disabled.guides, AlignmentGuides::default());

        let no_candidates = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            target,
            false,
            None,
            monitor,
            true,
            &ResizeSnapCandidates::default(),
        );
        assert_eq!(no_candidates.size, [420, 260]);
        assert_eq!(no_candidates.guides, AlignmentGuides::default());
    }

    #[test]
    fn snapping_uses_the_scaled_output_resolution() {
        let monitor = (3840.0, 2160.0);
        let dst = [200.0, 200.0];
        let size = [600.0, 400.0];
        let candidates = ResizeSnapCandidates {
            widths: vec![800.0],
            ..ResizeSnapCandidates::default()
        };
        let snapped = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            [782.0, 400.0],
            false,
            None,
            monitor,
            true,
            &candidates,
        );
        assert_eq!(snapped.size, [800, 400]);
        assert_eq!(snapped.guides.x, Some(1000.0));

        let free = resize_manual_size_snapped(
            dst,
            size,
            Corner::BottomRight,
            [778.0, 400.0],
            false,
            None,
            monitor,
            true,
            &candidates,
        );
        assert_eq!(free.size, [780, 400]);
        assert_eq!(free.guides, AlignmentGuides::default());
    }

    #[test]
    fn resize_snap_candidates_include_flow_guides_and_other_widgets() {
        let mut editor = manual_editor(manual_box([200.0, 100.0], false, None), true);
        editor.widgets[0].dst = [100.0, 100.0];
        editor.widgets.push(WidgetBox {
            name: "coords".into(),
            dst: [500.0, 400.0],
            size: [120.0, 40.0],
            source_size: [120.0, 40.0],
            anchor: None,
            movable: true,
            resizable: true,
            aspect_locked: false,
            aspect_ratio: None,
            flow: None,
        });
        editor.flow = Some(FlowCanvasInfo {
            guides: Some(FlowGuidesOverlay {
                left_x: 300.0,
                right_x: 1620.0,
                center_y: 520.0,
            }),
            ..FlowCanvasInfo::default()
        });
        let candidates = editor.resize_snap_candidates("pie");
        for expected in [0.0, 300.0, 500.0, 560.0, 620.0, 960.0, 1620.0, 1920.0] {
            assert!(
                candidates
                    .x_edges
                    .iter()
                    .any(|value| (value - expected).abs() < 1e-9),
                "missing x candidate {expected}: {:?}",
                candidates.x_edges
            );
        }
        for expected in [0.0, 400.0, 420.0, 440.0, 520.0, 540.0, 1080.0] {
            assert!(
                candidates
                    .y_edges
                    .iter()
                    .any(|value| (value - expected).abs() < 1e-9),
                "missing y candidate {expected}: {:?}",
                candidates.y_edges
            );
        }
        assert!(candidates.widths.contains(&120.0));
        assert!(candidates.heights.contains(&40.0));
    }

    #[test]
    fn manual_canvas_resize_snaps_to_other_widgets_and_clears_the_guide() {
        let mut editor = manual_editor(manual_box([300.0, 200.0], false, None), true);
        editor.widgets.push(WidgetBox {
            name: "coords".into(),
            dst: [800.0, 400.0],
            size: [120.0, 40.0],
            source_size: [120.0, 40.0],
            anchor: None,
            movable: true,
            resizable: true,
            aspect_locked: false,
            aspect_ratio: None,
            flow: None,
        });
        let press = Point::new(400.0, 300.0);
        let moved = Point::new(797.0, 357.0);
        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), press).unwrap();
        let action = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let (message, _, _) = action.into_inner();
        match message {
            Some(Message::PreviewResizePlaced { size, .. }) => assert_eq!(size, [700, 260]),
            other => panic!("expected snapped resize message, got {other:?}"),
        }
        assert_eq!(state.alignment_guides.x, Some(800.0));
        assert_eq!(state.alignment_guides.y, None);

        let action = update_at(&editor, &mut state, &release_left(), moved).unwrap();
        let _ = action.into_inner();
        assert_eq!(state.alignment_guides, AlignmentGuides::default());
        assert!(state.drag.is_none());

        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), press).unwrap();
        let _ = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let _ = update_at(&editor, &mut state, &escape_event(), moved)
            .expect("escape clears the manual drag")
            .into_inner();
        assert_eq!(state.alignment_guides, AlignmentGuides::default());
        assert!(state.drag.is_none());
    }

    #[test]
    fn manual_canvas_resize_without_snap_ignores_widget_candidates() {
        let mut editor = manual_editor(manual_box([300.0, 200.0], false, None), false);
        editor.widgets.push(WidgetBox {
            name: "coords".into(),
            dst: [800.0, 400.0],
            size: [120.0, 40.0],
            source_size: [120.0, 40.0],
            anchor: None,
            movable: true,
            resizable: true,
            aspect_locked: false,
            aspect_ratio: None,
            flow: None,
        });
        let press = Point::new(400.0, 300.0);
        let moved = Point::new(797.0, 357.0);
        let mut state = EditorState::default();
        let _ = update_at(&editor, &mut state, &press_left(), press).unwrap();
        let action = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let (message, _, _) = action.into_inner();
        match message {
            Some(Message::PreviewResizePlaced { size, .. }) => assert_eq!(size, [697, 257]),
            other => panic!("expected free resize message, got {other:?}"),
        }
        assert_eq!(state.alignment_guides, AlignmentGuides::default());
    }

    #[test]
    fn flow_resize_snaps_preview_and_commit_with_a_guide() {
        let mut editor = resize_test_editor(Some("cCounter"), [376.0, 120.0]);
        editor.snap = true;
        editor
            .widgets
            .push(flow_widget("pie", "left", 0, [50.0, 50.0], [470.0, 80.0]));
        let corner = Point::new(1697.0, 260.0);
        let moved = Point::new(1787.0, 231.0);
        let mut state = EditorState::default();

        let _ = update_at(&editor, &mut state, &press_left(), corner).unwrap();
        let action = update_at(&editor, &mut state, &move_cursor(moved), moved).unwrap();
        let (message, _, _) = action.into_inner();
        assert!(message.is_none());
        let resize = state.flow_resize.as_ref().expect("resize state");
        assert!((resize.preview_size[0] - 470.0).abs() < 1e-6);
        assert!((resize.preview_size[1] - 150.0).abs() < 1e-6);
        assert!((resize.preview_dst[0] - 1321.0).abs() < 1e-6);
        assert!((resize.preview_dst[1] - 230.0).abs() < 1e-6);
        assert_eq!(state.alignment_guides.x, Some(1791.0));
        assert_eq!(state.alignment_guides.y, None);

        let action = update_at(&editor, &mut state, &release_left(), moved).unwrap();
        let (message, _, _) = action.into_inner();
        match message {
            Some(Message::FlowResizeCommit { uid, size }) => {
                assert_eq!(uid, "cCounter");
                assert!((size[0] - 470.0).abs() < 1e-6);
                assert!((size[1] - 150.0).abs() < 1e-6);
            }
            other => panic!("expected snapped flow resize commit, got {other:?}"),
        }
        assert_eq!(state.alignment_guides, AlignmentGuides::default());
        assert!(state.flow_resize.is_none());
    }
}
