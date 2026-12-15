//! The source-region picker canvas.
//!
//! It draws a reference frame (a user-supplied screenshot or the synthetic
//! session frame) and lets the user drag a rectangle, move it, or pull its
//! corners. Selections are made in reference pixels; the caller converts them
//! to the mode's `src` through the core helpers (`reference_to_mode`). The real
//! geometry stays in `crates/core/src/projector.rs`, and the profile is written
//! by the existing save path. No capture, OCR or reset logic lives here.

use iced::alignment;
use iced::mouse;
use iced::widget::canvas::{self, Event, Frame, Geometry, Image, Stroke, Text};
use iced::widget::image::Handle;
use iced::{Color, Pixels, Point, Rectangle, Size};

use crate::projector_editor::{
    PREVIEW_MAX_ZOOM, PREVIEW_MIN_ZOOM, canvas_size, centered_mapping, wheel_zoom_delta,
    wheel_zoom_factor,
};
use crate::settings::projector_tab::Message;
use crate::style;

/// Resize-handle hit radius in screen pixels, converted to reference pixels
/// with the canvas scale so the corners stay grabbable at every preview size.
const HANDLE_PX: f64 = 10.0;
/// Smallest source rectangle in reference pixels.
const MIN_SIZE: f64 = 1.0;

/// A computed guide drawn on the reference frame: a built-in widget's source
/// rect (already mapped back into reference pixels) with its name.
#[derive(Debug, Clone)]
pub struct Guide {
    pub name: String,
    pub rect: [f64; 4],
    pub highlight: bool,
}

/// The interactive overlay canvas: guides, the selection and its handles. The
/// reference screenshot is drawn by [`RegionImage`] in a separate layer below,
/// because Iced renders a canvas image above all of that canvas' shapes. Both
/// canvases share `zoom`/`pan` so they stay aligned.
pub struct RegionEditor {
    pub reference: (f64, f64),
    pub src: [f64; 4],
    pub label: String,
    pub guides: Vec<Guide>,
    pub zoom: f32,
    pub pan: Point,
    pub editable: bool,
}

/// The non-interactive reference layer: background, grid, screenshot, scrim and
/// frame. Kept separate from [`RegionEditor`] so the screenshot sits under the
/// vector overlays instead of covering them.
pub struct RegionImage {
    pub reference: (f64, f64),
    pub image: Option<Handle>,
    pub zoom: f32,
    pub pan: Point,
}

#[derive(Debug, Default)]
pub struct EditorState {
    drag: Option<DragState>,
}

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
    Create,
    Pan {
        screen_start: Point,
        pan_start: Point,
    },
}

#[derive(Debug)]
struct DragState {
    kind: DragKind,
    /// Pointer position when the drag started, in reference pixels.
    start: (f64, f64),
    /// Fixed anchor for a new rectangle, in reference pixels.
    anchor: (f64, f64),
    /// Source rect when the drag started.
    orig: [f64; 4],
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

/// The shared projection of the reference frame into a canvas of `size`, at the
/// given `zoom` and `pan`. Both the image layer and the overlay use it, so the
/// screenshot and the guides never drift apart.
fn mapping_for(reference: (f64, f64), size: Size, zoom: f32, pan: Point) -> Mapping {
    let (base_scale, base_origin) = centered_mapping(reference, size);
    let scale = (base_scale * zoom).max(0.0001);
    let grow = scale - base_scale;
    Mapping {
        scale,
        origin: Point::new(
            base_origin.x - reference.0 as f32 * grow / 2.0 + pan.x,
            base_origin.y - reference.1 as f32 * grow / 2.0 + pan.y,
        ),
    }
}

/// Zooms by `factor` while keeping the reference point under `local`
/// (canvas-local pixels) fixed. Returns the new `(zoom, pan)`.
fn zoomed(
    reference: (f64, f64),
    size: Size,
    zoom: f32,
    pan: Point,
    local: Point,
    factor: f32,
) -> (f32, Point) {
    let before = mapping_for(reference, size, zoom, pan).unproject(local);
    let next_zoom = (zoom * factor).clamp(PREVIEW_MIN_ZOOM, PREVIEW_MAX_ZOOM);
    let projected = mapping_for(reference, size, next_zoom, pan).project(before.0, before.1);
    (
        next_zoom,
        Point::new(pan.x + local.x - projected.x, pan.y + local.y - projected.y),
    )
}

impl RegionEditor {
    fn mapping(&self, size: Size) -> Mapping {
        mapping_for(self.reference, size, self.zoom, self.pan)
    }

