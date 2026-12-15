//! A profile-independent projector geometry calculator.
//!
//! It answers, for an explicit `(window, output, GUI scale, virtual output,
//! layout, widget selection)` tuple: which effective GUI scale is used, which
//! source rect every widget takes from the game window, where each widget lands
//! on the projector, which regions stay free and what the runtime would warn
//! about. It is a thin, read-only composition of the canonical helpers in
//! [`crate::projector`] (`effective_gui_scale`, `reserved_game_rect`,
//! `widget_specs`, `place`, `control`) — it adds no second geometry formula.
//!
//! The GUI uses it for its "Geometry calculator" panel; nothing here reads a
//! profile, a monitor or a file.

use serde::{Deserialize, Serialize};

use crate::config::{ModeProjector, ProjectorLayout};
use crate::projector::{self, ClientOptions, Geometry};

/// The inputs of one calculation. Every field is explicit so the calculator
/// runs without a loaded profile.
#[derive(Debug, Clone, PartialEq)]
pub struct CalculatorInput {
    /// Game-window size in game pixels (`modeSwitch.*.size`, or the fullscreen
    /// monitor size).
    pub window: (u32, u32),
    /// Projector/output monitor size in physical pixels.
    pub monitor: (u32, u32),
    /// The configured GUI scale (`0` = auto) and the Unicode-font flag.
    pub client: ClientOptions,
    /// Whether the mode runs on a virtual (headless) output.
    pub virtual_output: bool,
    /// Whether the game window is on the projector's own output. Only used when
    /// `virtual_output` is false: it decides whether the window (not just the
    /// band) reserves space. A standalone calculator defaults to `true`.
    pub projector_on_game_monitor: bool,
    /// Where the widgets go relative to the reserved middle.
    pub layout: ProjectorLayout,
    /// The widget selection and its per-widget overrides (built-ins and the
    /// mode's custom widgets).
    pub setup: ModeProjector,
}

impl CalculatorInput {
    /// A standalone input: auto GUI scale, no Unicode font, non-virtual with
    /// the projector on the game's output, `auto` layout and the default widget
    /// selection.
    pub fn new(window: (u32, u32), monitor: (u32, u32)) -> Self {
        Self {
            window,
            monitor,
            client: ClientOptions::default(),
            virtual_output: false,
            projector_on_game_monitor: true,
            layout: ProjectorLayout::Auto,
            setup: ModeProjector::default(),
        }
    }
}

/// How a widget gets its destination: the core's automatic layout, an explicit
/// anchor override, an explicit fractional `size`, or the centred `game` band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlacementKind {
    Auto,
    Anchored,
    Fractional,
    GameBand,
}

impl PlacementKind {
    pub fn label(self) -> &'static str {
        match self {
            PlacementKind::Auto => "auto",
            PlacementKind::Anchored => "anchored",
            PlacementKind::Fractional => "size",
            PlacementKind::GameBand => "game band",
        }
    }
}

/// One widget in a [`CalculatorReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetResult {
    pub name: String,
    /// The source crop in game-window pixels.
    pub source_rect: [i64; 4],
    pub placement: PlacementKind,
    /// `[x, y, w, h]` on the projector after capture clipping, or `None` when
    /// the core dropped or skipped it (no fabricated rectangle).
    pub destination: Option<[i64; 4]>,
    /// Integer magnification, when the pane uses `scale`.
    pub scale: Option<[u32; 2]>,
    /// Explicit fractional target size, when the pane uses `size`.
    pub size: Option<[u32; 2]>,
    /// True when `place` did not emit the widget at all (it does not fit).
    pub dropped: bool,
}

