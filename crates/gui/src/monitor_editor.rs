use iced::alignment;
use iced::mouse;
use iced::widget::Action;
use iced::widget::canvas::{self, Event, Frame, Geometry, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Size};

use crate::settings::monitors_tab::Message;
use crate::style;

/// Floor for the editor canvas so wide layouts keep their current size.
const MIN_CANVAS_HEIGHT: f32 = 300.0;
/// Ceiling for the editor canvas: taller layouts stay reachable through the
/// surrounding scrollable instead of squeezing every box into a sliver.
const MAX_CANVAS_HEIGHT: f32 = 900.0;

/// One monitor as drawn in the visual layout editor.
#[derive(Debug, Clone)]
pub struct MonitorBox {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub mode: String,
    pub scale: f64,
    pub connected: bool,
    pub in_layout: bool,
    pub modes: Vec<String>,
}

/// The interactive canvas program behind the monitor layout editor.
pub struct LayoutEditor {
    pub boxes: Vec<MonitorBox>,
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
    start_world: (f64, f64),
    orig_x: f64,
    orig_y: f64,
    mapping: Mapping,
    width: f64,
    height: f64,
}

#[derive(Debug, Clone, Copy)]
struct View {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Debug, Clone, Copy)]
struct Mapping {
    view: View,
    scale: f32,
    origin: Point,
}

impl Mapping {
    fn project(&self, x: f64, y: f64) -> Point {
        Point::new(
            self.origin.x + (x - self.view.x) as f32 * self.scale,
            self.origin.y + (y - self.view.y) as f32 * self.scale,
        )
    }

    fn unproject(&self, point: Point) -> (f64, f64) {
        (
            self.view.x + ((point.x - self.origin.x) / self.scale) as f64,
            self.view.y + ((point.y - self.origin.y) / self.scale) as f64,
        )
    }

    fn size(&self, width: f64, height: f64) -> Size {
        Size::new(width as f32 * self.scale, height as f32 * self.scale)
    }
}

impl LayoutEditor {
    fn view(&self) -> View {
        if self.boxes.is_empty() {
            return View {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            };
        }
        let min_x = self.boxes.iter().map(|b| b.x).fold(f64::INFINITY, f64::min);
        let min_y = self.boxes.iter().map(|b| b.y).fold(f64::INFINITY, f64::min);
        let max_x = self
            .boxes
            .iter()
            .map(|b| b.x + b.width)
            .fold(f64::NEG_INFINITY, f64::max);
        let max_y = self
            .boxes
            .iter()
            .map(|b| b.y + b.height)
            .fold(f64::NEG_INFINITY, f64::max);
        let pad = 80.0f64.max((max_x - min_x).max(max_y - min_y) * 0.08);
        View {
            x: min_x - pad,
            y: min_y - pad,
            w: (max_x - min_x + pad * 2.0).max(1.0),
            h: (max_y - min_y + pad * 2.0).max(1.0),
        }
    }

    /// Canvas height that keeps the layout's aspect ratio at the given width.
    /// Tall stacks get a taller canvas; wide layouts keep the fixed minimum.
    pub fn height_for_width(&self, width: f32) -> f32 {
        let view = self.view();
        let ratio = (view.h / view.w) as f32;
        (width.max(1.0) * ratio).clamp(MIN_CANVAS_HEIGHT, MAX_CANVAS_HEIGHT)
    }

    fn mapping(&self, size: Size) -> Mapping {
        let view = self.view();
        let scale = (size.width / view.w as f32).min(size.height / view.h as f32);
        Mapping {
            view,
            scale,
            origin: Point::new(
                (size.width - view.w as f32 * scale) / 2.0,
                (size.height - view.h as f32 * scale) / 2.0,
            ),
        }
    }

    fn hit(&self, x: f64, y: f64) -> Option<&MonitorBox> {
        self.boxes
            .iter()
            .rev()
            .find(|b| x >= b.x && x <= b.x + b.width && y >= b.y && y <= b.y + b.height)
    }

