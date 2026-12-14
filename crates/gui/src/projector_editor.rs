//! The drag canvas behind the projector widget preview.
//!
//! The preview is an approximation: it draws one box per active widget on a
//! scaled picture of the projector monitor and turns a drag into that mode's
//! `projector.widgets[].{anchor, offset}`. The real geometry lives in
//! `crates/core/src/projector.rs`; this module calls its `anchored_dst`/
//! `scaled_offset` so the preview and the saved values agree.

use iced::alignment;
use iced::mouse;
use iced::widget::Action;
use iced::widget::canvas::{self, Event, Frame, Geometry, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Size};

use crate::settings::projector_tab::Message;
use crate::style;
use hyprmcsr_core::config::ProjectorAnchor;

/// Resize-handle hit radius in screen pixels; converted to monitor pixels with
/// the canvas scale so the handles stay grabbable at every preview size.
const HANDLE_PX: f64 = 10.0;

/// Snap grid in 1080p pixels; scaled by `monitorH / 1080` like the offsets.
const GRID_1080: f64 = 10.0;
/// Distance in 1080p pixels within which a box snaps to a monitor edge.
const EDGE_SNAP_1080: f64 = 24.0;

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
}

#[derive(Debug, Default)]
pub struct EditorState {
    drag: Option<DragState>,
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

#[derive(Debug)]
struct DragState {
    name: String,
    kind: DragKind,
    start: (f64, f64),
    orig_dst: [f64; 2],
    size: [f64; 2],
    source_size: [f64; 2],
    anchor: Option<ProjectorAnchor>,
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

impl ProjectorEditor {
    fn mapping(&self, size: Size) -> Mapping {
        let (scale, origin) = centered_mapping(self.monitor, size);
        Mapping { scale, origin }
    }

    fn hit(&self, x: f64, y: f64) -> Option<&WidgetBox> {
        self.widgets.iter().rev().find(|widget| {
            x >= widget.dst[0]
                && x <= widget.dst[0] + widget.size[0]
                && y >= widget.dst[1]
                && y <= widget.dst[1] + widget.size[1]
        })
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
        let mapping = self.mapping(bounds.size());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let local = cursor.position_in(bounds)?;
                let (world_x, world_y) = mapping.unproject(local);
                let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
                if let Some((widget, corner)) = self.handle_at(world_x, world_y, threshold) {
                    let name = widget.name.clone();
                    state.drag = Some(DragState {
                        name: name.clone(),
                        kind: DragKind::Resize(corner),
                        start: (world_x, world_y),
                        orig_dst: widget.dst,
                        size: widget.size,
                        source_size: widget.source_size,
                        anchor: widget.anchor,
                        mapping,
                    });
                    return Some(Action::publish(Message::PreviewSelect(name)).and_capture());
                }
                let hit = self.hit(world_x, world_y)?;
                let name = hit.name.clone();
                if hit.movable {
                    state.drag = Some(DragState {
                        name: name.clone(),
                        kind: DragKind::Move,
                        start: (world_x, world_y),
                        orig_dst: hit.dst,
                        size: hit.size,
                        source_size: hit.source_size,
                        anchor: hit.anchor,
                        mapping,
                    });
                    Some(Action::publish(Message::PreviewSelect(name)).and_capture())
                } else {
                    Some(Action::publish(Message::PreviewSelect(name)))
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(drag) = &state.drag else {
                    return None;
                };
                let Some(local) = cursor.position_in(bounds) else {
                    return Some(Action::capture());
                };
                let (world_x, world_y) = drag.mapping.unproject(local);
                match drag.kind {
                    DragKind::Move => {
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
                        // One uniform factor on both axes keeps the current
                        // width:height ratio. The target is stored as pixel
                        // dimensions, so the size can be changed in 1-px steps.
                        let size = scale_size(drag.size, resize_scale(drag.size, target));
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
                    Some(Action::capture())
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
        // Keep the mapping stable while dragging so the picture does not
        // rescale underneath the pointer.
        let mapping = state
            .drag
            .as_ref()
            .map(|drag| drag.mapping)
            .unwrap_or_else(|| self.mapping(bounds.size()));

        let origin = mapping.project(0.0, 0.0);
        let size = mapping.size(self.monitor.0, self.monitor.1);
        frame.fill_rectangle(origin, size, style::bg());
        frame.stroke_rectangle(
            origin,
            size,
            Stroke::default().with_color(style::border_strong()),
        );

        for widget in &self.widgets {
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
                let label = if widget.resizable {
                    widget.name.clone()
                } else {
                    format!("{} (fixed)", widget.name)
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
        }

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
    let grid = (GRID_1080 * monitor.1 / 1080.0).max(1.0);
    let threshold = (EDGE_SNAP_1080 * monitor.1 / 1080.0).max(4.0);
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
            }],
            not_placed: Vec::new(),
            selected: None,
            snap: false,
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
}
