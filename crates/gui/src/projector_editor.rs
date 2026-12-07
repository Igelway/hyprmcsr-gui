//! The drag canvas behind the projector widget preview.
//!
//! The preview is an approximation: it draws one box per active widget on a
//! scaled picture of the projector monitor and turns a drag into that mode's
//! `projector.widgets[].{anchor, offset}`. The real geometry still lives in
//! `crates/core/src/projector.rs`; this module only mirrors the
//! `anchored_dst`/`scaled_offset` formula so the preview and the saved values
//! agree.

use iced::alignment;
use iced::mouse;
use iced::widget::Action;
use iced::widget::canvas::{self, Event, Frame, Geometry, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Size};

use crate::settings::projector_tab::Message;
use crate::style;
use hyprmcsr_core::config::ProjectorAnchor;

/// Floor for the preview canvas so a wide monitor keeps a usable height.
const MIN_CANVAS_HEIGHT: f32 = 200.0;
/// Ceiling for the preview canvas; taller monitors scroll instead.
const MAX_CANVAS_HEIGHT: f32 = 600.0;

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
    /// Approximate target size in projector-monitor pixels.
    pub size: [f64; 2],
}

/// The interactive canvas program behind the widget preview.
pub struct ProjectorEditor {
    /// Projector-monitor size in physical pixels.
    pub monitor: (f64, f64),
    pub widgets: Vec<WidgetBox>,
    pub selected: Option<String>,
    pub snap: bool,
}

#[derive(Debug, Default)]
pub struct EditorState {
    drag: Option<DragState>,
}

#[derive(Debug)]
struct DragState {
    name: String,
    start: (f64, f64),
    orig_dst: [f64; 2],
    size: [f64; 2],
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

impl ProjectorEditor {
    /// Canvas height that keeps the projector's aspect ratio at the given width.
    pub fn height_for_width(&self, width: f32) -> f32 {
        let (w, h) = self.monitor;
        if w <= 0.0 || h <= 0.0 {
            return MIN_CANVAS_HEIGHT;
        }
        let ratio = (h / w) as f32;
        (width.max(1.0) * ratio).clamp(MIN_CANVAS_HEIGHT, MAX_CANVAS_HEIGHT)
    }

    fn mapping(&self, size: Size) -> Mapping {
        let (w, h) = self.monitor;
        if w <= 0.0 || h <= 0.0 {
            return Mapping {
                scale: 1.0,
                origin: Point::new(0.0, 0.0),
            };
        }
        let scale = (size.width / w as f32).min(size.height / h as f32);
        Mapping {
            scale,
            origin: Point::new(
                (size.width - w as f32 * scale) / 2.0,
                (size.height - h as f32 * scale) / 2.0,
            ),
        }
    }

    fn hit(&self, x: f64, y: f64) -> Option<&WidgetBox> {
        self.widgets.iter().rev().find(|widget| {
            x >= widget.dst[0]
                && x <= widget.dst[0] + widget.size[0]
                && y >= widget.dst[1]
                && y <= widget.dst[1] + widget.size[1]
        })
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
                let hit = self.hit(world_x, world_y)?;
                let name = hit.name.clone();
                state.drag = Some(DragState {
                    name: name.clone(),
                    start: (world_x, world_y),
                    orig_dst: hit.dst,
                    size: hit.size,
                    mapping,
                });
                Some(Action::publish(Message::PreviewSelect(name)).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(drag) = &state.drag else {
                    return None;
                };
                let Some(local) = cursor.position_in(bounds) else {
                    return Some(Action::capture());
                };
                let (world_x, world_y) = drag.mapping.unproject(local);
                let raw = [
                    drag.orig_dst[0] + (world_x - drag.start.0),
                    drag.orig_dst[1] + (world_y - drag.start.1),
                ];
                let target = (drag.size[0].round() as i64, drag.size[1].round() as i64);
                let (anchor, offset) = drag_to_override(self.monitor, target, raw, self.snap);
                Some(
                    Action::publish(Message::PreviewDrag {
                        name: drag.name.clone(),
                        anchor,
                        offset,
                    })
                    .and_capture(),
                )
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
            let fill = if selected {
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
            frame.fill_rectangle(top_left, box_size, fill);
            frame.stroke_rectangle(
                top_left,
                box_size,
                Stroke::default()
                    .with_color(if selected {
                        style::accent_strong()
                    } else {
                        style::accent()
                    })
                    .with_width(if selected { 2.0 } else { 1.0 }),
            );

            let drawn = box_size.width.min(box_size.height);
            if drawn >= 14.0 {
                let font = (drawn * 0.22).clamp(9.0, 16.0);
                frame.fill_text(Text {
                    content: widget.name.clone(),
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

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drag.is_some() {
            return mouse::Interaction::Grabbing;
        }
        let mapping = self.mapping(bounds.size());
        if let Some(point) = cursor.position_in(bounds) {
            let (x, y) = mapping.unproject(point);
            if self.hit(x, y).is_some() {
                return mouse::Interaction::Grab;
            }
        }
        mouse::Interaction::default()
    }
}

/// `offset * monitorH / 1080`, rounded, exactly like the core's
/// `scaled_offset`.
pub fn scaled_offset(monitor_h: u32, offset: [i32; 2]) -> [i64; 2] {
    let factor = monitor_h as f64 / 1080.0;
    [
        (offset[0] as f64 * factor).round() as i64,
        (offset[1] as f64 * factor).round() as i64,
    ]
}

/// The top-left corner of a widget pinned to `anchor` with an offset in 1080p
/// pixels. Mirrors the core's `anchored_dst` so the preview matches the real
/// placement.
pub fn anchored_dst(
    monitor: (u32, u32),
    target: (i64, i64),
    anchor: ProjectorAnchor,
    offset: [i32; 2],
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
/// rounding like [`scaled_offset`].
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

    fn monitor() -> (u32, u32) {
        (1920, 1080)
    }

    #[test]
    fn the_scaled_offset_matches_the_core_formula() {
        assert_eq!(scaled_offset(1080, [100, -50]), [100, -50]);
        assert_eq!(scaled_offset(2160, [100, -50]), [200, -100]);
        assert_eq!(scaled_offset(1440, [100, -50]), [133, -67]);
    }

    #[test]
    fn anchoring_matches_the_documented_core_example() {
        // CONFIG.md: pie, anchor center, offset [360, 0], target 319x338 on a
        // 1920x1080 projector.
        assert_eq!(
            anchored_dst(monitor(), (319, 338), ProjectorAnchor::Center, [360, 0]),
            [1160, 371]
        );
        // The four corners pin flush with the offset as the gap.
        assert_eq!(
            anchored_dst(monitor(), (184, 56), ProjectorAnchor::TopRight, [10, 20]),
            [1920 - 184 - 10, 20]
        );
        assert_eq!(
            anchored_dst(monitor(), (184, 56), ProjectorAnchor::BottomRight, [10, 20]),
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
            let original = [37, -19];
            let dst = anchored_dst(monitor(), target, anchor, original);
            let offset = offset_for_anchor(monitor(), target, anchor, dst);
            assert_eq!(to_1080p(1080, offset), original);
        }
    }

    #[test]
    fn a_drag_near_the_center_pins_to_the_center() {
        let (anchor, offset) =
            drag_to_override((1920.0, 1080.0), (184, 56), [1320.0, 331.0], false);
        assert_eq!(anchor, ProjectorAnchor::Center);
        assert_eq!(offset, [452, -181]);
        assert_eq!(
            anchored_dst(monitor(), (184, 56), anchor, offset),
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
            anchored_dst((3840, 2160), (184, 56), anchor, offset),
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
}