/// The full result of one calculation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalculatorReport {
    pub effective_gui_scale: u32,
    /// The geometry the core helpers ran on (window, capture, origin, projector).
    pub geometry: Geometry,
    /// The middle kept free for the game, in projector pixels.
    pub reserved_game_rect: Option<[i64; 4]>,
    /// The free regions the automatic layout can use, largest first.
    pub free_regions: Vec<[i64; 4]>,
    pub widgets: Vec<WidgetResult>,
    /// The runtime's placement and capture warnings, plus the game-on-a-monitor
    /// note. Wording matches `place`/`control`.
    pub warnings: Vec<String>,
}

/// Computes a [`CalculatorReport`] from explicit inputs.
///
/// The capture output is the game window on a virtual output, the projector
/// output when the game is on it, and the game window itself otherwise (a
/// standalone assumption: the window is captured directly).
pub fn calculate(input: &CalculatorInput) -> CalculatorReport {
    let geometry = geometry_for(input);
    let gui_scale =
        projector::effective_gui_scale(geometry.window.0, geometry.window.1, input.client);

    let mut warnings = Vec::new();
    let mut setup = input.setup.clone();
    // The `game` widget follows the virtual output: a virtual mode always shows
    // the centred game band, while a non-virtual mode never projects the game
    // (it would only copy what the projector monitor already shows).
    let had_game = setup.widgets.iter().any(|widget| widget.name == "game");
    setup.sync_game_widget(input.virtual_output);
    if !input.virtual_output && had_game {
        warnings.push(
            "the game widget is only shown on a virtual output; the runtime leaves it out"
                .to_string(),
        );
    }
    let shows_game = setup.widgets.iter().any(|widget| widget.name == "game");

    let reserved = projector::reserved_game_rect(
        &geometry,
        input.virtual_output,
        shows_game,
        input.projector_on_game_monitor,
    );
    let (specs, skips) = projector::widget_specs_with_skips(&setup, &geometry, gui_scale);
    warnings.extend(skips);
    let flow =
        crate::projector_flow::effective_flow(&setup, geometry.projector, reserved, input.layout);
    let (placed, place_warnings) = match flow.as_ref() {
        Some(flow) => crate::projector_flow::place_with_flow(
            "calculator",
            geometry.projector,
            reserved,
            &specs,
            flow,
            input.layout,
        ),
        None => projector::place(
            "calculator",
            geometry.projector,
            reserved,
            &specs,
            input.layout,
        ),
    };
    let (control, control_warnings) =
        projector::control(&placed, &geometry, "calculator output", None);
    warnings.extend(place_warnings);
    warnings.extend(control_warnings);

    let free_regions = projector::free_regions(geometry.projector, reserved, input.layout)
        .into_iter()
        .map(|region| region.to_array())
        .collect();

    let widgets = specs
        .iter()
        .map(|spec| {
            let name = spec.name();
            let placed_pane = placed.iter().any(|pane| pane.name() == name);
            let control_pane = control.panes.iter().find(|pane| pane.name == name);
            let (destination, scale, size) = match control_pane {
                Some(pane) => {
                    let [w, h] = match pane.size {
                        Some(size) => [size[0] as i64, size[1] as i64],
                        None => {
                            let scale = pane.scale.unwrap_or([1, 1]);
                            [
                                pane.src[2] as i64 * scale[0] as i64,
                                pane.src[3] as i64 * scale[1] as i64,
                            ]
                        }
                    };
                    (
                        Some([pane.dst[0] as i64, pane.dst[1] as i64, w, h]),
                        pane.scale,
                        pane.size,
                    )
                }
                None => (None, None, None),
            };
            WidgetResult {
                name: name.to_string(),
                source_rect: spec.source_rect(),
                placement: placement_kind(&setup, name),
                destination,
                scale,
                size,
                dropped: !placed_pane,
            }
        })
        .collect();

    CalculatorReport {
        effective_gui_scale: gui_scale,
        geometry,
        reserved_game_rect: reserved.map(|rect| rect.to_array()),
        free_regions,
        widgets,
        warnings,
    }
}

