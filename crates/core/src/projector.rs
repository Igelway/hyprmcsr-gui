//! Turns a projector layout into the viewer's control file
//! (`$STATE_DIR/projector.json`): which rectangle of the capture output goes
//! where in the projector window. Pure functions, so the mapping is tested
//! without Hyprland or Wayland.

use serde::{Deserialize, Serialize};

use crate::config::{ProjectorDst, ProjectorPane, ProjectorSrc};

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
    #[serde(default)]
    pub panes: Vec<ControlPane>,
}

impl ControlFile {
    /// Black: no capture, no panes. The initial file at preload and the state
    /// of every mode without a projector layout.
    pub fn hidden() -> Self {
        Self {
            visible: false,
            capture: None,
            capture_size: None,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Rect {
    fn from_array([x, y, w, h]: [i32; 4]) -> Self {
        Self {
            x: x as i64,
            y: y as i64,
            w: w as i64,
            h: h as i64,
        }
    }

    fn right(&self) -> i64 {
        self.x + self.w
    }

    fn bottom(&self) -> i64 {
        self.y + self.h
    }
}

/// Toolscreen's EyeZoom panel (`useCustomSizePosition = false`): centred on the
/// projector, `viewportX/10` in from the sides and `screenH/8` from top and
/// bottom, where `viewportX = (screenW - windowW) / 2`.
fn eyezoom_panel(geometry: &Geometry) -> Rect {
    let screen_w = geometry.projector.0 as i64;
    let screen_h = geometry.projector.1 as i64;
    let viewport_x = ((screen_w - geometry.window.0 as i64) / 2).max(0);
    let margin_x = viewport_x / 10;
    let margin_y = screen_h / 8;
    Rect {
        x: margin_x,
        y: margin_y,
        w: (viewport_x - 2 * margin_x).max(1),
        h: (screen_h - 2 * margin_y).max(1),
    }
}

/// Toolscreen's ruler box height at this monitor height: `fontSize * 1.2`
/// (50 px at 1080p, font size 42).
fn overlay_box_height(monitor_h: u32) -> u32 {
    ((50.0 * monitor_h as f64 / 1080.0).round() as u32).max(1)
}

/// The pane's target size: an explicit `size`, otherwise `src * scale`.
fn target_size(pane: &ProjectorPane, source: &Rect, scale: [u32; 2]) -> (i64, i64) {
    match pane.size {
        Some([w, h]) => (w as i64, h as i64),
        None => (source.w * scale[0] as i64, source.h * scale[1] as i64),
    }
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
    Rect {
        x: (geometry.window.0 as i64 - w) / 2,
        y: (geometry.window.1 as i64 - h) / 2,
        w,
        h,
    }
}

/// The control file for one layout. Panes that lie completely outside the
/// capture output are skipped; partly visible ones are clipped and keep their
/// alignment. The returned warnings are meant for the log (one per switch).
pub fn control(
    layout_name: &str,
    layout: &[ProjectorPane],
    geometry: &Geometry,
    capture_output: &str,
) -> (ControlFile, Vec<String>) {
    let mut panes = Vec::new();
    let mut warnings = Vec::new();
    for (index, pane) in layout.iter().enumerate() {
        let name = pane
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| index.to_string());
        let source = if pane.src.is_band() {
            band(geometry)
        } else {
            match &pane.src {
                ProjectorSrc::Rect(rect) => Rect::from_array(*rect),
                ProjectorSrc::Center { center: [w, h] } => Rect {
                    x: (geometry.window.0 as i64 - *w as i64) / 2,
                    y: (geometry.window.1 as i64 - *h as i64) / 2,
                    w: *w as i64,
                    h: *h as i64,
                },
                // `validate_profile` rejects other keywords; a stale profile
                // gets a warning instead of a panic.
                ProjectorSrc::Band(value) => {
                    warnings.push(format!(
                        "projector layout {layout_name:?} pane {name:?}: unknown src {value:?}, skipped"
                    ));
                    continue;
                }
            }
        };
        let scale = pane.scale();
        // Game pixels → capture pixels.
        let capture = Rect {
            x: source.x + geometry.origin.0,
            y: source.y + geometry.origin.1,
            w: source.w,
            h: source.h,
        };

        // The target size and top-left, including the `"eyezoom"` shorthand.
        let (base_dst, target, explicit_size) = match &pane.dst {
            ProjectorDst::Point(point) => (
                (point[0] as i64, point[1] as i64),
                target_size(pane, &source, scale),
                pane.size.is_some(),
            ),
            ProjectorDst::Keyword(keyword) if keyword.trim() == "center" => {
                let target = target_size(pane, &source, scale);
                (
                    (
                        (geometry.projector.0 as i64 - target.0) / 2,
                        (geometry.projector.1 as i64 - target.1) / 2,
                    ),
                    target,
                    pane.size.is_some(),
                )
            }
            ProjectorDst::Keyword(keyword) if keyword.trim() == "eyezoom" => {
                let panel = eyezoom_panel(geometry);
                ((panel.x, panel.y), (panel.w, panel.h), true)
            }
            // `validate_profile` rejects other keywords.
            ProjectorDst::Keyword(value) => {
                warnings.push(format!(
                    "projector layout {layout_name:?} pane {name:?}: unknown dst {value:?}, skipped"
                ));
                continue;
            }
        };

        // Clip to the capture output; the visible part keeps its position.
        let left = capture.x.max(0);
        let top = capture.y.max(0);
        let right = capture.right().min(geometry.capture.0 as i64);
        let bottom = capture.bottom().min(geometry.capture.1 as i64);
        if right <= left || bottom <= top {
            warnings.push(format!(
                "projector layout {layout_name:?} pane {name:?}: outside the capture output {capture_output:?}, skipped \
                 (virtual output needed for parts of the window a monitor does not show)"
            ));
            continue;
        }

        // Non-integer targets (`size`, `"eyezoom"`) scale the clipped part
        // proportionally; the factors are whole numbers for `scale`.
        let fx = target.0 as f64 / source.w.max(1) as f64;
        let fy = target.1 as f64 / source.h.max(1) as f64;
        let dst = [
            (base_dst.0 as f64 + (left - capture.x) as f64 * fx).round() as i32,
            (base_dst.1 as f64 + (top - capture.y) as f64 * fy).round() as i32,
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
                "projector layout {layout_name:?} pane {name:?}: extends past the {}x{} projector window and is clipped",
                geometry.projector.0, geometry.projector.1
            ));
        }
        if left != capture.x
            || top != capture.y
            || right != capture.right()
            || bottom != capture.bottom()
        {
            warnings.push(format!(
                "projector layout {layout_name:?} pane {name:?}: clipped to the capture output {capture_output:?}"
            ));
        }

        let (scale_field, size_field) = if explicit_size {
            (None, Some([size[0] as u32, size[1] as u32]))
        } else {
            (Some(scale), None)
        };
        let overlay_is_eyezoom = pane.overlay.as_deref().map(str::trim) == Some("eyezoom");
        panes.push(ControlPane {
            name,
            src: [
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            ],
            dst,
            scale: scale_field,
            size: size_field,
            cursor: pane.cursor(),
            overlay: pane.overlay.clone(),
            overlay_width: pane.overlay_width,
            overlay_box_height: overlay_is_eyezoom
                .then(|| overlay_box_height(geometry.projector.1)),
        });
    }
    (
        ControlFile {
            visible: true,
            capture: Some(capture_output.to_string()),
            capture_size: Some([geometry.capture.0, geometry.capture.1]),
            panes,
        },
        warnings,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProjectorPane;

    fn pane(json: &str) -> ProjectorPane {
        serde_json::from_str(json).unwrap()
    }

    fn boat_eye() -> Vec<ProjectorPane> {
        vec![
            pane(r#"{"name": "game", "src": "band", "dst": "center", "cursor": true}"#),
            pane(
                r#"{"name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "eyezoom"}"#,
            ),
        ]
    }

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

    #[test]
    fn boat_eye_on_the_virtual_output() {
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (control, warnings) = control("boat-eye", &boat_eye(), &geometry, "HEADLESS-1");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(control.visible);
        assert_eq!(control.capture.as_deref(), Some("HEADLESS-1"));
        assert_eq!(control.capture_size, Some([384, 16384]));
        assert_eq!(control.panes.len(), 2);
        assert_eq!(
            control.panes[0],
            ControlPane {
                name: "game".into(),
                src: [0, 7652, 384, 1080],
                dst: [768, 0],
                scale: Some([1, 1]),
                size: None,
                cursor: true,
                overlay: None,
                overlay_width: None,
                overlay_box_height: None,
            }
        );
        assert_eq!(
            control.panes[1],
            ControlPane {
                name: "eye".into(),
                src: [162, 7922, 60, 540],
                dst: [48, 0],
                scale: Some([12, 2]),
                size: None,
                cursor: false,
                overlay: Some("eyezoom".into()),
                overlay_width: None,
                overlay_box_height: Some(50),
            }
        );
    }

    #[test]
    fn a_small_window_on_a_monitor_is_shown_whole() {
        // 350x750 centred on a 1920x1080 monitor.
        let layout = vec![pane(r#"{"src": "band", "dst": "center"}"#)];
        let geometry = geometry((350, 750), (1920, 1080), (785, 165), (1920, 1080));
        let (control, warnings) = control("tall", &layout, &geometry, "DP-9");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(control.panes[0].src, [785, 165, 350, 750]);
        assert_eq!(control.panes[0].dst, [785, 165]);
        assert_eq!(control.panes[0].scale, Some([1, 1]));
    }

    #[test]
    fn the_band_follows_the_projector_height() {
        // A 2560x1440 projector shows a taller band of the 384x16384 window.
        let layout = vec![pane(r#"{"src": "band", "dst": "center"}"#)];
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (2560, 1440));
        let (control, warnings) = control("boat-eye", &layout, &geometry, "HEADLESS-1");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(control.panes[0].src, [0, 7472, 384, 1440]);
        assert_eq!(control.panes[0].dst, [1088, 0]);
    }

    #[test]
    fn the_monitor_band_of_a_tall_window_is_the_visible_part() {
        // Boat Eye without a virtual output: the window is 7652 px above and
        // below the monitor's 1080-row band.
        let geometry = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let (control, warnings) = control("boat-eye", &boat_eye(), &geometry, "DP-9");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(control.panes[0].src, [768, 0, 384, 1080]);
        assert_eq!(control.panes[0].dst, [768, 0]);
        assert_eq!(control.panes[1].src, [930, 270, 60, 540]);
        assert_eq!(control.panes[1].dst, [48, 0]);
    }

    #[test]
    fn panes_outside_the_capture_output_are_skipped() {
        let layout = vec![
            pane(r#"{"name": "e", "src": [0, 0, 384, 100], "dst": [0, 0]}"#),
            pane(r#"{"name": "band", "src": "band", "dst": "center"}"#),
        ];
        let geometry = geometry((384, 16384), (1920, 1080), (768, -7652), (1920, 1080));
        let (control, warnings) = control("boat-eye", &layout, &geometry, "DP-9");
        assert_eq!(control.panes.len(), 1, "{warnings:?}");
        assert_eq!(control.panes[0].name, "band");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("\"e\"") && w.contains("skipped")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_window_wider_than_the_monitor_is_clipped_and_stays_aligned() {
        // 3000x1080 on a 1920x1080 monitor: 540 px are cut off on both sides.
        let layout = vec![pane(r#"{"src": [0, 0, 3000, 1080], "dst": "center"}"#)];
        let geometry = geometry((3000, 1080), (1920, 1080), (-540, 0), (1920, 1080));
        let (control, warnings) = control("wide", &layout, &geometry, "DP-9");
        assert_eq!(control.panes[0].src, [0, 0, 1920, 1080]);
        // Centred: (1920 - 3000) / 2 = -540, shifted by the clipped 540 px.
        assert_eq!(control.panes[0].dst, [0, 0]);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("clipped to the capture")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_pane_past_the_projector_window_is_reported() {
        let layout = vec![pane(r#"{"src": [0, 7652, 384, 1080], "dst": [1900, 0]}"#)];
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (control, warnings) = control("boat-eye", &layout, &geometry, "HEADLESS-1");
        assert_eq!(control.panes[0].dst, [1900, 0]);
        assert!(
            warnings.iter().any(|w| w.contains("past the 1920x1080")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_centred_source_is_centred_in_the_window() {
        let layout = vec![pane(
            r#"{"name": "eye", "src": {"center": [30, 1300]}, "dst": [0, 0], "scale": [1, 1]}"#,
        )];
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (control, _) = control("boat-eye", &layout, &geometry, "HEADLESS-1");
        // The test dst is taller than the projector; only the centred source
        // mapping is under test here.
        assert_eq!(control.panes[0].src, [177, 7542, 30, 1300]);
        assert_eq!(control.panes[0].dst, [0, 0]);
        assert_eq!(control.panes[0].scale, Some([1, 1]));
        assert_eq!(control.panes[0].size, None);
    }

    #[test]
    fn eyezoom_derives_position_and_size_from_the_projector() {
        let layout = vec![pane(
            r#"{"name": "eye", "src": {"center": [30, 1300]}, "dst": "eyezoom", "overlay": "eyezoom", "overlayWidth": 6}"#,
        )];
        let full_hd = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (out, warnings) = control("boat-eye", &layout, &full_hd, "HEADLESS-1");
        assert!(warnings.is_empty(), "{warnings:?}");
        let eye = &out.panes[0];
        assert_eq!(eye.src, [177, 7542, 30, 1300]);
        assert_eq!(eye.dst, [76, 135]);
        assert_eq!(eye.size, Some([616, 810]));
        assert_eq!(eye.scale, None);
        assert_eq!(eye.overlay.as_deref(), Some("eyezoom"));
        assert_eq!(eye.overlay_width, Some(6));

        // 2560x1440: viewportX 1088, marginX 108, marginY 180.
        let qhd = geometry((384, 16384), (384, 16384), (0, 0), (2560, 1440));
        let (out, warnings) = control("boat-eye", &layout, &qhd, "HEADLESS-1");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(out.panes[0].dst, [108, 180]);
        assert_eq!(out.panes[0].size, Some([872, 1080]));
    }

    #[test]
    fn an_explicit_size_is_passed_through() {
        let layout = vec![pane(
            r#"{"name": "eye", "src": [177, 7542, 30, 1300], "dst": [100, 200], "size": [600, 800]}"#,
        )];
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (control, warnings) = control("boat-eye", &layout, &geometry, "HEADLESS-1");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(control.panes[0].dst, [100, 200]);
        assert_eq!(control.panes[0].size, Some([600, 800]));
        assert_eq!(control.panes[0].scale, None);
    }

    #[test]
    fn the_hidden_state_serializes_without_capture() {
        let json = ControlFile::hidden().to_json();
        assert_eq!(json, r#"{"visible":false,"panes":[]}"#);
    }

    #[test]
    fn the_control_file_round_trips_into_the_viewer_schema() {
        // Field names must match what the viewer parses (`cursor` omitted when
        // false, `overlay` omitted when unset).
        let layout = boat_eye();
        let geometry = geometry((384, 16384), (384, 16384), (0, 0), (1920, 1080));
        let (control, _) = control("boat-eye", &layout, &geometry, "HEADLESS-1");
        let json = control.to_json();
        assert!(!json.contains("\"cursor\":false"), "{json}");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["captureSize"], serde_json::json!([384, 16384]));
        assert_eq!(value["panes"][1]["scale"], serde_json::json!([12, 2]));
    }
}
