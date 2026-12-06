//! The projector control file (`$STATE_DIR/projector.json`), written by the
//! core and polled by the viewer. It says which rectangle of which capture
//! output goes where in the viewer window. Kept free of Wayland and GL types so
//! the mapping can be unit-tested.

use serde::Deserialize;

/// A rectangle in pixels, top-left origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.w <= self.x + self.w
            && other.y + other.h <= self.y + self.h
    }

    fn area(&self) -> i64 {
        self.w as i64 * self.h as i64
    }

    /// The texture-coordinate rectangle of `inner` inside `region`:
    /// `[u, v, du, dv]`, where `v` counts from the **top** of the region (the
    /// shader applies the GL y flip). The capture texture contains exactly the
    /// region, row 0 being the top of the screen.
    pub fn texture_rect(region: &Rect, inner: &Rect) -> [f32; 4] {
        if region.w <= 0 || region.h <= 0 {
            return [0.0, 0.0, 1.0, 1.0];
        }
        [
            (inner.x - region.x) as f32 / region.w as f32,
            (inner.y - region.y) as f32 / region.h as f32,
            inner.w as f32 / region.w as f32,
            inner.h as f32 / region.h as f32,
        ]
    }
}

/// `dst` is in physical pixels of the viewer window, top-left origin. GL's y
/// axis points up, so the viewport's bottom edge is `win_h - dst_y - height`.
pub fn viewport(win_h: i32, dst: [i32; 2], size: [i32; 2]) -> (i32, i32, i32, i32) {
    (
        dst[0],
        win_h - dst[1] - size[1],
        size[0].max(1),
        size[1].max(1),
    )
}

/// One pane of a projector layout.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pane {
    pub name: String,
    /// `x, y, w, h` in pixels of the capture output.
    pub src: [i32; 4],
    /// Top-left corner in physical pixels of the viewer window.
    pub dst: [i32; 2],
    /// Positive integers; the pane is drawn `src * scale` pixels big.
    pub scale: [i32; 2],
    /// Include the pointer in this pane's capture (`overlay_cursor = 1`).
    pub cursor: bool,
    /// None/`"none"`, `"ruler"` or a PNG path.
    pub overlay: Option<String>,
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            name: String::new(),
            src: [0, 0, 0, 0],
            dst: [0, 0],
            scale: [1, 1],
            cursor: false,
            overlay: None,
        }
    }
}

impl Pane {
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.src[0],
            y: self.src[1],
            w: self.src[2],
            h: self.src[3],
        }
    }

    pub fn size(&self) -> [i32; 2] {
        [self.src[2] * self.scale[0], self.src[3] * self.scale[1]]
    }
}

/// The whole control file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Control {
    pub visible: bool,
    /// Output to capture; absent/empty means nothing is captured.
    pub capture: Option<String>,
    /// The capture output's current pixel size. Part of the file so that a
    /// reconfigured headless output always changes it.
    pub capture_size: Option<[u32; 2]>,
    pub panes: Vec<Pane>,
}

impl Control {
    /// Parses and validates a control file. An error means the caller keeps the
    /// last valid state.
    pub fn parse(text: &str) -> Result<Control, String> {
        let mut control: Control = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if let Some(capture) = control.capture.take() {
            let capture = capture.trim();
            if !capture.is_empty() {
                control.capture = Some(capture.to_string());
            }
        }
        for (index, pane) in control.panes.iter().enumerate() {
            let name = if pane.name.is_empty() {
                index.to_string()
            } else {
                pane.name.clone()
            };
            if pane.src[0] < 0 || pane.src[1] < 0 {
                return Err(format!("pane {name:?}: src must not be negative"));
            }
            if pane.src[2] <= 0 || pane.src[3] <= 0 {
                return Err(format!("pane {name:?}: src needs a positive size"));
            }
            if pane.scale[0] < 1 || pane.scale[1] < 1 {
                return Err(format!("pane {name:?}: scale must be at least 1"));
            }
        }
        Ok(control)
    }

    /// The capture regions for these panes: a pane inside another pane's `src`
    /// reuses that region, otherwise it gets its own.
    pub fn plan(&self) -> Plan {
        plan(&self.panes)
    }

    /// Whether anything has to be captured at all.
    pub fn wants_capture(&self) -> bool {
        self.visible && self.capture.is_some() && !self.panes.is_empty()
    }
}

/// One capture thread's rectangle, plus whether it includes the pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub rect: Rect,
    pub cursor: bool,
}

/// The regions to capture and which one each pane belongs to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub regions: Vec<Region>,
    /// Region index per pane (`panes[i]` is drawn from `regions[pane_regions[i]]`).
    pub pane_regions: Vec<usize>,
}