/// Builds the same geometry shape `modes.rs` builds, from explicit sizes. The
/// window origin is the centring offset inside the capture output.
fn geometry_for(input: &CalculatorInput) -> Geometry {
    let capture = if input.virtual_output {
        input.window
    } else if input.projector_on_game_monitor {
        input.monitor
    } else {
        input.window
    };
    let origin = if input.virtual_output {
        (0, 0)
    } else {
        (
            (capture.0 as i64 - input.window.0 as i64) / 2,
            (capture.1 as i64 - input.window.1 as i64) / 2,
        )
    };
    Geometry {
        window: input.window,
        capture,
        origin,
        projector: input.monitor,
    }
}

fn placement_kind(setup: &ModeProjector, name: &str) -> PlacementKind {
    if name == "game" {
        return PlacementKind::GameBand;
    }
    if let Some(widget) = setup.widgets.iter().find(|widget| widget.name == name) {
        if widget.anchor.is_some() {
            return PlacementKind::Anchored;
        }
        if widget.size.is_some() {
            return PlacementKind::Fractional;
        }
    }
    PlacementKind::Auto
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_PROJECTOR_WIDGETS, ProjectorWidget};

    fn settings(json: &str) -> ModeProjector {
        serde_json::from_str(json).unwrap()
    }

    fn names(items: &[&str]) -> ModeProjector {
        ModeProjector {
            widgets: items
                .iter()
                .map(|name| ProjectorWidget {
                    name: (*name).to_string(),
                    ..ProjectorWidget::default()
                })
                .collect(),
            ..ModeProjector::default()
        }
    }

    fn defaults() -> ModeProjector {
        names(&DEFAULT_PROJECTOR_WIDGETS)
    }

    fn by_name<'a>(report: &'a CalculatorReport, name: &str) -> &'a WidgetResult {
        report
            .widgets
            .iter()
            .find(|widget| widget.name == name)
            .unwrap_or_else(|| panic!("missing widget {name}: {:?}", report.widgets))
    }

    fn boat_eye(monitor: (u32, u32)) -> CalculatorInput {
        CalculatorInput {
            window: (384, 16384),
            monitor,
            client: ClientOptions::default(),
            virtual_output: true,
            projector_on_game_monitor: false,
            layout: ProjectorLayout::Auto,
            setup: defaults(),
        }
    }

    #[test]
    fn boat_eye_default_on_1080p_matches_the_documented_result() {
        let report = calculate(&boat_eye((1920, 1080)));
        assert_eq!(report.effective_gui_scale, 1);
        assert!(
            report.warnings.is_empty(),
            "unexpected warnings: {:?}",
            report.warnings
        );
        assert_eq!(report.reserved_game_rect, Some([768, 0, 384, 1080]));
        // Left and right of the 384 px band.
        assert_eq!(report.free_regions.len(), 2);

        let game = by_name(&report, "game");
        assert_eq!(game.placement, PlacementKind::GameBand);
        assert_eq!(game.source_rect, [0, 7652, 384, 1080]);
        assert_eq!(game.destination, Some([768, 0, 384, 1080]));
        assert_eq!(game.scale, Some([1, 1]));

        let eye = by_name(&report, "eyeZoom");
        assert_eq!(eye.source_rect, [177, 7542, 30, 1300]);
        assert_eq!(eye.destination, Some([77, 135, 616, 810]));
        assert_eq!(eye.size, Some([616, 810]));

        let pie = by_name(&report, "pie");
        assert_eq!(pie.source_rect, [54, 15984, 319, 169]);
        assert_eq!(pie.destination, Some([1321, 411, 319, 338]));
        assert_eq!(pie.scale, None);
        assert_eq!(pie.size, Some([319, 338]));

        let percent = by_name(&report, "piePercent");
        assert_eq!(percent.source_rect, [292, 16164, 11, 31]);
        assert_eq!(percent.destination, Some([1664, 456, 88, 248]));

        let counter = by_name(&report, "eCounter");
        assert_eq!(counter.source_rect, [14, 38, 23, 7]);
        assert_eq!(counter.destination, Some([1321, 331, 184, 56]));
    }

    #[test]
    fn boat_eye_default_on_1440p_matches_the_core_placement() {
        let report = calculate(&boat_eye((2560, 1440)));
        assert_eq!(report.effective_gui_scale, 1);
        assert_eq!(report.reserved_game_rect, Some([1088, 0, 384, 1440]));

        let game = by_name(&report, "game");
        assert_eq!(game.source_rect, [0, 7472, 384, 1440]);
        assert_eq!(game.destination, Some([1088, 0, 384, 1440]));

        let eye = by_name(&report, "eyeZoom");
        assert_eq!(eye.destination, Some([103, 180, 821, 1080]));

        assert_eq!(
            by_name(&report, "pie").destination,
            Some([1761, 548, 425, 451])
        );
        assert_eq!(
            by_name(&report, "piePercent").destination,
            Some([2218, 608, 117, 331])
        );
        assert_eq!(
            by_name(&report, "eCounter").destination,
            Some([1761, 441, 245, 75])
        );
    }

    #[test]
    fn tall_layout_matches_the_core_placement() {
        let input = CalculatorInput {
            window: (350, 750),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: false,
            projector_on_game_monitor: true,
            layout: ProjectorLayout::Auto,
            setup: names(&["eCounter", "pie", "piePercent"]),
        };
        let report = calculate(&input);
        assert_eq!(report.effective_gui_scale, 1);
        assert_eq!(report.geometry.origin, (785, 165));
        assert_eq!(report.reserved_game_rect, Some([785, 165, 350, 750]));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        assert_eq!(
            by_name(&report, "eCounter").destination,
            Some([1321, 331, 184, 56])
        );
        assert_eq!(
            by_name(&report, "pie").destination,
            Some([1321, 411, 319, 338])
        );
        assert_eq!(
            by_name(&report, "piePercent").destination,
            Some([1664, 456, 88, 248])
        );
    }

    #[test]
    fn wide_layout_matches_the_core_placement() {
        let input = CalculatorInput {
            window: (1920, 420),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: false,
            projector_on_game_monitor: true,
            layout: ProjectorLayout::Auto,
            setup: names(&["pie", "eCounter"]),
        };
        let report = calculate(&input);
        assert_eq!(report.effective_gui_scale, 1);
        assert_eq!(report.geometry.origin, (0, 330));
        assert_eq!(report.reserved_game_rect, Some([0, 330, 1920, 420]));
        // Two strips above and below the flat window; `auto` picks above/below.
        assert_eq!(report.free_regions.len(), 2);

        assert_eq!(
            by_name(&report, "eCounter").destination,
            Some([883, 141, 154, 47])
        );
        let pie = by_name(&report, "pie");
        assert_eq!(pie.destination, Some([827, 774, 266, 282]));
        assert_eq!(pie.size, Some([266, 282]));
        assert_eq!(pie.scale, None);
    }

    #[test]
    fn fullscreen_uses_the_window_gui_scale_on_1080p_and_1440p_outputs() {
        for monitor in [(1920, 1080), (2560, 1440)] {
            for (configured, unicode, expected) in [
                (0, false, 4),
                (1, false, 1),
                (2, false, 2),
                (3, false, 3),
                (4, false, 4),
                (0, true, 4),
                (1, true, 2),
                (2, true, 2),
                (3, true, 4),
                (4, true, 4),
            ] {
                let input = CalculatorInput {
                    window: (1920, 1080),
                    monitor,
                    client: ClientOptions {
                        gui_scale: configured,
                        force_unicode_font: unicode,
                    },
                    virtual_output: false,
                    // A fullscreen game on its own output, projector elsewhere.
                    projector_on_game_monitor: false,
                    layout: ProjectorLayout::Auto,
                    setup: names(&["eCounter", "pie", "piePercent", "coords"]),
                };
                let report = calculate(&input);
                assert_eq!(
                    report.effective_gui_scale, expected,
                    "monitor {monitor:?}, configured {configured}, unicode {unicode}"
                );
                // The source rects come straight from the core at that scale.
                let sources = projector::sources(1920, 1080, expected);
                assert_eq!(
                    by_name(&report, "eCounter").source_rect,
                    sources.e_counter.to_array()
                );
                assert_eq!(by_name(&report, "pie").source_rect, sources.pie.to_array());
            }
        }
    }

    #[test]
    fn eye_zoom_keeps_its_thirty_pixel_strip() {
        for window in [(384, 16384), (350, 750), (1920, 420), (1920, 1080)] {
            let input = CalculatorInput {
                window,
                monitor: (1920, 1080),
                client: ClientOptions::default(),
                virtual_output: window == (384, 16384),
                projector_on_game_monitor: window != (384, 16384),
                layout: ProjectorLayout::LeftRight,
                setup: names(&["eyeZoom"]),
            };
            let report = calculate(&input);
            let eye = by_name(&report, "eyeZoom");
            assert_eq!(eye.source_rect[2], 30, "window {window:?}");
            assert_eq!(
                eye.source_rect[3],
                window.1.min(1300) as i64,
                "window {window:?}"
            );
        }
    }

    #[test]
    fn a_dropped_widget_has_a_warning_and_no_destination() {
        // A 350x750 window with the above/below forced layout leaves flat
        // strips too short for the pie, so the flow drops the widget.
        let input = CalculatorInput {
            window: (350, 750),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: false,
            projector_on_game_monitor: true,
            layout: ProjectorLayout::AboveBelow,
            setup: names(&["pie"]),
        };
        let report = calculate(&input);
        let pie = by_name(&report, "pie");
        assert!(pie.dropped);
        assert_eq!(pie.destination, None);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("pie") && warning.contains("does not fit")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_custom_widget_is_reported_as_anchored() {
        let input = CalculatorInput {
            window: (384, 16384),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: true,
            projector_on_game_monitor: false,
            layout: ProjectorLayout::Auto,
            setup: settings(
                r#"{
                  "manualMode": true,
                  "widgets": [
                    {"name": "clock", "anchor": "topLeft", "offset": [10, 10], "zoom": [4, 4]}
                  ],
                  "custom": [
                    {"name": "clock", "src": [0, 0, 50, 20], "anchor": "topLeft",
                     "offset": [10, 10], "zoom": [4, 4]}
                  ]
                }"#,
            ),
        };
        let report = calculate(&input);
        let clock = by_name(&report, "clock");
        assert_eq!(clock.placement, PlacementKind::Anchored);
        assert_eq!(clock.source_rect, [0, 0, 50, 20]);
        assert_eq!(clock.destination, Some([10, 10, 200, 80]));
    }

    #[test]
    fn a_custom_widget_without_manual_mode_uses_the_flow() {
        let input = CalculatorInput {
            window: (384, 16384),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: true,
            projector_on_game_monitor: false,
            layout: ProjectorLayout::Auto,
            setup: settings(
                r#"{
                  "widgets": [
                    {"name": "clock", "anchor": "topLeft", "offset": [10, 10], "zoom": [4, 4]}
                  ],
                  "custom": [
                    {"name": "clock", "src": [0, 0, 50, 20], "anchor": "topLeft",
                     "offset": [10, 10], "zoom": [4, 4]}
                  ]
                }"#,
            ),
        };
        let report = calculate(&input);
        let clock = by_name(&report, "clock");
        assert_eq!(clock.source_rect, [0, 0, 50, 20]);
        assert_eq!(clock.destination, Some([1321, 460, 400, 160]));
    }

    #[test]
    fn runs_without_a_profile() {
        // No config/profile is consulted; a standalone input is enough.
        let report = calculate(&CalculatorInput::new((1920, 1080), (1920, 1080)));
        assert_eq!(report.effective_gui_scale, 4);
        assert!(report.widgets.is_empty());
    }

    #[test]
    fn a_virtual_output_adds_the_game_widget_when_the_setup_lacks_it() {
        let input = CalculatorInput {
            window: (384, 16384),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: true,
            projector_on_game_monitor: false,
            layout: ProjectorLayout::Auto,
            setup: names(&["pie"]),
        };
        let report = calculate(&input);
        assert_eq!(report.reserved_game_rect, Some([768, 0, 384, 1080]));
        let game = by_name(&report, "game");
        assert_eq!(game.placement, PlacementKind::GameBand);
        assert_eq!(game.source_rect, [0, 7652, 384, 1080]);
        assert_eq!(game.destination, Some([768, 0, 384, 1080]));
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| !warning.contains("game")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn the_game_widget_is_left_out_on_a_non_virtual_output() {
        let input = CalculatorInput {
            window: (350, 750),
            monitor: (1920, 1080),
            client: ClientOptions::default(),
            virtual_output: false,
            projector_on_game_monitor: true,
            layout: ProjectorLayout::Auto,
            setup: names(&["game", "eCounter"]),
        };
        let report = calculate(&input);
        assert!(report.widgets.iter().all(|widget| widget.name != "game"));
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("only shown on a virtual output")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn the_json_report_round_trips_for_the_documented_examples() {
        let inputs = [
            // Boat Eye: a virtual output, the default widget set.
            boat_eye((1920, 1080)),
            // Tall: an in-bounds window, the counters and the pie.
            CalculatorInput {
                window: (350, 750),
                monitor: (1920, 1080),
                client: ClientOptions::default(),
                virtual_output: false,
                projector_on_game_monitor: true,
                layout: ProjectorLayout::Auto,
                setup: names(&["eCounter", "pie", "piePercent"]),
            },
            // Fullscreen at a fixed scale, widgets left and right.
            CalculatorInput {
                window: (1920, 1080),
                monitor: (2560, 1440),
                client: ClientOptions {
                    gui_scale: 2,
                    force_unicode_font: false,
                },
                virtual_output: false,
                projector_on_game_monitor: false,
                layout: ProjectorLayout::LeftRight,
                setup: names(&["eCounter", "pie", "piePercent", "coords"]),
            },
            // Fullscreen with the Unicode font and above/below placement.
            CalculatorInput {
                window: (1920, 1080),
                monitor: (1920, 1080),
                client: ClientOptions {
                    gui_scale: 3,
                    force_unicode_font: true,
                },
                virtual_output: false,
                projector_on_game_monitor: false,
                layout: ProjectorLayout::AboveBelow,
                setup: names(&["eCounter", "pie"]),
            },
        ];
        for input in inputs {
            let report = calculate(&input);
            let json = serde_json::to_string(&report).unwrap();
            let decoded: CalculatorReport = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, report, "JSON must round-trip to the report");
        }
    }

    #[test]
    fn the_json_report_carries_the_full_report_fields() {
        let report = calculate(&boat_eye((1920, 1080)));
        let value = serde_json::to_value(&report).unwrap();

        assert_eq!(value["effectiveGuiScale"], 1);
        assert_eq!(
            value["reservedGameRect"],
            serde_json::json!([768, 0, 384, 1080])
        );
        assert_eq!(value["geometry"]["window"], serde_json::json!([384, 16384]));
        assert_eq!(
            value["geometry"]["projector"],
            serde_json::json!([1920, 1080])
        );
        assert_eq!(value["freeRegions"].as_array().unwrap().len(), 2);
        assert!(value["warnings"].as_array().unwrap().is_empty());

        let game = value["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|widget| widget["name"] == "game")
            .unwrap();
        assert_eq!(game["sourceRect"], serde_json::json!([0, 7652, 384, 1080]));
        assert_eq!(game["placement"], "gameBand");
        assert_eq!(game["destination"], serde_json::json!([768, 0, 384, 1080]));
        assert_eq!(game["dropped"], false);
    }
}
