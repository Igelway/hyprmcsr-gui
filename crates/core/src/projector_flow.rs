//! Token-flow projector layout engine (issue #153).
//!
//! The engine is the single source of projector geometry for the token flow
//! model: normalized shared screen guides, ordered rows of widget/gap tokens,
//! dynamic 2x3 fields for above/below layouts, a global fit factor with
//! `MIN_SLOT_SCALE` fallback, and position-locked tokens as fixed obstacles
//! with a monotone row-band obstacle sweep.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::config::{ModeProjector, ProjectorLayout};
use crate::projector::{PlacedPane, Rect, WidgetSpec};

pub const REF_W: f64 = 1920.0;
pub const REF_H: f64 = 1080.0;
pub const GAP_LOGICAL: f64 = 24.0;
pub const MIN_SLOT_SCALE: f64 = 0.5;
pub const NARROW_TOKEN_WIDTH: f64 = 140.0;
pub const MIN_FLOW_TOKEN_OUTPUT_PX: f64 = 16.0;

/// Logical 1080p widget base sizes.
pub const WIDGET_BASE: [(&str, (f64, f64)); 9] = [
    ("cCounter", (376.0, 56.0)),
    ("eCounter", (184.0, 56.0)),
    ("coords", (566.0, 26.0)),
    ("chunkCoords", (256.0, 28.0)),
    ("blockCoords", (289.0, 27.0)),
    ("facing", (684.0, 26.0)),
    ("pie", (319.0, 338.0)),
    ("piePercent", (88.0, 248.0)),
    ("eyeZoom", (616.0, 810.0)),
];

pub fn widget_base(widget: &str) -> Option<(f64, f64)> {
    WIDGET_BASE
        .iter()
        .find(|(name, _)| *name == widget)
        .map(|(_, size)| *size)
}

/// The normalized screen guides: screen fractions of the output width/height.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectorFlow {
    /// Left guide x as a fraction of the output width (`77/1920`).
    pub left_x: f64,
    /// Right guide x as a fraction of the output width (`1321/1920`).
    pub right_x: f64,
    /// Horizontal centre guide y as a fraction of the output height (`540/1080`).
    pub center_y: f64,
    /// Ordered rows per zone. LeftRight zones: `left-top`, `left-middle`,
    /// `left-bottom`, `right-top`, `right-middle`, `right-bottom`; AboveBelow
    /// zones: `top-left`, `top-center`, `top-right`, `bottom-left`,
    /// `bottom-center`, `bottom-right`. Legacy `left`/`right` flows migrate to
    /// the side zones on layout.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub zones: BTreeMap<String, Vec<Vec<FlowToken>>>,
}

impl Default for ProjectorFlow {
    fn default() -> Self {
        Self {
            left_x: 77.0 / REF_W,
            right_x: 1321.0 / REF_W,
            center_y: 540.0 / REF_H,
            zones: BTreeMap::new(),
        }
    }
}