/// Picks the regions. The largest pane is considered first, so containment is
/// independent of the pane order; the region captures the pointer when the
/// outer (containing) pane asks for it.
pub fn plan(panes: &[Pane]) -> Plan {
    let mut order: Vec<usize> = (0..panes.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(panes[index].rect().area()));
    let mut regions: Vec<Region> = Vec::new();
    let mut pane_regions = vec![0; panes.len()];
    for index in order {
        let rect = panes[index].rect();
        let region = match regions.iter().position(|r| r.rect.contains(&rect)) {
            Some(region) => region,
            None => {
                regions.push(Region {
                    rect,
                    cursor: panes[index].cursor,
                });
                regions.len() - 1
            }
        };
        pane_regions[index] = region;
    }
    Plan {
        regions,
        pane_regions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
        "visible": true,
        "capture": "HEADLESS-1",
        "captureSize": [384, 16384],
        "panes": [
            { "name": "game", "src": [0, 7652, 384, 1080], "dst": [768, 0], "scale": [1, 1], "cursor": true },
            { "name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "ruler" }
        ]
    }"#;

    #[test]
    fn parses_the_example_and_fills_defaults() {
        let control = Control::parse(EXAMPLE).unwrap();
        assert!(control.visible);
        assert_eq!(control.capture.as_deref(), Some("HEADLESS-1"));
        assert_eq!(control.capture_size, Some([384, 16384]));
        assert_eq!(control.panes.len(), 2);
        assert_eq!(control.panes[1].scale, [12, 2]);
        assert_eq!(control.panes[1].overlay.as_deref(), Some("ruler"));
        assert!(!control.panes[1].cursor);
        assert_eq!(control.panes[1].size(), [720, 540 * 2]);
    }

    #[test]
    fn the_initial_state_needs_no_capture() {
        let control = Control::parse(r#"{"visible": false, "panes": []}"#).unwrap();
        assert!(!control.visible);
        assert_eq!(control.capture, None);
        assert_eq!(control.panes, Vec::new());
        assert!(!control.wants_capture());
    }

    #[test]
    fn empty_capture_means_none() {
        let control = Control::parse(r#"{"visible": true, "capture": "  "}"#).unwrap();
        assert_eq!(control.capture, None);
        assert!(!control.wants_capture());
    }

    #[test]
    fn invalid_files_are_rejected() {
        for bad in [
            "not json",
            r#"{"panes": [{"src": [0, 0, 0, 10]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "scale": [0, 1]}]}"#,
            r#"{"panes": [{"src": [-1, 0, 10, 10]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "scale": [12]}]}"#,
        ] {
            assert!(Control::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pane_inside_another_reuses_its_region() {
        let control = Control::parse(EXAMPLE).unwrap();
        let plan = control.plan();
        assert_eq!(plan.regions.len(), 1);
        assert_eq!(
            plan.regions[0],
            Region {
                rect: Rect {
                    x: 0,
                    y: 7652,
                    w: 384,
                    h: 1080
                },
                cursor: true,
            }
        );
        assert_eq!(plan.pane_regions, [0, 0]);
    }

    #[test]
    fn the_region_does_not_depend_on_the_pane_order() {
        let mut control = Control::parse(EXAMPLE).unwrap();
        control.panes.reverse();
        let plan = control.plan();
        assert_eq!(plan.regions.len(), 1);
        assert_eq!(plan.regions[0].rect.h, 1080);
        assert!(plan.regions[0].cursor, "the containing pane's flag wins");
        assert_eq!(plan.pane_regions, [0, 0]);
    }

    #[test]
    fn disjoint_panes_get_their_own_regions() {
        let control = Control::parse(
            r#"{"visible": true, "capture": "HEADLESS-1", "panes": [
                {"name": "top", "src": [0, 0, 384, 100]},
                {"name": "pie", "src": [100, 16200, 100, 100], "cursor": false}
            ]}"#,
        )
        .unwrap();
        let plan = control.plan();
        assert_eq!(plan.regions.len(), 2);
        assert_eq!(plan.pane_regions, [0, 1]);
        assert!(!plan.regions[1].cursor);
    }

    #[test]
    fn texture_rect_selects_the_pane_inside_its_region() {
        let region = Rect {
            x: 0,
            y: 7652,
            w: 384,
            h: 1080,
        };
        let eye = Rect {
            x: 162,
            y: 7922,
            w: 60,
            h: 540,
        };
        let uv = Rect::texture_rect(&region, &eye);
        assert!((uv[0] - 162.0 / 384.0).abs() < 1e-6);
        assert!((uv[1] - 270.0 / 1080.0).abs() < 1e-6);
        assert!((uv[2] - 60.0 / 384.0).abs() < 1e-6);
        assert!((uv[3] - 540.0 / 1080.0).abs() < 1e-6);

        // The whole region is the whole texture.
        assert_eq!(Rect::texture_rect(&region, &region), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn viewport_flips_the_y_axis() {
        // The band covers the full window height.
        assert_eq!(viewport(1080, [768, 0], [384, 1080]), (768, 0, 384, 1080));
        // A pane near the top of the window ends up at a high GL y.
        assert_eq!(viewport(1080, [0, 100], [200, 300]), (0, 680, 200, 300));
        // Degenerate sizes never produce an empty viewport.
        assert_eq!(viewport(1080, [0, 0], [0, 0]), (0, 1080, 1, 1));
    }
}