    fn handle_at(&self, x: f64, y: f64, threshold: f64) -> Option<Corner> {
        let [sx, sy, sw, sh] = self.src;
        [
            (Corner::TopLeft, (sx, sy)),
            (Corner::TopRight, (sx + sw, sy)),
            (Corner::BottomLeft, (sx, sy + sh)),
            (Corner::BottomRight, (sx + sw, sy + sh)),
        ]
        .into_iter()
        .find(|(_, (hx, hy))| (x - hx).abs() <= threshold && (y - hy).abs() <= threshold)
        .map(|(corner, _)| corner)
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let [sx, sy, sw, sh] = self.src;
        x >= sx && x <= sx + sw && y >= sy && y <= sy + sh
    }
}

impl RegionImage {
    fn mapping(&self, size: Size) -> Mapping {
        mapping_for(self.reference, size, self.zoom, self.pan)
    }
}

fn corner_positions(src: [f64; 4]) -> [(Corner, [f64; 2]); 4] {
    let [x, y, w, h] = src;
    [
        (Corner::TopLeft, [x, y]),
        (Corner::TopRight, [x + w, y]),
        (Corner::BottomLeft, [x, y + h]),
        (Corner::BottomRight, [x + w, y + h]),
    ]
}

fn resize_interaction(corner: Corner) -> mouse::Interaction {
    match corner {
        Corner::TopLeft | Corner::BottomRight => mouse::Interaction::ResizingDiagonallyDown,
        Corner::TopRight | Corner::BottomLeft => mouse::Interaction::ResizingDiagonallyUp,
    }
}

/// A near-black halo drawn under every overlay so guides and the selection read
/// clearly on both a bright reference screenshot and the dark canvas grid.
fn overlay_halo() -> Color {
    Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.72,
    }
}

/// A translucent dark layer that tones down the screenshot behind the
/// authoritative vector overlays without hiding the picture.
fn scrim() -> Color {
    Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.30,
    }
}

/// A guide name on a small dark plate, readable over the screenshot.
fn draw_guide_label(frame: &mut Frame, content: &str, top_left: Point, color: Color) {
    let pad = 3.0;
    let width = content.chars().count() as f32 * 6.0 + pad * 2.0;
    let height = 13.0;
    let plate = Point::new(top_left.x + 2.0, top_left.y - height - 1.0);
    frame.fill_rectangle(
        plate,
        Size::new(width, height),
        Color {
            a: 0.72,
            ..style::bg()
        },
    );
    frame.fill_text(Text {
        content: content.to_string(),
        position: Point::new(plate.x + pad, plate.y + 1.5),
        color,
        size: Pixels(10.0),
        ..Text::default()
    });
}

