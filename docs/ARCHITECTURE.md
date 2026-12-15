# Architecture — canonical helpers and duplication traps

Contributor/AI map for the error-prone domain logic. This is the detail layer
behind [`../AGENTS.md`](../AGENTS.md); for the crate layout see
[`../README.md#for-contributors`](../README.md#for-contributors).

## Compute in core, render in the GUI

Projector geometry is a pure function of `(W, H)`, the effective GUI scale `s`,
the projector monitor and the mode. It is computed exactly once in
`crates/core/src/projector.rs` (sources and legacy placement) and
`crates/core/src/projector_flow.rs` (the token-flow layout); the GUI draws that
result and derives nothing from scratch.

Concretely, `sources` and `widget_specs` work in game-window pixels,
`projector_flow::effective_flow` selects the stored/generated flow (or `None`
for manual mode), `place_with_flow`/`place` lay out in projector-window pixels,
and `control` converts to capture-output pixels and clips. They are deterministic
and do no I/O, so a mode switch is a pure recomputation plus one control-file
write.

## Canonical helpers

Same table as `AGENTS.md`, with the details that are easy to get wrong:

| Concept | Canonical location (`crates/core`) | Notes |
|---|---|---|
| Projector source rects / placement | `projector.rs`: `sources`, `widget_specs`, `place`, `control`; `projector_flow.rs`: `effective_flow`, `auto_flow`, `place_with_flow` | `control` and `Geometry.capture` are capture-output pixels; `src` / `widget_specs` are game-window pixels, shifted by `Geometry.origin`. `effective_flow` is the one runtime/preview/calculator selector for stored vs automatic flow; `manualMode` uses legacy `place`. |
| EyeZoom `30 × min(1300,H)` strip | `projector::eye_zoom_rect` | One centred strip shared by `sources` and the region picker. |
| Region ↔ mode mapping | `projector::map_reference_region` / `mode_to_reference_region` | One per-axis formula over `RegionMapping` (`Axes`/`Band`/`Centred`) and the canonical `ReferenceFrame` (1920×1080 @ GUI scale 3). `reference_to_mode` / `mode_to_reference` are thin `SourceAnchor` presets over it; `SourceAnchor` is the GUI dropdown view only. Custom/unknown defaults are GUI-scale/start/band=false; `Fixed pixels` remains a picker preset. `resolve_reference` / `resolve_custom_reference` return the effective policy: `is_f3_line_band` resolves an old explicitly stored custom fixed+band selection on the left F3 line grid to GUI-scale/start/band=false. |
| Offset / anchor placement | `projector::scaled_offset`, `projector::anchored_dst` | Offset is 1080p pixels scaled by `monitorH/1080`. The GUI’s only inverse is `offset_for_anchor` / `to_1080p` in `projector_editor.rs`. |
| Game-reserve policy | `projector::reserved_game_rect` (via `game_rect`) | Virtual mode reserves the band only when `game` is shown; on the game’s own monitor the window rect; else nothing. |
| Projector monitor target | `projector_process::resolve_projector_monitor_name` | The one resolver for `game`, `other` and explicit names/indices; the daemon and the GUI preview both call it. Never returns a headless output; `other` is `None` when there is no second enabled output. |
| virtualOutput inheritance | `config::effective_virtual_output` + `Profile::virtual_output` | Mode value wins, else profile default, else off (`effective_virtual_output`). `Profile::virtual_output` additionally gates the result on the global projector switch: with `projector.enabled = false` it returns `false`, while the raw per-mode `virtualOutput` values stay in the profile. Runtime, validation and the GUI all use this resolver. |
| GUI scale / client options | `projector::effective_gui_scale`, `max_gui_scale`, `ClientOptions` | `0`/auto starts at the window maximum then clamps down; `forceUnicodeFont` raises an odd scale to even. |
| Geometry calculator/report | `projector_calc::calculate` | Composes only `effective_gui_scale`, `reserved_game_rect`, `widget_specs`, `projector_flow::effective_flow`, `place_with_flow`/`place`, `control` and `free_regions`; it reports their result, it is no second formula. |

## Duplication traps we already hit

Each trap below is now covered by a helper (and a test where the value matters);
re-deriving it in a second place is the bug. `scripts/check-canonical.sh` fails
`just check` when a helper definition or the EyeZoom strip reappears outside
`crates/core`.

- **EyeZoom strip written 3×** (#133) → one `eye_zoom_rect` plus the test
  `eye_zoom_rect_is_the_one_source_of_the_centred_strip`.
- **`scaled_offset` / `anchored_dst` mirrored in the GUI** (#136) → call the core
  helper instead of re-deriving the placement.
- **Game-reserve `if`/`else` copied** (#138) → `reserved_game_rect`.
- **virtualOutput inheritance copied** (#137) → `effective_virtual_output`.
- **Global projector switch ignored by virtualOutput** (#164) → call
  `Profile::virtual_output`, which returns `false` while the projector is off;
  do not read `modeSwitch.*.virtualOutput` directly for the runtime or the GUI
  preview.
- **Reference ↔ mode mapping re-derived** → one `map_reference_region` (and
  `mode_to_reference_region` for guides/seeding); the GUI stores `reference` +
  `RegionMapping` and only draws the result. `scripts/check-canonical.sh`
  guards both names.
- **Flow selection duplicated** → runtime, calculator and preview call
  `projector_flow::effective_flow` so an absent flow uses the same automatic
  flow and `manualMode` stays on the legacy path.
- **Flow natural sizes hard-coded** → `WidgetSpec::flow_base_size` derives the
  text widgets' base size from the computed source rect, so effective GUI scale
  scales their output size with the crop. Custom reference-driven widgets use
  the stored reference selection size as the 1080p baseline (× explicit zoom),
  not the scaled mode `src` crop; built-ins keep the source-rect behavior.
- **Custom/F3 crop defaults drifting** → new or unmapped custom widgets default
  to GUI-scale/start/band=false like text widgets (Fixed pixels stays in the
  picker dropdown). `is_f3_line_band` still detects the left F3 line row grid
  on the reference frame for legacy profiles that explicitly stored fixed+band;
  `resolve_reference` returns the effective GUI-scale/start/band=false mapping
  so runtime, preview, picker and calculator agree, while non-F3 explicitly
  fixed+band crops keep that policy.
- **Comment drift 210 vs. 212** → the `coords` width is `212` in `sources`;
  comments must match the code, not an older value.
- **Three `Geometry` assemblies — do not unify.** The struct is built in three
  deliberate places: `modes.rs` (runtime: real window position, `capture` = game
  output), the GUI `preview_geometry` (preview: centred, `capture` = projector)
  and `projector_calc::geometry_for` (explicit calculator input). They differ on
  purpose — runtime truth vs. preview approximation vs. explicit input — and must
  **not** be folded into one formula or helper. The canonical rect/offset/
  placement formulas stay in `crates/core/src/projector.rs` only.

## Before you add a rect, formula or constant

1. `git grep` over `crates/` for the value or concept.
2. Call the existing helper; if it is private, widen it in core.
3. Only then add it next to the related helper: `projector.rs` for geometry,
   `config.rs` for policy — and test the value.
4. Update [`CONFIG.md`](CONFIG.md) §Projector when the contract changes.

## Verify

- `just check`
- `./scripts/check-canonical.sh`
- `cargo test -p hyprmcsr-core projector`