impl ProjectorFlow {
    pub fn is_empty(&self) -> bool {
        self.zones
            .values()
            .all(|rows| rows.iter().all(|row| row.is_empty()))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlowTokenKind {
    #[default]
    Widget,
    Gap,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowLocks {
    pub position: bool,
    pub size: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowLockRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowLockOutput {
    pub w: u32,
    pub h: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rect: Option<FlowLockRect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_frac_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_x_logical: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowSize {
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowToken {
    #[serde(default)]
    pub kind: FlowTokenKind,
    pub widget: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    #[serde(default)]
    pub locks: FlowLocks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_rect: Option<FlowLockRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_output: Option<FlowLockOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<FlowSize>,
}

impl FlowToken {
    pub fn widget(widget: &str) -> Self {
        Self {
            kind: FlowTokenKind::Widget,
            widget: widget.to_string(),
            uid: Some(widget.to_string()),
            locks: FlowLocks::default(),
            lock_rect: None,
            lock_output: None,
            size: None,
        }
    }

    pub fn gap(widget: &str) -> Self {
        Self {
            kind: FlowTokenKind::Gap,
            widget: widget.to_string(),
            uid: None,
            locks: FlowLocks::default(),
            lock_rect: None,
            lock_output: None,
            size: None,
        }
    }
}

/// Resolved screen-pixel guides for one output size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedGuides {
    pub left_x: i64,
    pub right_x: i64,
    pub center_y: i64,
}

/// Resolve the normalized guide fractions to output pixels.
pub fn resolve_guides(flow: &ProjectorFlow, screen_w: u32, screen_h: u32) -> ResolvedGuides {
    ResolvedGuides {
        left_x: (flow.left_x * screen_w as f64).round() as i64,
        right_x: (flow.right_x * screen_w as f64).round() as i64,
        center_y: (flow.center_y * screen_h as f64).round() as i64,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowOrientation {
    LeftRight,
    AboveBelow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl FlowRect {
    pub fn to_array(self) -> [i64; 4] {
        [self.x, self.y, self.w, self.h]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowClearances {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowMetrics {
    pub output_w: u32,
    pub output_h: u32,
    pub scale: f64,
    pub gap_px: f64,
    pub factor: f64,
    pub k: u32,
    pub orientation: FlowOrientation,
    /// True when LeftRight is using the shared guide columns.
    pub guided: bool,
    pub guides: ResolvedGuides,
    pub game: Option<FlowRect>,
    pub clearances: FlowClearances,
    pub zones: BTreeMap<String, FlowRect>,
    pub fields: BTreeMap<String, FlowRect>,
    pub side_score: f64,
    pub field_score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowConflictKind {
    Bounds,
    Overlap,
    Obstacle,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowConflict {
    pub kind: FlowConflictKind,
    pub zone: String,
    pub widget: String,
    pub uid: Option<String>,
    pub rect: FlowRect,
    pub other_widget: Option<String>,
    pub other_uid: Option<String>,
    pub other_zone: Option<String>,
    pub overlaps_game: bool,
    pub out_of_screen: bool,
    pub unplaced: bool,
    pub reasons: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowPlacement {
    pub zone: String,
    pub widget: String,
    pub uid: Option<String>,
    pub kind: FlowTokenKind,
    pub rect: FlowRect,
    pub locks: FlowLocks,
    pub fixed: bool,
    pub position_locked: bool,
    pub unplaced: bool,
    pub row_index: usize,
    pub col_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowDropped {
    pub zone: String,
    pub widget: String,
    pub kind: FlowTokenKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlowDropSide {
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlowDropTarget {
    NewRow {
        zone: String,
        row_index: usize,
    },
    Dock {
        zone: String,
        target_uid: String,
        side: FlowDropSide,
    },
    Gap {
        zone: String,
        target_uid: String,
    },
    Swap {
        target_uid: String,
    },
    NoOp,
    Blocked {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowLayout {
    pub metrics: FlowMetrics,
    pub factor: f64,
    pub k: u32,
    pub rects_by_uid: BTreeMap<String, FlowRect>,
    pub rects: BTreeMap<String, FlowRect>,
    /// Natural logical (1080p-baseline) size per widget, derived from the
    /// current effective GUI scale and widget overrides.
    pub natural_sizes: BTreeMap<String, FlowSize>,
    pub placements: Vec<FlowPlacement>,
    pub conflicts: Vec<FlowConflict>,
    pub dropped: Vec<FlowDropped>,
    pub warnings: Vec<String>,
}

/// Result of capturing a position lock from the current layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LockCapture {
    pub lock_rect: FlowLockRect,
    pub lock_output: FlowLockOutput,
}

pub const SIDE_ZONE_KEYS: [&str; 6] = [
    "left-top",
    "left-middle",
    "left-bottom",
    "right-top",
    "right-middle",
    "right-bottom",
];
pub const LEGACY_SIDE_ZONE_KEYS: [&str; 2] = ["left", "right"];
pub const FIELD_ZONE_KEYS: [&str; 6] = [
    "top-left",
    "top-center",
    "top-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
];
pub const ALL_ZONE_KEYS: [&str; 14] = [
    "left-top",
    "left-middle",
    "left-bottom",
    "right-top",
    "right-middle",
    "right-bottom",
    "top-left",
    "top-center",
    "top-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
    "left",
    "right",
];

pub fn is_side_zone(zone: &str) -> bool {
    SIDE_ZONE_KEYS.contains(&zone) || LEGACY_SIDE_ZONE_KEYS.contains(&zone)
}

fn side_zone_side(zone: &str) -> Option<&'static str> {
    match zone {
        "left-top" | "left-middle" | "left-bottom" | "left" => Some("left"),
        "right-top" | "right-middle" | "right-bottom" | "right" => Some("right"),
        _ => None,
    }
}

fn is_new_side_zone(zone: &str) -> bool {
    SIDE_ZONE_KEYS.contains(&zone)
}

/// Fixed side slot for a standard widget in LeftRight layouts.
pub fn auto_side_zone(widget: &str) -> Option<&'static str> {
    match widget {
        "eyeZoom" => Some("left-middle"),
        "cCounter" => Some("right-top"),
        "eCounter" | "coords" | "chunkCoords" | "blockCoords" | "facing" | "pie" | "piePercent" => {
            Some("right-middle")
        }
        _ => None,
    }
}

fn row_auto_side_zone<'a>(widgets: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    widgets.into_iter().find_map(auto_side_zone)
}

fn legacy_row_side_zone(widgets: &[&str], side: &str, row_index: usize) -> &'static str {
    if let Some(zone) = row_auto_side_zone(widgets.iter().copied()) {
        if side_zone_side(zone) == Some(side) {
            return zone;
        }
    }
    let targets: &[&'static str] = if side == "left" {
        &["left-top", "left-middle", "left-bottom"]
    } else {
        &["right-top", "right-middle", "right-bottom"]
    };
    targets[row_index.min(targets.len().saturating_sub(1))]
}

fn field_fallback_side_zone(field: &str) -> &'static str {
    match field {
        "top-left" => "left-top",
        "bottom-left" => "left-bottom",
        "top-center" => "right-top",
        "top-right" => "right-middle",
        "bottom-center" | "bottom-right" => "right-bottom",
        _ => "right-bottom",
    }
}

/// Orientation and free-space scores for one monitor, reserved game rect and
/// layout preference. Shared by the layout engine and [`auto_flow`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowOrientationMetrics {
    pub orientation: FlowOrientation,
    pub clearances: FlowClearances,
    pub side_score: f64,
    pub field_score: f64,
}

/// Resolve the automatic/forced orientation using the same side/field free
/// space scores as the layout engine.
pub fn flow_orientation(
    monitor: (u32, u32),
    game: Option<Rect>,
    layout: ProjectorLayout,
) -> FlowOrientationMetrics {
    let sw = monitor.0 as f64;
    let sh = monitor.1 as f64;
    let scale = sh / REF_H;
    let game = game.map(|rect| FRect {
        x: rect.x() as f64,
        y: rect.y() as f64,
        w: rect.w() as f64,
        h: rect.h() as f64,
    });
    let (clearances, side_score, field_score, orientation) =
        orientation_metrics(sw, sh, scale, game, layout);
    FlowOrientationMetrics {
        orientation,
        clearances,
        side_score,
        field_score,
    }
}

fn orientation_metrics(
    sw: f64,
    sh: f64,
    scale: f64,
    game: Option<FRect>,
    layout: ProjectorLayout,
) -> (FlowClearances, f64, f64, FlowOrientation) {
    let gap = GAP_LOGICAL * scale;
    let clearances = if let Some(game) = game {
        FlowClearances {
            left: game.x.max(0.0),
            right: (sw - (game.x + game.w)).max(0.0),
            top: game.y.max(0.0),
            bottom: (sh - (game.y + game.h)).max(0.0),
        }
    } else {
        FlowClearances {
            left: sw,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    };
    let usable_h = (sh - 2.0 * gap).max(0.0);
    let side_w = (clearances.left - 2.0 * gap).max(0.0) + (clearances.right - 2.0 * gap).max(0.0);
    let side_score = side_w * usable_h;
    let field_w = 3.0 * ((sw / 3.0).floor() - 2.0 * gap).max(0.0);
    let band_h = (clearances.top - 2.0 * gap).max(0.0) + (clearances.bottom - 2.0 * gap).max(0.0);
    let field_score = band_h * field_w;
    let automatic = if side_score >= field_score {
        FlowOrientation::LeftRight
    } else {
        FlowOrientation::AboveBelow
    };
    let orientation = match layout {
        ProjectorLayout::Auto => automatic,
        ProjectorLayout::LeftRight => FlowOrientation::LeftRight,
        ProjectorLayout::AboveBelow => FlowOrientation::AboveBelow,
    };
    (clearances, side_score, field_score, orientation)
}

fn is_standard_flow_widget(widget: &str) -> bool {
    matches!(
        widget,
        "eyeZoom"
            | "cCounter"
            | "eCounter"
            | "coords"
            | "chunkCoords"
            | "blockCoords"
            | "facing"
            | "pie"
            | "piePercent"
    )
}

fn above_below_extra_zone(
    zones: &BTreeMap<String, Vec<Vec<FlowToken>>>,
    extra: &str,
) -> &'static str {
    if extra == "eyeZoom" {
        let eye_zone = FIELD_ZONE_KEYS
            .iter()
            .find(|key| !zones.contains_key(**key))
            .copied();
        if let Some(zone) = eye_zone {
            return zone;
        }
    }
    let mut target = FIELD_ZONE_KEYS[0];
    let mut best_rows = usize::MAX;
    for key in FIELD_ZONE_KEYS {
        let rows = zones.get(key).map_or(0, Vec::len);
        if rows < best_rows {
            best_rows = rows;
            target = key;
        }
    }
    target
}

fn side_extra_zone(zones: &BTreeMap<String, Vec<Vec<FlowToken>>>, extra: &str) -> &'static str {
    if extra == "eyeZoom" && !zones.contains_key("left-middle") {
        return "left-middle";
    }
    if let Some(zone) = SIDE_ZONE_KEYS.iter().find(|key| !zones.contains_key(**key)) {
        return zone;
    }
    let mut target = SIDE_ZONE_KEYS[0];
    let mut best_rows = usize::MAX;
    for key in SIDE_ZONE_KEYS {
        let rows = zones.get(key).map_or(0, Vec::len);
        if rows < best_rows {
            best_rows = rows;
            target = key;
        }
    }
    target
}

/// The flow a mode actually renders with: the stored flow when present, the
/// generated automatic flow when it is not, or `None` for manual mode (which
/// uses the legacy anchored placement path). Runtime and GUI preview both call
/// this so an unsaved mode cannot lay out differently on screen.
pub fn effective_flow(
    setup: &ModeProjector,
    monitor: (u32, u32),
    game: Option<Rect>,
    layout: ProjectorLayout,
) -> Option<ProjectorFlow> {
    if setup.manual_mode() {
        return None;
    }
    if let Some(flow) = setup.flow.as_ref().filter(|flow| !flow.is_empty()) {
        return Some(flow.clone());
    }
    let flow = auto_flow(&setup.widget_names(), monitor, game, layout);
    (!flow.is_empty()).then_some(flow)
}

/// Build the automatic token flow for the selected widgets, monitor, reserved
/// game rect and layout preference. Uses the same orientation scores as the
/// layout engine and the default shared guides.
pub fn auto_flow(
    widget_names: &[String],
    monitor: (u32, u32),
    game: Option<Rect>,
    layout: ProjectorLayout,
) -> ProjectorFlow {
    let orientation = flow_orientation(monitor, game, layout).orientation;
    let mut selected: Vec<String> = Vec::new();
    for name in widget_names {
        let name = name.trim();
        if name.is_empty() || name == "game" || selected.iter().any(|known| known == name) {
            continue;
        }
        selected.push(name.to_string());
    }
    let mut flow = ProjectorFlow::default();
    if selected.is_empty() {
        return flow;
    }
    let has = |name: &str| selected.iter().any(|selected| selected == name);
    let mut zones: BTreeMap<String, Vec<Vec<FlowToken>>> = BTreeMap::new();
    match orientation {
        FlowOrientation::LeftRight => {
            let push_row = |zones: &mut BTreeMap<String, Vec<Vec<FlowToken>>>,
                            zone: &str,
                            tokens: Vec<FlowToken>| {
                zones.entry(zone.to_string()).or_default().push(tokens);
            };
            if has("eyeZoom") {
                push_row(
                    &mut zones,
                    "left-middle",
                    vec![FlowToken::widget("eyeZoom")],
                );
            }
            if has("cCounter") {
                push_row(&mut zones, "right-top", vec![FlowToken::widget("cCounter")]);
            }
            for name in ["eCounter", "coords", "chunkCoords", "blockCoords", "facing"] {
                if has(name) {
                    push_row(&mut zones, "right-middle", vec![FlowToken::widget(name)]);
                }
            }
            match (has("pie"), has("piePercent")) {
                (true, true) => push_row(
                    &mut zones,
                    "right-middle",
                    vec![FlowToken::widget("pie"), FlowToken::widget("piePercent")],
                ),
                (true, false) => {
                    push_row(&mut zones, "right-middle", vec![FlowToken::widget("pie")])
                }
                (false, true) => push_row(
                    &mut zones,
                    "right-middle",
                    vec![FlowToken::widget("piePercent")],
                ),
                (false, false) => {}
            }
            for name in &selected {
                if !is_standard_flow_widget(name) {
                    let target = side_extra_zone(&zones, name);
                    push_row(&mut zones, target, vec![FlowToken::widget(name)]);
                }
            }
        }
        FlowOrientation::AboveBelow => {
            let push_row = |zones: &mut BTreeMap<String, Vec<Vec<FlowToken>>>,
                            zone: &str,
                            tokens: Vec<FlowToken>| {
                zones.entry(zone.to_string()).or_default().push(tokens);
            };
            if has("cCounter") {
                push_row(&mut zones, "top-left", vec![FlowToken::widget("cCounter")]);
            }
            if has("eCounter") {
                push_row(
                    &mut zones,
                    "top-center",
                    vec![FlowToken::widget("eCounter")],
                );
            }
            for name in ["coords", "chunkCoords", "blockCoords", "facing"] {
                if has(name) {
                    push_row(&mut zones, "top-right", vec![FlowToken::widget(name)]);
                }
            }
            match (has("pie"), has("piePercent")) {
                (true, true) => push_row(
                    &mut zones,
                    "bottom-center",
                    vec![FlowToken::widget("pie"), FlowToken::widget("piePercent")],
                ),
                (true, false) => {
                    push_row(&mut zones, "bottom-center", vec![FlowToken::widget("pie")])
                }
                (false, true) => push_row(
                    &mut zones,
                    "bottom-center",
                    vec![FlowToken::widget("piePercent")],
                ),
                (false, false) => {}
            }
            let mut extras: Vec<String> = Vec::new();
            if has("eyeZoom") {
                extras.push("eyeZoom".to_string());
            }
            for name in &selected {
                if !is_standard_flow_widget(name) {
                    extras.push(name.clone());
                }
            }
            for extra in extras {
                let target = above_below_extra_zone(&zones, &extra);
                push_row(&mut zones, target, vec![FlowToken::widget(&extra)]);
            }
        }
    }
    flow.zones = zones;
    flow
}

/// Default shared Guide/row seed used by Boat Eye and Tall.
pub fn default_shared_flow() -> ProjectorFlow {
    let mut zones = BTreeMap::new();
    zones.insert(
        "left-middle".to_string(),
        vec![vec![FlowToken::widget("eyeZoom")]],
    );
    zones.insert(
        "right-top".to_string(),
        vec![vec![FlowToken::widget("cCounter")]],
    );
    zones.insert(
        "right-middle".to_string(),
        vec![
            vec![FlowToken::widget("eCounter")],
            vec![FlowToken::widget("coords")],
            vec![FlowToken::widget("pie"), FlowToken::widget("piePercent")],
        ],
    );
    ProjectorFlow {
        zones,
        ..ProjectorFlow::default()
    }
}

pub fn default_boat_flow() -> ProjectorFlow {
    default_shared_flow()
}

pub fn default_tall_flow() -> ProjectorFlow {
    default_shared_flow()
}

fn field_zones() -> BTreeMap<String, Vec<Vec<FlowToken>>> {
    let mut zones = BTreeMap::new();
    zones.insert(
        "top-left".to_string(),
        vec![vec![FlowToken::widget("cCounter")]],
    );
    zones.insert(
        "top-center".to_string(),
        vec![vec![FlowToken::widget("eCounter")]],
    );
    zones.insert(
        "top-right".to_string(),
        vec![vec![FlowToken::widget("coords")]],
    );
    zones.insert("bottom-left".to_string(), Vec::new());
    zones.insert(
        "bottom-center".to_string(),
        vec![vec![
            FlowToken::widget("pie"),
            FlowToken::widget("piePercent"),
        ]],
    );
    zones.insert("bottom-right".to_string(), Vec::new());
    zones
}

/// Default Wide field seed (1920x420 planar-fog band, 2x3 fields).
pub fn default_wide_flow() -> ProjectorFlow {
    ProjectorFlow {
        zones: field_zones(),
        ..ProjectorFlow::default()
    }
}

/// Default Overflow field seed.
pub fn default_overflow_flow() -> ProjectorFlow {
    ProjectorFlow {
        zones: field_zones(),
        ..ProjectorFlow::default()
    }
}

/// Validate flow data (guide bounds/clearances, positive lock rects, tokens).
pub fn validate_flow(flow: &ProjectorFlow) -> Result<(), String> {
    if !flow.left_x.is_finite() || !flow.right_x.is_finite() || !flow.center_y.is_finite() {
        return Err("guides must be finite numbers".to_string());
    }
    if flow.left_x < 0.0 || flow.left_x > 1.0 || flow.right_x < 0.0 || flow.right_x > 1.0 {
        return Err("guide x must be between 0 and 1".to_string());
    }
    if flow.center_y < 0.0 || flow.center_y > 1.0 {
        return Err("guide center_y must be between 0 and 1".to_string());
    }
    if flow.left_x >= flow.right_x {
        return Err("left guide must be left of the right guide".to_string());
    }
    let min_gap = GAP_LOGICAL / REF_W;
    if flow.left_x + min_gap > flow.right_x + 1e-12 {
        return Err(
            "left and right guides are too close (need at least 24 logical px)".to_string(),
        );
    }
    if flow.right_x >= 1.0 - min_gap {
        return Err("right guide leaves no positive right clearance".to_string());
    }
    let mut uids = BTreeMap::new();
    for (zone, rows) in &flow.zones {
        for (row_index, row) in rows.iter().enumerate() {
            for (col_index, token) in row.iter().enumerate() {
                let path = format!("zones.{zone}[{row_index}][{col_index}]");
                if token.widget.trim().is_empty() {
                    return Err(format!("{path}.widget must not be empty"));
                }
                if let Some(uid) = token.uid.as_deref().filter(|uid| !uid.is_empty()) {
                    if uids.insert(uid.to_string(), path.clone()).is_some() {
                        return Err(format!("{path}.uid {uid:?} is used twice"));
                    }
                }
                if let Some(size) = &token.size {
                    if !size.w.is_finite()
                        || !size.h.is_finite()
                        || size.w <= 0.0
                        || size.h <= 0.0
                        || size.w > 1_000_000.0
                        || size.h > 1_000_000.0
                    {
                        return Err(format!("{path}.size needs a positive finite size"));
                    }
                }
                if let Some(rect) = &token.lock_rect {
                    if !rect.x.is_finite()
                        || !rect.y.is_finite()
                        || !rect.w.is_finite()
                        || !rect.h.is_finite()
                    {
                        return Err(format!("{path}.lockRect must be finite"));
                    }
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        return Err(format!("{path}.lockRect needs a positive size"));
                    }
                }
                if let Some(output) = &token.lock_output {
                    if output.w == 0 || output.h == 0 {
                        return Err(format!("{path}.lockOutput needs a positive output size"));
                    }
                    if let Some(rect) = &output.rect {
                        if !rect.x.is_finite()
                            || !rect.y.is_finite()
                            || !rect.w.is_finite()
                            || !rect.h.is_finite()
                            || rect.w <= 0.0
                            || rect.h <= 0.0
                        {
                            return Err(format!("{path}.lockOutput.rect is invalid"));
                        }
                    }
                    for value in [output.anchor_frac_x, output.offset_x_logical]
                        .into_iter()
                        .flatten()
                    {
                        if !value.is_finite() {
                            return Err(format!("{path}.lockOutput must be finite"));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Assign deterministic, unique uids to tokens that lack one, preserving every
/// existing non-empty uid. Missing uids use the widget name as base (`-2`, `-3`
/// suffixes on collision), including gap tokens.
pub fn ensure_flow_uids(flow: &mut ProjectorFlow) {
    let mut used: BTreeSet<String> = flow
        .zones
        .values()
        .flat_map(|rows| rows.iter())
        .flat_map(|row| row.iter())
        .filter_map(|token| {
            token
                .uid
                .as_deref()
                .filter(|uid| !uid.is_empty())
                .map(str::to_string)
        })
        .collect();
    for rows in flow.zones.values_mut() {
        for row in rows {
            for token in row {
                if token.uid.as_deref().is_some_and(|uid| !uid.is_empty()) {
                    continue;
                }
                let widget = token.widget.trim();
                let base = if widget.is_empty() { "token" } else { widget };
                let mut candidate = base.to_string();
                let mut index = 2u32;
                while used.contains(&candidate) {
                    candidate = format!("{base}-{index}");
                    index += 1;
                }
                token.uid = Some(candidate.clone());
                used.insert(candidate);
            }
        }
    }
}

/// Locate a token by uid as `(zone, row_index, col_index)`.
pub fn flow_token_location(flow: &ProjectorFlow, uid: &str) -> Option<(String, usize, usize)> {
    if uid.is_empty() {
        return None;
    }
    flow.zones.iter().find_map(|(zone, rows)| {
        rows.iter().enumerate().find_map(|(row_index, row)| {
            row.iter().enumerate().find_map(|(col_index, token)| {
                (token.uid.as_deref() == Some(uid)).then(|| (zone.clone(), row_index, col_index))
            })
        })
    })
}

fn flow_rect_contains(rect: FlowRect, pointer: (f64, f64)) -> bool {
    pointer.0 >= rect.x as f64
        && pointer.0 <= (rect.x + rect.w) as f64
        && pointer.1 >= rect.y as f64
        && pointer.1 <= (rect.y + rect.h) as f64
}

fn flow_rect_contains_padded(rect: FlowRect, pointer: (f64, f64), pad: f64) -> bool {
    pointer.0 >= rect.x as f64 - pad
        && pointer.0 <= (rect.x + rect.w) as f64 + pad
        && pointer.1 >= rect.y as f64 - pad
        && pointer.1 <= (rect.y + rect.h) as f64 + pad
}

fn flow_rect_center_distance(rect: FlowRect, pointer: (f64, f64)) -> f64 {
    let center_x = rect.x as f64 + rect.w as f64 / 2.0;
    let center_y = rect.y as f64 + rect.h as f64 / 2.0;
    let dx = pointer.0 - center_x;
    let dy = pointer.1 - center_y;
    dx * dx + dy * dy
}

fn flow_placement_matches_location(
    flow: &ProjectorFlow,
    placement: &FlowPlacement,
    zone: &str,
    row: usize,
    col: usize,
    uid: &str,
) -> bool {
    if placement.uid.as_deref() == Some(uid) {
        return true;
    }
    matches!(
        flow_placement_location(flow, placement),
        Some((placement_zone, placement_row, placement_col, _))
            if placement_zone == zone && placement_row == row && placement_col == col
    )
}

fn flow_dock_zone_bounds(layout: &FlowLayout, zone: &str) -> Option<FRect> {
    if layout.metrics.guided && is_side_zone(zone) {
        let gap = layout.metrics.gap_px.max(0.0);
        let screen_w = layout.metrics.output_w as f64;
        let screen_h = layout.metrics.output_h as f64;
        let height = (screen_h - 2.0 * gap).max(0.0);
        if side_zone_side(zone) == Some("left") {
            let x = layout.metrics.guides.left_x as f64;
            let bound = layout
                .metrics
                .game
                .map(|game| game.x as f64)
                .unwrap_or(screen_w);
            return Some(FRect {
                x,
                y: gap,
                w: (bound - x - gap).max(0.0),
                h: height,
            });
        }
        let x = layout.metrics.guides.right_x as f64;
        return Some(FRect {
            x,
            y: gap,
            w: (screen_w - x - gap).max(0.0),
            h: height,
        });
    }
    if let Some(side) = side_zone_side(zone).filter(|_| is_new_side_zone(zone)) {
        let mut rect: Option<FRect> = None;
        for key in SIDE_ZONE_KEYS {
            if side_zone_side(key) != Some(side) {
                continue;
            }
            let Some(zone_rect) = layout.metrics.zones.get(key) else {
                continue;
            };
            let current = FRect::from_flow(*zone_rect);
            rect = Some(match rect {
                None => current,
                Some(existing) => {
                    let x = existing.x.min(current.x);
                    let y = existing.y.min(current.y);
                    let right = existing.right().max(current.right());
                    let bottom = existing.bottom().max(current.bottom());
                    FRect {
                        x,
                        y,
                        w: right - x,
                        h: bottom - y,
                    }
                }
            });
        }
        if rect.is_some() {
            return rect;
        }
    }
    let base = layout.metrics.zones.get(zone)?;
    Some(FRect::from_flow(*base))
}

fn flow_dragged_size(
    flow: &ProjectorFlow,
    layout: &FlowLayout,
    dragged_uid: &str,
    dragged_loc: &(String, usize, usize),
    dragged_token: &FlowToken,
) -> (f64, f64) {
    if let Some(placement) = layout.placements.iter().find(|placement| {
        !placement.unplaced
            && flow_placement_matches_location(
                flow,
                placement,
                &dragged_loc.0,
                dragged_loc.1,
                dragged_loc.2,
                dragged_uid,
            )
    }) {
        return (
            placement.rect.w.max(0) as f64,
            placement.rect.h.max(0) as f64,
        );
    }
    let scale = layout.metrics.scale;
    layout
        .natural_sizes
        .get(&dragged_token.widget)
        .map(|size| (size.w, size.h))
        .or_else(|| widget_base(&dragged_token.widget))
        .map(|(w, h)| ((w * scale).round().max(1.0), (h * scale).round().max(1.0)))
        .unwrap_or((100.0 * scale, 50.0 * scale))
}

fn other_drop_side(side: FlowDropSide) -> FlowDropSide {
    match side {
        FlowDropSide::Before => FlowDropSide::After,
        FlowDropSide::After => FlowDropSide::Before,
    }
}

#[allow(clippy::too_many_arguments)]
fn locked_side_dock_fits(
    flow: &ProjectorFlow,
    layout: &FlowLayout,
    dragged_uid: &str,
    dragged_loc: &(String, usize, usize),
    dragged_token: &FlowToken,
    target_placement: &FlowPlacement,
    target_token: &FlowToken,
    side: FlowDropSide,
) -> bool {
    let (width, height) = flow_dragged_size(flow, layout, dragged_uid, dragged_loc, dragged_token);
    let target_rect = FRect::from_flow(target_placement.rect);
    let gap = layout.metrics.gap_px.max(0.0);
    let x = match side {
        FlowDropSide::Before => target_rect.x - gap - width,
        FlowDropSide::After => target_rect.right() + gap,
    };
    let y = target_rect.y + ((target_rect.h - height) / 2.0).trunc();
    let predicted = FRect {
        x,
        y,
        w: width,
        h: height,
    };
    let Some(zone_bounds) = flow_dock_zone_bounds(layout, &target_placement.zone) else {
        return false;
    };
    const EPS: f64 = 0.5;
    if predicted.x < -EPS
        || predicted.y < -EPS
        || predicted.right() > layout.metrics.output_w as f64 + EPS
        || predicted.bottom() > layout.metrics.output_h as f64 + EPS
    {
        return false;
    }
    if predicted.x < zone_bounds.x - EPS
        || predicted.y < zone_bounds.y - EPS
        || predicted.right() > zone_bounds.right() + EPS
        || predicted.bottom() > zone_bounds.bottom() + EPS
    {
        return false;
    }
    if let Some(game) = layout.metrics.game {
        if intersects(predicted, FRect::from_flow(game)) {
            return false;
        }
    }
    if let Some(lock_rect) = resolve_lock_rect(
        target_token,
        layout.metrics.output_w as f64,
        layout.metrics.output_h as f64,
        layout.metrics.scale,
    ) {
        if intersects(predicted, lock_rect) {
            return false;
        }
    }
    if intersects(predicted, target_rect) {
        return false;
    }
    for placement in &layout.placements {
        if placement.unplaced {
            continue;
        }
        if flow_placement_matches_location(
            flow,
            placement,
            &dragged_loc.0,
            dragged_loc.1,
            dragged_loc.2,
            dragged_uid,
        ) {
            continue;
        }
        if intersects(predicted, FRect::from_flow(placement.rect)) {
            return false;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn resolve_dock_with_locked_target(
    flow: &ProjectorFlow,
    layout: &FlowLayout,
    dragged_uid: &str,
    dragged_loc: &(String, usize, usize),
    dragged_token: &FlowToken,
    target_placement: &FlowPlacement,
    target_token: &FlowToken,
    target_uid: String,
    preferred_side: FlowDropSide,
) -> FlowDropTarget {
    let locked = target_token.kind == FlowTokenKind::Widget
        && ((target_token.locks.position
            && (target_token.lock_rect.is_some()
                || target_placement.fixed
                || target_placement.position_locked))
            || target_placement.fixed
            || target_placement.position_locked);
    if !locked {
        return FlowDropTarget::Dock {
            zone: target_placement.zone.clone(),
            target_uid,
            side: preferred_side,
        };
    }
    for side in [preferred_side, other_drop_side(preferred_side)] {
        if locked_side_dock_fits(
            flow,
            layout,
            dragged_uid,
            dragged_loc,
            dragged_token,
            target_placement,
            target_token,
            side,
        ) {
            return FlowDropTarget::Dock {
                zone: target_placement.zone.clone(),
                target_uid: target_uid.clone(),
                side,
            };
        }
    }
    FlowDropTarget::Blocked {
        reason: "Position is locked – no valid side beside the obstacle.".to_string(),
    }
}

fn resolve_token_ref(flow: &ProjectorFlow, id: &str) -> Option<(String, usize, usize)> {
    if let Some(location) = flow_token_location(flow, id) {
        return Some(location);
    }
    let mut parts = id.splitn(4, ':');
    let zone = parts.next()?;
    let row: usize = parts.next()?.parse().ok()?;
    let col: usize = parts.next()?.parse().ok()?;
    let widget = parts.next()?;
    let token = flow.zones.get(zone)?.get(row)?.get(col)?;
    if token.widget == widget {
        Some((zone.to_string(), row, col))
    } else {
        None
    }
}

fn flow_placement_location<'a>(
    flow: &'a ProjectorFlow,
    placement: &FlowPlacement,
) -> Option<(String, usize, usize, &'a FlowToken)> {
    if let Some(uid) = placement.uid.as_deref().filter(|uid| !uid.is_empty()) {
        if let Some((zone, row, col)) = flow_token_location(flow, uid) {
            let token = &flow.zones[&zone][row][col];
            return Some((zone, row, col, token));
        }
    }
    if let Some(rows) = flow.zones.get(&placement.zone) {
        if let Some(token) = rows
            .get(placement.row_index)
            .and_then(|row| row.get(placement.col_index))
            .filter(|token| token.widget == placement.widget)
        {
            return Some((
                placement.zone.clone(),
                placement.row_index,
                placement.col_index,
                token,
            ));
        }
        for (row_index, row) in rows.iter().enumerate() {
            for (col_index, token) in row.iter().enumerate() {
                if token.widget == placement.widget
                    && (placement.uid.is_none() || token.uid == placement.uid)
                {
                    return Some((placement.zone.clone(), row_index, col_index, token));
                }
            }
        }
    }
    if placement.uid.is_none() {
        for (zone, rows) in &flow.zones {
            for (row_index, row) in rows.iter().enumerate() {
                for (col_index, token) in row.iter().enumerate() {
                    if token.widget == placement.widget
                        && row_index == placement.row_index
                        && col_index == placement.col_index
                    {
                        return Some((zone.clone(), row_index, col_index, token));
                    }
                }
            }
        }
    }
    None
}

fn flow_placement_target_id(flow: &ProjectorFlow, placement: &FlowPlacement) -> Option<String> {
    let (zone, row, col, token) = flow_placement_location(flow, placement)?;
    if let Some(uid) = token.uid.as_deref().filter(|uid| !uid.is_empty()) {
        return Some(uid.to_string());
    }
    Some(format!("{zone}:{row}:{col}:{}", token.widget))
}

struct DropRow<'a> {
    items: Vec<&'a FlowPlacement>,
    top: f64,
    bottom: f64,
    center_y: f64,
}

/// Resolve a pointer (output pixels, same coordinates as [`FlowPlacement::rect`])
/// to a deterministic drop target using the current layout geometry.
pub fn flow_drop_target(
    flow: &ProjectorFlow,
    layout: &FlowLayout,
    dragged_uid: &str,
    pointer: (f64, f64),
) -> FlowDropTarget {
    flow_drop_target_with_modifiers(flow, layout, dragged_uid, pointer, false)
}

/// Resolve a pointer to a drop target with modifier support: gap fill has
/// priority over token docking and Shift-swap.
pub fn flow_drop_target_with_modifiers(
    flow: &ProjectorFlow,
    layout: &FlowLayout,
    dragged_uid: &str,
    pointer: (f64, f64),
    shift: bool,
) -> FlowDropTarget {
    let Some(dragged_loc) = flow_token_location(flow, dragged_uid) else {
        return FlowDropTarget::Blocked {
            reason: format!("Token not found: {dragged_uid}"),
        };
    };
    let dragged_token = &flow.zones[&dragged_loc.0][dragged_loc.1][dragged_loc.2];
    if dragged_token.widget == "game" {
        return FlowDropTarget::Blocked {
            reason: "The game band is fixed and cannot be moved.".to_string(),
        };
    }
    if dragged_token.locks.position {
        return FlowDropTarget::Blocked {
            reason: "Position is locked – unlock it first.".to_string(),
        };
    }
    let output_w = layout.metrics.output_w as f64;
    let output_h = layout.metrics.output_h as f64;
    if !pointer.0.is_finite()
        || !pointer.1.is_finite()
        || pointer.0 < 0.0
        || pointer.1 < 0.0
        || pointer.0 > output_w
        || pointer.1 > output_h
    {
        return FlowDropTarget::Blocked {
            reason: "Pointer outside the screen.".to_string(),
        };
    }
    let is_dragged = |placement: &FlowPlacement| {
        if placement.unplaced {
            return false;
        }
        flow_placement_matches_location(
            flow,
            placement,
            &dragged_loc.0,
            dragged_loc.1,
            dragged_loc.2,
            dragged_uid,
        )
    };
    if dragged_token.kind == FlowTokenKind::Widget {
        let gap_hit = layout
            .placements
            .iter()
            .enumerate()
            .filter(|(_, placement)| {
                !placement.unplaced
                    && placement.kind == FlowTokenKind::Gap
                    && !is_dragged(placement)
                    && flow_rect_contains_padded(placement.rect, pointer, 6.0)
            })
            .min_by(|(index_a, a), (index_b, b)| {
                let area_a = a.rect.w.max(0) as i128 * a.rect.h.max(0) as i128;
                let area_b = b.rect.w.max(0) as i128 * b.rect.h.max(0) as i128;
                let dist_a = flow_rect_center_distance(a.rect, pointer);
                let dist_b = flow_rect_center_distance(b.rect, pointer);
                area_a
                    .cmp(&area_b)
                    .then_with(|| {
                        dist_a
                            .partial_cmp(&dist_b)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| index_b.cmp(index_a))
            });
        if let Some((_, placement)) = gap_hit {
            let Some(target_uid) = flow_placement_target_id(flow, placement) else {
                return FlowDropTarget::Blocked {
                    reason: "Target token not found.".to_string(),
                };
            };
            return FlowDropTarget::Gap {
                zone: placement.zone.clone(),
                target_uid,
            };
        }
    }
    if layout.placements.iter().any(|placement| {
        !placement.unplaced
            && placement.widget == "game"
            && flow_rect_contains_padded(placement.rect, pointer, 4.0)
    }) {
        return FlowDropTarget::Blocked {
            reason: "The game band is fixed and cannot be moved.".to_string(),
        };
    }
    if shift {
        let swap_hit = layout
            .placements
            .iter()
            .enumerate()
            .filter(|(_, placement)| {
                !placement.unplaced
                    && placement.kind == FlowTokenKind::Widget
                    && placement.widget != "game"
                    && !is_dragged(placement)
                    && flow_rect_contains_padded(placement.rect, pointer, 4.0)
            })
            .min_by(|(index_a, a), (index_b, b)| {
                let area_a = a.rect.w.max(0) as i128 * a.rect.h.max(0) as i128;
                let area_b = b.rect.w.max(0) as i128 * b.rect.h.max(0) as i128;
                let dist_a = flow_rect_center_distance(a.rect, pointer);
                let dist_b = flow_rect_center_distance(b.rect, pointer);
                area_a
                    .cmp(&area_b)
                    .then_with(|| {
                        dist_a
                            .partial_cmp(&dist_b)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| index_b.cmp(index_a))
            });
        if let Some((_, placement)) = swap_hit {
            let Some(target_uid) = flow_placement_target_id(flow, placement) else {
                return FlowDropTarget::Blocked {
                    reason: "Target token not found.".to_string(),
                };
            };
            let Some((_, _, _, target_token)) = flow_placement_location(flow, placement) else {
                return FlowDropTarget::Blocked {
                    reason: "Target token not found.".to_string(),
                };
            };
            if placement.position_locked || placement.fixed || target_token.locks.position {
                return FlowDropTarget::Blocked {
                    reason: "Position is locked – token cannot be swapped.".to_string(),
                };
            }
            return FlowDropTarget::Swap { target_uid };
        }
    }
    let hit = layout
        .placements
        .iter()
        .enumerate()
        .filter(|(_, placement)| {
            !placement.unplaced
                && placement.widget != "game"
                && !is_dragged(placement)
                && flow_rect_contains(placement.rect, pointer)
        })
        .min_by(|(index_a, a), (index_b, b)| {
            let area_a = a.rect.w.max(0) as i128 * a.rect.h.max(0) as i128;
            let area_b = b.rect.w.max(0) as i128 * b.rect.h.max(0) as i128;
            area_a.cmp(&area_b).then_with(|| index_b.cmp(index_a))
        });
    if let Some((_, placement)) = hit {
        let Some(target_uid) = flow_placement_target_id(flow, placement) else {
            return FlowDropTarget::Blocked {
                reason: "Target token not found.".to_string(),
            };
        };
        let Some((_, _, _, target_token)) = flow_placement_location(flow, placement) else {
            return FlowDropTarget::Blocked {
                reason: "Target token not found.".to_string(),
            };
        };
        let center_x = placement.rect.x as f64 + placement.rect.w as f64 / 2.0;
        let side = if pointer.0 < center_x {
            FlowDropSide::Before
        } else {
            FlowDropSide::After
        };
        return resolve_dock_with_locked_target(
            flow,
            layout,
            dragged_uid,
            &dragged_loc,
            dragged_token,
            placement,
            target_token,
            target_uid,
            side,
        );
    }
    let over_dragged = layout
        .placements
        .iter()
        .any(|placement| is_dragged(placement) && flow_rect_contains(placement.rect, pointer));
    if over_dragged {
        return FlowDropTarget::NoOp;
    }

    let candidates: Vec<&str> = match layout.metrics.orientation {
        FlowOrientation::LeftRight => SIDE_ZONE_KEYS.to_vec(),
        FlowOrientation::AboveBelow => FIELD_ZONE_KEYS.to_vec(),
    };
    let mut zone = candidates.iter().find_map(|key| {
        let rect = layout.metrics.zones.get(*key)?;
        flow_rect_contains(*rect, pointer).then(|| (*key).to_string())
    });
    if zone.is_none() {
        let mut best: Option<(String, f64)> = None;
        for key in &candidates {
            let Some(rect) = layout.metrics.zones.get(*key) else {
                continue;
            };
            let center_x = rect.x as f64 + rect.w as f64 / 2.0;
            let center_y = rect.y as f64 + rect.h as f64 / 2.0;
            let dx = pointer.0 - center_x;
            let dy = pointer.1 - center_y;
            let distance = dx * dx + dy * dy;
            if best
                .as_ref()
                .is_none_or(|(_, best_distance)| distance < *best_distance)
            {
                best = Some(((*key).to_string(), distance));
            }
        }
        zone = best.map(|(key, _)| key);
    }
    let Some(zone) = zone else {
        return FlowDropTarget::Blocked {
            reason: "No active zone found.".to_string(),
        };
    };

    let mut grouped: BTreeMap<usize, Vec<&FlowPlacement>> = BTreeMap::new();
    for placement in &layout.placements {
        if placement.unplaced || placement.zone != zone {
            continue;
        }
        grouped
            .entry(placement.row_index)
            .or_default()
            .push(placement);
    }
    let mut rows: Vec<DropRow> = Vec::new();
    for mut items in grouped.into_values() {
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| {
            a.col_index
                .cmp(&b.col_index)
                .then_with(|| a.rect.x.cmp(&b.rect.x))
                .then_with(|| a.rect.y.cmp(&b.rect.y))
                .then_with(|| a.uid.cmp(&b.uid))
        });
        let top = items
            .iter()
            .map(|placement| placement.rect.y as f64)
            .fold(f64::INFINITY, f64::min);
        let bottom = items
            .iter()
            .map(|placement| (placement.rect.y + placement.rect.h) as f64)
            .fold(f64::NEG_INFINITY, f64::max);
        rows.push(DropRow {
            items,
            top,
            bottom,
            center_y: (top + bottom) / 2.0,
        });
    }

    let mut active_row: Option<&DropRow> = None;
    for row in &rows {
        if pointer.1 < row.top || pointer.1 > row.bottom {
            continue;
        }
        match active_row {
            Some(current)
                if (pointer.1 - current.center_y).abs() <= (pointer.1 - row.center_y).abs() => {}
            _ => active_row = Some(row),
        }
    }
    if let Some(row) = active_row {
        let first = row.items[0];
        let last = row.items[row.items.len() - 1];
        let (target, side) = if pointer.0 <= first.rect.x as f64 {
            (first, FlowDropSide::Before)
        } else if pointer.0 >= (last.rect.x + last.rect.w) as f64 {
            (last, FlowDropSide::After)
        } else {
            let nearest = row
                .items
                .iter()
                .copied()
                .min_by(|a, b| {
                    let left_a = a.rect.x as f64;
                    let right_a = (a.rect.x + a.rect.w) as f64;
                    let left_b = b.rect.x as f64;
                    let right_b = (b.rect.x + b.rect.w) as f64;
                    let dist_a = if pointer.0 < left_a {
                        left_a - pointer.0
                    } else if pointer.0 > right_a {
                        pointer.0 - right_a
                    } else {
                        0.0
                    };
                    let dist_b = if pointer.0 < left_b {
                        left_b - pointer.0
                    } else if pointer.0 > right_b {
                        pointer.0 - right_b
                    } else {
                        0.0
                    };
                    dist_a
                        .partial_cmp(&dist_b)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.col_index.cmp(&b.col_index))
                        .then_with(|| a.rect.x.cmp(&b.rect.x))
                })
                .unwrap_or(first);
            let center_x = nearest.rect.x as f64 + nearest.rect.w as f64 / 2.0;
            let side = if pointer.0 < center_x {
                FlowDropSide::Before
            } else {
                FlowDropSide::After
            };
            (nearest, side)
        };
        let Some(target_uid) = flow_placement_target_id(flow, target) else {
            return FlowDropTarget::Blocked {
                reason: "Target token not found.".to_string(),
            };
        };
        if target_uid == dragged_uid {
            return FlowDropTarget::NoOp;
        }
        let Some((_, _, _, target_token)) = flow_placement_location(flow, target) else {
            return FlowDropTarget::Blocked {
                reason: "Target token not found.".to_string(),
            };
        };
        return resolve_dock_with_locked_target(
            flow,
            layout,
            dragged_uid,
            &dragged_loc,
            dragged_token,
            target,
            target_token,
            target_uid,
            side,
        );
    }

    let row_index = rows.iter().filter(|row| pointer.1 > row.bottom).count();
    FlowDropTarget::NewRow { zone, row_index }
}

fn orientation_for_zone(zone: &str) -> Option<FlowOrientation> {
    if is_side_zone(zone) {
        Some(FlowOrientation::LeftRight)
    } else if FIELD_ZONE_KEYS.contains(&zone) {
        Some(FlowOrientation::AboveBelow)
    } else {
        None
    }
}

fn migrate_flow_legacy_sides(zones: &mut BTreeMap<String, Vec<Vec<FlowToken>>>) {
    for (legacy, side) in [("left", "left"), ("right", "right")] {
        let rows = zones.remove(legacy).unwrap_or_default();
        for (row_index, row) in rows.into_iter().enumerate() {
            if row.is_empty() {
                continue;
            }
            let names: Vec<&str> = row.iter().map(|token| token.widget.as_str()).collect();
            let target = legacy_row_side_zone(&names, side, row_index);
            zones.entry(target.to_string()).or_default().push(row);
        }
    }
}

fn migrate_flow_fields_to_sides(zones: &mut BTreeMap<String, Vec<Vec<FlowToken>>>) {
    for field in FIELD_ZONE_KEYS {
        let rows = zones.remove(field).unwrap_or_default();
        for row in rows {
            if row.is_empty() {
                continue;
            }
            let names: Vec<&str> = row.iter().map(|token| token.widget.as_str()).collect();
            let target = row_auto_side_zone(names.iter().copied())
                .unwrap_or(field_fallback_side_zone(field));
            zones.entry(target.to_string()).or_default().push(row);
        }
    }
}

fn distribute_flow_rows(
    zones: &mut BTreeMap<String, Vec<Vec<FlowToken>>>,
    rows: Vec<Vec<FlowToken>>,
    targets: &[&str],
) {
    let last = targets.len().saturating_sub(1);
    for (index, row) in rows.into_iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        let target = targets[index.min(last)];
        zones.entry(target.to_string()).or_default().push(row);
    }
}

/// Migrate stored flow zones to the requested orientation using the same
/// token-level rules as the layout engine.
pub fn migrate_flow_to_orientation(
    flow: &ProjectorFlow,
    orientation: FlowOrientation,
) -> ProjectorFlow {
    let mut out = flow.clone();
    match orientation {
        FlowOrientation::LeftRight => {
            let has_fields = out.zones.iter().any(|(zone, rows)| {
                FIELD_ZONE_KEYS.contains(&zone.as_str()) && rows.iter().any(|row| !row.is_empty())
            });
            let has_legacy = LEGACY_SIDE_ZONE_KEYS.iter().any(|key| {
                out.zones
                    .get(*key)
                    .is_some_and(|rows| rows.iter().any(|row| !row.is_empty()))
            });
            if has_fields {
                migrate_flow_fields_to_sides(&mut out.zones);
            }
            if has_legacy {
                migrate_flow_legacy_sides(&mut out.zones);
            }
        }
        FlowOrientation::AboveBelow => {
            let has_sides = out
                .zones
                .iter()
                .any(|(zone, rows)| is_side_zone(zone) && rows.iter().any(|row| !row.is_empty()));
            if !has_sides {
                return out;
            }
            let mut left_rows = Vec::new();
            for key in ["left-top", "left-middle", "left-bottom", "left"] {
                if let Some(rows) = out.zones.remove(key) {
                    left_rows.extend(rows.into_iter().filter(|row| !row.is_empty()));
                }
            }
            let mut right_rows = Vec::new();
            for key in ["right-top", "right-middle", "right-bottom", "right"] {
                if let Some(rows) = out.zones.remove(key) {
                    right_rows.extend(rows.into_iter().filter(|row| !row.is_empty()));
                }
            }
            distribute_flow_rows(&mut out.zones, left_rows, &["top-left", "bottom-left"]);
            distribute_flow_rows(
                &mut out.zones,
                right_rows,
                &["top-center", "top-right", "bottom-center", "bottom-right"],
            );
        }
    }
    out
}

fn cleanup_flow_zones(flow: &mut ProjectorFlow) {
    for rows in flow.zones.values_mut() {
        rows.retain(|row| !row.is_empty());
    }
    flow.zones.retain(|_, rows| !rows.is_empty());
}

fn normalized_zones(
    zones: &BTreeMap<String, Vec<Vec<FlowToken>>>,
) -> BTreeMap<String, Vec<Vec<FlowToken>>> {
    zones
        .iter()
        .filter_map(|(zone, rows)| {
            let rows: Vec<Vec<FlowToken>> =
                rows.iter().filter(|row| !row.is_empty()).cloned().collect();
            (!rows.is_empty()).then(|| (zone.clone(), rows))
        })
        .collect()
}

fn remove_flow_token_at(
    flow: &mut ProjectorFlow,
    zone: &str,
    row: usize,
    col: usize,
) -> Option<FlowToken> {
    let token = {
        let rows = flow.zones.get_mut(zone)?;
        let row_tokens = rows.get_mut(row)?;
        if col >= row_tokens.len() {
            return None;
        }
        let token = row_tokens.remove(col);
        if row_tokens.is_empty() {
            rows.remove(row);
        }
        token
    };
    if flow.zones.get(zone).is_some_and(Vec::is_empty) {
        flow.zones.remove(zone);
    }
    Some(token)
}

fn set_flow_token_at(
    flow: &mut ProjectorFlow,
    zone: &str,
    row_index: usize,
    col_index: usize,
    token: FlowToken,
) -> Result<(), String> {
    let rows = flow
        .zones
        .get_mut(zone)
        .ok_or_else(|| format!("Zone not found: {zone}"))?;
    let row = rows
        .get_mut(row_index)
        .ok_or_else(|| format!("Row not found: {row_index}"))?;
    let cell = row
        .get_mut(col_index)
        .ok_or_else(|| format!("Column not found: {col_index}"))?;
    *cell = token;
    Ok(())
}

fn canonical_zone_key(zone: &str) -> &str {
    match zone {
        "left" => "left-middle",
        "right" => "right-middle",
        _ => zone,
    }
}

/// Apply a drop target to the flow, migrating to the target orientation first.
/// Returns `Ok(true)` when the stored flow changed, `Ok(false)` for a no-op.
/// On any error the original flow is left unchanged.
pub fn apply_flow_drop(
    flow: &mut ProjectorFlow,
    dragged_uid: &str,
    target: &FlowDropTarget,
) -> Result<bool, String> {
    let Some(dragged_loc) = flow_token_location(flow, dragged_uid) else {
        return Err(format!("Token not found: {dragged_uid}"));
    };
    let dragged_token = &flow.zones[&dragged_loc.0][dragged_loc.1][dragged_loc.2];
    if dragged_token.widget == "game" {
        return Err("The game band is fixed and cannot be moved.".to_string());
    }
    if dragged_token.locks.position {
        return Err("Position is locked – unlock it first.".to_string());
    }
    if let FlowDropTarget::Swap { target_uid } = target {
        if target_uid == dragged_uid {
            return Ok(false);
        }
    }
    let target_zone: String = match target {
        FlowDropTarget::NoOp => return Ok(false),
        FlowDropTarget::Blocked { reason } => return Err(reason.clone()),
        FlowDropTarget::NewRow { zone, .. } => canonical_zone_key(zone).to_string(),
        FlowDropTarget::Dock { zone, .. } => canonical_zone_key(zone).to_string(),
        FlowDropTarget::Gap { zone, .. } => canonical_zone_key(zone).to_string(),
        FlowDropTarget::Swap { target_uid } => {
            let Some((zone, _, _)) = resolve_token_ref(flow, target_uid) else {
                return Err(format!("Target not found: {target_uid}"));
            };
            canonical_zone_key(&zone).to_string()
        }
    };
    if !ALL_ZONE_KEYS.contains(&target_zone.as_str()) {
        return Err(format!("Unknown zone: {target_zone}"));
    }
    if let FlowDropTarget::Dock { target_uid, .. } = target {
        if target_uid == dragged_uid {
            return Ok(false);
        }
    }
    let Some(orientation) = orientation_for_zone(&target_zone) else {
        return Err(format!("Unknown zone: {target_zone}"));
    };
    let original_norm = normalized_zones(&flow.zones);
    let mut next = migrate_flow_to_orientation(flow, orientation);
    cleanup_flow_zones(&mut next);
    let Some((source_zone, source_row, source_col)) = resolve_token_ref(&next, dragged_uid) else {
        return Err(format!("Token not found: {dragged_uid}"));
    };
    match target {
        FlowDropTarget::Gap { target_uid, .. } => {
            let dragged_token = next
                .zones
                .get(&source_zone)
                .and_then(|rows| rows.get(source_row))
                .and_then(|row| row.get(source_col))
                .cloned()
                .ok_or_else(|| format!("Token not found: {dragged_uid}"))?;
            if dragged_token.kind != FlowTokenKind::Widget {
                return Err("Only widgets can fill a gap.".to_string());
            }
            let Some((gap_zone, gap_row, gap_col)) = resolve_token_ref(&next, target_uid) else {
                return Err(format!("Target not found: {target_uid}"));
            };
            if gap_zone == source_zone && gap_row == source_row && gap_col == source_col {
                return Err(format!("Target is not a gap: {target_uid}"));
            }
            let target_gap = next
                .zones
                .get(&gap_zone)
                .and_then(|rows| rows.get(gap_row))
                .and_then(|row| row.get(gap_col))
                .cloned()
                .ok_or_else(|| format!("Target not found: {target_uid}"))?;
            if target_gap.kind != FlowTokenKind::Gap {
                return Err(format!("Target is not a gap: {target_uid}"));
            }
            if target_gap.widget == "game" {
                return Err("The game band is fixed and cannot be reordered.".to_string());
            }
            let mut incoming = dragged_token;
            if target_gap.locks.size {
                incoming.locks.size = true;
            }
            let mut source_gap = FlowToken::gap(&incoming.widget);
            source_gap.size = incoming.size;
            set_flow_token_at(&mut next, &source_zone, source_row, source_col, source_gap)?;
            set_flow_token_at(&mut next, &gap_zone, gap_row, gap_col, incoming)?;
            ensure_flow_uids(&mut next);
            cleanup_flow_zones(&mut next);
            validate_flow(&next)?;
            let changed = normalized_zones(&next.zones) != original_norm;
            *flow = next;
            return Ok(changed);
        }
        FlowDropTarget::Swap { target_uid } => {
            let Some((target_zone, target_row, target_col)) = resolve_token_ref(&next, target_uid)
            else {
                return Err(format!("Target not found: {target_uid}"));
            };
            if source_zone == target_zone && source_row == target_row && source_col == target_col {
                return Ok(false);
            }
            let target_token = next
                .zones
                .get(&target_zone)
                .and_then(|rows| rows.get(target_row))
                .and_then(|row| row.get(target_col))
                .cloned()
                .ok_or_else(|| format!("Target not found: {target_uid}"))?;
            if target_token.widget == "game" {
                return Err("The game band is fixed and cannot be swapped.".to_string());
            }
            if target_token.locks.position {
                return Err("Position is locked – token cannot be swapped.".to_string());
            }
            let source_token = next
                .zones
                .get(&source_zone)
                .and_then(|rows| rows.get(source_row))
                .and_then(|row| row.get(source_col))
                .cloned()
                .ok_or_else(|| format!("Token not found: {dragged_uid}"))?;
            if source_token.locks.position {
                return Err("Position is locked – unlock it first.".to_string());
            }
            set_flow_token_at(
                &mut next,
                &source_zone,
                source_row,
                source_col,
                target_token,
            )?;
            set_flow_token_at(
                &mut next,
                &target_zone,
                target_row,
                target_col,
                source_token,
            )?;
            cleanup_flow_zones(&mut next);
            validate_flow(&next)?;
            let changed = normalized_zones(&next.zones) != original_norm;
            *flow = next;
            return Ok(changed);
        }
        _ => {}
    }
    let source_row_will_vanish = next
        .zones
        .get(&source_zone)
        .and_then(|rows| rows.get(source_row))
        .is_some_and(|row| row.len() == 1);
    let Some(moved_token) = remove_flow_token_at(&mut next, &source_zone, source_row, source_col)
    else {
        return Err(format!("Token not found: {dragged_uid}"));
    };
    match target {
        FlowDropTarget::Dock {
            target_uid, side, ..
        } => {
            let Some((target_zone, target_row, target_col)) = resolve_token_ref(&next, target_uid)
            else {
                return Err(format!("Target not found: {target_uid}"));
            };
            if next
                .zones
                .get(&target_zone)
                .and_then(|rows| rows.get(target_row))
                .and_then(|row| row.get(target_col))
                .is_some_and(|token| token.widget == "game")
            {
                return Err("The game band is fixed and cannot be reordered.".to_string());
            }
            let Some(rows) = next.zones.get_mut(&target_zone) else {
                return Err(format!("Zone not found: {target_zone}"));
            };
            let Some(row) = rows.get_mut(target_row) else {
                return Err(format!("Row not found: {target_row}"));
            };
            let col = match side {
                FlowDropSide::Before => target_col.min(row.len()),
                FlowDropSide::After => (target_col + 1).min(row.len()),
            };
            row.insert(col, moved_token);
        }
        FlowDropTarget::NewRow { zone, row_index } => {
            let zone = canonical_zone_key(zone).to_string();
            let mut index = *row_index;
            if source_zone == zone && source_row_will_vanish && source_row < index {
                index -= 1;
            }
            let rows = next.zones.entry(zone).or_default();
            index = index.min(rows.len());
            rows.insert(index, vec![moved_token]);
        }
        FlowDropTarget::Gap { .. }
        | FlowDropTarget::Swap { .. }
        | FlowDropTarget::NoOp
        | FlowDropTarget::Blocked { .. } => {}
    }
    cleanup_flow_zones(&mut next);
    validate_flow(&next)?;
    let changed = normalized_zones(&next.zones) != original_norm;
    *flow = next;
    Ok(changed)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl FRect {
    fn from_flow(rect: FlowRect) -> Self {
        Self {
            x: rect.x as f64,
            y: rect.y as f64,
            w: rect.w as f64,
            h: rect.h as f64,
        }
    }

    fn to_flow(self) -> FlowRect {
        FlowRect {
            x: self.x.round() as i64,
            y: self.y.round() as i64,
            w: self.w.round() as i64,
            h: self.h.round() as i64,
        }
    }

    fn right(self) -> f64 {
        self.x + self.w
    }

    fn bottom(self) -> f64 {
        self.y + self.h
    }

    fn inflate(self, pad: f64) -> Self {
        Self {
            x: self.x - pad,
            y: self.y - pad,
            w: self.w + 2.0 * pad,
            h: self.h + 2.0 * pad,
        }
    }
}

fn intersects(a: FRect, b: FRect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

#[derive(Debug, Clone)]
struct TokenNode {
    token: FlowToken,
    key: String,
    base: (f64, f64),
}

impl TokenNode {
    fn position_locked(&self) -> bool {
        self.token.locks.position
    }

    fn size_locked(&self) -> bool {
        self.token.locks.size
    }

    fn locked(&self) -> bool {
        self.position_locked() || self.size_locked()
    }

    fn custom_size(&self) -> bool {
        self.token.size.is_some()
    }

    fn fixed_size(&self) -> bool {
        self.size_locked() || self.custom_size()
    }

    fn protected(&self) -> bool {
        self.locked() || self.custom_size()
    }

    fn is_fixed_obstacle(&self) -> bool {
        self.token.kind == FlowTokenKind::Widget
            && self.position_locked()
            && self.token.lock_rect.is_some()
    }
}

fn base_for(widget: &str, specs: &BTreeMap<String, &WidgetSpec>) -> (f64, f64) {
    if widget == "eyeZoom" {
        return widget_base(widget).unwrap_or((616.0, 810.0));
    }
    if let Some(spec) = specs.get(widget) {
        return spec.flow_base_size();
    }
    if let Some(base) = widget_base(widget) {
        return base;
    }
    (100.0, 50.0)
}

fn build_nodes(
    flow: &ProjectorFlow,
    specs: &BTreeMap<String, &WidgetSpec>,
) -> BTreeMap<String, Vec<Vec<TokenNode>>> {
    let mut source: BTreeMap<String, Vec<Vec<FlowToken>>> = BTreeMap::new();
    for key in ALL_ZONE_KEYS {
        source.insert(key.to_string(), Vec::new());
    }
    for (zone, rows) in &flow.zones {
        source.insert(zone.clone(), rows.clone());
    }
    let mut zones: BTreeMap<String, Vec<Vec<TokenNode>>> = BTreeMap::new();
    for (zone, rows) in source {
        let mut out_rows = Vec::new();
        for (row_index, row) in rows.into_iter().enumerate() {
            if row.is_empty() {
                continue;
            }
            let mut out_row = Vec::new();
            for (col_index, token) in row.into_iter().enumerate() {
                let key = token
                    .uid
                    .clone()
                    .unwrap_or_else(|| format!("{zone}:{row_index}:{col_index}:{}", token.widget));
                let base = token
                    .size
                    .map(|size| (size.w, size.h))
                    .unwrap_or_else(|| base_for(&token.widget, specs));
                out_row.push(TokenNode { token, key, base });
            }
            if !out_row.is_empty() {
                out_rows.push(out_row);
            }
        }
        zones.insert(zone, out_rows);
    }
    zones
}

fn zone_has_tokens(zones: &BTreeMap<String, Vec<Vec<TokenNode>>>, keys: &[&str]) -> bool {
    keys.iter().any(|key| {
        zones
            .get(*key)
            .is_some_and(|rows| rows.iter().any(|row| !row.is_empty()))
    })
}

fn migrate_legacy_node_sides(zones: &mut BTreeMap<String, Vec<Vec<TokenNode>>>) {
    for (legacy, side) in [("left", "left"), ("right", "right")] {
        let rows = zones.remove(legacy).unwrap_or_default();
        for (row_index, row) in rows.into_iter().enumerate() {
            if row.is_empty() {
                continue;
            }
            let names: Vec<&str> = row.iter().map(|node| node.token.widget.as_str()).collect();
            let target = legacy_row_side_zone(&names, side, row_index);
            zones.entry(target.to_string()).or_default().push(row);
        }
    }
}

fn migrate_field_nodes_to_sides(zones: &mut BTreeMap<String, Vec<Vec<TokenNode>>>) {
    for field in FIELD_ZONE_KEYS {
        let rows = zones.remove(field).unwrap_or_default();
        for row in rows {
            if row.is_empty() {
                continue;
            }
            let names: Vec<&str> = row.iter().map(|node| node.token.widget.as_str()).collect();
            let target = row_auto_side_zone(names.iter().copied())
                .unwrap_or(field_fallback_side_zone(field));
            zones.entry(target.to_string()).or_default().push(row);
        }
    }
}

fn distribute_node_rows(
    zones: &mut BTreeMap<String, Vec<Vec<TokenNode>>>,
    rows: Vec<Vec<TokenNode>>,
    targets: &[&str],
) {
    let last = targets.len().saturating_sub(1);
    for (index, row) in rows.into_iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        let target = targets[index.min(last)];
        zones.entry(target.to_string()).or_default().push(row);
    }
}

fn migrate_zones(
    zones: &mut BTreeMap<String, Vec<Vec<TokenNode>>>,
    from: FlowOrientation,
    to: FlowOrientation,
) {
    if from == to {
        return;
    }
    if from == FlowOrientation::AboveBelow && to == FlowOrientation::LeftRight {
        migrate_field_nodes_to_sides(zones);
        migrate_legacy_node_sides(zones);
        return;
    }
    let mut left_rows = Vec::new();
    for key in ["left-top", "left-middle", "left-bottom", "left"] {
        if let Some(rows) = zones.remove(key) {
            left_rows.extend(rows.into_iter().filter(|row| !row.is_empty()));
        }
    }
    let mut right_rows = Vec::new();
    for key in ["right-top", "right-middle", "right-bottom", "right"] {
        if let Some(rows) = zones.remove(key) {
            right_rows.extend(rows.into_iter().filter(|row| !row.is_empty()));
        }
    }
    distribute_node_rows(zones, left_rows, &["top-left", "bottom-left"]);
    distribute_node_rows(
        zones,
        right_rows,
        &["top-center", "top-right", "bottom-center", "bottom-right"],
    );
}

#[derive(Debug, Clone)]
struct Geo {
    sw: f64,
    sh: f64,
    scale: f64,
    gap: f64,
    game: Option<FRect>,
    clearances: FlowClearances,
    orientation: FlowOrientation,
    guided: bool,
    guides: ResolvedGuides,
    fields: BTreeMap<String, FRect>,
    side_regions: BTreeMap<String, FRect>,
    side_columns: BTreeMap<String, FRect>,
    side_score: f64,
    field_score: f64,
}

fn round_f64(value: f64) -> f64 {
    value.round()
}

fn build_geo(
    flow: &ProjectorFlow,
    sw: f64,
    sh: f64,
    scale: f64,
    game: Option<FRect>,
    layout: ProjectorLayout,
) -> Geo {
    let gap = GAP_LOGICAL * scale;
    let (clearances, side_score, field_score, orientation) =
        orientation_metrics(sw, sh, scale, game, layout);
    let guide = resolve_guides(flow, sw.round() as u32, sh.round() as u32);
    let guides = ResolvedGuides {
        left_x: round_f64(flow.left_x * sw) as i64,
        right_x: round_f64(flow.right_x * sw) as i64,
        center_y: round_f64(flow.center_y * sh) as i64,
    };
    let _ = guide;
    let top_band = FRect {
        x: 0.0,
        y: 0.0,
        w: sw,
        h: clearances.top,
    };
    let bottom_y = game.map(|game| game.y + game.h).unwrap_or(sh);
    let bottom_band = FRect {
        x: 0.0,
        y: bottom_y,
        w: sw,
        h: clearances.bottom,
    };
    let split_band = |band: FRect, col: usize| {
        let x0 = (col as f64 * band.w / 3.0).round();
        let x1 = ((col + 1) as f64 * band.w / 3.0).round();
        FRect {
            x: band.x + x0,
            y: band.y,
            w: (x1 - x0).max(0.0),
            h: band.h,
        }
    };
    let mut fields = BTreeMap::new();
    for (col, key) in ["top-left", "top-center", "top-right"].iter().enumerate() {
        fields.insert(key.to_string(), split_band(top_band, col));
    }
    for (col, key) in ["bottom-left", "bottom-center", "bottom-right"]
        .iter()
        .enumerate()
    {
        fields.insert(key.to_string(), split_band(bottom_band, col));
    }
    let right_x = game.map(|game| game.x + game.w).unwrap_or(sw);
    let mut side_columns = BTreeMap::new();
    side_columns.insert(
        "left".to_string(),
        FRect {
            x: 0.0,
            y: 0.0,
            w: clearances.left,
            h: sh,
        },
    );
    side_columns.insert(
        "right".to_string(),
        FRect {
            x: right_x,
            y: 0.0,
            w: clearances.right,
            h: sh,
        },
    );
    let split_column = |column: FRect, row: usize| {
        let y0 = (row as f64 * column.h / 3.0).round();
        let y1 = ((row + 1) as f64 * column.h / 3.0).round();
        FRect {
            x: column.x,
            y: column.y + y0,
            w: column.w,
            h: (y1 - y0).max(0.0),
        }
    };
    let mut side_regions = BTreeMap::new();
    for (side, keys) in [
        ("left", ["left-top", "left-middle", "left-bottom"]),
        ("right", ["right-top", "right-middle", "right-bottom"]),
    ] {
        let column = *side_columns.get(side).expect("side column");
        for (row, key) in keys.iter().enumerate() {
            side_regions.insert(key.to_string(), split_column(column, row));
        }
        side_regions.insert(side.to_string(), column);
    }
    Geo {
        sw,
        sh,
        scale,
        gap,
        game,
        clearances,
        orientation,
        guided: false,
        guides,
        fields,
        side_regions,
        side_columns,
        side_score,
        field_score,
    }
}

fn region_for(zone: &str, geo: &Geo) -> FRect {
    if let Some(field) = geo.fields.get(zone) {
        return *field;
    }
    if let Some(side) = geo.side_regions.get(zone) {
        return *side;
    }
    FRect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    }
}

fn shared_guide_avail(zone: &str, geo: &Geo) -> (f64, f64) {
    let h = (geo.sh - 2.0 * geo.gap).max(0.0);
    if side_zone_side(zone) == Some("left") {
        let bound = geo.game.map(|game| game.x).unwrap_or(geo.sw);
        let w = (bound - geo.guides.left_x as f64 - geo.gap).max(0.0);
        (w, h)
    } else {
        let w = (geo.sw - geo.guides.right_x as f64 - geo.gap).max(0.0);
        (w, h)
    }
}

fn zone_inner(zone: &str, geo: &Geo, guided: bool) -> (f64, f64) {
    if guided && is_side_zone(zone) {
        return shared_guide_avail(zone, geo);
    }
    if is_new_side_zone(zone) {
        let column = side_zone_side(zone)
            .and_then(|side| geo.side_columns.get(side))
            .copied()
            .unwrap_or_else(|| region_for(zone, geo));
        return (
            (column.w - 2.0 * geo.gap).max(0.0),
            (column.h - 2.0 * geo.gap).max(0.0),
        );
    }
    let region = region_for(zone, geo);
    (
        (region.w - 2.0 * geo.gap).max(0.0),
        (region.h - 2.0 * geo.gap).max(0.0),
    )
}

fn fit_ratio(available: f64, needed: f64) -> f64 {
    if needed <= 0.0 {
        f64::INFINITY
    } else {
        available / needed
    }
}

fn vertical_fits_at(
    rows: &[Vec<TokenNode>],
    k: u32,
    inner_w: f64,
    inner_h: f64,
    factor: f64,
    geo: &Geo,
) -> bool {
    let mut rows_count = 0usize;
    let mut sum_max_h = 0.0;
    let mut ok = true;
    for row in rows {
        if row.is_empty() {
            continue;
        }
        rows_count += 1;
        let mut sum_w = 0.0;
        let mut max_h = 0.0_f64;
        for node in row {
            let (w, h) = if node.fixed_size() {
                (node.base.0 * geo.scale, node.base.1 * geo.scale)
            } else {
                let bw = node.base.0 * k as f64 * geo.scale;
                let bh = node.base.1 * k as f64 * geo.scale;
                (bw * factor, bh * factor)
            };
            sum_w += w;
            max_h = max_h.max(h);
        }
        let row_gaps = geo.gap * (row.len().saturating_sub(1)) as f64;
        if sum_w + row_gaps > inner_w + 1e-6 {
            ok = false;
        }
        sum_max_h += max_h;
    }
    let total_gaps = geo.gap * rows_count.saturating_sub(1) as f64;
    if sum_max_h + total_gaps > inner_h + 1e-6 {
        ok = false;
    }
    ok
}

fn vertical_zone_factor(
    rows: &[Vec<TokenNode>],
    k: u32,
    inner_w: f64,
    inner_h: f64,
    geo: &Geo,
) -> f64 {
    let token_count: usize = rows.iter().map(Vec::len).sum();
    if token_count == 0 {
        return f64::INFINITY;
    }
    if rows.iter().flatten().all(TokenNode::protected) {
        return 1.0;
    }
    if rows.iter().flatten().any(TokenNode::fixed_size) {
        if vertical_fits_at(rows, k, inner_w, inner_h, 1.0, geo) {
            return 1.0;
        }
        let mut lo = 0.0;
        let mut hi = 1.0;
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if vertical_fits_at(rows, k, inner_w, inner_h, mid, geo) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return lo;
    }
    let mut f = f64::INFINITY;
    let mut sum_max_h = 0.0;
    let mut rows_count = 0usize;
    for row in rows {
        if row.is_empty() {
            continue;
        }
        rows_count += 1;
        let mut sum_w = 0.0;
        let mut max_h = 0.0_f64;
        for node in row {
            let bw = node.base.0 * k as f64 * geo.scale;
            let bh = node.base.1 * k as f64 * geo.scale;
            sum_w += bw;
            max_h = max_h.max(bh);
        }
        let row_gaps = geo.gap * (row.len().saturating_sub(1)) as f64;
        f = f.min(fit_ratio(inner_w - row_gaps, sum_w));
        sum_max_h += max_h;
    }
    let total_gaps = geo.gap * rows_count.saturating_sub(1) as f64;
    f = f.min(fit_ratio(inner_h - total_gaps, sum_max_h));
    f.max(0.0)
}

fn fit_raw_for_zones(
    zones: &BTreeMap<String, Vec<Vec<TokenNode>>>,
    k: u32,
    geo: &Geo,
    available: &[&str],
    guided: bool,
) -> f64 {
    let mut f = f64::INFINITY;
    for key in available {
        let Some(rows) = zones.get(*key) else {
            continue;
        };
        if rows.iter().all(|row| row.is_empty()) {
            continue;
        }
        let (inner_w, inner_h) = zone_inner(key, geo, guided);
        f = f.min(vertical_zone_factor(rows, k, inner_w, inner_h, geo));
    }
    f
}

fn find_largest_token(
    zones: &BTreeMap<String, Vec<Vec<TokenNode>>>,
    available: &[&str],
) -> Option<(String, usize, usize, f64)> {
    let mut best: Option<(String, usize, usize, f64)> = None;
    for key in available {
        let Some(rows) = zones.get(*key) else {
            continue;
        };
        for (row_index, row) in rows.iter().enumerate() {
            for (col_index, node) in row.iter().enumerate() {
                if node.protected() {
                    continue;
                }
                let area = node.base.0 * node.base.1;
                if best
                    .as_ref()
                    .map(|(_, _, _, best_area)| area > *best_area)
                    .unwrap_or(true)
                {
                    best = Some((key.to_string(), row_index, col_index, area));
                }
            }
        }
    }
    best
}

fn size_at_factor(node: &TokenNode, k: u32, factor: f64, geo: &Geo) -> (f64, f64) {
    let (bw, bh) = if node.fixed_size() {
        (node.base.0 * geo.scale, node.base.1 * geo.scale)
    } else {
        (
            node.base.0 * k as f64 * geo.scale,
            node.base.1 * k as f64 * geo.scale,
        )
    };
    let (w, h) = if node.fixed_size() || factor >= 1.0 {
        (bw, bh)
    } else {
        (bw * factor, bh * factor)
    };
    (w.round().max(1.0), h.round().max(1.0))
}

fn resolve_lock_rect(token: &FlowToken, sw: f64, sh: f64, scale: f64) -> Option<FRect> {
    let lr = token.lock_rect.as_ref()?;
    if let Some(output) = &token.lock_output {
        if let Some(rect) = &output.rect {
            if output.w as f64 == sw && output.h as f64 == sh {
                return Some(FRect {
                    x: rect.x.round(),
                    y: rect.y.round(),
                    w: rect.w.round(),
                    h: rect.h.round(),
                });
            }
        }
    }
    let mut x = (lr.x * sw).round();
    if let Some(output) = &token.lock_output {
        if let (Some(anchor_frac), Some(offset)) = (output.anchor_frac_x, output.offset_x_logical) {
            let anchor = (anchor_frac * sw).round();
            x = (anchor + offset * scale).round();
        }
    }
    Some(FRect {
        x,
        y: (lr.y * sh).round(),
        w: (lr.w * sh).round().max(1.0),
        h: (lr.h * sh).round().max(1.0),
    })
}

fn nominal_flow_rects(
    zone: &str,
    rows: &[Vec<TokenNode>],
    k: u32,
    factor: f64,
    geo: &Geo,
    guided: bool,
) -> BTreeMap<String, FRect> {
    let mut out = BTreeMap::new();
    struct RowData {
        entries: Vec<(TokenNode, f64, f64)>,
        width: f64,
        height: f64,
    }
    let mut data_rows = Vec::new();
    for row in rows {
        if row.is_empty() {
            continue;
        }
        let mut entries = Vec::new();
        let mut width = 0.0;
        let mut height = 0.0_f64;
        for (col, node) in row.iter().enumerate() {
            let (w, h) = size_at_factor(node, k, factor, geo);
            entries.push((node.clone(), w, h));
            width += w;
            if col > 0 {
                width += geo.gap;
            }
            height = height.max(h);
        }
        data_rows.push(RowData {
            entries,
            width,
            height,
        });
    }
    if data_rows.is_empty() {
        return out;
    }
    let total_w = data_rows
        .iter()
        .map(|row| row.width)
        .fold(0.0_f64, f64::max);
    let mut total_h = 0.0;
    for (index, row) in data_rows.iter().enumerate() {
        total_h += row.height;
        if index > 0 {
            total_h += geo.gap;
        }
    }
    let (start_x, content_y) = if guided {
        let start_x = if side_zone_side(zone) == Some("left") {
            geo.guides.left_x as f64
        } else {
            geo.guides.right_x as f64
        };
        let content_y = if is_new_side_zone(zone) {
            let region = region_for(zone, geo);
            region.y + ((region.h - total_h) / 2.0).floor()
        } else {
            (geo.guides.center_y as f64 - total_h / 2.0).round()
        };
        (start_x, content_y)
    } else {
        let region = region_for(zone, geo);
        (
            region.x + ((region.w - total_w).max(0.0) / 2.0).floor(),
            region.y + ((region.h - total_h).max(0.0) / 2.0).floor(),
        )
    };
    let mut y = content_y;
    for row in data_rows {
        let mut x = start_x;
        for (node, w, h) in row.entries {
            let dst_y = y + ((row.height - h) / 2.0).trunc();
            out.insert(node.key.clone(), FRect { x, y: dst_y, w, h });
            x += w + geo.gap;
        }
        y += row.height + geo.gap;
    }
    out
}

#[derive(Debug, Clone)]
struct RowEntry {
    node: TokenNode,
    size: (f64, f64),
    fixed_rect: Option<FRect>,
    col_index: usize,
}

#[derive(Debug, Clone)]
struct DataRow {
    entries: Vec<RowEntry>,
    width: f64,
    height: f64,
    has_fixed: bool,
}

#[derive(Debug, Clone)]
struct OutEntry {
    node: TokenNode,
    rect: FRect,
    col_index: usize,
}

#[derive(Debug, Clone)]
struct OutRow {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    entries: Vec<OutEntry>,
}

#[derive(Debug, Clone)]
struct UnplacedRow {
    entries: Vec<OutEntry>,
}

#[derive(Debug, Clone)]
struct ZoneLayout {
    rows: Vec<OutRow>,
    unplaced: Vec<UnplacedRow>,
}

#[derive(Debug, Clone)]
struct FixedEntry {
    node: TokenNode,
    zone: String,
    rect: FRect,
    row_index: usize,
    col_index: usize,
}

fn collect_fixed_entries(
    zones: &BTreeMap<String, Vec<Vec<TokenNode>>>,
    available: &[&str],
    geo: &Geo,
) -> Vec<FixedEntry> {
    let mut entries = Vec::new();
    for zone_key in ALL_ZONE_KEYS {
        let Some(rows) = zones.get(zone_key) else {
            continue;
        };
        for (row_index, row) in rows.iter().enumerate() {
            for (col_index, node) in row.iter().enumerate() {
                if node.is_fixed_obstacle() {
                    if let Some(rect) = resolve_lock_rect(&node.token, geo.sw, geo.sh, geo.scale) {
                        let target_zone = if available.contains(&zone_key) {
                            zone_key.to_string()
                        } else {
                            available.first().copied().unwrap_or(zone_key).to_string()
                        };
                        entries.push(FixedEntry {
                            node: node.clone(),
                            zone: target_zone,
                            rect,
                            row_index,
                            col_index,
                        });
                    }
                }
            }
        }
    }
    entries
}

#[allow(clippy::too_many_arguments)]
fn find_free_candidate(
    row: &DataRow,
    row_x: f64,
    nominal_y: f64,
    cursor_y: f64,
    route_top: f64,
    route_bottom: f64,
    obstacles: &[FRect],
    out_rows: &[OutRow],
    gap: f64,
) -> Option<f64> {
    let floor_y = route_top.max(cursor_y);
    let max_y = route_bottom - row.height;
    if max_y < floor_y - 1e-6 {
        return None;
    }
    let mut blockers: Vec<FRect> = obstacles.to_vec();
    for placed in out_rows {
        blockers.push(FRect {
            x: placed.x,
            y: placed.y - gap,
            w: placed.w,
            h: placed.h + 2.0 * gap,
        });
    }
    let mut candidates = vec![route_top, max_y, nominal_y, cursor_y];
    for blocker in &blockers {
        if blocker.w <= 0.0 || blocker.h <= 0.0 {
            continue;
        }
        candidates.push(blocker.y - row.height);
        candidates.push(blocker.y + blocker.h);
    }
    let mut unique: Vec<f64> = Vec::new();
    for cy in candidates {
        if !cy.is_finite() {
            continue;
        }
        if cy < floor_y - 1e-6 || cy > max_y + 1e-6 {
            continue;
        }
        if unique.iter().any(|existing| (*existing - cy).abs() < 1e-9) {
            continue;
        }
        unique.push(cy);
    }
    unique.sort_by(|a, b| {
        let da = (a - nominal_y).abs();
        let db = (b - nominal_y).abs();
        if (da - db).abs() > 1e-9 {
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
        }
    });
    for cy in unique {
        let candidate = FRect {
            x: row_x,
            y: cy,
            w: row.width,
            h: row.height,
        };
        if !blockers
            .iter()
            .any(|blocker| blocker.w > 0.0 && blocker.h > 0.0 && intersects(candidate, *blocker))
        {
            return Some(cy);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn remaining_flow_fits_below(
    after_row_index: usize,
    next_cursor: f64,
    rows: &[DataRow],
    route_bottom: f64,
    gap: f64,
) -> bool {
    let mut count = 0usize;
    let mut sum_h = 0.0;
    for row in rows.iter().skip(after_row_index + 1) {
        if row.has_fixed {
            continue;
        }
        sum_h += row.height;
        count += 1;
    }
    if count == 0 {
        return next_cursor - gap <= route_bottom + 1e-6;
    }
    next_cursor + sum_h + gap * (count.saturating_sub(1)) as f64 <= route_bottom + 1e-6
}

#[allow(clippy::too_many_arguments)]
fn try_fit_above_free(
    row: &DataRow,
    row_x: f64,
    initial_y: f64,
    min_y: f64,
    route_top: f64,
    route_bottom: f64,
    obstacles: &[FRect],
    gap: f64,
) -> Option<f64> {
    let mut candidate_y = initial_y;
    for _ in 0..64 {
        let candidate = FRect {
            x: row_x,
            y: candidate_y,
            w: row.width,
            h: row.height,
        };
        let mut top_edge = f64::INFINITY;
        for obs in obstacles {
            if obs.w <= 0.0 || obs.h <= 0.0 {
                continue;
            }
            if intersects(candidate, *obs) {
                top_edge = top_edge.min(obs.y);
            }
        }
        if !top_edge.is_finite() {
            if candidate_y < min_y - 1e-6
                || candidate_y < route_top - 1e-6
                || candidate_y + row.height > route_bottom + 1e-6
            {
                return None;
            }
            return Some(candidate_y);
        }
        let next = top_edge - gap - row.height;
        if next < min_y - 1e-6 || next >= candidate_y - 1e-9 {
            return None;
        }
        candidate_y = next;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn try_fit_above(
    row: &DataRow,
    row_x: f64,
    initial_y: f64,
    route_top: f64,
    obstacles: &[FRect],
    out_rows: &mut [OutRow],
    last_fixed_out_index: Option<usize>,
    gap: f64,
) -> Option<f64> {
    let initial_rect = FRect {
        x: row_x,
        y: initial_y,
        w: row.width,
        h: row.height,
    };
    let mut top_edge = f64::INFINITY;
    for obs in obstacles {
        if obs.w <= 0.0 || obs.h <= 0.0 {
            continue;
        }
        if intersects(initial_rect, *obs) {
            top_edge = top_edge.min(obs.y);
        }
    }
    if !top_edge.is_finite() {
        return None;
    }
    let delta = initial_y + row.height - top_edge;
    if delta <= 1e-9 {
        return None;
    }
    let new_y = initial_y - delta;
    if new_y < route_top - 1e-6 {
        return None;
    }
    let mut min_floor = route_top;
    if let Some(index) = last_fixed_out_index {
        let fixed = &out_rows[index];
        min_floor = fixed.y + fixed.h + gap;
    }
    let block_start = last_fixed_out_index.map(|index| index + 1).unwrap_or(0);
    for placed in out_rows.iter().skip(block_start) {
        let shifted_y = placed.y - delta;
        if shifted_y < min_floor - 1e-6 {
            return None;
        }
        let shifted_rect = FRect {
            x: placed.x,
            y: shifted_y,
            w: placed.w,
            h: placed.h,
        };
        if obstacles
            .iter()
            .any(|obs| obs.w > 0.0 && obs.h > 0.0 && intersects(shifted_rect, *obs))
        {
            return None;
        }
    }
    if block_start >= out_rows.len() && new_y < min_floor - 1e-6 {
        return None;
    }
    let current_rect = FRect {
        x: row_x,
        y: new_y,
        w: row.width,
        h: row.height,
    };
    if obstacles
        .iter()
        .any(|obs| obs.w > 0.0 && obs.h > 0.0 && intersects(current_rect, *obs))
    {
        return None;
    }
    for shifting in out_rows.iter_mut().skip(block_start) {
        shifting.y -= delta;
        for entry in &mut shifting.entries {
            entry.rect.y -= delta;
        }
    }
    Some(new_y)
}

#[allow(clippy::too_many_arguments)]
fn layout_zone(
    zone: &str,
    rows_in: &[Vec<TokenNode>],
    k: u32,
    factor: f64,
    geo: &Geo,
    guided: bool,
    obstacles: &[FRect],
    fixed_rect_by_key: &BTreeMap<String, FRect>,
) -> ZoneLayout {
    let fixed_rect_of = |node: &TokenNode| -> Option<FRect> {
        if !node.is_fixed_obstacle() {
            return None;
        }
        if let Some(rect) = fixed_rect_by_key.get(&node.key) {
            return Some(*rect);
        }
        resolve_lock_rect(&node.token, geo.sw, geo.sh, geo.scale)
    };
    let build_rows = |use_fixed: bool| -> Vec<DataRow> {
        let mut list = Vec::new();
        for row in rows_in.iter() {
            if row.is_empty() {
                continue;
            }
            let mut entries = Vec::new();
            let mut width = 0.0;
            let mut height = 0.0_f64;
            for (col_index, node) in row.iter().enumerate() {
                let fixed = if use_fixed { fixed_rect_of(node) } else { None };
                let (w, h) = if let Some(rect) = fixed {
                    (rect.w, rect.h)
                } else {
                    size_at_factor(node, k, factor, geo)
                };
                entries.push(RowEntry {
                    node: node.clone(),
                    size: (w, h),
                    fixed_rect: fixed,
                    col_index,
                });
                width += w;
                if col_index > 0 {
                    width += geo.gap;
                }
                height = height.max(h);
            }
            let has_fixed = entries.iter().any(|entry| entry.fixed_rect.is_some());
            list.push(DataRow {
                entries,
                width,
                height,
                has_fixed,
            });
        }
        list
    };
    let nominal_rows = build_rows(false);
    let rows = build_rows(true);
    if rows.is_empty() {
        return ZoneLayout {
            rows: Vec::new(),
            unplaced: Vec::new(),
        };
    }
    let mut total_w = 0.0_f64;
    let mut total_h = 0.0;
    for (index, row) in nominal_rows.iter().enumerate() {
        total_w = total_w.max(row.width);
        total_h += row.height;
        if index > 0 {
            total_h += geo.gap;
        }
    }
    let (start_x, content_y) = if guided {
        let start_x = if side_zone_side(zone) == Some("left") {
            geo.guides.left_x as f64
        } else {
            geo.guides.right_x as f64
        };
        let content_y = if is_new_side_zone(zone) {
            let region = region_for(zone, geo);
            region.y + ((region.h - total_h) / 2.0).floor()
        } else {
            (geo.guides.center_y as f64 - total_h / 2.0).round()
        };
        (start_x, content_y)
    } else {
        let region = region_for(zone, geo);
        (
            region.x + ((region.w - total_w).max(0.0) / 2.0).floor(),
            region.y + ((region.h - total_h).max(0.0) / 2.0).floor(),
        )
    };
    let mut nominal_row_ys = Vec::with_capacity(nominal_rows.len());
    let mut nominal_cursor = content_y;
    for row in &nominal_rows {
        nominal_row_ys.push(nominal_cursor);
        nominal_cursor += row.height + geo.gap;
    }
    let region = region_for(zone, geo);
    let route_column = if is_new_side_zone(zone) && !guided {
        side_zone_side(zone)
            .and_then(|side| geo.side_columns.get(side))
            .copied()
            .unwrap_or(region)
    } else {
        region
    };
    let route_top = if guided { 0.0 } else { route_column.y };
    let route_bottom = if guided {
        geo.sh
    } else {
        route_column.y + route_column.h
    };
    let mut cursor_y = content_y;
    let mut last_fixed_out_index: Option<usize> = None;
    let mut out_rows: Vec<OutRow> = Vec::new();
    let mut unplaced: Vec<UnplacedRow> = Vec::new();
    let make_entry = |entry: &RowEntry, x: f64, y: f64| OutEntry {
        node: entry.node.clone(),
        rect: FRect {
            x,
            y,
            w: entry.size.0,
            h: entry.size.1,
        },
        col_index: entry.col_index,
    };
    // A mixed row (some tokens position-locked, some not) gets its geometry
    // from the locked anchor. Its unlocked tokens are still real row content,
    // so reserve their rects before laying out the other unlocked rows.
    let read_fixed_row = |row: &DataRow| -> Option<(OutRow, Vec<FRect>)> {
        let mut first_fixed = None;
        let mut offset_x = 0.0;
        for candidate in &row.entries {
            if let Some(rect) = candidate.fixed_rect {
                first_fixed = Some((candidate, rect));
                break;
            }
            offset_x += candidate.size.0 + geo.gap;
        }
        let (first, fixed_rect) = first_fixed?;
        let offset_y = ((row.height - first.size.1) / 2.0).trunc();
        let fixed_row_x = fixed_rect.x - offset_x;
        let fixed_row_y = fixed_rect.y - offset_y;
        let mut fixed_entries = Vec::new();
        let mut reserved = Vec::new();
        let mut fx = fixed_row_x;
        for entry in &row.entries {
            if entry.fixed_rect.is_none() {
                let dst_y = fixed_row_y + ((row.height - entry.size.1) / 2.0).trunc();
                let out = make_entry(entry, fx, dst_y);
                reserved.push(out.rect);
                fixed_entries.push(out);
            }
            fx += entry.size.0 + geo.gap;
        }
        Some((
            OutRow {
                x: fixed_row_x,
                y: fixed_row_y,
                w: row.width,
                h: row.height,
                entries: fixed_entries,
            },
            reserved,
        ))
    };
    let fixed_rows: Vec<Option<(OutRow, Vec<FRect>)>> = rows
        .iter()
        .map(|row| row.has_fixed.then(|| read_fixed_row(row)).flatten())
        .collect();
    let mut effective_obstacles = obstacles.to_vec();
    for (_, reserved) in fixed_rows.iter().flatten() {
        effective_obstacles.extend(reserved.iter().copied());
    }
    let obstacles = &effective_obstacles[..];
    // Free rows immediately above a fixed row pack against it with the normal
    // row gap. Without this, rows before a locked obstacle stay centred for
    // the whole zone height (or drift away when another row is pushed below),
    // leaving an oversized gap above the fixed row.
    let mut planned_y: Vec<Option<f64>> = vec![None; rows.len()];
    for (fixed_index, fixed_row) in fixed_rows.iter().enumerate() {
        let Some((fixed_out, _)) = fixed_row else {
            continue;
        };
        let mut block_start = fixed_index;
        while block_start > 0 && fixed_rows[block_start - 1].is_none() {
            block_start -= 1;
        }
        if block_start == fixed_index {
            continue;
        }
        let mut ys = vec![0.0; fixed_index - block_start];
        let mut bottom = fixed_out.y - geo.gap;
        let mut fits = true;
        for index in (block_start..fixed_index).rev() {
            let row = &rows[index];
            let y = bottom - row.height;
            if y < route_top - 1e-6 || y + row.height > route_bottom + 1e-6 {
                fits = false;
                break;
            }
            let rect = FRect {
                x: start_x,
                y,
                w: row.width,
                h: row.height,
            };
            if obstacles
                .iter()
                .any(|obs| obs.w > 0.0 && obs.h > 0.0 && intersects(rect, *obs))
            {
                fits = false;
                break;
            }
            ys[index - block_start] = y;
            bottom = y - geo.gap;
        }
        if fits {
            for (offset, y) in ys.into_iter().enumerate() {
                planned_y[block_start + offset] = Some(y);
            }
        }
    }
    for (row_index, row) in rows.iter().enumerate() {
        let row_x = start_x;
        if let Some((fixed_out, _)) = &fixed_rows[row_index] {
            out_rows.push(fixed_out.clone());
            last_fixed_out_index = Some(out_rows.len() - 1);
            cursor_y = cursor_y.max(fixed_out.y + fixed_out.h + geo.gap);
            continue;
        }
        if let Some(py) = planned_y[row_index] {
            let mut entries = Vec::new();
            let mut px = row_x;
            for entry in &row.entries {
                let dst_y = py + ((row.height - entry.size.1) / 2.0).trunc();
                entries.push(make_entry(entry, px, dst_y));
                px += entry.size.0 + geo.gap;
            }
            out_rows.push(OutRow {
                x: row_x,
                y: py,
                w: row.width,
                h: row.height,
                entries,
            });
            cursor_y = cursor_y.max(py + row.height + geo.gap);
            continue;
        }
        let initial_y = cursor_y;
        let mut y = initial_y;
        let mut placed_y: Option<f64> = None;
        let mut tried_above = false;
        let mut guard = 0usize;
        let nominal_y = nominal_row_ys.get(row_index).copied().unwrap_or(content_y);
        while guard < 4096 {
            guard += 1;
            let candidate = FRect {
                x: row_x,
                y,
                w: row.width,
                h: row.height,
            };
            let mut hit = false;
            let mut next_y = y;
            for obs in obstacles {
                if obs.w <= 0.0 || obs.h <= 0.0 {
                    continue;
                }
                if !intersects(candidate, *obs) {
                    continue;
                }
                hit = true;
                let bottom = obs.y + obs.h;
                if bottom > next_y + 1e-9 {
                    next_y = bottom;
                }
            }
            if hit && !tried_above {
                tried_above = true;
                let min_y = if out_rows.is_empty() {
                    route_top
                } else {
                    cursor_y
                };
                if let Some(above) = try_fit_above_free(
                    row,
                    row_x,
                    initial_y,
                    min_y,
                    route_top,
                    route_bottom,
                    obstacles,
                    geo.gap,
                ) {
                    placed_y = Some(above);
                    break;
                }
            }
            if !hit {
                let inside_bounds = y >= route_top - 1e-6 && y + row.height <= route_bottom + 1e-6;
                if inside_bounds || obstacles.is_empty() {
                    placed_y = Some(y);
                    break;
                }
                if let Some(cy) = find_free_candidate(
                    row,
                    row_x,
                    nominal_y,
                    cursor_y,
                    route_top,
                    route_bottom,
                    obstacles,
                    &out_rows,
                    geo.gap,
                ) {
                    placed_y = Some(cy);
                    break;
                }
                placed_y = Some(y);
                break;
            }
            if next_y <= y {
                next_y = y + 1.0;
            }
            if next_y + row.height > route_bottom + 1e-6 || next_y < route_top - 1e-6 {
                if let Some(cy) = find_free_candidate(
                    row,
                    row_x,
                    nominal_y,
                    cursor_y,
                    route_top,
                    route_bottom,
                    obstacles,
                    &out_rows,
                    geo.gap,
                ) {
                    placed_y = Some(cy);
                    break;
                }
                break;
            }
            y = next_y;
        }
        if let Some(py) = placed_y {
            if py > initial_y + 1e-6
                && !remaining_flow_fits_below(
                    row_index,
                    py + row.height + geo.gap,
                    &rows,
                    route_bottom,
                    geo.gap,
                )
            {
                if let Some(fitted) = try_fit_above(
                    row,
                    row_x,
                    initial_y,
                    route_top,
                    obstacles,
                    &mut out_rows,
                    last_fixed_out_index,
                    geo.gap,
                ) {
                    placed_y = Some(fitted);
                }
            }
        } else if let Some(fitted) = try_fit_above(
            row,
            row_x,
            initial_y,
            route_top,
            obstacles,
            &mut out_rows,
            last_fixed_out_index,
            geo.gap,
        ) {
            placed_y = Some(fitted);
        }
        if let Some(py) = placed_y {
            let mut entries = Vec::new();
            let mut px = row_x;
            for entry in &row.entries {
                let dst_y = py + ((row.height - entry.size.1) / 2.0).trunc();
                entries.push(make_entry(entry, px, dst_y));
                px += entry.size.0 + geo.gap;
            }
            out_rows.push(OutRow {
                x: row_x,
                y: py,
                w: row.width,
                h: row.height,
                entries,
            });
            cursor_y = py + row.height + geo.gap;
        } else {
            let max_attempt = (route_bottom - row.height).max(route_top);
            let attempt_y = nominal_y.clamp(route_top, max_attempt);
            let mut entries = Vec::new();
            let mut px = row_x;
            for entry in &row.entries {
                let dst_y = attempt_y + ((row.height - entry.size.1) / 2.0).trunc();
                let mut out = make_entry(entry, px, dst_y);
                out.rect.y = dst_y;
                entries.push(out);
                px += entry.size.0 + geo.gap;
            }
            unplaced.push(UnplacedRow { entries });
        }
    }
    ZoneLayout {
        rows: out_rows,
        unplaced,
    }
}

fn detect_conflicts(
    placements: &[FlowPlacement],
    unplaced: &[FlowPlacement],
    geo: &Geo,
    guided: bool,
) -> Vec<FlowConflict> {
    let mut conflicts = Vec::new();
    for placement in placements {
        let rect = FRect::from_flow(placement.rect);
        let mut reasons = Vec::new();
        let overlaps_game = geo.game.is_some_and(|game| intersects(rect, game));
        let out_of_screen =
            rect.x < 0.0 || rect.y < 0.0 || rect.right() > geo.sw || rect.bottom() > geo.sh;
        if overlaps_game {
            reasons.push("overlaps game band".to_string());
        }
        if out_of_screen {
            reasons.push("outside the screen".to_string());
        }
        if guided && is_side_zone(&placement.zone) {
            let (w, h) = shared_guide_avail(&placement.zone, geo);
            let bound = if side_zone_side(&placement.zone) == Some("left") {
                FRect {
                    x: geo.guides.left_x as f64,
                    y: geo.gap,
                    w,
                    h,
                }
            } else {
                FRect {
                    x: geo.guides.right_x as f64,
                    y: geo.gap,
                    w,
                    h,
                }
            };
            let outside = rect.x < bound.x - 0.5
                || rect.right() > bound.right() + 1.0
                || rect.y < 0.0
                || rect.bottom() > geo.sh;
            if outside {
                reasons.push("outside the guide/zone area".to_string());
            }
        }
        if FIELD_ZONE_KEYS.contains(&placement.zone.as_str()) {
            let field = region_for(&placement.zone, geo);
            let outside = rect.x < field.x - 0.5
                || rect.right() > field.right() + 1.0
                || rect.y < field.y - 0.5
                || rect.bottom() > field.bottom() + 1.0;
            if outside {
                reasons.push("outside the field".to_string());
            }
        }
        if reasons.is_empty() {
            continue;
        }
        conflicts.push(FlowConflict {
            kind: FlowConflictKind::Bounds,
            zone: placement.zone.clone(),
            widget: placement.widget.clone(),
            uid: placement.uid.clone(),
            rect: placement.rect,
            other_widget: None,
            other_uid: None,
            other_zone: None,
            overlaps_game,
            out_of_screen,
            unplaced: false,
            message: format!(
                "Conflict: {} ({}) {} (not moved)",
                placement.widget,
                placement.zone,
                reasons.join(" / ")
            ),
            reasons,
        });
    }
    for (index, a) in placements.iter().enumerate() {
        for b in placements.iter().skip(index + 1) {
            let ra = FRect::from_flow(a.rect);
            let rb = FRect::from_flow(b.rect);
            if !intersects(ra, rb) {
                continue;
            }
            conflicts.push(FlowConflict {
                kind: FlowConflictKind::Overlap,
                zone: a.zone.clone(),
                widget: a.widget.clone(),
                uid: a.uid.clone(),
                rect: a.rect,
                other_widget: Some(b.widget.clone()),
                other_uid: b.uid.clone(),
                other_zone: Some(b.zone.clone()),
                overlaps_game: false,
                out_of_screen: false,
                unplaced: false,
                reasons: vec![format!("overlaps {} ({})", b.widget, b.zone)],
                message: format!(
                    "Conflict: {} ({}) overlaps {} ({}) (token overlap)",
                    a.widget, a.zone, b.widget, b.zone
                ),
            });
        }
    }
    for placement in unplaced {
        conflicts.push(FlowConflict {
            kind: FlowConflictKind::Obstacle,
            zone: placement.zone.clone(),
            widget: placement.widget.clone(),
            uid: placement.uid.clone(),
            rect: placement.rect,
            other_widget: None,
            other_uid: None,
            other_zone: None,
            overlaps_game: false,
            out_of_screen: false,
            unplaced: true,
            reasons: vec!["no free space (obstacle)".to_string()],
            message: format!(
                "Conflict: {} ({}) no free space (obstacle) – not placed locally",
                placement.widget, placement.zone
            ),
        });
    }
    conflicts
}

#[allow(clippy::too_many_arguments)]
fn layout_engine(
    mode: &str,
    sw: f64,
    sh: f64,
    scale: f64,
    game: Option<FRect>,
    widgets: &[WidgetSpec],
    flow: &ProjectorFlow,
    layout: ProjectorLayout,
) -> FlowLayout {
    let specs: BTreeMap<String, &WidgetSpec> = widgets
        .iter()
        .map(|spec| (spec.name().to_string(), spec))
        .collect();
    let mut geo = build_geo(flow, sw, sh, scale, game, layout);
    let mut zones = build_nodes(flow, &specs);
    let mut natural_sizes = BTreeMap::new();
    for rows in zones.values() {
        for row in rows {
            for node in row {
                if node.token.kind == FlowTokenKind::Widget {
                    natural_sizes
                        .entry(node.token.widget.clone())
                        .or_insert(FlowSize {
                            w: node.base.0,
                            h: node.base.1,
                        });
                }
            }
        }
    }
    let available: Vec<&str> = match geo.orientation {
        FlowOrientation::LeftRight => SIDE_ZONE_KEYS.to_vec(),
        FlowOrientation::AboveBelow => FIELD_ZONE_KEYS.to_vec(),
    };
    let side_keys: Vec<&str> = SIDE_ZONE_KEYS
        .iter()
        .chain(LEGACY_SIDE_ZONE_KEYS.iter())
        .copied()
        .collect();
    let raw_has_side = zone_has_tokens(&zones, &side_keys);
    let raw_has_fields = zone_has_tokens(&zones, &FIELD_ZONE_KEYS);
    if geo.orientation == FlowOrientation::LeftRight && !raw_has_side && raw_has_fields {
        migrate_zones(
            &mut zones,
            FlowOrientation::AboveBelow,
            FlowOrientation::LeftRight,
        );
        geo.guided = false;
    } else if geo.orientation == FlowOrientation::AboveBelow && !raw_has_fields && raw_has_side {
        migrate_zones(
            &mut zones,
            FlowOrientation::LeftRight,
            FlowOrientation::AboveBelow,
        );
        geo.guided = false;
    } else if geo.orientation == FlowOrientation::LeftRight {
        migrate_legacy_node_sides(&mut zones);
        geo.guided = raw_has_side || !raw_has_fields;
    } else {
        geo.guided = false;
    }
    let guided = geo.guided;
    let mut warnings = Vec::new();
    if geo.side_score <= 0.0 && geo.field_score <= 0.0 {
        warnings.push(
            "Neither side columns nor 2×3 fields are usable – the game window covers the screen; \
             fallback/conflict visible."
                .to_string(),
        );
    }
    let mut total_tokens = 0usize;
    for key in &available {
        if let Some(rows) = zones.get(*key) {
            total_tokens += rows.iter().map(Vec::len).sum::<usize>();
        }
    }
    let fixed_entries = collect_fixed_entries(&zones, &available, &geo);
    let has_fixed = !fixed_entries.is_empty();
    let mut k = 1u32;
    if total_tokens > 0 {
        let f2 = fit_raw_for_zones(&zones, 2, &geo, &available, guided);
        if f2 >= 1.0 - 1e-9 {
            k = 2;
        }
    }
    let mut factor = if total_tokens > 0 {
        fit_raw_for_zones(&zones, k, &geo, &available, guided).min(1.0)
    } else if has_fixed {
        1.0
    } else {
        0.0
    };
    let mut dropped = Vec::new();
    if total_tokens > 0 && factor < MIN_SLOT_SCALE - 1e-9 {
        let mut guard = 0usize;
        while total_tokens > 0 && factor < MIN_SLOT_SCALE - 1e-9 && guard < 40 {
            guard += 1;
            let Some((zone, row_index, col_index, _)) = find_largest_token(&zones, &available)
            else {
                warnings.push(
                    "Protected tokens (position/size locked) do not fit with f≥MIN_SLOT_SCALE – \
                     not dropped/changed; conflict visible."
                        .to_string(),
                );
                break;
            };
            let removed = {
                let rows = zones.get_mut(&zone).expect("zone exists");
                if let Some(row) = rows.get_mut(row_index) {
                    if col_index < row.len() {
                        let removed = row.remove(col_index);
                        if row.is_empty() {
                            rows.remove(row_index);
                        }
                        Some(removed)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            let Some(node) = removed else {
                break;
            };
            dropped.push(FlowDropped {
                zone: zone.clone(),
                widget: node.token.widget.clone(),
                kind: node.token.kind,
            });
            if node.token.kind == FlowTokenKind::Widget {
                warnings.push(format!(
                    "{} does not fit in mode {}",
                    node.token.widget, mode
                ));
            } else {
                warnings.push(format!(
                    "Gap ({}) does not fit in mode {}",
                    node.token.widget, mode
                ));
            }
            total_tokens -= 1;
            factor = if total_tokens > 0 {
                fit_raw_for_zones(&zones, k, &geo, &available, guided).min(1.0)
            } else if has_fixed {
                1.0
            } else {
                0.0
            };
        }
    }
    let mut fixed_rect_by_key: BTreeMap<String, FRect> = BTreeMap::new();
    let mut layout_obstacles: Vec<FRect> = Vec::new();
    let mut fixed_entries = fixed_entries;
    if has_fixed {
        let mut nominal_by_key: BTreeMap<String, FRect> = BTreeMap::new();
        for key in &available {
            if let Some(rows) = zones.get(*key) {
                let map = nominal_flow_rects(key, rows, k, factor, &geo, guided);
                for (token_key, rect) in map {
                    nominal_by_key.insert(token_key, rect);
                }
            }
        }
        for fe in &mut fixed_entries {
            if let Some(nominal) = nominal_by_key.get(&fe.node.key) {
                if let Some(output) = &fe.node.token.lock_output {
                    if (output.w as f64 != sw || output.h as f64 != sh)
                        && (fe.rect.x - nominal.x).abs() <= 2.0
                        && (fe.rect.y - nominal.y).abs() <= 2.0
                        && (fe.rect.w - nominal.w).abs() <= 2.0
                        && (fe.rect.h - nominal.h).abs() <= 2.0
                    {
                        fe.rect = *nominal;
                    }
                }
            }
            fixed_rect_by_key.insert(fe.node.key.clone(), fe.rect);
            layout_obstacles.push(fe.rect);
        }
    }
    let mut fixed_by_zone: BTreeMap<String, Vec<FixedEntry>> = BTreeMap::new();
    for fe in &fixed_entries {
        fixed_by_zone
            .entry(fe.zone.clone())
            .or_default()
            .push(fe.clone());
    }
    let mut placements: Vec<FlowPlacement> = Vec::new();
    let mut unplaced_placements: Vec<FlowPlacement> = Vec::new();
    let mut rects_by_uid: BTreeMap<String, FlowRect> = BTreeMap::new();
    let mut rects: BTreeMap<String, FlowRect> = BTreeMap::new();
    let mut zone_obstacles: Vec<FRect> = Vec::new();
    let cross_zone_avoidance = geo.orientation == FlowOrientation::LeftRight;
    for key in &available {
        let rows = zones.get(*key).cloned().unwrap_or_default();
        let cross_obstacles = cross_zone_avoidance.then(|| {
            layout_obstacles
                .iter()
                .copied()
                .chain(
                    fixed_entries
                        .iter()
                        .filter(|entry| entry.zone != *key)
                        .map(|entry| entry.rect.inflate(geo.gap)),
                )
                .chain(zone_obstacles.iter().copied())
                .collect::<Vec<_>>()
        });
        let obstacles: &[FRect] = match &cross_obstacles {
            Some(obstacles) => obstacles,
            None => &layout_obstacles,
        };
        let zl = layout_zone(
            key,
            &rows,
            k,
            factor,
            &geo,
            guided,
            obstacles,
            &fixed_rect_by_key,
        );
        for (row_index, row) in zl.rows.iter().enumerate() {
            for entry in &row.entries {
                let rect = entry.rect.to_flow();
                let placement = FlowPlacement {
                    zone: key.to_string(),
                    widget: entry.node.token.widget.clone(),
                    uid: entry.node.token.uid.clone(),
                    kind: entry.node.token.kind,
                    rect,
                    locks: entry.node.token.locks,
                    fixed: false,
                    position_locked: false,
                    unplaced: false,
                    row_index,
                    col_index: entry.col_index,
                };
                placements.push(placement);
                rects_by_uid.insert(entry.node.key.clone(), rect);
                if entry.node.token.kind == FlowTokenKind::Widget
                    || !rects.contains_key(&entry.node.token.widget)
                {
                    rects.insert(entry.node.token.widget.clone(), rect);
                }
            }
        }
        for failed in &zl.unplaced {
            for entry in &failed.entries {
                let rect = entry.rect.to_flow();
                unplaced_placements.push(FlowPlacement {
                    zone: key.to_string(),
                    widget: entry.node.token.widget.clone(),
                    uid: entry.node.token.uid.clone(),
                    kind: entry.node.token.kind,
                    rect,
                    locks: entry.node.token.locks,
                    fixed: false,
                    position_locked: false,
                    unplaced: true,
                    row_index: 0,
                    col_index: entry.col_index,
                });
            }
        }
        if let Some(fixed) = fixed_by_zone.get(*key) {
            for fe in fixed {
                let rect = fe.rect.to_flow();
                placements.push(FlowPlacement {
                    zone: fe.zone.clone(),
                    widget: fe.node.token.widget.clone(),
                    uid: fe.node.token.uid.clone(),
                    kind: fe.node.token.kind,
                    rect,
                    locks: fe.node.token.locks,
                    fixed: true,
                    position_locked: true,
                    unplaced: false,
                    row_index: fe.row_index,
                    col_index: fe.col_index,
                });
                rects_by_uid.insert(fe.node.key.clone(), rect);
                if fe.node.token.kind == FlowTokenKind::Widget
                    || !rects.contains_key(&fe.node.token.widget)
                {
                    rects.insert(fe.node.token.widget.clone(), rect);
                }
            }
        }
        if cross_zone_avoidance {
            for row in &zl.rows {
                for entry in &row.entries {
                    zone_obstacles.push(entry.rect.inflate(geo.gap));
                }
            }
        }
    }
    // Fixed entries may target a zone not in `available` only in degenerate
    // migrations; include them anyway so locked tokens never disappear.
    for fe in &fixed_entries {
        if available.contains(&fe.zone.as_str()) {
            continue;
        }
        let rect = fe.rect.to_flow();
        placements.push(FlowPlacement {
            zone: fe.zone.clone(),
            widget: fe.node.token.widget.clone(),
            uid: fe.node.token.uid.clone(),
            kind: fe.node.token.kind,
            rect,
            locks: fe.node.token.locks,
            fixed: true,
            position_locked: true,
            unplaced: false,
            row_index: fe.row_index,
            col_index: fe.col_index,
        });
        rects_by_uid.insert(fe.node.key.clone(), rect);
        rects.insert(fe.node.token.widget.clone(), rect);
    }
    let conflicts = detect_conflicts(&placements, &unplaced_placements, &geo, guided);
    for conflict in &conflicts {
        warnings.push(conflict.message.clone());
    }
    let mut zone_regions = BTreeMap::new();
    for key in ALL_ZONE_KEYS {
        zone_regions.insert(key.to_string(), region_for(key, &geo).to_flow());
    }
    let mut field_boxes = BTreeMap::new();
    for key in FIELD_ZONE_KEYS {
        field_boxes.insert(key.to_string(), region_for(key, &geo).to_flow());
    }
    let metrics = FlowMetrics {
        output_w: sw.round() as u32,
        output_h: sh.round() as u32,
        scale,
        gap_px: geo.gap,
        factor,
        k,
        orientation: geo.orientation,
        guided,
        guides: geo.guides,
        game: geo.game.map(FRect::to_flow),
        clearances: geo.clearances,
        zones: zone_regions,
        fields: field_boxes,
        side_score: geo.side_score,
        field_score: geo.field_score,
    };
    FlowLayout {
        metrics,
        factor,
        k,
        rects_by_uid,
        rects,
        natural_sizes,
        placements,
        conflicts,
        dropped,
        warnings,
    }
}

/// Compute the complete token-flow layout, metrics and conflicts without
/// building panes.
pub fn compute_flow_layout(
    mode: &str,
    monitor: (u32, u32),
    game: Option<Rect>,
    widgets: &[WidgetSpec],
    flow: &ProjectorFlow,
    layout: ProjectorLayout,
) -> FlowLayout {
    let game = game.map(|rect| {
        let [x, y, w, h] = rect.to_array();
        FRect {
            x: x as f64,
            y: y as f64,
            w: w as f64,
            h: h as f64,
        }
    });
    let scale = monitor.1 as f64 / REF_H;
    layout_engine(
        mode,
        monitor.0 as f64,
        monitor.1 as f64,
        scale,
        game,
        widgets,
        flow,
        layout,
    )
}

/// Place widgets through the token-flow engine. Legacy [`crate::projector::place`]
/// remains the fallback when no flow is configured.
pub fn place_with_flow(
    mode: &str,
    monitor: (u32, u32),
    game: Option<Rect>,
    widgets: &[WidgetSpec],
    flow: &ProjectorFlow,
    layout: ProjectorLayout,
) -> (Vec<PlacedPane>, Vec<String>) {
    let result = compute_flow_layout(mode, monitor, game, widgets, flow, layout);
    let specs: BTreeMap<String, &WidgetSpec> = widgets
        .iter()
        .map(|spec| (spec.name().to_string(), spec))
        .collect();
    let mut warnings = result.warnings;
    let mut panes_by_name: BTreeMap<String, PlacedPane> = BTreeMap::new();
    for placement in &result.placements {
        if placement.unplaced
            || placement.kind != FlowTokenKind::Widget
            || placement.widget == "game"
        {
            continue;
        }
        let Some(spec) = specs.get(&placement.widget) else {
            let message = format!(
                "widget {} has no source in mode {} and is not rendered",
                placement.widget, mode
            );
            if !warnings.contains(&message) {
                warnings.push(message);
            }
            continue;
        };
        if spec.is_game() {
            continue;
        }
        panes_by_name.insert(
            placement.widget.clone(),
            spec.flow_pane(
                [placement.rect.x, placement.rect.y],
                [placement.rect.w, placement.rect.h],
                monitor.1,
            ),
        );
    }
    let mut panes = Vec::new();
    for spec in widgets {
        if spec.is_game() {
            panes.push(spec.game_flow_pane(monitor));
            continue;
        }
        if let Some(pane) = panes_by_name.remove(spec.name()) {
            panes.push(pane);
        }
    }
    (panes, warnings)
}

/// Resize a widget token to a requested output-pixel target while preserving
/// its current aspect ratio. The stored logical size is height-normalized
/// (1080p base); rendering scales it uniformly with the output height.
pub fn resize_flow_token(
    flow: &mut ProjectorFlow,
    layout: &FlowLayout,
    uid: &str,
    target_output: (f64, f64),
) -> Result<bool, String> {
    let Some((zone, row, col)) = flow_token_location(flow, uid) else {
        return Err(format!("Token not found: {uid}"));
    };
    let token = &flow.zones[&zone][row][col];
    if token.kind != FlowTokenKind::Widget {
        return Err("Only widgets can be resized.".to_string());
    }
    if token.locks.position {
        return Err("Position is locked – unlock it first.".to_string());
    }
    if token.locks.size {
        return Err("Size is locked – unlock it first.".to_string());
    }
    if !target_output.0.is_finite()
        || !target_output.1.is_finite()
        || target_output.0 <= 0.0
        || target_output.1 <= 0.0
    {
        return Err("Target size must be positive and finite.".to_string());
    }
    let scale = layout.metrics.scale;
    if !scale.is_finite() || scale <= 0.0 {
        return Err("Layout scale is invalid.".to_string());
    }
    let current = layout
        .placements
        .iter()
        .find(|placement| {
            !placement.unplaced
                && placement.kind == FlowTokenKind::Widget
                && placement.uid.as_deref() == Some(uid)
        })
        .map(|placement| (placement.rect.w as f64, placement.rect.h as f64))
        .filter(|(w, h)| *w > 0.0 && *h > 0.0 && w.is_finite() && h.is_finite())
        .or_else(|| {
            token
                .size
                .map(|size| (size.w * scale, size.h * scale))
                .or_else(|| {
                    layout
                        .natural_sizes
                        .get(&token.widget)
                        .map(|base| (base.w * scale, base.h * scale))
                })
                .or_else(|| widget_base(&token.widget).map(|base| (base.0 * scale, base.1 * scale)))
        })
        .filter(|(w, h)| *w > 0.0 && *h > 0.0 && w.is_finite() && h.is_finite())
        .ok_or_else(|| format!("Current size not available: {uid}"))?;
    let sx = target_output.0 / current.0;
    let sy = target_output.1 / current.1;
    let raw_scale = if (sx - 1.0).abs() >= (sy - 1.0).abs() {
        sx
    } else {
        sy
    };
    let min_scale =
        (MIN_FLOW_TOKEN_OUTPUT_PX / current.0).max(MIN_FLOW_TOKEN_OUTPUT_PX / current.1);
    let max_scale = (layout.metrics.output_w as f64 / current.0)
        .min(layout.metrics.output_h as f64 / current.1);
    let factor = raw_scale.max(min_scale).min(max_scale);
    let round_logical = |value: f64| (value * 1_000_000.0).round() / 1_000_000.0;
    let logical = FlowSize {
        w: round_logical(current.0 * factor / scale),
        h: round_logical(current.1 * factor / scale),
    };
    let unchanged = match token.size {
        Some(size) => (logical.w - size.w).abs() <= 0.01 && (logical.h - size.h).abs() <= 0.01,
        None => match layout.natural_sizes.get(&token.widget) {
            Some(base) => (logical.w - base.w).abs() <= 0.01 && (logical.h - base.h).abs() <= 0.01,
            None => widget_base(&token.widget).is_some_and(|base| {
                (logical.w - base.0).abs() <= 0.01 && (logical.h - base.1).abs() <= 0.01
            }),
        },
    };
    if unchanged {
        return Ok(false);
    }
    let mut next = flow.clone();
    let target = next
        .zones
        .get_mut(&zone)
        .and_then(|rows| rows.get_mut(row))
        .and_then(|row| row.get_mut(col))
        .ok_or_else(|| format!("Token not found: {uid}"))?;
    target.size = Some(logical);
    validate_flow(&next)?;
    *flow = next;
    Ok(true)
}

/// Clear a token's custom size so it returns to its natural widget base size.
pub fn reset_flow_token_size(flow: &mut ProjectorFlow, uid: &str) -> Result<bool, String> {
    let Some((zone, row, col)) = flow_token_location(flow, uid) else {
        return Err(format!("Token not found: {uid}"));
    };
    let token = &flow.zones[&zone][row][col];
    if token.locks.position {
        return Err("Position is locked – unlock it first.".to_string());
    }
    if token.locks.size {
        return Err("Size is locked – unlock it first.".to_string());
    }
    if token.size.is_none() {
        return Ok(false);
    }
    let mut next = flow.clone();
    let target = next
        .zones
        .get_mut(&zone)
        .and_then(|rows| rows.get_mut(row))
        .and_then(|row| row.get_mut(col))
        .ok_or_else(|| format!("Token not found: {uid}"))?;
    target.size = None;
    validate_flow(&next)?;
    *flow = next;
    Ok(true)
}

/// Capture a position lock for `token_uid` from the current layout.
///
/// The logical reference rect is computed at scale 1 on the logical screen width
/// (`SW / scale`) so repeated output-resolution round-trips do not leak rounding
/// drift.
pub fn capture_lock_rect(
    mode: &str,
    monitor: (u32, u32),
    game: Option<Rect>,
    widgets: &[WidgetSpec],
    flow: &ProjectorFlow,
    layout: ProjectorLayout,
    token_uid: &str,
) -> Option<LockCapture> {
    let current = compute_flow_layout(mode, monitor, game, widgets, flow, layout);
    let current_placement = current.placements.iter().find(|placement| {
        !placement.unplaced
            && placement.kind == FlowTokenKind::Widget
            && placement.uid.as_deref() == Some(token_uid)
    })?;
    let current_rect = FRect::from_flow(current_placement.rect);
    let scale = monitor.1 as f64 / REF_H;
    let logical_w = monitor.0 as f64 / scale;
    let ref_game = game.map(|rect| {
        let [x, y, w, h] = rect.to_array();
        FRect {
            x: (x as f64 / scale).round(),
            y: (y as f64 / scale).round(),
            w: (w as f64 / scale).round(),
            h: (h as f64 / scale).round(),
        }
    });
    let reference = layout_engine(mode, logical_w, REF_H, 1.0, ref_game, widgets, flow, layout);
    let ref_placement = reference.placements.iter().find(|placement| {
        !placement.unplaced
            && placement.kind == FlowTokenKind::Widget
            && placement.uid.as_deref() == Some(token_uid)
    })?;
    let ref_rect = FRect::from_flow(ref_placement.rect);
    let lock_rect = FlowLockRect {
        x: ref_rect.x / logical_w,
        y: ref_rect.y / REF_H,
        w: ref_rect.w / REF_H,
        h: ref_rect.h / REF_H,
    };
    let zone = current_placement.zone.as_str();
    let guided = current.metrics.guided && is_side_zone(zone);
    let (anchor_frac_x, offset_x_logical) = if guided {
        let left = side_zone_side(zone) == Some("left");
        let frac = if left { flow.left_x } else { flow.right_x };
        let guide_px = if left {
            current.metrics.guides.left_x as f64
        } else {
            current.metrics.guides.right_x as f64
        };
        (frac, (current_rect.x - guide_px) / scale)
    } else {
        let region = current
            .metrics
            .fields
            .get(zone)
            .or_else(|| current.metrics.zones.get(zone))
            .copied()
            .unwrap_or(FlowRect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            });
        let anchor_px = region.x as f64 + region.w as f64 / 2.0;
        (
            anchor_px / monitor.0 as f64,
            (current_rect.x - anchor_px) / scale,
        )
    };
    let lock_output = FlowLockOutput {
        w: monitor.0,
        h: monitor.1,
        rect: Some(FlowLockRect {
            x: current_rect.x,
            y: current_rect.y,
            w: current_rect.w,
            h: current_rect.h,
        }),
        anchor_frac_x: Some(anchor_frac_x),
        offset_x_logical: Some(offset_x_logical),
    };
    Some(LockCapture {
        lock_rect,
        lock_output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        AxisAnchor, AxisMapping, AxisScale, CustomWidget, ModeProjector, ProjectorAnchor,
        ProjectorLayout, ProjectorWidget, RegionMapping,
    };
    use crate::projector::{self, Geometry};

    type RectMap = BTreeMap<String, [i64; 4]>;
    type ScaleCase = ((u32, u32), (u32, u32), RectMap);

    fn specs(names: &[&str], window: (u32, u32), monitor: (u32, u32)) -> Vec<WidgetSpec> {
        let setup = ModeProjector {
            widgets: names
                .iter()
                .map(|name| ProjectorWidget {
                    name: (*name).to_string(),
                    ..ProjectorWidget::default()
                })
                .collect(),
            ..ModeProjector::default()
        };
        let geometry = Geometry {
            window,
            capture: window,
            origin: (0, 0),
            projector: monitor,
        };
        projector::widget_specs(&setup, &geometry, 1)
    }

    fn all_specs(window: (u32, u32), monitor: (u32, u32)) -> Vec<WidgetSpec> {
        specs(
            &[
                "eyeZoom",
                "cCounter",
                "eCounter",
                "coords",
                "pie",
                "piePercent",
            ],
            window,
            monitor,
        )
    }

    fn specs_at_scale(
        names: &[&str],
        window: (u32, u32),
        monitor: (u32, u32),
        gui_scale: u32,
    ) -> Vec<WidgetSpec> {
        let setup = ModeProjector {
            widgets: names
                .iter()
                .map(|name| ProjectorWidget {
                    name: (*name).to_string(),
                    ..ProjectorWidget::default()
                })
                .collect(),
            ..ModeProjector::default()
        };
        let geometry = Geometry {
            window,
            capture: window,
            origin: (0, 0),
            projector: monitor,
        };
        projector::widget_specs(&setup, &geometry, gui_scale)
    }

    fn rect_of(panes: &[PlacedPane], name: &str) -> [i64; 4] {
        let pane = panes
            .iter()
            .find(|pane| pane.name() == name)
            .unwrap_or_else(|| panic!("missing pane {name}"));
        let [x, y] = pane.dst();
        let [w, h] = pane.target_size();
        [x, y, w, h]
    }

    fn boat_game(monitor: (u32, u32)) -> Rect {
        let scale = monitor.1 as f64 / REF_H;
        let w = (384.0 * scale).round() as i64;
        Rect::new((monitor.0 as i64 - w) / 2, 0, w, monitor.1 as i64)
    }

    fn tall_game(monitor: (u32, u32)) -> Rect {
        let scale = monitor.1 as f64 / REF_H;
        let w = (350.0 * scale).round() as i64;
        let h = (750.0 * scale).round() as i64;
        Rect::new((monitor.0 as i64 - w) / 2, (monitor.1 as i64 - h) / 2, w, h)
    }

    fn centered_game(monitor: (u32, u32), logical: (f64, f64)) -> Rect {
        let scale = monitor.1 as f64 / REF_H;
        let w = (logical.0 * scale).round() as i64;
        let h = (logical.1 * scale).round() as i64;
        Rect::new((monitor.0 as i64 - w) / 2, (monitor.1 as i64 - h) / 2, w, h)
    }

    fn token_mut<'a>(flow: &'a mut ProjectorFlow, widget: &str) -> &'a mut FlowToken {
        for rows in flow.zones.values_mut() {
            for row in rows {
                for token in row {
                    if token.kind == FlowTokenKind::Widget && token.widget == widget {
                        return token;
                    }
                }
            }
        }
        panic!("missing token {widget}");
    }

    fn lock_token(
        flow: &mut ProjectorFlow,
        widget: &str,
        monitor: (u32, u32),
        game: Rect,
        specs: &[WidgetSpec],
        layout: ProjectorLayout,
    ) -> LockCapture {
        let uid = token_mut(flow, widget)
            .uid
            .clone()
            .unwrap_or_else(|| widget.to_string());
        let capture = capture_lock_rect("test", monitor, Some(game), specs, flow, layout, &uid)
            .unwrap_or_else(|| panic!("could not capture lock for {widget}"));
        let token = token_mut(flow, widget);
        token.locks.position = true;
        token.lock_rect = Some(capture.lock_rect);
        token.lock_output = Some(capture.lock_output.clone());
        capture
    }

    fn unlock_token(flow: &mut ProjectorFlow, widget: &str) {
        let token = token_mut(flow, widget);
        token.locks.position = false;
        token.lock_rect = None;
        token.lock_output = None;
    }

    fn default_rects(
        flow: &ProjectorFlow,
        monitor: (u32, u32),
        game: Rect,
        window: (u32, u32),
    ) -> RectMap {
        let specs = all_specs(window, monitor);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            flow,
            ProjectorLayout::Auto,
        );
        layout
            .rects
            .into_iter()
            .map(|(name, rect)| (name, rect.to_array()))
            .collect()
    }

    fn boat_flow_with_pie_in_right_bottom() -> ProjectorFlow {
        let mut flow = default_boat_flow();
        let pie_row = flow.zones.get_mut("right-middle").unwrap().pop().unwrap();
        flow.zones.insert("right-bottom".to_string(), vec![pie_row]);
        flow
    }

    #[test]
    fn flow_natural_sizes_follow_the_effective_gui_scale() {
        let monitor = (1920, 1080);
        let names = [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "chunkCoords",
            "blockCoords",
            "facing",
            "pie",
            "piePercent",
        ];
        let specs = specs_at_scale(&names, monitor, monitor, 2);
        let by_name: BTreeMap<String, &WidgetSpec> = specs
            .iter()
            .map(|spec| (spec.name().to_string(), spec))
            .collect();
        assert_eq!(base_for("eCounter", &by_name), (368.0, 112.0));
        assert_eq!(base_for("cCounter", &by_name), (752.0, 112.0));
        assert_eq!(base_for("coords", &by_name), (566.0, 26.0));
        assert_eq!(base_for("chunkCoords", &by_name), (256.0, 28.0));
        assert_eq!(base_for("blockCoords", &by_name), (289.0, 27.0));
        assert_eq!(base_for("facing", &by_name), (684.0, 26.0));
        // Framebuffer-space widgets and the EyeZoom panel do not scale with
        // the GUI scale.
        assert_eq!(base_for("pie", &by_name), (319.0, 338.0));
        assert_eq!(base_for("piePercent", &by_name), (88.0, 248.0));
        assert_eq!(base_for("eyeZoom", &by_name), (616.0, 810.0));

        let flow = ProjectorFlow {
            zones: BTreeMap::from([(
                "right".to_string(),
                vec![vec![FlowToken::widget("eCounter")]],
            )]),
            ..ProjectorFlow::default()
        };
        let layout = compute_flow_layout(
            "scaled",
            monitor,
            None,
            &specs,
            &flow,
            ProjectorLayout::LeftRight,
        );
        let rect = layout.rects["eCounter"];
        assert_eq!((rect.w, rect.h), (368, 112));
        assert_eq!(layout.natural_sizes["eCounter"].w, 368.0);
        assert_eq!(layout.natural_sizes["eCounter"].h, 112.0);

        // Resizing back to the scaled natural size is a no-op, not a custom
        // size pinned to the scale-1 baseline.
        let mut flow = flow;
        assert!(!resize_flow_token(&mut flow, &layout, "eCounter", (368.0, 112.0)).unwrap());
        assert!(flow.zones["right"][0][0].size.is_none());
    }

    fn chunk_coords_flow_specs(
        window: (u32, u32),
        monitor: (u32, u32),
        selection: [i64; 4],
        gui_scale: u32,
        zoom: Option<[u32; 2]>,
    ) -> Vec<WidgetSpec> {
        let mapping = RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::FramebufferPixels,
                anchor: AxisAnchor::Start,
            },
            y: AxisMapping {
                scale: AxisScale::FramebufferPixels,
                anchor: AxisAnchor::Start,
            },
            band: true,
        };
        let setup = ModeProjector {
            widgets: vec![
                ProjectorWidget {
                    name: "eCounter".into(),
                    ..ProjectorWidget::default()
                },
                ProjectorWidget {
                    name: "coords".into(),
                    ..ProjectorWidget::default()
                },
                ProjectorWidget {
                    name: "pie".into(),
                    ..ProjectorWidget::default()
                },
                ProjectorWidget {
                    name: "ChunkCoords".into(),
                    reference: Some(selection),
                    reference_mapping: Some(mapping),
                    zoom,
                    ..ProjectorWidget::default()
                },
            ],
            custom: vec![CustomWidget {
                name: "ChunkCoords".into(),
                src: [
                    selection[0] as i32,
                    selection[1] as i32,
                    selection[2] as i32,
                    selection[3] as i32,
                ],
                anchor: ProjectorAnchor::TopLeft,
                offset: None,
                zoom,
                cursor: None,
                overlay_width: None,
                reference: Some(selection),
                reference_mapping: Some(mapping),
                extra: BTreeMap::new(),
            }],
            ..ModeProjector::default()
        };
        let geometry = Geometry {
            window,
            capture: window,
            origin: (0, 0),
            projector: monitor,
        };
        projector::widget_specs(&setup, &geometry, gui_scale)
    }

    fn chunk_coords_flow() -> ProjectorFlow {
        ProjectorFlow {
            zones: BTreeMap::from([(
                "right".to_string(),
                vec![
                    vec![FlowToken::widget("eCounter")],
                    vec![FlowToken::widget("coords")],
                    vec![FlowToken::widget("pie")],
                    vec![FlowToken::widget("ChunkCoords")],
                ],
            )]),
            ..ProjectorFlow::default()
        }
    }

    #[test]
    fn reference_region_builtin_natural_sizes_follow_the_default_reference() {
        let monitor = (1920, 1080);
        let names = ["coords", "chunkCoords", "blockCoords", "facing"];
        let expected = [
            ("coords", 566.0, 26.0),
            ("chunkCoords", 256.0, 28.0),
            ("blockCoords", 289.0, 27.0),
            ("facing", 684.0, 26.0),
        ];
        for gui_scale in [1, 2, 3] {
            let specs = specs_at_scale(&names, (1920, 1080), monitor, gui_scale);
            let specs_by_name: BTreeMap<String, &WidgetSpec> = specs
                .iter()
                .map(|spec| (spec.name().to_string(), spec))
                .collect();
            for (name, width, height) in expected {
                assert_eq!(
                    specs_by_name[name].flow_base_size(),
                    (width, height),
                    "{name} s{gui_scale}"
                );
            }
            let flow = ProjectorFlow {
                zones: BTreeMap::from([(
                    "right-middle".to_string(),
                    names
                        .iter()
                        .map(|name| vec![FlowToken::widget(name)])
                        .collect(),
                )]),
                ..ProjectorFlow::default()
            };
            let layout = compute_flow_layout(
                "reference-region",
                monitor,
                None,
                &specs,
                &flow,
                ProjectorLayout::LeftRight,
            );
            for (name, width, height) in expected {
                let natural = layout.natural_sizes[name];
                assert_eq!(
                    (natural.w, natural.h),
                    (width, height),
                    "{name} s{gui_scale}"
                );
                assert!(layout.rects.contains_key(name));
            }
        }
    }

    #[test]
    fn auto_flow_places_reference_region_builtins_as_standard_widgets() {
        let monitor = (1920, 1080);
        let tall = boat_game(monitor);
        let names = [
            "eyeZoom",
            "eCounter",
            "coords",
            "chunkCoords",
            "blockCoords",
            "facing",
            "pie",
            "piePercent",
        ]
        .map(str::to_string);
        let flow = auto_flow(&names, monitor, Some(tall), ProjectorLayout::Auto);
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec![
                "eCounter",
                "coords",
                "chunkCoords",
                "blockCoords",
                "facing",
                "pie",
            ]
        );

        let wide = centered_game(monitor, (1920.0, 420.0));
        let flow = auto_flow(&names, monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(
            flow.zones["top-right"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "chunkCoords", "blockCoords", "facing"]
        );
        assert_eq!(flow.zones["top-center"][0][0].widget, "eCounter");
        assert_eq!(flow.zones["bottom-center"][0][0].widget, "pie");
    }

    #[test]
    fn reference_driven_custom_natural_size_comes_from_the_reference_selection() {
        let monitor = (1920, 1080);
        let cases = [
            ((350, 1080), 1, [107, 327, 278, 27]),
            ((1920, 1080), 3, [98, 327, 277, 27]),
            ((384, 16384), 1, [98, 327, 277, 27]),
        ];
        for (window, gui_scale, selection) in cases {
            let specs = chunk_coords_flow_specs(window, monitor, selection, gui_scale, None);
            let flow = chunk_coords_flow();
            let layout = compute_flow_layout(
                "chunk",
                monitor,
                None,
                &specs,
                &flow,
                ProjectorLayout::LeftRight,
            );
            let natural = layout.natural_sizes["ChunkCoords"];
            assert_eq!(
                (natural.w, natural.h),
                (selection[2] as f64, selection[3] as f64),
                "window {window:?}"
            );
            let rect = layout.rects["ChunkCoords"];
            assert_eq!(
                (rect.w, rect.h),
                (selection[2], selection[3]),
                "window {window:?}"
            );
            // Built-in natural sizes keep following the effective GUI scale.
            let counter = layout.natural_sizes["eCounter"];
            assert_eq!(
                (counter.w, counter.h),
                (184.0 * gui_scale as f64, 56.0 * gui_scale as f64)
            );
        }
    }

    #[test]
    fn reference_driven_custom_natural_size_scales_with_output_height() {
        let monitor = (2560, 1440);
        let selection = [98, 327, 277, 27];
        let specs = chunk_coords_flow_specs((1920, 1080), monitor, selection, 3, None);
        let layout = compute_flow_layout(
            "chunk",
            monitor,
            None,
            &specs,
            &chunk_coords_flow(),
            ProjectorLayout::LeftRight,
        );
        let natural = layout.natural_sizes["ChunkCoords"];
        assert_eq!((natural.w, natural.h), (277.0, 27.0));
        let rect = layout.rects["ChunkCoords"];
        assert_eq!(rect.h, (27.0_f64 * 1440.0 / 1080.0).round() as i64);
        assert_eq!(rect.w, (277.0_f64 * 1440.0 / 1080.0).round() as i64);
    }

    #[test]
    fn explicit_zoom_and_token_size_overrides_still_win_over_reference_size() {
        let monitor = (1920, 1080);
        let selection = [98, 327, 277, 27];
        let specs = chunk_coords_flow_specs((1920, 1080), monitor, selection, 3, Some([2, 2]));
        let layout = compute_flow_layout(
            "chunk",
            monitor,
            None,
            &specs,
            &chunk_coords_flow(),
            ProjectorLayout::LeftRight,
        );
        let natural = layout.natural_sizes["ChunkCoords"];
        assert_eq!((natural.w, natural.h), (554.0, 54.0));

        let mut flow = chunk_coords_flow();
        flow.zones.get_mut("right").unwrap().last_mut().unwrap()[0].size =
            Some(FlowSize { w: 400.0, h: 40.0 });
        let layout = compute_flow_layout(
            "chunk",
            monitor,
            None,
            &specs,
            &flow,
            ProjectorLayout::LeftRight,
        );
        let natural = layout.natural_sizes["ChunkCoords"];
        assert_eq!((natural.w, natural.h), (400.0, 40.0));
    }

    #[test]
    fn boat_and_tall_share_exact_default_rects_at_1080p() {
        let monitor = (1920, 1080);
        let expected = BTreeMap::from([
            ("eyeZoom".to_string(), [77, 135, 616, 810]),
            ("cCounter".to_string(), [1321, 152, 376, 56]),
            ("eCounter".to_string(), [1321, 306, 184, 56]),
            ("coords".to_string(), [1321, 386, 566, 26]),
            ("pie".to_string(), [1321, 436, 319, 338]),
            ("piePercent".to_string(), [1664, 481, 88, 248]),
        ]);
        let flow = default_boat_flow();
        let guides = resolve_guides(&flow, 1920, 1080);
        assert_eq!(
            guides,
            ResolvedGuides {
                left_x: 77,
                right_x: 1321,
                center_y: 540
            }
        );
        assert!((flow.left_x - 77.0 / 1920.0).abs() < 1e-12);
        assert!((flow.right_x - 1321.0 / 1920.0).abs() < 1e-12);
        assert!((flow.center_y - 540.0 / 1080.0).abs() < 1e-12);

        for (flow, game, window) in [
            (default_boat_flow(), boat_game(monitor), (384, 16384)),
            (default_tall_flow(), tall_game(monitor), (350, 750)),
        ] {
            let specs = all_specs(window, monitor);
            let layout = compute_flow_layout(
                "test",
                monitor,
                Some(game),
                &specs,
                &flow,
                ProjectorLayout::Auto,
            );
            assert_eq!(layout.factor, 1.0);
            assert_eq!(layout.k, 1);
            assert_eq!(layout.metrics.orientation, FlowOrientation::LeftRight);
            assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
            let rects: BTreeMap<_, _> = layout
                .rects
                .iter()
                .map(|(name, r)| (name.clone(), r.to_array()))
                .collect();
            assert_eq!(rects, expected);
            let (panes, _) = place_with_flow(
                "test",
                monitor,
                Some(game),
                &specs,
                &flow,
                ProjectorLayout::Auto,
            );
            for (name, rect) in &expected {
                assert_eq!(&rect_of(&panes, name), rect, "{name}");
            }
        }
    }

    #[test]
    fn boat_and_tall_scale_pixel_equal_at_1440p_and_720p() {
        let cases: [ScaleCase; 2] = [
            (
                (2560, 1440),
                (384, 16384),
                BTreeMap::from([
                    ("eyeZoom".to_string(), [103, 180, 821, 1080]),
                    ("cCounter".to_string(), [1761, 202, 501, 75]),
                    ("eCounter".to_string(), [1761, 407, 245, 75]),
                    ("coords".to_string(), [1761, 514, 755, 35]),
                    ("pie".to_string(), [1761, 581, 425, 451]),
                    ("piePercent".to_string(), [2218, 641, 117, 331]),
                ]),
            ),
            (
                (1280, 720),
                (350, 750),
                BTreeMap::from([
                    ("eyeZoom".to_string(), [51, 90, 411, 540]),
                    ("cCounter".to_string(), [881, 101, 251, 37]),
                    ("pie".to_string(), [881, 290, 213, 225]),
                ]),
            ),
        ];
        for (monitor, window, expected) in cases {
            for (flow, game) in [
                (default_boat_flow(), boat_game(monitor)),
                (default_tall_flow(), tall_game(monitor)),
            ] {
                let rects = default_rects(&flow, monitor, game, window);
                for (name, rect) in &expected {
                    assert_eq!(rects.get(name), Some(rect), "{monitor:?} {name}");
                }
                let specs = all_specs(window, monitor);
                let layout = compute_flow_layout(
                    "test",
                    monitor,
                    Some(game),
                    &specs,
                    &flow,
                    ProjectorLayout::Auto,
                );
                assert_eq!(layout.factor, 1.0, "{monitor:?}");
            }
        }
    }

    #[test]
    fn wide_and_overflow_use_dynamic_fields_with_expected_rects() {
        let monitor = (1920, 1080);
        let wide_flow = default_wide_flow();
        let wide_game = centered_game(monitor, (1920.0, 420.0));
        assert_eq!(wide_game.to_array(), [0, 330, 1920, 420]);
        let specs = all_specs((1920, 420), monitor);
        let wide = compute_flow_layout(
            "wide",
            monitor,
            Some(wide_game),
            &specs,
            &wide_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(wide.metrics.orientation, FlowOrientation::AboveBelow);
        assert!(
            (wide.factor - 282.0 / 338.0).abs() < 1e-9,
            "{}",
            wide.factor
        );
        assert_eq!(wide.metrics.fields["top-left"].to_array(), [0, 0, 640, 330]);
        assert_eq!(
            wide.metrics.fields["top-center"].to_array(),
            [640, 0, 640, 330]
        );
        assert_eq!(
            wide.metrics.fields["top-right"].to_array(),
            [1280, 0, 640, 330]
        );
        assert_eq!(
            wide.metrics.fields["bottom-center"].to_array(),
            [640, 750, 640, 330]
        );
        let expected = [
            ("cCounter", [163, 141, 314, 47]),
            ("eCounter", [883, 141, 154, 47]),
            ("coords", [1364, 154, 472, 22]),
            ("pie", [778, 774, 266, 282]),
            ("piePercent", [1068, 811, 73, 207]),
        ];
        for (name, rect) in expected {
            assert_eq!(wide.rects[name].to_array(), rect, "{name}");
        }
        assert!(wide.conflicts.is_empty(), "{:?}", wide.conflicts);

        let overflow_flow = default_overflow_flow();
        let overflow_game = centered_game(monitor, (1920.0, 900.0));
        assert_eq!(overflow_game.to_array(), [0, 90, 1920, 900]);
        let overflow = compute_flow_layout(
            "wide",
            monitor,
            Some(overflow_game),
            &specs,
            &overflow_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(
            overflow.metrics.fields["top-left"].to_array(),
            [0, 0, 640, 90]
        );
        assert_eq!(
            overflow.metrics.fields["bottom-left"].to_array(),
            [0, 990, 640, 90]
        );
        assert!((overflow.factor - 0.75).abs() < 1e-9, "{}", overflow.factor);
        assert_eq!(overflow.rects["cCounter"].to_array(), [179, 24, 282, 42]);
        assert_eq!(overflow.rects["eCounter"].to_array(), [891, 24, 138, 42]);
        assert_eq!(overflow.rects["coords"].to_array(), [1387, 35, 425, 20]);
        assert!(!overflow.rects.contains_key("pie"));
        assert!(!overflow.rects.contains_key("piePercent"));
        let dropped: Vec<&str> = overflow.dropped.iter().map(|d| d.widget.as_str()).collect();
        assert_eq!(dropped, vec!["pie", "piePercent"]);
        assert!(
            overflow
                .warnings
                .iter()
                .any(|w| w.contains("pie does not fit"))
        );
    }

    #[test]
    fn position_locks_are_stable_and_unlock_is_exact() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let baseline_flow = default_boat_flow();
        let baseline = default_rects(&baseline_flow, monitor, game, (384, 16384));
        for widget in [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
        ] {
            let mut flow = default_boat_flow();
            lock_token(
                &mut flow,
                widget,
                monitor,
                game,
                &specs,
                ProjectorLayout::Auto,
            );
            let locked = default_rects(&flow, monitor, game, (384, 16384));
            assert_eq!(locked, baseline, "locking {widget} moved layout");
            let layout = compute_flow_layout(
                "test",
                monitor,
                Some(game),
                &specs,
                &flow,
                ProjectorLayout::Auto,
            );
            assert_eq!(layout.factor, 1.0, "locking {widget} changed factor");
            unlock_token(&mut flow, widget);
            let unlocked = default_rects(&flow, monitor, game, (384, 16384));
            assert_eq!(unlocked, baseline, "unlocking {widget} changed layout");
        }
        let mut flow = default_boat_flow();
        for widget in ["pie", "piePercent", "cCounter"] {
            lock_token(
                &mut flow,
                widget,
                monitor,
                game,
                &specs,
                ProjectorLayout::Auto,
            );
            let locked = default_rects(&flow, monitor, game, (384, 16384));
            assert_eq!(locked, baseline, "sequential lock at {widget}");
        }
        assert_eq!(
            default_rects(&flow, monitor, game, (384, 16384))["piePercent"],
            [1664, 481, 88, 248]
        );
    }

    #[test]
    fn output_resolution_scales_locks_aspect_safely_without_rounding_leak() {
        let specs_1080 = all_specs((384, 16384), (1920, 1080));
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "cCounter",
            (1920, 1080),
            boat_game((1920, 1080)),
            &specs_1080,
            ProjectorLayout::Auto,
        );
        let monitor = (3440, 1440);
        let specs = all_specs((384, 16384), monitor);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(boat_game(monitor)),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.rects["cCounter"].to_array(), [2367, 202, 501, 75]);
        assert_eq!(layout.rects["piePercent"].to_array()[0..2], [2824, 641]);
        let back = compute_flow_layout(
            "test",
            (1920, 1080),
            Some(boat_game((1920, 1080))),
            &specs_1080,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(back.rects["cCounter"].to_array(), [1321, 152, 376, 56]);

        // Capture at 1280, round-trip to 1920, then change the left guide.
        let specs_720 = all_specs((384, 16384), (1280, 720));
        let mut flow2 = default_boat_flow();
        lock_token(
            &mut flow2,
            "cCounter",
            (1280, 720),
            boat_game((1280, 720)),
            &specs_720,
            ProjectorLayout::Auto,
        );
        let at_1080 = compute_flow_layout(
            "test",
            (1920, 1080),
            Some(boat_game((1920, 1080))),
            &specs_1080,
            &flow2,
            ProjectorLayout::Auto,
        );
        assert_eq!(at_1080.rects["cCounter"].to_array(), [1321, 152, 376, 56]);
        flow2.left_x = 300.0 / 1920.0;
        let guide_changed = compute_flow_layout(
            "test",
            (1920, 1080),
            Some(boat_game((1920, 1080))),
            &specs_1080,
            &flow2,
            ProjectorLayout::Auto,
        );
        assert_eq!(
            guide_changed.rects["cCounter"].to_array(),
            [1321, 152, 376, 56]
        );
    }

    #[test]
    fn locks_cycle_without_drift_across_resolutions() {
        let resolutions = [(1920, 1080), (2560, 1440), (1280, 720), (3440, 1440)];
        let widgets = [
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
            "eyeZoom",
        ];
        for (sw, sh) in resolutions {
            let monitor = (sw, sh);
            let window = (384, 16384);
            let specs = all_specs(window, monitor);
            let game = boat_game(monitor);
            let baseline_flow = default_boat_flow();
            let baseline = default_rects(&baseline_flow, monitor, game, window);
            for widget in widgets {
                let mut flow = default_boat_flow();
                lock_token(
                    &mut flow,
                    widget,
                    monitor,
                    game,
                    &specs,
                    ProjectorLayout::Auto,
                );
                for (tsw, tsh) in resolutions {
                    let target = (tsw, tsh);
                    let target_specs = all_specs(window, target);
                    let target_game = boat_game(target);
                    let locked = compute_flow_layout(
                        "test",
                        target,
                        Some(target_game),
                        &target_specs,
                        &flow,
                        ProjectorLayout::Auto,
                    );
                    let reference = default_rects(&baseline_flow, target, target_game, window);
                    for name in widgets {
                        assert_eq!(
                            locked.rects[name].to_array(),
                            reference[name],
                            "lock {widget} captured at {monitor:?} at target {target:?} widget {name}"
                        );
                    }
                }
                let unlocked = default_rects(&flow, monitor, game, window);
                assert_eq!(unlocked, baseline);
            }
        }
    }

    #[test]
    fn all_locked_zone_has_factor_one() {
        let monitor = (1920, 1080);
        let window = (384, 16384);
        let specs = all_specs(window, monitor);
        let default_game = boat_game(monitor);
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "eyeZoom",
            monitor,
            default_game,
            &specs,
            ProjectorLayout::Auto,
        );
        let game1400 = Rect::new(260, 0, 1400, 1080);
        let locked = compute_flow_layout(
            "boat",
            monitor,
            Some(game1400),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(locked.factor, 1.0, "{:?}", locked.warnings);
        assert_eq!(locked.rects["eyeZoom"].to_array(), [77, 135, 616, 810]);
        for name in ["cCounter", "eCounter", "coords", "pie", "piePercent"] {
            assert!(locked.rects.contains_key(name), "missing {name}");
        }
        assert!(locked.conflicts.iter().any(|c| c.overlaps_game));
        assert!(locked.conflicts.iter().all(|c| !c.unplaced));

        // Wide 1600x350 forced LeftRight: locked cCounter zone contributes 1,
        // unlocked right column keeps eCounter at 112/184.
        let wide_specs = all_specs((1920, 420), monitor);
        let mut wide = default_wide_flow();
        let wide_default_game = centered_game(monitor, (1920.0, 420.0));
        lock_token(
            &mut wide,
            "cCounter",
            monitor,
            wide_default_game,
            &wide_specs,
            ProjectorLayout::Auto,
        );
        let wide_game = centered_game(monitor, (1600.0, 350.0));
        let forced = compute_flow_layout(
            "wide",
            monitor,
            Some(wide_game),
            &wide_specs,
            &wide,
            ProjectorLayout::LeftRight,
        );
        assert!(
            (forced.factor - 112.0 / 184.0).abs() < 1e-6,
            "factor {}",
            forced.factor
        );
        assert!(forced.rects.contains_key("cCounter"));
        assert!(forced.rects.contains_key("eCounter"));
        assert!(!forced.rects.contains_key("pie"));
        assert!(forced.conflicts.iter().all(|c| !c.unplaced));
    }

    #[test]
    fn obstacle_sweep_preserves_row_order_and_minimal_disturbance() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let mut base = boat_flow_with_pie_in_right_bottom();
        lock_token(
            &mut base,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let pie = token_mut(&mut base, "pie").clone();

        // Move piePercent beside cCounter in right-top; middle stays centered
        // and the fixed pie stays put.
        let mut flow = base.clone();
        flow.zones.insert(
            "right-top".to_string(),
            vec![vec![
                FlowToken::widget("cCounter"),
                FlowToken::widget("piePercent"),
            ]],
        );
        flow.zones.insert(
            "right-middle".to_string(),
            vec![
                vec![FlowToken::widget("eCounter")],
                vec![FlowToken::widget("coords")],
            ],
        );
        flow.zones
            .insert("right-bottom".to_string(), vec![vec![pie.clone()]]);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        assert_eq!(layout.rects["cCounter"].to_array(), [1321, 152, 376, 56]);
        assert_eq!(layout.rects["piePercent"].to_array(), [1721, 56, 88, 248]);
        assert_eq!(layout.rects["eCounter"].to_array(), [1321, 487, 184, 56]);
        assert_eq!(layout.rects["coords"].to_array(), [1321, 567, 566, 26]);
        assert_eq!(layout.rects["pie"].to_array(), [1321, 731, 319, 338]);

        // Move piePercent beside eCounter: the following coords row shifts
        // below the expanded row without touching the fixed pie.
        let mut flow = base.clone();
        flow.zones.insert(
            "right-top".to_string(),
            vec![vec![FlowToken::widget("cCounter")]],
        );
        flow.zones.insert(
            "right-middle".to_string(),
            vec![
                vec![
                    FlowToken::widget("eCounter"),
                    FlowToken::widget("piePercent"),
                ],
                vec![FlowToken::widget("coords")],
            ],
        );
        flow.zones
            .insert("right-bottom".to_string(), vec![vec![pie]]);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        assert_eq!(layout.rects["cCounter"].to_array(), [1321, 152, 376, 56]);
        assert_eq!(layout.rects["eCounter"].to_array(), [1321, 487, 184, 56]);
        assert_eq!(layout.rects["piePercent"].to_array(), [1529, 391, 88, 248]);
        assert_eq!(layout.rects["coords"].to_array(), [1321, 663, 566, 26]);
        assert_eq!(layout.rects["pie"].to_array(), [1321, 731, 319, 338]);
    }

    #[test]
    fn locked_pie_companion_stays_beside_fixed_pie() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.rects["pie"].to_array(), [1321, 436, 319, 338]);
        assert_eq!(layout.rects["piePercent"].to_array(), [1664, 481, 88, 248]);
    }

    #[test]
    fn flow_serde_roundtrip_validation_and_old_profiles() {
        let flow = default_shared_flow();
        let json = serde_json::to_string(&flow).unwrap();
        assert!(json.contains("\"leftX\""));
        assert!(json.contains("\"zones\""));
        let back: ProjectorFlow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, flow);
        let minimal: ProjectorFlow = serde_json::from_str("{}").unwrap();
        assert_eq!(minimal, ProjectorFlow::default());
        assert_eq!(minimal.left_x, 77.0 / 1920.0);
        validate_flow(&flow).unwrap();

        let with_flow = ModeProjector {
            widgets: vec![ProjectorWidget {
                name: "eyeZoom".into(),
                ..ProjectorWidget::default()
            }],
            flow: Some(flow.clone()),
            ..ModeProjector::default()
        };
        let json = serde_json::to_string(&with_flow).unwrap();
        assert!(json.contains("\"flow\""));
        let back: ModeProjector = serde_json::from_str(&json).unwrap();
        assert_eq!(back, with_flow);

        let old = ModeProjector {
            widgets: with_flow.widgets.clone(),
            ..ModeProjector::default()
        };
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("\"flow\""));

        let mut invalid = flow.clone();
        invalid.left_x = 0.9;
        invalid.right_x = 0.1;
        assert!(validate_flow(&invalid).is_err());
        let mut invalid = flow.clone();
        invalid.left_x = f64::NAN;
        assert!(validate_flow(&invalid).is_err());
        let mut invalid = flow.clone();
        invalid.zones.get_mut("left-middle").unwrap()[0][0].lock_rect = Some(FlowLockRect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        });
        assert!(validate_flow(&invalid).is_err());
        let mut custom = flow.clone();
        custom.zones.insert(
            "custom".to_string(),
            vec![vec![FlowToken::widget("myCustomWidget")]],
        );
        validate_flow(&custom).unwrap();
    }

    #[test]
    fn conflicts_report_game_zone_overlap_and_obstacle() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let mut flow = default_boat_flow();
        // Shift the right guide into the game band: unlocked widgets conflict,
        // but stay rendered.
        flow.right_x = 1100.0 / 1920.0;
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.rects.len(), 6);
        assert!(
            layout
                .conflicts
                .iter()
                .any(|c| c.kind == FlowConflictKind::Bounds)
        );
        assert!(!layout.conflicts.iter().any(|c| c.unplaced));

        // Two overlapping fixed obstacles produce a local overlap conflict.
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "eyeZoom",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let first = token_mut(&mut flow, "eyeZoom").clone();
        let mut second = first.clone();
        second.uid = Some("eyeZoom2".to_string());
        second.widget = "pie".to_string();
        flow.zones
            .insert("left".to_string(), vec![vec![first], vec![second]]);
        // Make the pie share the fixed eyeZoom rect by copying its lock rect.
        let eye_lock = token_mut(&mut flow, "eyeZoom").lock_rect.unwrap();
        if let Some(rows) = flow.zones.get_mut("left") {
            rows[1][0].lock_rect = Some(eye_lock);
        }
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(
            layout
                .conflicts
                .iter()
                .any(|c| c.kind == FlowConflictKind::Overlap)
        );
    }

    #[test]
    fn obstacle_without_free_slot_is_locally_unplaced() {
        let monitor = (1920, 1080);
        let specs = specs(&["eCounter", "pie"], (1920, 420), monitor);
        let game = centered_game(monitor, (1920.0, 420.0));
        let mut flow = ProjectorFlow::default();
        flow.zones.insert(
            "top-left".to_string(),
            vec![vec![FlowToken::widget("eCounter")]],
        );
        let mut blocker = FlowToken::widget("pie");
        blocker.locks.position = true;
        blocker.lock_rect = Some(FlowLockRect {
            x: 0.0,
            y: 0.0,
            w: 640.0 / 1080.0,
            h: 330.0 / 1080.0,
        });
        blocker.lock_output = Some(FlowLockOutput {
            w: 1920,
            h: 1080,
            rect: Some(FlowLockRect {
                x: 0.0,
                y: 0.0,
                w: 640.0,
                h: 330.0,
            }),
            anchor_frac_x: Some(0.0),
            offset_x_logical: Some(0.0),
        });
        flow.zones.insert("left".to_string(), vec![vec![blocker]]);
        let layout = compute_flow_layout(
            "wide",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(
            layout
                .conflicts
                .iter()
                .any(|conflict| conflict.unplaced && conflict.kind == FlowConflictKind::Obstacle),
            "{:?}",
            layout.conflicts
        );
        assert!(
            layout
                .conflicts
                .iter()
                .any(|c| c.widget == "eCounter" && c.unplaced)
        );
        assert!(
            layout
                .warnings
                .iter()
                .any(|warning| warning.contains("no free space (obstacle)"))
        );
        let (panes, _) = place_with_flow(
            "wide",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(panes.iter().all(|pane| pane.name() != "eCounter"));
    }

    fn all_names() -> Vec<String> {
        [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
        ]
        .iter()
        .map(|name| (*name).to_string())
        .collect()
    }

    #[test]
    fn auto_flow_tall_wide_default_geometry_and_shared_scores() {
        let monitor = (1920, 1080);
        let names = all_names();
        let tall = boat_game(monitor);
        let tall_metrics = flow_orientation(monitor, Some(tall), ProjectorLayout::Auto);
        assert_eq!(tall_metrics.orientation, FlowOrientation::LeftRight);
        let tall_flow = auto_flow(&names, monitor, Some(tall), ProjectorLayout::Auto);
        assert_eq!(tall_flow, default_boat_flow());
        let tall_layout = compute_flow_layout(
            "tall",
            monitor,
            Some(tall),
            &all_specs((384, 16384), monitor),
            &tall_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(tall_layout.metrics.orientation, tall_metrics.orientation);
        assert_eq!(tall_layout.metrics.side_score, tall_metrics.side_score);
        assert_eq!(tall_layout.metrics.field_score, tall_metrics.field_score);
        assert_eq!(tall_layout.rects["eyeZoom"].to_array(), [77, 135, 616, 810]);
        assert_eq!(
            tall_layout.rects["piePercent"].to_array(),
            [1664, 481, 88, 248]
        );

        let wide = centered_game(monitor, (1920.0, 420.0));
        let wide_metrics = flow_orientation(monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(wide_metrics.orientation, FlowOrientation::AboveBelow);
        let wide_flow = auto_flow(&names, monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(wide_flow.zones["top-left"][0][0].widget, "cCounter");
        assert_eq!(wide_flow.zones["top-center"][0][0].widget, "eCounter");
        assert_eq!(wide_flow.zones["top-right"][0][0].widget, "coords");
        assert_eq!(
            wide_flow.zones["bottom-center"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["pie", "piePercent"]
        );
        assert_eq!(wide_flow.zones["bottom-left"][0][0].widget, "eyeZoom");
        let wide_layout = compute_flow_layout(
            "wide",
            monitor,
            Some(wide),
            &all_specs((1920, 420), monitor),
            &wide_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(wide_layout.metrics.orientation, wide_metrics.orientation);
        assert_eq!(wide_layout.metrics.side_score, wide_metrics.side_score);
        assert_eq!(wide_layout.metrics.field_score, wide_metrics.field_score);

        // The default widget set places EyeZoom in the first free field.
        let default_names: Vec<String> = ["game", "eyeZoom", "pie", "piePercent", "eCounter"]
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        let wide_default = auto_flow(&default_names, monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(wide_default.zones["top-left"][0][0].widget, "eyeZoom");
        assert_eq!(wide_default.zones["top-center"][0][0].widget, "eCounter");
        assert_eq!(
            wide_default.zones["bottom-center"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["pie", "piePercent"]
        );

        // Without a game rect (default free monitor) the side columns win.
        let free = flow_orientation(monitor, None, ProjectorLayout::Auto);
        assert_eq!(free.orientation, FlowOrientation::LeftRight);
        let free_flow = auto_flow(&names, monitor, None, ProjectorLayout::Auto);
        assert_eq!(free_flow, default_boat_flow());

        // Forced layouts override the automatic orientation and zone shape.
        assert_eq!(
            flow_orientation(monitor, Some(tall), ProjectorLayout::AboveBelow).orientation,
            FlowOrientation::AboveBelow
        );
        assert_eq!(
            flow_orientation(monitor, Some(wide), ProjectorLayout::LeftRight).orientation,
            FlowOrientation::LeftRight
        );
        let forced_wide = auto_flow(&names, monitor, Some(tall), ProjectorLayout::AboveBelow);
        assert!(forced_wide.zones.contains_key("top-left"));
        assert!(!forced_wide.zones.contains_key("left-middle"));
        let forced_tall = auto_flow(&names, monitor, Some(wide), ProjectorLayout::LeftRight);
        assert!(forced_tall.zones.contains_key("left-middle"));
        assert!(!forced_tall.zones.contains_key("top-left"));
    }

    #[test]
    fn auto_flow_handles_subsets_eyezoom_and_custom_widgets_deterministically() {
        let monitor = (1920, 1080);
        let tall = boat_game(monitor);
        let wide = centered_game(monitor, (1920.0, 420.0));

        let only_percent = vec!["piePercent".to_string()];
        let flow = auto_flow(&only_percent, monitor, Some(tall), ProjectorLayout::Auto);
        assert!(!flow.zones.contains_key("left-middle"));
        assert_eq!(
            flow.zones["right-middle"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["piePercent"]
        );

        let mixed = vec![
            "game".to_string(),
            "pie".to_string(),
            "pie".to_string(),
            "customClock".to_string(),
            "piePercent".to_string(),
            "eyeZoom".to_string(),
        ];
        let flow = auto_flow(&mixed, monitor, Some(tall), ProjectorLayout::Auto);
        assert_eq!(
            flow.zones
                .get("left-middle")
                .unwrap()
                .iter()
                .flatten()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["eyeZoom"]
        );
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|token| token.widget.as_str())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            vec![vec!["pie", "piePercent"]]
        );
        assert_eq!(
            flow.zones["left-top"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            ["customClock"]
        );

        let without_eye = vec!["pie".to_string()];
        let flow = auto_flow(&without_eye, monitor, Some(tall), ProjectorLayout::Auto);
        assert!(!flow.zones.contains_key("left-middle"));
        assert_eq!(flow.zones["right-middle"][0][0].widget, "pie");

        let above_subset = vec!["piePercent".to_string(), "eyeZoom".to_string()];
        let flow = auto_flow(&above_subset, monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(flow.zones["top-left"][0][0].widget, "eyeZoom");
        assert_eq!(flow.zones["bottom-center"][0][0].widget, "piePercent");

        let all_plus = [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
            "customClock",
        ]
        .map(str::to_string);
        let flow = auto_flow(&all_plus, monitor, Some(wide), ProjectorLayout::Auto);
        assert_eq!(flow.zones["bottom-left"][0][0].widget, "eyeZoom");
        assert_eq!(flow.zones["bottom-right"][0][0].widget, "customClock");

        let only_game = vec!["game".to_string()];
        assert!(auto_flow(&only_game, monitor, Some(tall), ProjectorLayout::Auto).is_empty());
    }

    #[test]
    fn layout_engine_migrates_saved_zones_and_honors_forced_orientation() {
        let monitor = (1920, 1080);
        let tall = tall_game(monitor);
        let wide = centered_game(monitor, (1920.0, 420.0));
        let names = all_names();

        // Saved field zones on a tall/narrow game migrate to left/right.
        let field_flow = auto_flow(&names, monitor, Some(wide), ProjectorLayout::AboveBelow);
        let tall_layout = compute_flow_layout(
            "tall",
            monitor,
            Some(tall),
            &all_specs((350, 750), monitor),
            &field_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(tall_layout.metrics.orientation, FlowOrientation::LeftRight);
        assert!(!tall_layout.metrics.guided);
        assert!(tall_layout.rects.contains_key("eyeZoom"));
        assert!(
            tall_layout
                .placements
                .iter()
                .all(|placement| SIDE_ZONE_KEYS.contains(&placement.zone.as_str()))
        );

        // Saved side zones on a wide/short game migrate to the 2x3 fields.
        let side_flow = default_shared_flow();
        let wide_layout = compute_flow_layout(
            "wide",
            monitor,
            Some(wide),
            &all_specs((1920, 420), monitor),
            &side_flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(wide_layout.metrics.orientation, FlowOrientation::AboveBelow);
        assert!(!wide_layout.metrics.guided);
        assert!(!wide_layout.rects.is_empty());
        assert!(
            wide_layout
                .placements
                .iter()
                .all(|placement| FIELD_ZONE_KEYS.contains(&placement.zone.as_str()))
        );

        // Forced layouts override the detected orientation even when saved
        // zones are for the other orientation.
        let forced_lr = compute_flow_layout(
            "wide",
            monitor,
            Some(wide),
            &all_specs((1920, 420), monitor),
            &side_flow,
            ProjectorLayout::LeftRight,
        );
        assert_eq!(forced_lr.metrics.orientation, FlowOrientation::LeftRight);
        let forced_ab = compute_flow_layout(
            "tall",
            monitor,
            Some(tall),
            &all_specs((350, 750), monitor),
            &field_flow,
            ProjectorLayout::AboveBelow,
        );
        assert_eq!(forced_ab.metrics.orientation, FlowOrientation::AboveBelow);
    }

    fn layout_for(
        flow: &ProjectorFlow,
        monitor: (u32, u32),
        game: Rect,
        window: (u32, u32),
    ) -> FlowLayout {
        let specs = all_specs(window, monitor);
        compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            flow,
            ProjectorLayout::Auto,
        )
    }

    fn placement_rect(layout: &FlowLayout, uid: &str) -> FlowRect {
        layout
            .placements
            .iter()
            .find(|placement| !placement.unplaced && placement.uid.as_deref() == Some(uid))
            .map(|placement| placement.rect)
            .unwrap_or_else(|| panic!("missing placement {uid}"))
    }

    #[test]
    fn ensure_flow_uids_assigns_deterministic_unique_uids() {
        let mut flow = ProjectorFlow::default();
        let mut missing_a = FlowToken::widget("cCounter");
        missing_a.uid = None;
        let existing = FlowToken::widget("customWidget");
        let mut missing_b = FlowToken::widget("cCounter");
        missing_b.uid = None;
        let mut taken = FlowToken::widget("other");
        taken.uid = Some("cCounter-2".to_string());
        flow.zones.insert(
            "right".to_string(),
            vec![
                vec![missing_a, existing, missing_b],
                vec![taken],
                vec![FlowToken::gap("gap"), FlowToken::gap("gap")],
            ],
        );
        ensure_flow_uids(&mut flow);
        assert_eq!(flow.zones["right"][0][0].uid.as_deref(), Some("cCounter"));
        assert_eq!(
            flow.zones["right"][0][1].uid.as_deref(),
            Some("customWidget")
        );
        assert_eq!(flow.zones["right"][0][2].uid.as_deref(), Some("cCounter-3"));
        assert_eq!(flow.zones["right"][1][0].uid.as_deref(), Some("cCounter-2"));
        assert_eq!(flow.zones["right"][2][0].uid.as_deref(), Some("gap"));
        assert_eq!(flow.zones["right"][2][1].uid.as_deref(), Some("gap-2"));
        validate_flow(&flow).unwrap();
        assert_eq!(
            flow_token_location(&flow, "cCounter-3"),
            Some(("right".to_string(), 0, 2))
        );
        assert_eq!(flow_token_location(&flow, "missing"), None);
        let snapshot = flow.clone();
        ensure_flow_uids(&mut flow);
        assert_eq!(flow, snapshot);
        let json = serde_json::to_string(&flow).unwrap();
        let back: ProjectorFlow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, flow);
    }

    #[test]
    fn drop_target_docks_on_token_and_blocks_outside_or_missing() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie = placement_rect(&layout, "pie");
        let center_x = pie.x as f64 + pie.w as f64 / 2.0;
        assert_eq!(
            flow_drop_target(
                &flow,
                &layout,
                "coords",
                (center_x - 10.0, pie.y as f64 + 10.0)
            ),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert_eq!(
            flow_drop_target(
                &flow,
                &layout,
                "coords",
                (center_x + 10.0, pie.y as f64 + 10.0)
            ),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        let c_counter = placement_rect(&layout, "cCounter");
        let c_center = (
            c_counter.x as f64 + c_counter.w as f64 / 2.0,
            c_counter.y as f64 + c_counter.h as f64 / 2.0,
        );
        assert_eq!(
            flow_drop_target(&flow, &layout, "cCounter", c_center),
            FlowDropTarget::NoOp
        );
        assert!(matches!(
            flow_drop_target(&flow, &layout, "coords", (-1.0, 10.0)),
            FlowDropTarget::Blocked { .. }
        ));
        assert!(matches!(
            flow_drop_target(&flow, &layout, "coords", (5000.0, 10.0)),
            FlowDropTarget::Blocked { .. }
        ));
        assert!(matches!(
            flow_drop_target(&flow, &layout, "missing", (10.0, 10.0)),
            FlowDropTarget::Blocked { .. }
        ));
    }

    #[test]
    fn drop_target_prefers_smallest_placed_token_and_skips_unplaced() {
        let flow = ProjectorFlow {
            zones: BTreeMap::from([(
                "left".to_string(),
                vec![vec![
                    FlowToken::widget("a"),
                    FlowToken::widget("off"),
                    FlowToken::widget("big"),
                    FlowToken::widget("small"),
                ]],
            )]),
            ..ProjectorFlow::default()
        };
        let placement = |widget: &str, rect: FlowRect, unplaced: bool| FlowPlacement {
            zone: "left".to_string(),
            widget: widget.to_string(),
            uid: Some(widget.to_string()),
            kind: FlowTokenKind::Widget,
            rect,
            locks: FlowLocks::default(),
            fixed: false,
            position_locked: false,
            unplaced,
            row_index: 0,
            col_index: 0,
        };
        let metrics = FlowMetrics {
            output_w: 1920,
            output_h: 1080,
            scale: 1.0,
            gap_px: 24.0,
            factor: 1.0,
            k: 1,
            orientation: FlowOrientation::LeftRight,
            guided: true,
            guides: ResolvedGuides {
                left_x: 0,
                right_x: 100,
                center_y: 540,
            },
            game: None,
            clearances: FlowClearances {
                left: 1920.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            },
            zones: BTreeMap::from([
                (
                    "left".to_string(),
                    FlowRect {
                        x: 0,
                        y: 0,
                        w: 1920,
                        h: 1080,
                    },
                ),
                (
                    "right".to_string(),
                    FlowRect {
                        x: 1920,
                        y: 0,
                        w: 0,
                        h: 1080,
                    },
                ),
            ]),
            fields: BTreeMap::new(),
            side_score: 0.0,
            field_score: 0.0,
        };
        let layout = FlowLayout {
            metrics,
            factor: 1.0,
            k: 1,
            rects_by_uid: BTreeMap::new(),
            rects: BTreeMap::new(),
            natural_sizes: BTreeMap::new(),
            placements: vec![
                placement(
                    "a",
                    FlowRect {
                        x: 0,
                        y: 0,
                        w: 10,
                        h: 10,
                    },
                    false,
                ),
                placement(
                    "off",
                    FlowRect {
                        x: 0,
                        y: 0,
                        w: 1920,
                        h: 1080,
                    },
                    true,
                ),
                placement(
                    "big",
                    FlowRect {
                        x: 100,
                        y: 100,
                        w: 200,
                        h: 200,
                    },
                    false,
                ),
                placement(
                    "small",
                    FlowRect {
                        x: 150,
                        y: 150,
                        w: 50,
                        h: 50,
                    },
                    false,
                ),
            ],
            conflicts: Vec::new(),
            dropped: Vec::new(),
            warnings: Vec::new(),
        };
        assert_eq!(
            flow_drop_target(&flow, &layout, "a", (160.0, 160.0)),
            FlowDropTarget::Dock {
                zone: "left".to_string(),
                target_uid: "small".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert_eq!(
            flow_drop_target(&flow, &layout, "a", (110.0, 110.0)),
            FlowDropTarget::Dock {
                zone: "left".to_string(),
                target_uid: "big".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert_eq!(
            flow_drop_target(&flow, &layout, "a", (5.0, 5.0)),
            FlowDropTarget::NoOp
        );
    }

    #[test]
    fn apply_dock_before_after_and_noop_keeps_row() {
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow.zones["right-bottom"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "pie", "piePercent"]
        );
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(("right-bottom".to_string(), 0, 0))
        );
        let before = flow.zones.clone();
        let changed = apply_flow_drop(
            &mut flow,
            "piePercent",
            &FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            },
        )
        .unwrap();
        assert!(!changed);
        assert_eq!(flow.zones, before);
        let changed = apply_flow_drop(
            &mut flow,
            "pie",
            &FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "piePercent".to_string(),
                side: FlowDropSide::Before,
            },
        )
        .unwrap();
        assert!(!changed);
        assert_eq!(flow.zones, before);
        let changed = apply_flow_drop(
            &mut flow,
            "piePercent",
            &FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "coords".to_string(),
                side: FlowDropSide::After,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow.zones["right-bottom"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "piePercent", "pie"]
        );
    }

    #[test]
    fn apply_new_row_reorders_up_and_down_and_clamps() {
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 0,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(("right-middle".to_string(), 0, 0))
        );
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "eCounter"]
        );
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 2,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(("right-middle".to_string(), 1, 0))
        );
        let changed = apply_flow_drop(
            &mut flow,
            "eCounter",
            &FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 2,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "eCounter"),
            Some(("right-middle".to_string(), 1, 0))
        );
        let before = flow.clone();
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 1,
            },
        )
        .unwrap();
        assert!(!changed);
        assert_eq!(flow.zones, before.zones);
    }

    #[test]
    fn drop_target_free_canvas_returns_new_row_and_moves_there() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let target = flow_drop_target(&flow, &layout, "eCounter", (1600.0, 1075.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-bottom".to_string(),
                row_index: 1,
            }
        );
        let changed = apply_flow_drop(&mut flow, "eCounter", &target).unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "eCounter"),
            Some(("right-bottom".to_string(), 1, 0))
        );
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let target = flow_drop_target(&flow, &layout, "eCounter", (1600.0, 20.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-top".to_string(),
                row_index: 0,
            }
        );
        apply_flow_drop(&mut flow, "eCounter", &target).unwrap();
        assert_eq!(
            flow_token_location(&flow, "eCounter"),
            Some(("right-top".to_string(), 0, 0))
        );
    }

    #[test]
    fn drop_target_vertical_gaps_return_new_row_and_insert_between_rows() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let fresh = || {
            let flow = boat_flow_with_pie_in_right_bottom();
            let layout = layout_for(&flow, monitor, game, (384, 16384));
            (flow, layout)
        };

        let (mut flow, layout) = fresh();
        let e_counter = placement_rect(&layout, "eCounter");
        let coords = placement_rect(&layout, "coords");
        let pie = placement_rect(&layout, "pie");
        assert_eq!((e_counter.y + e_counter.h, coords.y), (543, 567));
        assert_eq!((coords.y + coords.h, pie.y), (593, 731));
        let target = flow_drop_target(&flow, &layout, "coords", (1400.0, 470.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 0,
            }
        );
        assert!(apply_flow_drop(&mut flow, "coords", &target).unwrap());
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "eCounter"]
        );
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(("right-middle".to_string(), 0, 0))
        );

        let (mut shifted, shifted_layout) = fresh();
        let target = flow_drop_target(&shifted, &shifted_layout, "piePercent", (1400.0, 550.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 1,
            }
        );
        assert!(apply_flow_drop(&mut shifted, "piePercent", &target).unwrap());
        assert_eq!(
            flow_token_location(&shifted, "piePercent"),
            Some(("right-middle".to_string(), 1, 0))
        );
        assert_eq!(
            flow_token_location(&shifted, "pie"),
            Some(("right-bottom".to_string(), 0, 0))
        );

        let (mut flow, layout) = fresh();
        let target = flow_drop_target(&flow, &layout, "coords", (1400.0, 100.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-top".to_string(),
                row_index: 0,
            }
        );
        assert!(apply_flow_drop(&mut flow, "coords", &target).unwrap());
        assert_eq!(
            flow.zones["right-top"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "cCounter"]
        );

        let (mut flow, layout) = fresh();
        let target = flow_drop_target(&flow, &layout, "coords", (1400.0, 240.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-top".to_string(),
                row_index: 1,
            }
        );
        assert!(apply_flow_drop(&mut flow, "coords", &target).unwrap());
        assert_eq!(
            flow.zones["right-top"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["cCounter", "coords"]
        );

        let (flow, layout) = fresh();
        assert_eq!(
            flow_drop_target(&flow, &layout, "coords", (1400.0, 1070.0)),
            FlowDropTarget::NewRow {
                zone: "right-bottom".to_string(),
                row_index: 1,
            }
        );

        let (mut locked, _) = fresh();
        let specs = all_specs((384, 16384), monitor);
        lock_token(
            &mut locked,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let locked_layout = layout_for(&locked, monitor, game, (384, 16384));
        assert_eq!(
            flow_drop_target(&locked, &locked_layout, "coords", (1400.0, 470.0)),
            FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 0,
            }
        );
    }

    #[test]
    fn drop_target_inside_row_span_docks_beside_and_at_token_center() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));

        let c_counter = placement_rect(&layout, "cCounter");
        let row_y = c_counter.y as f64 + c_counter.h as f64 / 2.0;
        assert_eq!(
            flow_drop_target(&flow, &layout, "coords", (1740.0, row_y)),
            FlowDropTarget::Dock {
                zone: "right-top".to_string(),
                target_uid: "cCounter".to_string(),
                side: FlowDropSide::After,
            }
        );

        let pie = placement_rect(&layout, "pie");
        let between_tokens_y = pie.y as f64 + pie.h as f64 / 2.0;
        assert_eq!(
            flow_drop_target(&flow, &layout, "coords", (1650.0, between_tokens_y)),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );

        let pie_center = (
            pie.x as f64 + pie.w as f64 / 2.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        );
        assert_eq!(
            flow_drop_target(&flow, &layout, "coords", pie_center),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
    }

    #[test]
    fn apply_moves_across_zones_and_fields() {
        let mut flow = default_boat_flow();
        let changed = apply_flow_drop(
            &mut flow,
            "eyeZoom",
            &FlowDropTarget::Dock {
                zone: "right-top".to_string(),
                target_uid: "cCounter".to_string(),
                side: FlowDropSide::After,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "eyeZoom"),
            Some(("right-top".to_string(), 0, 1))
        );
        assert!(!flow.zones.contains_key("left-middle"));

        let mut wide = default_wide_flow();
        let changed = apply_flow_drop(
            &mut wide,
            "cCounter",
            &FlowDropTarget::Dock {
                zone: "bottom-center".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            },
        )
        .unwrap();
        assert!(changed);
        assert!(!wide.zones.contains_key("top-left"));
        assert_eq!(
            wide.zones["bottom-center"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["pie", "cCounter", "piePercent"]
        );
        validate_flow(&wide).unwrap();
    }

    #[test]
    fn position_lock_blocks_drag_and_locked_target_docks_beside() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "cCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let before = flow.clone();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let target = flow_drop_target(&flow, &layout, "cCounter", (1600.0, 960.0));
        assert_eq!(
            target,
            FlowDropTarget::Blocked {
                reason: "Position is locked – unlock it first.".to_string(),
            }
        );
        assert!(apply_flow_drop(&mut flow, "cCounter", &target).is_err());
        assert!(
            apply_flow_drop(
                &mut flow,
                "cCounter",
                &FlowDropTarget::NewRow {
                    zone: "right-top".to_string(),
                    row_index: 0,
                },
            )
            .is_err()
        );
        assert_eq!(flow, before);

        let mut flow2 = boat_flow_with_pie_in_right_bottom();
        flow2.zones.get_mut("right-bottom").unwrap()[0] = vec![FlowToken::widget("pie")];
        flow2
            .zones
            .get_mut("right-bottom")
            .unwrap()
            .push(vec![FlowToken::widget("piePercent")]);
        lock_token(
            &mut flow2,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let layout2 = layout_for(&flow2, monitor, game, (384, 16384));
        let pie_rect = placement_rect(&layout2, "pie");
        let pointer = (pie_rect.x as f64 + 5.0, pie_rect.y as f64 + 20.0);
        let before2 = flow2.clone();
        let target = flow_drop_target(&flow2, &layout2, "coords", pointer);
        assert_eq!(
            target,
            FlowDropTarget::Blocked {
                reason: "Position is locked – no valid side beside the obstacle.".to_string(),
            }
        );
        assert!(apply_flow_drop(&mut flow2, "coords", &target).is_err());
        assert_eq!(flow2, before2);

        let target = flow_drop_target(&flow2, &layout2, "piePercent", pointer);
        assert_eq!(
            target,
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        let changed = apply_flow_drop(&mut flow2, "piePercent", &target).unwrap();
        assert!(changed);
        let pie_percent = flow_token_location(&flow2, "piePercent").unwrap();
        let pie = flow_token_location(&flow2, "pie").unwrap();
        assert_eq!(pie_percent.0, pie.0);
        assert_eq!(pie_percent.1, pie.1);
        assert_eq!(pie_percent.2, pie.2 + 1);
        let pie_token = &flow2.zones[&pie.0][pie.1][pie.2];
        assert!(pie_token.locks.position);
        assert!(pie_token.lock_rect.is_some());
    }

    #[test]
    fn drop_target_gap_priority_over_dock_and_swap() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        flow.zones.get_mut("right-bottom").unwrap()[0][1] = FlowToken::gap("piePercent");
        ensure_flow_uids(&mut flow);
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let gap_uid = flow.zones["right-bottom"][0][1].uid.clone().unwrap();
        let gap_rect = placement_rect(&layout, &gap_uid);
        let center = (
            gap_rect.x as f64 + gap_rect.w as f64 / 2.0,
            gap_rect.y as f64 + gap_rect.h as f64 / 2.0,
        );
        let expected = FlowDropTarget::Gap {
            zone: "right-bottom".to_string(),
            target_uid: gap_uid.clone(),
        };
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "cCounter", center, false),
            expected
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "cCounter", center, true),
            expected
        );
        let edge = (gap_rect.x as f64 - 5.0, center.1);
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "cCounter", edge, false),
            expected
        );

        let mut flow2 = boat_flow_with_pie_in_right_bottom();
        flow2.zones.get_mut("left-middle").unwrap()[0][0] = FlowToken::gap("eyeZoom");
        ensure_flow_uids(&mut flow2);
        let layout2 = layout_for(&flow2, monitor, game, (384, 16384));
        let gap_uid2 = flow2.zones["left-middle"][0][0].uid.clone().unwrap();
        let pie_rect = placement_rect(&layout2, "pie");
        let pointer = (pie_rect.x as f64 + 10.0, pie_rect.y as f64 + 10.0);
        assert_eq!(
            flow_drop_target(&flow2, &layout2, &gap_uid2, pointer),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow2, &layout2, &gap_uid2, pointer, true),
            FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            }
        );
    }

    #[test]
    fn apply_gap_fill_moves_widget_swaps_in_gap_and_cleans_rows() {
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let mut gap = FlowToken::gap("piePercent");
        gap.uid = Some("gap-slot".to_string());
        gap.locks.size = true;
        flow.zones.get_mut("right-bottom").unwrap()[0][1] = gap;
        flow.zones.get_mut("right-bottom").unwrap().push(Vec::new());
        let source_loc = flow_token_location(&flow, "coords").unwrap();
        let target_loc = flow_token_location(&flow, "gap-slot").unwrap();
        let coords = token_mut(&mut flow, "coords");
        coords.locks.size = true;
        coords.lock_rect = Some(FlowLockRect {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.1,
        });
        coords.lock_output = Some(FlowLockOutput {
            w: 1920,
            h: 1080,
            rect: Some(FlowLockRect {
                x: 192.0,
                y: 108.0,
                w: 384.0,
                h: 108.0,
            }),
            anchor_frac_x: Some(0.5),
            offset_x_logical: Some(0.0),
        });
        let original_lock = coords.lock_rect;
        let original_output = coords.lock_output.clone();
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "gap-slot".to_string(),
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(target_loc.clone())
        );
        assert_eq!(flow_token_location(&flow, "gap-slot"), None);
        let moved = &flow.zones[&target_loc.0][target_loc.1][target_loc.2];
        assert_eq!(moved.kind, FlowTokenKind::Widget);
        assert_eq!(moved.widget, "coords");
        assert_eq!(moved.uid.as_deref(), Some("coords"));
        assert!(moved.locks.size);
        assert!(!moved.locks.position);
        assert_eq!(moved.lock_rect, original_lock);
        assert_eq!(moved.lock_output, original_output);
        let source_gap = &flow.zones[&source_loc.0][source_loc.1][source_loc.2];
        assert_eq!(source_gap.kind, FlowTokenKind::Gap);
        assert_eq!(source_gap.widget, "coords");
        let source_gap_uid = source_gap.uid.clone().unwrap();
        assert_ne!(source_gap_uid, "coords");
        assert_ne!(source_gap_uid, "gap-slot");
        assert_eq!(source_gap.locks, FlowLocks::default());
        assert!(source_gap.lock_rect.is_none());
        assert!(source_gap.lock_output.is_none());
        assert!(
            flow.zones
                .values()
                .all(|rows| rows.iter().all(|row| !row.is_empty()))
        );
        validate_flow(&flow).unwrap();

        let mut flow2 = boat_flow_with_pie_in_right_bottom();
        let mut gap2 = FlowToken::gap("piePercent");
        gap2.uid = Some("gap2".to_string());
        gap2.locks.size = true;
        flow2.zones.get_mut("right-bottom").unwrap()[0][1] = gap2;
        let changed = apply_flow_drop(
            &mut flow2,
            "eCounter",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "gap2".to_string(),
            },
        )
        .unwrap();
        assert!(changed);
        let e_counter = flow_token_location(&flow2, "eCounter").unwrap();
        let incoming = &flow2.zones[&e_counter.0][e_counter.1][e_counter.2];
        assert_eq!(incoming.kind, FlowTokenKind::Widget);
        assert_eq!(incoming.widget, "eCounter");
        assert!(incoming.locks.size);
        assert!(incoming.lock_rect.is_none());
        let source_gap = &flow2.zones["right-middle"][0][0];
        assert_eq!(source_gap.kind, FlowTokenKind::Gap);
        assert_eq!(source_gap.widget, "eCounter");
        assert!(!source_gap.locks.size);
        validate_flow(&flow2).unwrap();
    }

    #[test]
    fn apply_gap_fill_rejects_invalid_sources_and_targets() {
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let mut gap = FlowToken::gap("piePercent");
        gap.uid = Some("gap-slot".to_string());
        flow.zones.get_mut("right-bottom").unwrap()[0][1] = gap;
        let before = flow.clone();
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "missing".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("missing"));
        assert_eq!(flow, before);
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("gap"));
        assert_eq!(flow, before);
        let err = apply_flow_drop(
            &mut flow,
            "gap-slot",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(err, "Only widgets can fill a gap.");
        assert_eq!(flow, before);

        let mut locked = default_boat_flow();
        token_mut(&mut locked, "coords").locks.position = true;
        let before_locked = locked.clone();
        let err = apply_flow_drop(
            &mut locked,
            "coords",
            &FlowDropTarget::Gap {
                zone: "right-bottom".to_string(),
                target_uid: "gap-slot".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("locked"));
        assert_eq!(locked, before_locked);
    }

    #[test]
    fn drop_target_shift_swap_and_apply_swaps_tokens() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie_rect = placement_rect(&layout, "pie");
        let pointer = (
            pie_rect.x as f64 + pie_rect.w as f64 / 2.0 + 5.0,
            pie_rect.y as f64 + pie_rect.h as f64 / 2.0,
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "coords", pointer, false),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "coords", pointer, true),
            FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            }
        );
        let near = (
            pie_rect.x as f64 + pie_rect.w as f64 + 3.0,
            pie_rect.y as f64 + pie_rect.h as f64 / 2.0,
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "coords", near, true),
            FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            }
        );

        let source_loc = flow_token_location(&flow, "coords").unwrap();
        let target_loc = flow_token_location(&flow, "pie").unwrap();
        let source_token = flow.zones[&source_loc.0][source_loc.1][source_loc.2].clone();
        let target_token = flow.zones[&target_loc.0][target_loc.1][target_loc.2].clone();
        let row_lengths: Vec<(String, Vec<usize>)> = flow
            .zones
            .iter()
            .map(|(zone, rows)| (zone.clone(), rows.iter().map(Vec::len).collect()))
            .collect();
        let changed = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            flow_token_location(&flow, "coords"),
            Some(target_loc.clone())
        );
        assert_eq!(flow_token_location(&flow, "pie"), Some(source_loc.clone()));
        assert_eq!(
            flow.zones[&target_loc.0][target_loc.1][target_loc.2],
            source_token
        );
        assert_eq!(
            flow.zones[&source_loc.0][source_loc.1][source_loc.2],
            target_token
        );
        assert_eq!(
            flow.zones
                .iter()
                .map(|(zone, rows)| (zone.clone(), rows.iter().map(Vec::len).collect()))
                .collect::<Vec<_>>(),
            row_lengths
        );
        validate_flow(&flow).unwrap();

        let before_self = flow.clone();
        assert!(
            !apply_flow_drop(
                &mut flow,
                "coords",
                &FlowDropTarget::Swap {
                    target_uid: "coords".to_string(),
                },
            )
            .unwrap()
        );
        assert_eq!(flow, before_self);
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Swap {
                target_uid: "missing".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("missing"));
        assert_eq!(flow, before_self);
    }

    #[test]
    fn apply_swap_blocks_position_locked_source_or_target() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let before = flow.clone();
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("locked"));
        assert_eq!(flow, before);

        let mut flow2 = default_boat_flow();
        lock_token(
            &mut flow2,
            "coords",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let before2 = flow2.clone();
        let err = apply_flow_drop(
            &mut flow2,
            "coords",
            &FlowDropTarget::Swap {
                target_uid: "pie".to_string(),
            },
        )
        .unwrap_err();
        assert!(err.contains("locked"));
        assert_eq!(flow2, before2);
    }

    #[test]
    fn drag_reorder_reflows_cleanly_and_guards_locks_and_game() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie = placement_rect(&layout, "pie");
        let pointer = (pie.x as f64 + 8.0, pie.y as f64 + pie.h as f64 / 2.0);
        assert_eq!(
            flow_drop_target(&flow, &layout, "coords", pointer),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert!(
            apply_flow_drop(
                &mut flow,
                "coords",
                &FlowDropTarget::Dock {
                    zone: "right-bottom".to_string(),
                    target_uid: "pie".to_string(),
                    side: FlowDropSide::Before,
                },
            )
            .unwrap()
        );
        assert_eq!(
            flow.zones["right-bottom"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "pie", "piePercent"]
        );
        validate_flow(&flow).unwrap();
        let reflowed = layout_for(&flow, monitor, game, (384, 16384));
        assert!(reflowed.conflicts.is_empty(), "{:?}", reflowed.conflicts);
        let placed: Vec<FlowRect> = reflowed
            .placements
            .iter()
            .filter(|placement| !placement.unplaced)
            .map(|placement| placement.rect)
            .collect();
        for (index, a) in placed.iter().enumerate() {
            for b in placed.iter().skip(index + 1) {
                let overlap_w = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0);
                let overlap_h = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0);
                assert_eq!(
                    overlap_w * overlap_h,
                    0,
                    "reordered tokens must not overlap: {a:?} vs {b:?}"
                );
            }
        }

        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie = placement_rect(&layout, "pie");
        let pointer = (pie.x as f64 + 4.0, pie.y as f64 + pie.h as f64 / 2.0);
        assert_eq!(
            flow_drop_target(&flow, &layout, "piePercent", pointer),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            }
        );
        assert!(
            apply_flow_drop(
                &mut flow,
                "piePercent",
                &FlowDropTarget::Dock {
                    zone: "right-bottom".to_string(),
                    target_uid: "pie".to_string(),
                    side: FlowDropSide::Before,
                },
            )
            .unwrap()
        );
        assert_eq!(
            flow.zones["right-bottom"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["coords", "piePercent", "pie"]
        );

        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie = placement_rect(&layout, "pie");
        let center = (
            pie.x as f64 + pie.w as f64 / 2.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        );
        assert!(matches!(
            flow_drop_target_with_modifiers(&flow, &layout, "coords", center, true),
            FlowDropTarget::Blocked { reason }
                if reason.contains("cannot be swapped")
        ));

        let mut with_game = boat_flow_with_pie_in_right_bottom();
        with_game
            .zones
            .get_mut("right-bottom")
            .unwrap()
            .push(vec![FlowToken::widget("game")]);
        ensure_flow_uids(&mut with_game);
        let layout = layout_for(&with_game, monitor, game, (384, 16384));
        assert!(matches!(
            flow_drop_target(&with_game, &layout, "game", (10.0, 10.0)),
            FlowDropTarget::Blocked { reason } if reason.contains("game band")
        ));
        let err = apply_flow_drop(
            &mut with_game,
            "game",
            &FlowDropTarget::NewRow {
                zone: "right-bottom".to_string(),
                row_index: 0,
            },
        )
        .unwrap_err();
        assert!(err.contains("game band"));
        let before = with_game.clone();
        let err = apply_flow_drop(
            &mut with_game,
            "coords",
            &FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "game".to_string(),
                side: FlowDropSide::Before,
            },
        )
        .unwrap_err();
        assert!(err.contains("game band"));
        assert_eq!(with_game, before);
    }

    #[test]
    fn locked_target_dock_validates_side_bounds_and_reports_blocked() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let pie = placement_rect(&layout, "pie");
        let pointer_right = (
            pie.x as f64 + pie.w as f64 - 5.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        );
        let pointer_left = (pie.x as f64 + 5.0, pie.y as f64 + 20.0);
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "piePercent", pointer_right, false),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        assert_eq!(
            flow_drop_target_with_modifiers(&flow, &layout, "piePercent", pointer_left, false),
            FlowDropTarget::Dock {
                zone: "right-bottom".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );

        let center = (
            pie.x as f64 + pie.w as f64 / 2.0,
            pie.y as f64 + pie.h as f64 / 2.0,
        );
        let before_flow = flow.clone();
        let before_layout = layout.clone();
        let blocked = flow_drop_target_with_modifiers(&flow, &layout, "coords", center, false);
        assert_eq!(
            blocked,
            FlowDropTarget::Blocked {
                reason: "Position is locked – no valid side beside the obstacle.".to_string(),
            }
        );
        assert_eq!(flow, before_flow);
        assert_eq!(layout, before_layout);
        assert!(apply_flow_drop(&mut flow, "coords", &blocked).is_err());
        assert_eq!(flow, before_flow);

        let free = flow_drop_target(&flow, &layout, "coords", (1600.0, 1075.0));
        assert!(matches!(free, FlowDropTarget::NewRow { .. }), "{free:?}");

        let mut flow_left = default_boat_flow();
        lock_token(
            &mut flow_left,
            "eyeZoom",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let layout_left = layout_for(&flow_left, monitor, game, (384, 16384));
        let eye = placement_rect(&layout_left, "eyeZoom");
        let eye_center = (
            eye.x as f64 + eye.w as f64 / 2.0,
            eye.y as f64 + eye.h as f64 / 2.0,
        );
        let before_left = flow_left.clone();
        let blocked_left = flow_drop_target(&flow_left, &layout_left, "piePercent", eye_center);
        assert_eq!(
            blocked_left,
            FlowDropTarget::Blocked {
                reason: "Position is locked – no valid side beside the obstacle.".to_string(),
            }
        );
        assert!(apply_flow_drop(&mut flow_left, "piePercent", &blocked_left).is_err());
        assert_eq!(flow_left, before_left);

        let wide_game = centered_game(monitor, (1920.0, 420.0));
        let wide_specs = all_specs((1920, 420), monitor);
        let mut wide = default_wide_flow();
        lock_token(
            &mut wide,
            "pie",
            monitor,
            wide_game,
            &wide_specs,
            ProjectorLayout::Auto,
        );
        let wide_layout = layout_for(&wide, monitor, wide_game, (1920, 420));
        let wide_pie = placement_rect(&wide_layout, "pie");
        let wide_after = (
            wide_pie.x as f64 + wide_pie.w as f64 - 2.0,
            wide_pie.y as f64 + wide_pie.h as f64 / 2.0,
        );
        let wide_before = (
            wide_pie.x as f64 + 2.0,
            wide_pie.y as f64 + wide_pie.h as f64 / 2.0,
        );
        assert_eq!(
            flow_drop_target(&wide, &wide_layout, "piePercent", wide_after),
            FlowDropTarget::Dock {
                zone: "bottom-center".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        assert_eq!(
            flow_drop_target(&wide, &wide_layout, "piePercent", wide_before),
            FlowDropTarget::Dock {
                zone: "bottom-center".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::Before,
            }
        );
    }

    #[test]
    fn orientation_migration_roundtrip_and_switched_drop() {
        let lr = default_boat_flow();
        let ab = migrate_flow_to_orientation(&lr, FlowOrientation::AboveBelow);
        assert!(
            SIDE_ZONE_KEYS
                .iter()
                .all(|key| !ab.zones.contains_key(*key))
        );
        assert!(
            ab.zones
                .keys()
                .all(|key| FIELD_ZONE_KEYS.contains(&key.as_str()))
        );
        assert_eq!(ab.zones["top-left"][0][0].uid.as_deref(), Some("eyeZoom"));
        assert_eq!(
            ab.zones["top-center"][0][0].uid.as_deref(),
            Some("cCounter")
        );
        assert_eq!(ab.zones["top-right"][0][0].uid.as_deref(), Some("eCounter"));
        assert_eq!(
            ab.zones["bottom-center"][0][0].uid.as_deref(),
            Some("coords")
        );
        assert_eq!(
            ab.zones["bottom-right"][0]
                .iter()
                .map(|token| token.widget.as_str())
                .collect::<Vec<_>>(),
            vec!["pie", "piePercent"]
        );
        assert_eq!(
            migrate_flow_to_orientation(&ab, FlowOrientation::LeftRight),
            lr
        );

        let mut multi = ProjectorFlow::default();
        multi.zones.insert(
            "left".to_string(),
            vec![
                vec![FlowToken::widget("a")],
                vec![FlowToken::widget("b")],
                vec![FlowToken::widget("c")],
            ],
        );
        multi.zones.insert(
            "right".to_string(),
            vec![
                vec![FlowToken::widget("d")],
                vec![FlowToken::widget("e")],
                vec![FlowToken::widget("f")],
                vec![FlowToken::widget("g")],
                vec![FlowToken::widget("h")],
            ],
        );
        let lr_multi = migrate_flow_to_orientation(&multi, FlowOrientation::LeftRight);
        assert_eq!(lr_multi.zones["left-top"][0][0].widget, "a");
        assert_eq!(lr_multi.zones["left-middle"][0][0].widget, "b");
        assert_eq!(lr_multi.zones["left-bottom"][0][0].widget, "c");
        assert_eq!(lr_multi.zones["right-top"][0][0].widget, "d");
        assert_eq!(lr_multi.zones["right-middle"][0][0].widget, "e");
        assert_eq!(
            lr_multi.zones["right-bottom"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["f", "g", "h"]
        );

        let ab_multi = migrate_flow_to_orientation(&multi, FlowOrientation::AboveBelow);
        assert_eq!(
            ab_multi.zones["top-left"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["a"]
        );
        assert_eq!(
            ab_multi.zones["bottom-left"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "c"]
        );
        assert_eq!(ab_multi.zones["top-center"][0][0].widget, "d");
        assert_eq!(ab_multi.zones["top-right"][0][0].widget, "e");
        assert_eq!(ab_multi.zones["bottom-center"][0][0].widget, "f");
        assert_eq!(
            ab_multi.zones["bottom-right"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["g", "h"]
        );
        let ab_back = migrate_flow_to_orientation(&ab_multi, FlowOrientation::LeftRight);
        assert_eq!(ab_back.zones["left-top"][0][0].widget, "a");
        assert_eq!(
            ab_back.zones["left-bottom"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "c"]
        );
        assert_eq!(ab_back.zones["right-top"][0][0].widget, "d");
        assert_eq!(ab_back.zones["right-middle"][0][0].widget, "e");
        assert_eq!(
            ab_back.zones["right-bottom"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["f", "g", "h"]
        );

        let monitor = (1920, 1080);
        let wide = centered_game(monitor, (1920.0, 420.0));
        let mut flow = default_boat_flow();
        let layout = layout_for(&flow, monitor, wide, (1920, 420));
        assert_eq!(layout.metrics.orientation, FlowOrientation::AboveBelow);
        let pie_rect = placement_rect(&layout, "pie");
        let pointer = (
            pie_rect.x as f64 + pie_rect.w as f64 / 2.0,
            pie_rect.y as f64 + 10.0,
        );
        let target = flow_drop_target(&flow, &layout, "coords", pointer);
        assert_eq!(
            target,
            FlowDropTarget::Dock {
                zone: "bottom-right".to_string(),
                target_uid: "pie".to_string(),
                side: FlowDropSide::After,
            }
        );
        let changed = apply_flow_drop(&mut flow, "coords", &target).unwrap();
        assert!(changed);
        assert!(
            flow.zones
                .keys()
                .all(|key| FIELD_ZONE_KEYS.contains(&key.as_str()))
        );
        for uid in [
            "eyeZoom",
            "cCounter",
            "eCounter",
            "coords",
            "pie",
            "piePercent",
        ] {
            assert!(
                flow_token_location(&flow, uid).is_some(),
                "lost token {uid}"
            );
        }
        let coords = flow_token_location(&flow, "coords").unwrap();
        let pie = flow_token_location(&flow, "pie").unwrap();
        assert_eq!(coords.0, "bottom-right");
        assert_eq!(coords.1, pie.1);
        assert_eq!(coords.2, pie.2 + 1);
        validate_flow(&flow).unwrap();

        let tall = tall_game(monitor);
        let mut wide_flow = default_wide_flow();
        let layout = layout_for(&wide_flow, monitor, tall, (350, 750));
        assert_eq!(layout.metrics.orientation, FlowOrientation::LeftRight);
        let c_rect = placement_rect(&layout, "cCounter");
        let target = flow_drop_target(
            &wide_flow,
            &layout,
            "coords",
            (c_rect.x as f64 + 5.0, c_rect.y as f64 + 5.0),
        );
        assert_eq!(
            target,
            FlowDropTarget::Dock {
                zone: "right-top".to_string(),
                target_uid: "cCounter".to_string(),
                side: FlowDropSide::Before,
            }
        );
        let changed = apply_flow_drop(&mut wide_flow, "coords", &target).unwrap();
        assert!(changed);
        assert!(
            wide_flow
                .zones
                .keys()
                .all(|key| SIDE_ZONE_KEYS.contains(&key.as_str()))
        );
        for uid in ["cCounter", "eCounter", "coords", "pie", "piePercent"] {
            assert!(
                flow_token_location(&wide_flow, uid).is_some(),
                "lost token {uid}"
            );
        }
        assert_eq!(
            flow_token_location(&wide_flow, "coords"),
            Some(("right-top".to_string(), 0, 0))
        );
        validate_flow(&wide_flow).unwrap();
    }

    #[test]
    fn apply_errors_for_unknown_uid_target_and_invalid_flow() {
        let mut flow = default_boat_flow();
        let before = flow.clone();
        let err = apply_flow_drop(
            &mut flow,
            "missing",
            &FlowDropTarget::NewRow {
                zone: "right".to_string(),
                row_index: 0,
            },
        )
        .unwrap_err();
        assert!(err.contains("missing"));
        assert_eq!(flow, before);
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Dock {
                zone: "right".to_string(),
                target_uid: "missing".to_string(),
                side: FlowDropSide::Before,
            },
        )
        .unwrap_err();
        assert!(err.contains("missing"));
        assert_eq!(flow, before);
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::NewRow {
                zone: "bogus".to_string(),
                row_index: 0,
            },
        )
        .unwrap_err();
        assert!(err.contains("bogus"));
        assert_eq!(flow, before);
        let err = apply_flow_drop(
            &mut flow,
            "coords",
            &FlowDropTarget::Blocked {
                reason: "nein".to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(err, "nein");
        assert_eq!(flow, before);

        let mut invalid = default_boat_flow();
        invalid.left_x = 0.9;
        invalid.right_x = 0.1;
        let before_invalid = invalid.clone();
        assert!(
            apply_flow_drop(
                &mut invalid,
                "coords",
                &FlowDropTarget::NewRow {
                    zone: "right".to_string(),
                    row_index: 0,
                },
            )
            .is_err()
        );
        assert_eq!(invalid, before_invalid);
    }

    #[test]
    fn flow_size_serde_roundtrip_and_validation() {
        let mut flow = default_boat_flow();
        token_mut(&mut flow, "pie").size = Some(FlowSize {
            w: 123.5,
            h: 456.25,
        });
        validate_flow(&flow).unwrap();
        let json = serde_json::to_string(&flow).unwrap();
        assert!(json.contains("\"size\""));
        let back: ProjectorFlow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, flow);

        let token: FlowToken = serde_json::from_str(r#"{"widget":"pie"}"#).unwrap();
        assert_eq!(token.size, None);

        for bad in [
            (0.0, 10.0),
            (10.0, 0.0),
            (-1.0, 10.0),
            (10.0, -1.0),
            (f64::NAN, 10.0),
            (10.0, f64::INFINITY),
            (1_000_001.0, 10.0),
        ] {
            let mut invalid = flow.clone();
            token_mut(&mut invalid, "pie").size = Some(FlowSize { w: bad.0, h: bad.1 });
            assert!(validate_flow(&invalid).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn resize_flow_token_preserves_aspect_and_scales_with_output_height() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let window = (384, 16384);
        let layout = layout_for(&default_boat_flow(), monitor, game, window);
        let mut flow = default_boat_flow();
        assert!(resize_flow_token(&mut flow, &layout, "cCounter", (470.0, 60.0)).unwrap());
        let size = token_mut(&mut flow, "cCounter").size.unwrap();
        assert!((size.w - 470.0).abs() < 1e-6, "{size:?}");
        assert!((size.h - 70.0).abs() < 1e-6, "{size:?}");
        validate_flow(&flow).unwrap();

        for (monitor, window) in [
            ((1920, 1080), (384, 16384)),
            ((2560, 1440), (384, 16384)),
            ((1280, 720), (350, 750)),
        ] {
            let scale = monitor.1 as f64 / REF_H;
            let specs = all_specs(window, monitor);
            let layout = compute_flow_layout(
                "test",
                monitor,
                Some(boat_game(monitor)),
                &specs,
                &flow,
                ProjectorLayout::Auto,
            );
            let rect = placement_rect(&layout, "cCounter");
            assert!(
                (rect.w as f64 - 470.0 * scale).abs() <= 1.0,
                "{monitor:?} {rect:?}"
            );
            assert!(
                (rect.h as f64 - 70.0 * scale).abs() <= 1.0,
                "{monitor:?} {rect:?}"
            );
        }
    }

    #[test]
    fn resize_from_scaled_layout_uses_rendered_placement_size() {
        let monitor = (1920, 1080);
        let game = centered_game(monitor, (1920.0, 420.0));
        let window = (1920, 420);
        let specs = all_specs(window, monitor);
        let mut flow = default_wide_flow();
        let before = compute_flow_layout(
            "wide",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(before.factor < 1.0);
        let pie = placement_rect(&before, "pie");
        assert!(
            resize_flow_token(&mut flow, &before, "pie", (pie.w as f64, pie.h as f64)).unwrap()
        );
        let size = token_mut(&mut flow, "pie").size.unwrap();
        assert!((size.w - pie.w as f64).abs() < 0.01, "{size:?}");
        assert!((size.h - pie.h as f64).abs() < 0.01, "{size:?}");
        let after = compute_flow_layout(
            "wide",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        let rect = placement_rect(&after, "pie");
        assert_eq!((rect.w, rect.h), (pie.w, pie.h));
    }

    #[test]
    fn resize_flow_token_clamps_to_min_output_and_screen_bounds() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let window = (384, 16384);
        let specs = all_specs(window, monitor);
        let base_layout = layout_for(&default_boat_flow(), monitor, game, window);

        let mut small = default_boat_flow();
        assert!(resize_flow_token(&mut small, &base_layout, "cCounter", (1.0, 1.0)).unwrap());
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &small,
            ProjectorLayout::Auto,
        );
        let rect = placement_rect(&layout, "cCounter");
        assert_eq!(rect.h, 16, "{rect:?}");
        assert!(rect.w >= 16, "{rect:?}");

        let mut large = default_boat_flow();
        assert!(
            resize_flow_token(&mut large, &base_layout, "cCounter", (100_000.0, 100_000.0))
                .unwrap()
        );
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &large,
            ProjectorLayout::Auto,
        );
        let rect = placement_rect(&layout, "cCounter");
        assert_eq!(rect.w, 1920, "{rect:?}");
        assert_eq!(rect.h, 286, "{rect:?}");
    }

    #[test]
    fn resize_noop_reset_and_lock_guards() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let window = (384, 16384);
        let mut flow = default_boat_flow();
        let layout = layout_for(&flow, monitor, game, window);
        let before = flow.clone();
        assert!(!resize_flow_token(&mut flow, &layout, "cCounter", (376.0, 56.0)).unwrap());
        assert_eq!(flow, before);
        assert!(resize_flow_token(&mut flow, &layout, "missing", (100.0, 100.0)).is_err());

        assert!(resize_flow_token(&mut flow, &layout, "cCounter", (470.0, 60.0)).unwrap());
        let after_resize = flow.clone();
        let layout_resized = layout_for(&flow, monitor, game, window);
        let rect = placement_rect(&layout_resized, "cCounter");
        assert_eq!((rect.w, rect.h), (470, 70));
        assert!(
            !resize_flow_token(
                &mut flow,
                &layout_resized,
                "cCounter",
                (rect.w as f64, rect.h as f64)
            )
            .unwrap()
        );
        assert_eq!(flow, after_resize);

        token_mut(&mut flow, "cCounter").locks.position = true;
        assert_eq!(
            resize_flow_token(&mut flow, &layout_resized, "cCounter", (470.0, 70.0)).unwrap_err(),
            "Position is locked – unlock it first."
        );
        assert_eq!(
            reset_flow_token_size(&mut flow, "cCounter").unwrap_err(),
            "Position is locked – unlock it first."
        );
        assert_eq!(
            token_mut(&mut flow, "cCounter").size,
            Some(FlowSize { w: 470.0, h: 70.0 })
        );
        token_mut(&mut flow, "cCounter").locks.position = false;

        token_mut(&mut flow, "cCounter").locks.size = true;
        let frozen = layout_for(&flow, monitor, game, window);
        let rect = placement_rect(&frozen, "cCounter");
        assert_eq!((rect.w, rect.h), (470, 70));
        assert_eq!(
            resize_flow_token(&mut flow, &frozen, "cCounter", (500.0, 74.0)).unwrap_err(),
            "Size is locked – unlock it first."
        );
        assert_eq!(
            reset_flow_token_size(&mut flow, "cCounter").unwrap_err(),
            "Size is locked – unlock it first."
        );
        token_mut(&mut flow, "cCounter").locks.size = false;
        assert_eq!(
            token_mut(&mut flow, "cCounter").size,
            Some(FlowSize { w: 470.0, h: 70.0 })
        );

        assert!(reset_flow_token_size(&mut flow, "cCounter").unwrap());
        assert!(token_mut(&mut flow, "cCounter").size.is_none());
        assert!(!reset_flow_token_size(&mut flow, "cCounter").unwrap());
        let natural = placement_rect(&layout_for(&flow, monitor, game, window), "cCounter");
        assert_eq!(natural.to_array(), [1321, 152, 376, 56]);
        assert!(reset_flow_token_size(&mut flow, "missing").is_err());

        let mut gap_flow = boat_flow_with_pie_in_right_bottom();
        let mut gap = FlowToken::gap("piePercent");
        gap.uid = Some("gap-slot".to_string());
        gap.size = Some(FlowSize { w: 88.0, h: 248.0 });
        gap_flow.zones.get_mut("right-bottom").unwrap()[0][1] = gap;
        let gap_layout = layout_for(&gap_flow, monitor, game, window);
        assert_eq!(
            resize_flow_token(&mut gap_flow, &gap_layout, "gap-slot", (100.0, 100.0)).unwrap_err(),
            "Only widgets can be resized."
        );
        gap_flow.zones.get_mut("right-bottom").unwrap()[0][1]
            .locks
            .size = true;
        assert!(reset_flow_token_size(&mut gap_flow, "gap-slot").is_err());
        gap_flow.zones.get_mut("right-bottom").unwrap()[0][1]
            .locks
            .size = false;
        assert!(reset_flow_token_size(&mut gap_flow, "gap-slot").unwrap());
        assert!(gap_flow.zones["right-bottom"][0][1].size.is_none());
    }

    #[test]
    fn custom_size_survives_gap_moves_swaps_and_position_lock_capture() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let window = (384, 16384);
        let specs = all_specs(window, monitor);
        let expected_size = FlowSize { w: 470.0, h: 70.0 };

        let mut gap_flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&gap_flow, monitor, game, window);
        assert!(resize_flow_token(&mut gap_flow, &layout, "cCounter", (470.0, 60.0)).unwrap());
        let mut gap = FlowToken::gap("piePercent");
        gap.uid = Some("gap-slot".to_string());
        gap_flow.zones.get_mut("right-bottom").unwrap()[0][1] = gap;
        let source = flow_token_location(&gap_flow, "cCounter").unwrap();
        assert!(
            apply_flow_drop(
                &mut gap_flow,
                "cCounter",
                &FlowDropTarget::Gap {
                    zone: "right-bottom".to_string(),
                    target_uid: "gap-slot".to_string(),
                },
            )
            .unwrap()
        );
        let source_gap = &gap_flow.zones[&source.0][source.1][source.2];
        assert_eq!(source_gap.kind, FlowTokenKind::Gap);
        assert_eq!(source_gap.size, Some(expected_size));
        assert!(!source_gap.locks.position);
        assert!(!source_gap.locks.size);
        let moved = token_mut(&mut gap_flow, "cCounter");
        assert_eq!(moved.size, Some(expected_size));

        let mut swap_flow = default_boat_flow();
        assert!(resize_flow_token(&mut swap_flow, &layout, "cCounter", (470.0, 60.0)).unwrap());
        assert!(
            apply_flow_drop(
                &mut swap_flow,
                "cCounter",
                &FlowDropTarget::Swap {
                    target_uid: "pie".to_string(),
                },
            )
            .unwrap()
        );
        assert_eq!(
            token_mut(&mut swap_flow, "cCounter").size,
            Some(expected_size)
        );
        assert_eq!(token_mut(&mut swap_flow, "pie").size, None);

        let mut lock_flow = default_boat_flow();
        assert!(resize_flow_token(&mut lock_flow, &layout, "cCounter", (470.0, 60.0)).unwrap());
        let resized = layout_for(&lock_flow, monitor, game, window);
        let resized_rect = placement_rect(&resized, "cCounter");
        assert_eq!((resized_rect.w, resized_rect.h), (470, 70));
        let capture = lock_token(
            &mut lock_flow,
            "cCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        assert_eq!(
            capture.lock_output.rect,
            Some(FlowLockRect {
                x: resized_rect.x as f64,
                y: resized_rect.y as f64,
                w: 470.0,
                h: 70.0,
            })
        );
        let locked = layout_for(&lock_flow, monitor, game, window);
        assert_eq!(placement_rect(&locked, "cCounter"), resized_rect);
        assert_eq!(
            token_mut(&mut lock_flow, "cCounter").size,
            Some(expected_size)
        );
    }

    #[test]
    fn custom_sized_tokens_are_protected_from_fallback_and_keep_overflow_conflict() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let window = (384, 16384);
        let specs = all_specs(window, monitor);

        let mut custom = FlowToken::widget("cCounter");
        custom.size = Some(FlowSize { w: 700.0, h: 56.0 });
        let mut flow = ProjectorFlow::default();
        flow.zones.insert(
            "right".to_string(),
            vec![vec![custom.clone(), FlowToken::widget("pie")]],
        );
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.factor, 1.0, "{:?}", layout.warnings);
        assert!(!layout.dropped.iter().any(|d| d.widget == "cCounter"));
        assert!(layout.dropped.iter().any(|d| d.widget == "pie"));
        let conflict = layout
            .conflicts
            .iter()
            .find(|conflict| conflict.widget == "cCounter")
            .expect("custom overflow conflict");
        assert_eq!(conflict.kind, FlowConflictKind::Bounds);
        assert!(conflict.out_of_screen);

        let mut only_custom = ProjectorFlow::default();
        only_custom
            .zones
            .insert("right".to_string(), vec![vec![custom.clone()]]);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &only_custom,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.factor, 1.0);
        assert!(layout.dropped.is_empty());
        assert!(layout.conflicts.iter().any(|c| c.out_of_screen));

        let mut all_custom = ProjectorFlow::default();
        all_custom.zones.insert(
            "right".to_string(),
            vec![vec![
                FlowToken {
                    size: Some(FlowSize { w: 200.0, h: 80.0 }),
                    ..custom
                },
                FlowToken {
                    size: Some(FlowSize { w: 150.0, h: 60.0 }),
                    ..FlowToken::widget("eCounter")
                },
            ]],
        );
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &all_custom,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.factor, 1.0);
        let rect = placement_rect(&layout, "cCounter");
        assert_eq!((rect.w, rect.h), (200, 80));
        let rect = placement_rect(&layout, "eCounter");
        assert_eq!((rect.w, rect.h), (150, 60));
    }
    #[test]
    fn locked_rows_allow_a_new_row_above_and_keep_row_order() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let names: Vec<String> = ["game", "eyeZoom", "pie", "piePercent", "eCounter"]
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        let mut flow = auto_flow(&names, monitor, Some(game), ProjectorLayout::Auto);
        lock_token(
            &mut flow,
            "eCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        lock_token(
            &mut flow,
            "piePercent",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        flow.zones
            .get_mut("right-middle")
            .unwrap()
            .insert(0, vec![FlowToken::widget("cCounter")]);
        ensure_flow_uids(&mut flow);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let c_counter = layout.rects["cCounter"].to_array();
        let e_counter = layout.rects["eCounter"].to_array();
        assert!(
            c_counter[1] + c_counter[3] <= e_counter[1],
            "new row before locked rows must fit above: {c_counter:?} vs {e_counter:?}"
        );
    }

    #[test]
    fn unlocking_one_widget_in_locked_row_does_not_overlap_other_rows() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let names: Vec<String> = ["game", "eyeZoom", "pie", "piePercent", "eCounter"]
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        let mut flow = auto_flow(&names, monitor, Some(game), ProjectorLayout::Auto);
        lock_token(
            &mut flow,
            "eCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        lock_token(
            &mut flow,
            "piePercent",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        flow.zones
            .get_mut("right-middle")
            .unwrap()
            .insert(1, vec![FlowToken::widget("cCounter")]);
        ensure_flow_uids(&mut flow);
        unlock_token(&mut flow, "pie");
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let c_counter = FRect::from_flow(layout.rects["cCounter"]);
        let pie = FRect::from_flow(layout.rects["pie"]);
        assert!(!intersects(c_counter, pie));
    }
    #[test]
    fn left_right_side_zones_use_vertical_thirds_and_fixed_widget_slots() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let flow = auto_flow(&all_names(), monitor, Some(game), ProjectorLayout::Auto);
        assert_eq!(flow.zones["left-middle"][0][0].widget, "eyeZoom");
        assert_eq!(flow.zones["right-top"][0][0].widget, "cCounter");
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| row
                    .iter()
                    .map(|token| token.widget.as_str())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            vec![vec!["eCounter"], vec!["coords"], vec!["pie", "piePercent"]]
        );
        assert!(!flow.zones.contains_key("right-bottom"));
        let layout = compute_flow_layout(
            "tall",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.metrics.orientation, FlowOrientation::LeftRight);
        assert!(layout.metrics.guided);
        assert_eq!(
            layout.metrics.zones["left-top"].to_array(),
            [0, 0, 768, 360]
        );
        assert_eq!(
            layout.metrics.zones["left-middle"].to_array(),
            [0, 360, 768, 360]
        );
        assert_eq!(
            layout.metrics.zones["left-bottom"].to_array(),
            [0, 720, 768, 360]
        );
        assert_eq!(
            layout.metrics.zones["right-top"].to_array(),
            [1152, 0, 768, 360]
        );
        assert_eq!(
            layout.metrics.zones["right-middle"].to_array(),
            [1152, 360, 768, 360]
        );
        assert_eq!(
            layout.metrics.zones["right-bottom"].to_array(),
            [1152, 720, 768, 360]
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        for placement in &layout.placements {
            assert!(
                SIDE_ZONE_KEYS.contains(&placement.zone.as_str()),
                "{placement:?}"
            );
        }
        assert_eq!(layout.rects["eyeZoom"].to_array(), [77, 135, 616, 810]);
        assert_eq!(layout.rects["cCounter"].to_array(), [1321, 152, 376, 56]);
        assert_eq!(layout.rects["eCounter"].to_array(), [1321, 306, 184, 56]);
        assert_eq!(layout.rects["coords"].to_array(), [1321, 386, 566, 26]);
        assert_eq!(layout.rects["pie"].to_array(), [1321, 436, 319, 338]);
        assert_eq!(layout.rects["piePercent"].to_array(), [1664, 481, 88, 248]);
    }

    #[test]
    fn legacy_left_right_flow_migrates_to_side_zones_without_losing_widgets() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);
        let legacy = ProjectorFlow {
            zones: BTreeMap::from([
                ("left".to_string(), vec![vec![FlowToken::widget("eyeZoom")]]),
                (
                    "right".to_string(),
                    vec![
                        vec![FlowToken::widget("cCounter")],
                        vec![FlowToken::widget("eCounter")],
                        vec![FlowToken::widget("coords")],
                        vec![FlowToken::widget("pie"), FlowToken::widget("piePercent")],
                    ],
                ),
            ]),
            ..ProjectorFlow::default()
        };
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &legacy,
            ProjectorLayout::Auto,
        );
        assert_eq!(layout.metrics.orientation, FlowOrientation::LeftRight);
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        for placement in &layout.placements {
            assert!(
                SIDE_ZONE_KEYS.contains(&placement.zone.as_str()),
                "{placement:?}"
            );
        }
        for (uid, zone) in [
            ("eyeZoom", "left-middle"),
            ("cCounter", "right-top"),
            ("eCounter", "right-middle"),
            ("coords", "right-middle"),
            ("pie", "right-middle"),
            ("piePercent", "right-middle"),
        ] {
            let placement = layout
                .placements
                .iter()
                .find(|placement| placement.uid.as_deref() == Some(uid))
                .unwrap_or_else(|| panic!("lost token {uid}"));
            assert_eq!(placement.zone, zone, "{uid}");
        }
        assert_eq!(layout.rects["eyeZoom"].to_array(), [77, 135, 616, 810]);
        assert_eq!(layout.rects["cCounter"].to_array(), [1321, 152, 376, 56]);
        assert_eq!(layout.rects["pie"].to_array(), [1321, 436, 319, 338]);
    }

    #[test]
    fn side_area_protrusion_is_allowed_cross_area_avoidance_and_conflict_work() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let specs = all_specs((384, 16384), monitor);

        let flow = default_boat_flow();
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let eye_zone = layout.metrics.zones["left-middle"];
        let eye = layout.rects["eyeZoom"];
        assert!(eye.y < eye_zone.y, "eyeZoom protrudes above left-middle");
        assert!(
            eye.y + eye.h > eye_zone.y + eye_zone.h,
            "eyeZoom protrudes below left-middle"
        );

        let mut flow = boat_flow_with_pie_in_right_bottom();
        flow.zones.insert(
            "right-middle".to_string(),
            vec![vec![FlowToken::widget("eCounter")]],
        );
        token_mut(&mut flow, "eCounter").size = Some(FlowSize { w: 184.0, h: 350.0 });
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let e_rect = layout.rects["eCounter"];
        let pie_rect = layout.rects["pie"];
        assert_eq!(
            layout
                .placements
                .iter()
                .find(|placement| placement.uid.as_deref() == Some("eCounter"))
                .unwrap()
                .zone,
            "right-middle"
        );
        assert_eq!(
            layout
                .placements
                .iter()
                .find(|placement| placement.uid.as_deref() == Some("pie"))
                .unwrap()
                .zone,
            "right-bottom"
        );
        assert!(!intersects(
            FRect::from_flow(e_rect),
            FRect::from_flow(pie_rect)
        ));
        assert_eq!(
            pie_rect.y as f64,
            e_rect.y as f64 + e_rect.h as f64 + layout.metrics.gap_px
        );

        let mut flow = default_shared_flow();
        lock_token(
            &mut flow,
            "cCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        lock_token(
            &mut flow,
            "eCounter",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let c_lock = token_mut(&mut flow, "cCounter").lock_rect.unwrap();
        let c_output = token_mut(&mut flow, "cCounter").lock_output.clone();
        let e = token_mut(&mut flow, "eCounter");
        e.lock_rect = Some(c_lock);
        e.lock_output = c_output;
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.iter().any(|conflict| {
            conflict.kind == FlowConflictKind::Overlap
                && conflict.other_zone.is_some()
                && conflict.other_zone.as_deref() != Some(conflict.zone.as_str())
        }));
    }

    #[test]
    fn side_zone_drop_targets_and_new_rows_map_across_areas() {
        let monitor = (1920, 1080);
        let game = boat_game(monitor);
        let mut flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let target = flow_drop_target(&flow, &layout, "piePercent", (1400.0, 550.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-middle".to_string(),
                row_index: 1,
            }
        );
        assert!(apply_flow_drop(&mut flow, "piePercent", &target).unwrap());
        assert_eq!(
            flow_token_location(&flow, "piePercent"),
            Some(("right-middle".to_string(), 1, 0))
        );
        assert_eq!(
            flow.zones["right-middle"]
                .iter()
                .map(|row| row[0].widget.as_str())
                .collect::<Vec<_>>(),
            vec!["eCounter", "piePercent", "coords"]
        );
        assert_eq!(
            flow_token_location(&flow, "pie"),
            Some(("right-bottom".to_string(), 0, 0))
        );

        let mut flow = boat_flow_with_pie_in_right_bottom();
        let layout = layout_for(&flow, monitor, game, (384, 16384));
        let target = flow_drop_target(&flow, &layout, "cCounter", (1400.0, 1078.0));
        assert_eq!(
            target,
            FlowDropTarget::NewRow {
                zone: "right-bottom".to_string(),
                row_index: 1,
            }
        );
        assert!(apply_flow_drop(&mut flow, "cCounter", &target).unwrap());
        assert_eq!(
            flow_token_location(&flow, "cCounter"),
            Some(("right-bottom".to_string(), 1, 0))
        );
        assert!(!flow.zones.contains_key("right-top"));
        validate_flow(&flow).unwrap();
    }
    #[test]
    fn rows_before_a_locked_widget_pack_above_it_with_the_normal_gap() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let mut flow = default_boat_flow();
        lock_token(
            &mut flow,
            "pie",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        flow.zones
            .get_mut("right-middle")
            .unwrap()
            .insert(2, vec![FlowToken::widget("smallWidget")]);
        ensure_flow_uids(&mut flow);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let e_counter = layout.rects["eCounter"].to_array();
        let coords = layout.rects["coords"].to_array();
        let small = layout.rects["smallWidget"].to_array();
        let pie = layout.rects["pie"].to_array();
        assert_eq!(pie, [1321, 436, 319, 338]);
        assert_eq!(small[1] + small[3] + 24, pie[1], "{small:?} vs {pie:?}");
        assert_eq!(
            coords[1] + coords[3] + 24,
            small[1],
            "{coords:?} vs {small:?}"
        );
        assert_eq!(
            e_counter[1] + e_counter[3] + 24,
            coords[1],
            "{e_counter:?} vs {coords:?}"
        );
    }

    #[test]
    fn two_small_rows_fill_the_space_above_a_locked_eyezoom() {
        let monitor = (1920, 1080);
        let specs = all_specs((384, 16384), monitor);
        let game = boat_game(monitor);
        let mut flow = default_tall_flow();
        lock_token(
            &mut flow,
            "eyeZoom",
            monitor,
            game,
            &specs,
            ProjectorLayout::Auto,
        );
        let small = |name: &str| FlowToken {
            size: Some(FlowSize { w: 120.0, h: 26.0 }),
            ..FlowToken::widget(name)
        };
        let rows = flow.zones.get_mut("left-middle").unwrap();
        rows.insert(0, vec![small("smallA")]);
        rows.insert(1, vec![small("smallB")]);
        ensure_flow_uids(&mut flow);
        let layout = compute_flow_layout(
            "test",
            monitor,
            Some(game),
            &specs,
            &flow,
            ProjectorLayout::Auto,
        );
        assert!(layout.conflicts.is_empty(), "{:?}", layout.conflicts);
        let eye_zoom = layout.rects["eyeZoom"].to_array();
        let first = layout.rects["smallA"].to_array();
        let second = layout.rects["smallB"].to_array();
        assert_eq!(eye_zoom, [77, 135, 616, 810]);
        assert_eq!(
            second[1] + second[3] + 24,
            eye_zoom[1],
            "{second:?} vs {eye_zoom:?}"
        );
        assert_eq!(
            first[1] + first[3] + 24,
            second[1],
            "{first:?} vs {second:?}"
        );
        assert!(first[1] >= 0, "{first:?}");
    }
}