    fn snap_position(
        &self,
        name: &str,
        raw_x: f64,
        raw_y: f64,
        width: f64,
        height: f64,
    ) -> (i64, i64) {
        let grid = 10.0;
        let threshold = 20.0f64.max(width.min(height) * 0.02);
        let mut x_edges = vec![0.0];
        let mut y_edges = vec![0.0];
        for other in self.boxes.iter().filter(|b| b.name != name) {
            x_edges.push(other.x);
            x_edges.push(other.x + other.width);
            y_edges.push(other.y);
            y_edges.push(other.y + other.height);
        }

        let mut x = (raw_x / grid).round() * grid;
        let mut best_x = threshold;
        for target in &x_edges {
            for offset in [0.0, width] {
                let candidate = target - offset;
                let distance = (candidate - raw_x).abs();
                if distance < best_x {
                    best_x = distance;
                    x = candidate;
                }
            }
        }

        let mut y = (raw_y / grid).round() * grid;
        let mut best_y = threshold;
        for target in &y_edges {
            for offset in [0.0, height] {
                let candidate = target - offset;
                let distance = (candidate - raw_y).abs();
                if distance < best_y {
                    best_y = distance;
                    y = candidate;
                }
            }
        }

        (x.round() as i64, y.round() as i64)
    }
}

