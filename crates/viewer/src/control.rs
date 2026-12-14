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

/// Aspect-fit placement of `image` inside `window`: the largest size with the
/// image's aspect ratio that fits, centred. The uncovered bars stay black, so
/// the image is never stretched. Returns `(dst, size)` with a top-left origin.
pub fn aspect_fit(image: (u32, u32), window: (u32, u32)) -> ([i32; 2], [i32; 2]) {
    let (iw, ih) = (image.0.max(1) as i64, image.1.max(1) as i64);
    let (ww, wh) = (window.0.max(1) as i64, window.1.max(1) as i64);
    // Width-limited when the window is narrower than the image's ratio.
    let (dw, dh) = if ww * ih <= wh * iw {
        (ww, (ww * ih / iw).max(1))
    } else {
        ((wh * iw / ih).max(1), wh)
    };
    let dst = [((ww - dw) / 2) as i32, ((wh - dh) / 2) as i32];
    (dst, [dw as i32, dh as i32])
}

/// The source column that screen column `x` (0-based, inside a pane of `dst_w`
/// pixels) samples: nearest-neighbour, `floor((x + 0.5) * src_w / dst_w)`.
///
/// The frag shader computes the texture coordinate of the texel centre,
/// `u = (x + 0.5) / dst_w`, and `GL_NEAREST` rounds that to
/// `floor(u * region_w)`. Inside the region the pane origin is a whole number
/// of texels, so the sampled source column is exactly this function — the
/// generated EyeZoom ruler uses it to line every box up with one source column.
pub fn source_column(x: i32, src_w: i32, dst_w: i32) -> i32 {
    if src_w <= 0 || dst_w <= 0 {
        return 0;
    }
    (((x as i64) * 2 + 1) * src_w as i64 / (2 * dst_w as i64)) as i32
}