/// The selection's size label, centred on a dark plate so it stays readable
/// over both the screenshot and the accent-tinted fill.
fn draw_selection_label(
    frame: &mut Frame,
    content: &str,
    top_left: Point,
    box_size: Size,
    font: f32,
) {
    let width = content.chars().count() as f32 * font * 0.62 + 8.0;
    let height = font + 6.0;
    let plate = Point::new(
        top_left.x + (box_size.width - width) / 2.0,
        top_left.y + (box_size.height - height) / 2.0,
    );
    frame.fill_rectangle(
        plate,
        Size::new(width, height),
        Color {
            a: 0.66,
            ..style::bg()
        },
    );
    frame.fill_text(Text {
        content: content.to_string(),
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

impl canvas::Program<Message> for RegionEditor {
    type State = EditorState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let mapping = self.mapping(bounds.size());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if !self.editable {
                    return None;
                }
                let local = cursor.position_in(bounds)?;
                let (x, y) = mapping.unproject(local);
                let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
                let kind = match self.handle_at(x, y, threshold) {
                    Some(corner) => DragKind::Resize(corner),
                    None if self.contains(x, y) => DragKind::Move,
                    None => DragKind::Create,
                };
                state.drag = Some(DragState {
                    kind,
                    start: (x, y),
                    anchor: (
                        x.clamp(0.0, self.reference.0),
                        y.clamp(0.0, self.reference.1),
                    ),
                    orig: self.src,
                    mapping,
                });
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                let local = cursor.position_in(bounds)?;
                state.drag = Some(DragState {
                    kind: DragKind::Pan {
                        screen_start: local,
                        pan_start: self.pan,
                    },
                    start: (0.0, 0.0),
                    anchor: (0.0, 0.0),
                    orig: self.src,
                    mapping,
                });
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let dy = wheel_zoom_delta(delta);
                if dy == 0.0 {
                    return None;
                }
                let local = cursor.position_in(bounds)?;
                let (zoom, pan) = zoomed(
                    self.reference,
                    bounds.size(),
                    self.zoom,
                    self.pan,
                    local,
                    wheel_zoom_factor(dy),
                );
                Some(
                    canvas::Action::publish(Message::RegionView {
                        zoom,
                        pan: pan.into(),
                    })
                    .and_capture(),
                )
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(drag) = &state.drag else {
                    return None;
                };
                if let DragKind::Pan {
                    screen_start,
                    pan_start,
                } = drag.kind
                {
                    let local = cursor.position_in(bounds)?;
                    let pan = Point::new(
                        pan_start.x + (local.x - screen_start.x),
                        pan_start.y + (local.y - screen_start.y),
                    );
                    return Some(
                        canvas::Action::publish(Message::RegionView {
                            zoom: self.zoom,
                            pan: pan.into(),
                        })
                        .and_capture(),
                    );
                }
                let Some(local) = cursor.position_in(bounds) else {
                    return Some(canvas::Action::capture());
                };
                let (x, y) = drag.mapping.unproject(local);
                let src = match drag.kind {
                    DragKind::Move => move_to(self.reference, drag.orig, (x, y), drag.start),
                    DragKind::Resize(corner) => {
                        resize_corner(self.reference, drag.orig, corner, x, y)
                    }
                    DragKind::Create => create_rect(self.reference, drag.anchor, (x, y)),
                    DragKind::Pan { .. } => unreachable!(),
                };
                Some(canvas::Action::publish(Message::RegionDrag { src }).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle)) => {
                if state.drag.take().is_some() {
                    Some(canvas::Action::request_redraw().and_capture())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let mapping = self.mapping(bounds.size());

        for guide in &self.guides {
            let top_left = mapping.project(guide.rect[0], guide.rect[1]);
            let guide_size = mapping.size(guide.rect[2], guide.rect[3]);
            let (color, width) = if guide.highlight {
                (style::accent_strong(), 2.5)
            } else {
                (style::text_color(), 1.5)
            };
            // The dark halo keeps the outline visible over both the bright
            // screenshot and the dark grid.
            frame.stroke_rectangle(
                top_left,
                guide_size,
                Stroke::default()
                    .with_color(overlay_halo())
                    .with_width(width + 2.0),
            );
            frame.stroke_rectangle(
                top_left,
                guide_size,
                Stroke::default().with_color(color).with_width(width),
            );
            if guide_size.width >= 42.0 {
                draw_guide_label(&mut frame, &guide.name, top_left, color);
            }
        }

        let [x, y, w, h] = self.src;
        let top_left = mapping.project(x, y);
        let box_size = mapping.size(w, h);
        frame.fill_rectangle(
            top_left,
            box_size,
            Color {
                a: 0.22,
                ..style::accent()
            },
        );
        frame.stroke_rectangle(
            top_left,
            box_size,
            Stroke::default().with_color(overlay_halo()).with_width(4.0),
        );
        frame.stroke_rectangle(
            top_left,
            box_size,
            Stroke::default()
                .with_color(style::accent_strong())
                .with_width(2.0),
        );

        let handle = (box_size.width.min(box_size.height) * 0.12).clamp(4.0, 10.0);
        for (_, [hx, hy]) in corner_positions(self.src) {
            let point = mapping.project(hx, hy);
            let corner = Point::new(point.x - handle / 2.0, point.y - handle / 2.0);
            frame.fill_rectangle(corner, Size::new(handle, handle), style::accent_strong());
            frame.stroke_rectangle(
                corner,
                Size::new(handle, handle),
                Stroke::default().with_color(overlay_halo()).with_width(1.5),
            );
        }

        if box_size.width.min(box_size.height) >= 14.0 {
            let font = (box_size.width.min(box_size.height) * 0.18).clamp(9.0, 15.0);
            draw_selection_label(&mut frame, &self.label, top_left, box_size, font);
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if !self.editable {
            return mouse::Interaction::default();
        }
        if let Some(drag) = &state.drag {
            return match drag.kind {
                DragKind::Move => mouse::Interaction::Grabbing,
                DragKind::Resize(corner) => resize_interaction(corner),
                DragKind::Create => mouse::Interaction::Crosshair,
                DragKind::Pan { .. } => mouse::Interaction::Grabbing,
            };
        }
        let mapping = self.mapping(bounds.size());
        if let Some(point) = cursor.position_in(bounds) {
            let (x, y) = mapping.unproject(point);
            let threshold = (HANDLE_PX / mapping.scale.max(0.001) as f64).max(1.0);
            if let Some(corner) = self.handle_at(x, y, threshold) {
                return resize_interaction(corner);
            }
            if self.contains(x, y) {
                return mouse::Interaction::Grab;
            }
            return mouse::Interaction::Crosshair;
        }
        mouse::Interaction::default()
    }
}

impl canvas::Program<Message> for RegionImage {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let mapping = self.mapping(bounds.size());

        let origin = mapping.project(0.0, 0.0);
        let size = mapping.size(self.reference.0, self.reference.1);
        frame.fill_rectangle(origin, size, style::bg());
        draw_grid(&mut frame, &mapping, self.reference);
        if let Some(handle) = &self.image {
            frame.draw_image(Rectangle::new(origin, size), Image::new(handle.clone()));
            // Tone the screenshot down so the vector overlays drawn on the
            // layer above read clearly on a bright scene (a daytime sky).
            frame.fill_rectangle(origin, size, scrim());
        }
        frame.stroke_rectangle(
            origin,
            size,
            Stroke::default().with_color(style::border_strong()),
        );

        vec![frame.into_geometry()]
    }
}

/// A small non-interactive preview of the chosen source region, the
/// "raw output" check: it crops the reference image/grid to `src`.
pub struct RegionPreview {
    pub reference: (f64, f64),
    pub src: [f64; 4],
    pub image: Option<Handle>,
}

impl canvas::Program<Message> for RegionPreview {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let [x, y, w, h] = self.src;
        if w <= 0.0 || h <= 0.0 {
            frame.fill_rectangle(Point::new(0.0, 0.0), bounds.size(), style::bg());
            return vec![frame.into_geometry()];
        }
        // Fit the crop into the preview box, one uniform scale on both axes.
        let fitted = canvas_size((w, h), (bounds.width, bounds.height), 1.0);
        let scale = fitted.width / w as f32;
        let origin = Point::new(
            (bounds.width - fitted.width) / 2.0,
            (bounds.height - fitted.height) / 2.0,
        );
        frame.fill_rectangle(origin, fitted, style::bg());
        if let Some(handle) = &self.image {
            // Draw the full reference at this scale, shifted so the crop's
            // top-left lands on the preview's top-left, clipped to the crop.
            let full = Size::new(
                self.reference.0 as f32 * scale,
                self.reference.1 as f32 * scale,
            );
            let full_origin = Point::new(origin.x - x as f32 * scale, origin.y - y as f32 * scale);
            frame.with_clip(Rectangle::new(origin, fitted), |frame| {
                frame.draw_image(
                    Rectangle::new(full_origin, full),
                    Image::new(handle.clone()),
                );
            });
        } else {
            // Draw the crop's slice of the reference grid.
            let mapping = Mapping { scale, origin };
            draw_grid_offset(&mut frame, &mapping, self.reference, self.src, fitted);
        }
        frame.stroke_rectangle(
            origin,
            fitted,
            Stroke::default().with_color(style::border_strong()),
        );
        vec![frame.into_geometry()]
    }
}

/// A "nice" grid step: about ten divisions along the longer axis, rounded to a
/// power of ten times 1/2/5, and never smaller than 8 reference pixels.
fn grid_step(reference: (f64, f64)) -> f64 {
    let longest = reference.0.max(reference.1).max(1.0);
    let raw = longest / 10.0;
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let nice = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };
    (nice * magnitude).max(8.0)
}

fn draw_grid(frame: &mut Frame, mapping: &Mapping, reference: (f64, f64)) {
    let step = grid_step(reference);
    let color = Color {
        a: 0.14,
        ..style::text_color()
    };
    let height = mapping.size(0.0, reference.1).height;
    let width = mapping.size(reference.0, 0.0).width;
    let mut x = 0.0;
    while x <= reference.0 {
        let top = mapping.project(x, 0.0);
        frame.fill_rectangle(top, Size::new(1.0, height), color);
        x += step;
    }
    let mut y = 0.0;
    while y <= reference.1 {
        let left = mapping.project(0.0, y);
        frame.fill_rectangle(left, Size::new(width, 1.0), color);
        y += step;
    }
}

/// The grid inside a source crop: lines are drawn at their absolute reference
/// positions but projected relative to the crop's top-left corner.
fn draw_grid_offset(
    frame: &mut Frame,
    mapping: &Mapping,
    reference: (f64, f64),
    src: [f64; 4],
    fitted: Size,
) {
    let step = grid_step(reference);
    let color = Color {
        a: 0.14,
        ..style::text_color()
    };
    let (origin, origin_y) = (mapping.origin.x, mapping.origin.y);
    let right = origin + fitted.width;
    let bottom = origin_y + fitted.height;
    let mut x = (src[0] / step).floor() * step;
    while x <= src[0] + src[2] {
        let local_x = origin + (x - src[0]) as f32 * mapping.scale;
        if local_x >= origin && local_x <= right {
            frame.fill_rectangle(
                Point::new(local_x, origin_y),
                Size::new(1.0, fitted.height),
                color,
            );
        }
        x += step;
    }
    let mut y = (src[1] / step).floor() * step;
    while y <= src[1] + src[3] {
        let local_y = origin_y + (y - src[1]) as f32 * mapping.scale;
        if local_y >= origin_y && local_y <= bottom {
            frame.fill_rectangle(
                Point::new(origin, local_y),
                Size::new(fitted.width, 1.0),
                color,
            );
        }
        y += step;
    }
}

/// Clamps a source rect into the reference frame, keeping a positive size.
pub fn clamp_src(reference: (f64, f64), src: [f64; 4]) -> [f64; 4] {
    let w = src[2].max(MIN_SIZE).min(reference.0.max(MIN_SIZE));
    let h = src[3].max(MIN_SIZE).min(reference.1.max(MIN_SIZE));
    let x = src[0].clamp(0.0, (reference.0 - w).max(0.0));
    let y = src[1].clamp(0.0, (reference.1 - h).max(0.0));
    [x, y, w, h]
}

/// Moves the whole rectangle so its top-left lands at `orig` plus the pointer
/// delta, clamped inside the reference frame.
fn move_to(
    reference: (f64, f64),
    orig: [f64; 4],
    pointer: (f64, f64),
    start: (f64, f64),
) -> [i32; 4] {
    let [x, y, w, h] = orig;
    let next = [x + (pointer.0 - start.0), y + (pointer.1 - start.1), w, h];
    round_src(clamp_src(reference, next))
}

/// Drags one corner to `(px, py)`, keeping the opposite corner fixed.
fn resize_corner(
    reference: (f64, f64),
    orig: [f64; 4],
    corner: Corner,
    px: f64,
    py: f64,
) -> [i32; 4] {
    let [x, y, w, h] = orig;
    let (mut left, mut top, mut right, mut bottom) = (x, y, x + w, y + h);
    match corner {
        Corner::TopLeft => {
            left = px;
            top = py;
        }
        Corner::TopRight => {
            right = px;
            top = py;
        }
        Corner::BottomLeft => {
            left = px;
            bottom = py;
        }
        Corner::BottomRight => {
            right = px;
            bottom = py;
        }
    }
    let x0 = left.min(right).clamp(0.0, reference.0);
    let y0 = top.min(bottom).clamp(0.0, reference.1);
    let x1 = left.max(right).clamp(0.0, reference.0);
    let y1 = top.max(bottom).clamp(0.0, reference.1);
    round_src(clamp_src(
        reference,
        [x0, y0, (x1 - x0).max(MIN_SIZE), (y1 - y0).max(MIN_SIZE)],
    ))
}

/// A rectangle between two corners of a fresh drag.
fn create_rect(reference: (f64, f64), a: (f64, f64), b: (f64, f64)) -> [i32; 4] {
    let x0 = a.0.min(b.0).clamp(0.0, reference.0);
    let y0 = a.1.min(b.1).clamp(0.0, reference.1);
    let x1 = a.0.max(b.0).clamp(0.0, reference.0);
    let y1 = a.1.max(b.1).clamp(0.0, reference.1);
    round_src(clamp_src(
        reference,
        [x0, y0, (x1 - x0).max(MIN_SIZE), (y1 - y0).max(MIN_SIZE)],
    ))
}

fn round_src(src: [f64; 4]) -> [i32; 4] {
    [
        src[0].round() as i32,
        src[1].round() as i32,
        src[2].round().max(1.0) as i32,
        src[3].round().max(1.0) as i32,
    ]
}

/// Moves a source rect by a whole-pixel delta (arrow keys), clamped inside the
/// reference frame; the size is unchanged.
pub fn nudge_src(reference: (i32, i32), src: [i32; 4], dx: i32, dy: i32) -> [i32; 4] {
    let w = src[2].max(1).min(reference.0.max(1));
    let h = src[3].max(1).min(reference.1.max(1));
    let x = (src[0] + dx).clamp(0, (reference.0 - w).max(0));
    let y = (src[1] + dy).clamp(0, (reference.1 - h).max(0));
    [x, y, w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> (f64, f64) {
        (1920.0, 1080.0)
    }

    #[test]
    fn a_move_keeps_the_size_and_stays_inside() {
        let moved = move_to(
            reference(),
            [100.0, 100.0, 200.0, 100.0],
            (150.0, 140.0),
            (100.0, 100.0),
        );
        assert_eq!(moved, [150, 140, 200, 100]);
        let pinned = move_to(
            reference(),
            [100.0, 100.0, 200.0, 100.0],
            (-5000.0, 5000.0),
            (100.0, 100.0),
        );
        assert_eq!(pinned, [0, 980, 200, 100]);
    }

    #[test]
    fn resizing_the_bottom_right_keeps_the_top_left() {
        let resized = resize_corner(
            reference(),
            [100.0, 100.0, 200.0, 100.0],
            Corner::BottomRight,
            500.0,
            400.0,
        );
        assert_eq!(resized, [100, 100, 400, 300]);
    }

    #[test]
    fn resizing_the_top_left_keeps_the_bottom_right() {
        let resized = resize_corner(
            reference(),
            [100.0, 100.0, 200.0, 100.0],
            Corner::TopLeft,
            50.0,
            60.0,
        );
        assert_eq!(resized, [50, 60, 250, 140]);
    }

    #[test]
    fn resizing_never_goes_below_one_pixel_or_outside() {
        let resized = resize_corner(
            reference(),
            [100.0, 100.0, 200.0, 100.0],
            Corner::BottomRight,
            5000.0,
            -50.0,
        );
        assert!(resized[2] >= 1 && resized[3] >= 1);
        assert!(resized[0] >= 0 && resized[1] >= 0);
        assert!(resized[0] + resized[2] <= 1920);
        assert!(resized[1] + resized[3] <= 1080);
    }

    #[test]
    fn a_new_drag_normalizes_its_corners() {
        let created = create_rect(reference(), (400.0, 300.0), (100.0, 100.0));
        assert_eq!(created, [100, 100, 300, 200]);
    }

    #[test]
    fn a_new_drag_clamps_to_the_reference() {
        let created = create_rect(reference(), (-100.0, -100.0), (3000.0, 2000.0));
        assert_eq!(created, [0, 0, 1920, 1080]);
    }

    #[test]
    fn the_arrow_nudge_stays_inside_the_reference() {
        assert_eq!(
            nudge_src((1920, 1080), [100, 100, 200, 100], 10, -10),
            [110, 90, 200, 100]
        );
        assert_eq!(
            nudge_src((1920, 1080), [1800, 1000, 200, 100], 50, 50),
            [1720, 980, 200, 100]
        );
        assert_eq!(
            nudge_src((1920, 1080), [0, 0, 200, 100], -50, -50),
            [0, 0, 200, 100]
        );
    }

    #[test]
    fn the_grid_step_stays_sane() {
        assert!(grid_step((1920.0, 1080.0)) >= 8.0);
        assert!(grid_step((384.0, 16384.0)) >= 8.0);
        // About ten divisions along the longer axis.
        let step = grid_step((1920.0, 1080.0));
        assert!((100.0..=500.0).contains(&step));
    }

    #[test]
    fn clamp_keeps_a_positive_size() {
        let clamped = clamp_src(reference(), [10.0, 10.0, 0.0, -5.0]);
        assert_eq!(clamped, [10.0, 10.0, 1.0, 1.0]);
    }

    fn region_editor(editable: bool, zoom: f32) -> RegionEditor {
        RegionEditor {
            reference: reference(),
            src: [100.0, 100.0, 200.0, 100.0],
            label: "200×100".into(),
            guides: Vec::new(),
            zoom,
            pan: Point::ORIGIN,
            editable,
        }
    }

    #[test]
    fn wheel_over_region_canvas_zooms_clamps_and_captures() {
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
        let point = Point::new(400.0, 300.0);
        let wheel = |y: f32| {
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y },
            })
        };

        let editor = region_editor(true, 1.0);
        let action = canvas::Program::update(
            &editor,
            &mut EditorState::default(),
            &wheel(1.0),
            bounds,
            mouse::Cursor::Available(point),
        )
        .expect("wheel publishes a canvas view update");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        match message {
            Some(Message::RegionView { zoom, .. }) => {
                assert!((zoom - wheel_zoom_factor(1.0)).abs() < 1e-6)
            }
            other => panic!("expected region view, got {other:?}"),
        }

        let action = canvas::Program::update(
            &region_editor(true, 2.0),
            &mut EditorState::default(),
            &wheel(5.0),
            bounds,
            mouse::Cursor::Available(point),
        )
        .expect("wheel clamps at the upper bound");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::RegionView { zoom, .. }) if zoom == 2.0));

        let action = canvas::Program::update(
            &region_editor(true, 0.5),
            &mut EditorState::default(),
            &wheel(-5.0),
            bounds,
            mouse::Cursor::Available(point),
        )
        .expect("wheel clamps at the lower bound");
        let (message, _, _) = action.into_inner();
        assert!(matches!(message, Some(Message::RegionView { zoom, .. }) if zoom == 0.5));

        assert!(
            canvas::Program::update(
                &editor,
                &mut EditorState::default(),
                &wheel(1.0),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .is_none()
        );

        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        assert!(
            canvas::Program::update(
                &region_editor(false, 1.0),
                &mut EditorState::default(),
                &press,
                bounds,
                mouse::Cursor::Available(point),
            )
            .is_none()
        );
    }
    #[test]
    fn region_wheel_anchors_at_pointer_and_middle_drag_pans() {
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
        let point = Point::new(220.0, 170.0);
        let editor = region_editor(true, 1.0);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
        });
        let action = canvas::Program::update(
            &editor,
            &mut EditorState::default(),
            &wheel,
            bounds,
            mouse::Cursor::Available(point),
        )
        .expect("wheel publishes a view");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        let (zoom, pan) = match message {
            Some(Message::RegionView { zoom, pan }) => (zoom, pan),
            other => panic!("expected region view, got {other:?}"),
        };
        let before =
            mapping_for(editor.reference, bounds.size(), editor.zoom, editor.pan).unproject(point);
        let after = mapping_for(
            editor.reference,
            bounds.size(),
            zoom,
            Point::new(pan[0], pan[1]),
        )
        .unproject(point);
        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);

        let middle_press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle));
        let mut state = EditorState::default();
        let action = canvas::Program::update(
            &editor,
            &mut state,
            &middle_press,
            bounds,
            mouse::Cursor::Available(point),
        )
        .expect("middle press starts pan");
        assert_eq!(action.into_inner().2, iced::event::Status::Captured);
        let moved = Point::new(260.0, 200.0);
        let action = canvas::Program::update(
            &editor,
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position: moved }),
            bounds,
            mouse::Cursor::Available(moved),
        )
        .expect("pan move publishes a view");
        let (message, _, status) = action.into_inner();
        assert_eq!(status, iced::event::Status::Captured);
        match message {
            Some(Message::RegionView { zoom, pan }) => {
                assert_eq!(zoom, editor.zoom);
                assert!((pan[0] - 40.0).abs() < 1e-4);
                assert!((pan[1] - 30.0).abs() < 1e-4);
            }
            other => panic!("expected region view, got {other:?}"),
        }
    }
}