impl canvas::Program<Message> for LayoutEditor {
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
                    start_world: (world_x, world_y),
                    orig_x: hit.x,
                    orig_y: hit.y,
                    mapping,
                    width: hit.width,
                    height: hit.height,
                });
                Some(Action::publish(Message::MonitorSelect(name)).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(drag) = &state.drag else {
                    return None;
                };
                let Some(local) = cursor.position_in(bounds) else {
                    return Some(Action::capture());
                };
                let (world_x, world_y) = drag.mapping.unproject(local);
                let dx = world_x - drag.start_world.0;
                let dy = world_y - drag.start_world.1;
                let (x, y) = if self.snap {
                    self.snap_position(
                        &drag.name,
                        drag.orig_x + dx,
                        drag.orig_y + dy,
                        drag.width,
                        drag.height,
                    )
                } else {
                    (
                        (drag.orig_x + dx).round() as i64,
                        (drag.orig_y + dy).round() as i64,
                    )
                };
                Some(
                    Action::publish(Message::MonitorCanvasDrag {
                        name: drag.name.clone(),
                        position: format!("{x}x{y}"),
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
        if self.boxes.is_empty() {
            return vec![frame.into_geometry()];
        }

        // Keep the view stable while dragging so the canvas does not rescale
        // underneath the pointer as monitors move past the current bounds.
        let mapping = state
            .drag
            .as_ref()
            .map(|drag| drag.mapping)
            .unwrap_or_else(|| self.mapping(bounds.size()));
        let font = (bounds.width.min(bounds.height) * 0.055).clamp(11.0, 26.0);

        for monitor in &self.boxes {
            let top_left = mapping.project(monitor.x, monitor.y);
            let size = mapping.size(monitor.width, monitor.height);
            let selected = self.selected.as_deref() == Some(monitor.name.as_str());

            let fill = if selected {
                Color {
                    a: 0.24,
                    ..style::accent()
                }
            } else if !monitor.connected {
                style::bg()
            } else {
                style::panel_alt()
            };
            frame.fill_rectangle(top_left, size, fill);

            let border = if selected {
                style::accent()
            } else if !monitor.connected {
                style::border()
            } else if !monitor.in_layout {
                style::warn()
            } else {
                style::border_strong()
            };
            frame.stroke_rectangle(
                top_left,
                size,
                Stroke::default()
                    .with_color(border)
                    .with_width(if selected { 2.0 } else { 1.0 }),
            );

            let center = mapping.project(
                monitor.x + monitor.width / 2.0,
                monitor.y + monitor.height / 2.0,
            );
            let color = if monitor.connected {
                style::text_color()
            } else {
                style::muted()
            };

            frame.fill_text(Text {
                content: monitor.name.clone(),
                position: Point::new(center.x, center.y - font * 0.85),
                color,
                size: Pixels(font),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
            frame.fill_text(Text {
                content: monitor.mode.clone(),
                position: center,
                color: style::muted(),
                size: Pixels(font * 0.72),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
            frame.fill_text(Text {
                content: format!(
                    "{}×{}",
                    monitor.width.round() as i64,
                    monitor.height.round() as i64
                ),
                position: Point::new(center.x, center.y + font * 0.85),
                color: style::muted(),
                size: Pixels(font * 0.66),
                align_x: alignment::Horizontal::Center.into(),
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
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

#[cfg(test)]
mod tests {
    use super::{LayoutEditor, MAX_CANVAS_HEIGHT, MIN_CANVAS_HEIGHT, MonitorBox, Size};

    fn monitor(name: &str, x: f64, y: f64) -> MonitorBox {
        MonitorBox {
            name: name.to_string(),
            x,
            y,
            width: 1920.0,
            height: 1080.0,
            mode: "1920x1080".to_string(),
            scale: 1.0,
            connected: true,
            in_layout: true,
            modes: vec!["1920x1080".to_string()],
        }
    }

    fn editor(boxes: Vec<MonitorBox>) -> LayoutEditor {
        LayoutEditor {
            boxes,
            selected: None,
            snap: false,
        }
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_vertical_stack_gets_a_taller_canvas_than_a_wide_row() {
        let width = 1000.0;
        let wide = editor(vec![
            monitor("A", 0.0, 0.0),
            monitor("B", 1920.0, 0.0),
            monitor("C", 3840.0, 0.0),
        ]);
        let tall = editor(vec![
            monitor("A", 0.0, 0.0),
            monitor("B", 0.0, 1080.0),
            monitor("C", 0.0, 2160.0),
        ]);

        assert_close(wide.height_for_width(width), MIN_CANVAS_HEIGHT);
        assert_close(tall.height_for_width(width), MAX_CANVAS_HEIGHT);
        assert!(tall.height_for_width(width) > wide.height_for_width(width));
    }

    #[test]
    fn canvas_height_is_clamped_for_all_layout_shapes() {
        let width = 1000.0;
        for boxes in [
            Vec::new(),
            vec![monitor("only", 0.0, 0.0)],
            vec![
                monitor("A", 0.0, 0.0),
                monitor("B", 1920.0, 0.0),
                monitor("C", 3840.0, 0.0),
                monitor("D", 5760.0, 0.0),
            ],
            vec![
                monitor("A", 0.0, 0.0),
                monitor("B", 0.0, 1080.0),
                monitor("C", 0.0, 2160.0),
                monitor("D", 0.0, 3240.0),
            ],
        ] {
            let height = editor(boxes).height_for_width(width);
            assert!(
                (MIN_CANVAS_HEIGHT..=MAX_CANVAS_HEIGHT).contains(&height),
                "height {height} outside the clamp"
            );
        }
    }

    #[test]
    fn the_adaptive_canvas_keeps_every_box_visible() {
        let editor = editor(vec![
            monitor("A", 0.0, 0.0),
            monitor("B", 0.0, 1080.0),
            monitor("C", 0.0, 2160.0),
        ]);
        let size = Size::new(1000.0, editor.height_for_width(1000.0));
        let mapping = editor.mapping(size);

        for monitor in &editor.boxes {
            for (x, y) in [
                (monitor.x, monitor.y),
                (monitor.x + monitor.width, monitor.y),
                (monitor.x, monitor.y + monitor.height),
                (monitor.x + monitor.width, monitor.y + monitor.height),
            ] {
                let point = mapping.project(x, y);
                assert!(point.x >= -0.001 && point.x <= size.width + 0.001);
                assert!(point.y >= -0.001 && point.y <= size.height + 0.001);
            }
        }
    }

    #[test]
    fn drag_mapping_round_trips_world_coordinates() {
        let editor = editor(vec![monitor("A", 0.0, 0.0), monitor("B", 0.0, 1080.0)]);
        let size = Size::new(1000.0, editor.height_for_width(1000.0));
        let mapping = editor.mapping(size);

        for (x, y) in [(0.0, 0.0), (960.0, 540.0), (1920.0, 2160.0)] {
            let point = mapping.project(x, y);
            let (round_trip_x, round_trip_y) = mapping.unproject(point);
            assert_close(round_trip_x as f32, x as f32);
            assert_close(round_trip_y as f32, y as f32);
        }
    }
}