/// One pane of a projector layout.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pane {
    pub name: String,
    /// `x, y, w, h` in pixels of the capture output.
    pub src: [i32; 4],
    /// Top-left corner in physical pixels of the viewer window.
    pub dst: [i32; 2],
    /// Positive integers; the pane is drawn `src * scale` pixels big. Exactly
    /// one of `scale` and `size` is given.
    pub scale: Option<[i32; 2]>,
    /// Target size in projector pixels, for non-integer magnification. Exactly
    /// one of `scale` and `size` is given.
    pub size: Option<[i32; 2]>,
    /// Include the pointer in this pane's capture (`overlay_cursor = 1`).
    pub cursor: bool,
    /// None/`"none"`, `"eyezoom"` or a PNG path.
    pub overlay: Option<String>,
    /// Labelled EyeZoom columns per side, default 12.
    pub overlay_width: Option<i32>,
    /// EyeZoom box height in pixels, default 50 (Toolscreen at 1080p).
    pub overlay_box_height: Option<i32>,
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

    /// The drawn size in projector pixels. `parse` guarantees that exactly one
    /// of `scale` and `size` is set, so the fallback is only for defaults.
    pub fn size(&self) -> [i32; 2] {
        match (self.size, self.scale) {
            (Some(size), _) => size,
            (None, Some(scale)) => [self.src[2] * scale[0], self.src[3] * scale[1]],
            (None, None) => [self.src[2], self.src[3]],
        }
    }

    pub fn overlay_width(&self) -> i32 {
        self.overlay_width.unwrap_or(12).max(1)
    }

    pub fn overlay_box_height(&self) -> i32 {
        self.overlay_box_height.unwrap_or(50).max(1)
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
    /// Optional PNG drawn behind the panes, aspect-fit with letterbox.
    pub background: Option<String>,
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
        if let Some(background) = control.background.take() {
            let background = background.trim();
            if !background.is_empty() {
                control.background = Some(background.to_string());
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
            match (pane.scale, pane.size) {
                (Some(scale), None) => {
                    if scale[0] < 1 || scale[1] < 1 {
                        return Err(format!("pane {name:?}: scale must be at least 1"));
                    }
                }
                (None, Some(size)) => {
                    if size[0] < 1 || size[1] < 1 {
                        return Err(format!("pane {name:?}: size must be at least 1"));
                    }
                }
                (Some(_), Some(_)) => {
                    return Err(format!("pane {name:?}: give scale or size, not both"));
                }
                (None, None) => {
                    return Err(format!("pane {name:?}: needs scale or size"));
                }
            }
        }
        Ok(control)
    }

    /// The capture regions for these panes: a pane inside another pane's `src`
    /// reuses that region, otherwise it gets its own.
    pub fn plan(&self) -> Plan {
        plan(&self.panes)
    }

    /// Whether the viewer draws anything: visible with at least one pane or a
    /// background image.
    pub fn shows(&self) -> bool {
        self.visible && (!self.panes.is_empty() || self.background.is_some())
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
            { "name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "eyezoom" }
        ]
    }"#;

    #[test]
    fn parses_the_example_and_fills_defaults() {
        let control = Control::parse(EXAMPLE).unwrap();
        assert!(control.visible);
        assert_eq!(control.capture.as_deref(), Some("HEADLESS-1"));
        assert_eq!(control.capture_size, Some([384, 16384]));
        assert_eq!(control.panes.len(), 2);
        assert_eq!(control.panes[1].scale, Some([12, 2]));
        assert_eq!(control.panes[1].overlay.as_deref(), Some("eyezoom"));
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
        assert!(!control.shows());
    }

    #[test]
    fn a_background_without_panes_is_shown_without_capturing() {
        let control =
            Control::parse(r#"{"visible": true, "background": "/home/player/bg.png"}"#).unwrap();
        assert!(control.shows());
        assert!(!control.wants_capture());

        let hidden =
            Control::parse(r#"{"visible": false, "background": "/home/player/bg.png"}"#).unwrap();
        assert!(!hidden.shows());
        let empty = Control::parse(r#"{"visible": true, "panes": []}"#).unwrap();
        assert!(!empty.shows());
    }

    #[test]
    fn empty_capture_means_none() {
        let control = Control::parse(r#"{"visible": true, "capture": "  "}"#).unwrap();
        assert_eq!(control.capture, None);
        assert!(!control.wants_capture());
    }

    #[test]
    fn a_background_path_is_optional_and_trimmed() {
        let with = Control::parse(
            r#"{"visible": true, "background": " /home/player/bg.png ", "panes": []}"#,
        )
        .unwrap();
        assert_eq!(with.background.as_deref(), Some("/home/player/bg.png"));

        let without = Control::parse(r#"{"visible": true, "panes": []}"#).unwrap();
        assert_eq!(without.background, None);

        let blank = Control::parse(r#"{"visible": true, "background": "  "}"#).unwrap();
        assert_eq!(blank.background, None);
    }

    #[test]
    fn aspect_fit_letterboxes_without_stretching() {
        // The same shape fills the window exactly.
        assert_eq!(
            aspect_fit((1920, 1080), (1920, 1080)),
            ([0, 0], [1920, 1080])
        );
        // A square image in a wide window gets side bars.
        assert_eq!(
            aspect_fit((1000, 1000), (1920, 1080)),
            ([420, 0], [1080, 1080])
        );
        // A wide image in a square window gets top and bottom bars.
        assert_eq!(
            aspect_fit((1920, 1080), (1000, 1000)),
            ([0, 219], [1000, 562])
        );
        // A smaller window scales the image down proportionally.
        assert_eq!(aspect_fit((1920, 1080), (1280, 720)), ([0, 0], [1280, 720]));
        // Degenerate sizes never produce an empty rectangle.
        assert_eq!(aspect_fit((0, 0), (0, 0)), ([0, 0], [1, 1]));
    }

    #[test]
    fn invalid_files_are_rejected() {
        for bad in [
            "not json",
            r#"{"panes": [{"src": [0, 0, 0, 10], "scale": [1, 1]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "scale": [0, 1]}]}"#,
            r#"{"panes": [{"src": [-1, 0, 10, 10], "scale": [1, 1]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "scale": [12]}]}"#,
            // Neither, both, or a non-positive target size.
            r#"{"panes": [{"src": [0, 0, 10, 10]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "scale": [2, 2], "size": [20, 20]}]}"#,
            r#"{"panes": [{"src": [0, 0, 10, 10], "size": [0, 20]}]}"#,
        ] {
            assert!(Control::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pane_size_replaces_the_integer_scale() {
        let control = Control::parse(
            r#"{"panes": [
                {"name": "eye", "src": [177, 7542, 30, 1300], "size": [616, 810],
                 "overlay": "eyezoom", "overlayWidth": 4, "overlayBoxHeight": 67}
            ]}"#,
        )
        .unwrap();
        assert_eq!(control.panes[0].scale, None);
        assert_eq!(control.panes[0].size, Some([616, 810]));
        assert_eq!(control.panes[0].size(), [616, 810]);
        assert_eq!(control.panes[0].overlay_width(), 4);
        assert_eq!(control.panes[0].overlay_box_height(), 67);
        // The defaults match Toolscreen's `overlayWidth = 12` and 50 px boxes.
        let default =
            Control::parse(r#"{"panes": [{"src": [0, 0, 30, 1300], "size": [616, 810]}]}"#)
                .unwrap();
        assert_eq!(default.panes[0].overlay_width(), 12);
        assert_eq!(default.panes[0].overlay_box_height(), 50);
    }

    #[test]
    fn the_column_mapping_is_nearest_neighbour_with_texel_centres() {
        // The EyeZoom strip: 30 source columns over a 616 px panel.
        assert_eq!(source_column(0, 30, 616), 0);
        assert_eq!(source_column(61, 30, 616), 2);
        assert_eq!(source_column(62, 30, 616), 3);
        assert_eq!(source_column(81, 30, 616), 3);
        assert_eq!(source_column(82, 30, 616), 4);
        // The exact centre falls on the boundary between columns 14 and 15.
        assert_eq!(source_column(307, 30, 616), 14);
        assert_eq!(source_column(308, 30, 616), 15);
        assert_eq!(source_column(615, 30, 616), 29);
        // Every column is sampled exactly once and in order.
        let columns: Vec<i32> = (0..616).map(|x| source_column(x, 30, 616)).collect();
        assert_eq!(columns[0], 0);
        assert_eq!(*columns.last().unwrap(), 29);
        assert!(columns.windows(2).all(|pair| pair[0] <= pair[1]));
        for column in 0..30 {
            assert!(columns.contains(&column), "column {column} missing");
        }
        // 2x magnification: each source column covers two screen columns.
        assert_eq!(source_column(0, 30, 60), 0);
        assert_eq!(source_column(1, 30, 60), 0);
        assert_eq!(source_column(2, 30, 60), 1);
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
                {"name": "top", "src": [0, 0, 384, 100], "scale": [1, 1]},
                {"name": "pie", "src": [100, 16200, 100, 100], "cursor": false, "scale": [1, 1]}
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
