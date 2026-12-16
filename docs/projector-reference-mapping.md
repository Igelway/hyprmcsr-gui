# Projector reference mapping — design proposal

Status: **implemented**. Core owns the mapping
(`projector::map_reference_region` / `mode_to_reference_region`), the config
carries `reference` + `RegionMapping`, and the GUI only draws/edits.

Related: [CONFIG.md](CONFIG.md) §Projector · [ARCHITECTURE.md](ARCHITECTURE.md) ·
[TOOLS.md](TOOLS.md) §2 (Toolscreen tall-mode mechanics).

## 1. Problem

The region picker lets the user draw a crop on a fixed reference frame
(1920×1080 at GUI scale 3). Today the picker converts that selection into the
mode's `src` once, on **Apply**. The mode stores only the result. Later changes
to the window size, the GUI scale (`options.txt`) or the mode size therefore
leave `src` stale; the user must re-open the picker and apply again.

The per-widget mapping is also a single `SourceAnchor` per widget, which cannot
express the real policy:

- F3 text / counters and reference-region widgets (`eCounter`, `cCounter`,
  `coords`, `chunkCoords`, `blockCoords`, `facing`) scale with the GUI scale
  in **both** position and size.
- The profiler pie / percentages are anchored to the **right/bottom framebuffer
  edge** with a constant size.
- `eyeZoom` is recomputed from the mode (a centred `30 × min(1300, H)` strip).
- `game` is the visible **band** of the mode.
- New/unmapped custom or unknown widget names default to GUI-scale mapping
  (`guiScale` / `start`, `band: false`) like the built-in text widgets. A free
  fixed crop is still available through the picker’s **Fixed pixels** choice
  (fixed framebuffer pixels, shifted by `band_offset` for tall/boat-eye
  modes), and legacy profiles that explicitly stored fixed+band keep it unless
  the F3 line-band rule resolves it.

Goal: store the **reference selection + mapping policy** canonically and
recompute each mode's `src` in core whenever it is needed (runtime, preview,
geometry calculator). No re-apply after a geometry or GUI-scale change.

## 2. Scope and non-goals

In scope:

- Optional, backwards-compatible config fields on `ProjectorWidget` and
  `CustomWidget`.
- One per-axis mapping implementation in `crates/core/src/projector.rs`.
- `widget_specs` recomputes reference-driven widgets on every call.
- GUI picker seeds from the reference, applies reference + policy, and fans the
  same reference out across the modes of the current profile for new/custom
  widgets (built-in geometry is read-only; only `eyeZoom` columns apply). The
  picker edits only source data (name, `src`, source mapping, raw preview and
  `eyeZoom` columns); output placement stays in the projector editor, and
  applying a source change preserves the existing placement fields (`anchor`,
  `offset`, `zoom`, `size`, `cursor`, `overlay_width`). New custom widgets get
  the default anchor `center` with no offset/zoom/size.
- Tests for mapping, anchors, visibility, config round-trip, recomputation and
  drift between the canonical reference and `sources`.
- `docs/CONFIG.md` §Projector update.

Out of scope (unchanged):

- Capture, OCR, pixel classification, resets, RPC.
- Legacy projector placement (`place`), the control file format, the viewer.
- Writing across profiles. Apply stays scoped to the current profile;
  cross-profile fan-out would be a separate feature with its own gate.
- `#151` (handle/footer/overlay) and `#160` (custom widgets) behaviour.

## 3. Config extension

Both `ProjectorWidget` and `CustomWidget` gain two **optional** fields. They are
absent from old profiles and are written only when the picker has produced a
reference selection.

```rust
// crates/core/src/config.rs
pub struct ProjectorWidget {
    // … existing fields (name, src, anchor, offset, zoom, size, …)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<[i64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_mapping: Option<RegionMapping>,
}

pub struct CustomWidget {
    // … existing fields (name, src, anchor, offset, zoom, …)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<[i64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_mapping: Option<RegionMapping>,
}
```

JSON (camelCase, the shape the profile uses):

```jsonc
{
  "name": "pie",
  "reference": [1590, 680, 319, 169],          // 1920×1080 @ GUI scale 3 px
  "referenceMapping": {
    "kind": "axes",
    "x": { "scale": "framebufferPixels", "anchor": "end" },
    "y": { "scale": "framebufferPixels", "anchor": "end" },
    "band": false
  },
  "src": [54, 15984, 319, 169]                  // effective cache for this mode
}
```

The mapping type:

```rust
// crates/core/src/config.rs — policy data, no geometry
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RegionMapping {
    /// Per-axis scaling and anchoring. The normal form.
    Axes {
        x: AxisMapping,
        y: AxisMapping,
        /// Add the visible-band offset (`band_offset`) after mapping.
        band: bool,
    },
    /// Recompute `src = band(geometry)` (the `game` widget).
    Band,
    /// Recompute `src = eye_zoom_rect(mode)` (the `eyeZoom` widget).
    Centred,
}

#[serde(rename_all = "camelCase")]
pub struct AxisMapping {
    pub scale: AxisScale,
    pub anchor: AxisAnchor,
}

#[serde(rename_all = "camelCase")]
pub enum AxisScale {
    /// Position and size scale by `mode_scale / reference.gui_scale`.
    GuiScale,
    /// Position and size are framebuffer pixels (factor 1).
    FramebufferPixels,
    /// Position and size are a fraction of the mode extent (`M / R`).
    ModeFraction,
}

#[serde(rename_all = "camelCase")]
pub enum AxisAnchor {
    Start,
    End,
    Center,
}
```

Why the `Band` / `Centred` variants instead of only `Axes`: the two built-ins
are not representable by “one scale metric + one anchor”. `game` uses
`min(window, projector, capture)` and `eyeZoom` uses the literal `30` /
`min(1300, H)` constants. Keeping them as explicit recompute classes keeps the
constants in one place (`projector::band`, `projector::eye_zoom_rect`), instead
of hiding them in a magic reference rect. Every other widget uses `Axes`.

### 3.1 Compatibility and defaults

- **Absent `reference`** ⇒ old behaviour unchanged: `widget_specs` uses the
  explicit `src` (or the computed default), and nothing is recomputed. This is
  the guarantee for profiles written before this feature.
- **`reference` present, `reference_mapping` absent** ⇒ the mapping defaults to
  `RegionMapping::for_widget(name)` (the built-in policy table). This keeps a
  hand-edited profile working.
- **`reference_mapping` present, `reference` absent** ⇒ the mapping is ignored
  and `src` is used (legacy). No error.
- `src` is still written on Apply as the effective value for that mode. It
  stays the fallback for old viewers and for anyone reading the raw profile;
  the reference is the source of truth when present.
- Validation adds: a present `reference` needs a positive width/height. This is
  the only new hard rule; combinations above are lenient.

Unknown fields keep being preserved (`extra`). No migration is needed.

## 4. Per-axis mapping

For one axis, with reference extent `R` (`1920` for x, `1080` for y), mode
extent `M` (`window.w` / `window.h`), reference GUI scale `s1 = 3`, mode scale
`s2`, selection start `p`, length `l`:

```
f =  s2 / s1                 (GuiScale)
f =  1                       (FramebufferPixels)
f =  M / R                   (ModeFraction)

L = max(1, round(l * f))     new length

Start:   P = round(p * f)
End:     d = R - (p + l)     distance to the far reference edge
         P = M - round(d * f) - L
Center:  c = p + l/2         reference centre
         dc = c - R/2        offset from the reference centre
         C = M/2 + dc * f    new centre in the mode
         P = round(C - L/2)
```

`Axes` then runs both axes and, when `band` is true, adds
`band_offset(geometry)` to the result (both components; `band_offset` is `[0,
0]` for ordinary modes and `[0, 7652]` for Boat Eye, `[960, 0]` for a 3840 px
window on a 1920 px projector).

`map_reference_region` is the one implementation:

```rust
pub fn map_reference_region(
    selection: [i64; 4],
    mapping: RegionMapping,
    reference: ReferenceFrame,
    geometry: &Geometry,
    mode_scale: u32,
) -> Mapped {
    // … returns rect in game-window pixels plus visibility (section 5)
}

pub struct Mapped {
    pub rect: [i64; 4],        // game-window pixels
    pub visible: bool,
    pub reason: Option<String>, // Some("open: …") marks an unresolved case
}
```

`mode_to_reference_region` is the inverse, used only to draw guides and to seed
the picker form from an existing `src`. It is approximate where rounding is
involved (the existing `mode_to_reference` has the same property).

`reference_to_mode` / `mode_to_reference` stay as thin wrappers that convert a
`SourceAnchor` to an `Axes`/`Centred` mapping, so there is exactly one formula.
`SourceAnchor` remains the GUI dropdown preset; it is no longer a separate
geometry model.

## 5. Visibility

A mapped rect can lie outside the mode’s picture. It must not be stored or shown
“blindly”. Visibility is evaluated in two spaces:

1. **Window** (content exists): `rect` must be inside `[0, W] × [0, H]`, where
   `W, H = geometry.window`. This catches a selection that targets, for example,
   the right F3 column of a 1920 px reference when the mode is only 384 px wide:
   the mapped x is beyond `W`, so that column is not part of the picture.
2. **Capture** (the pane can be captured): `rect + geometry.origin` must be
   inside `[0, cw] × [0, ch]`, where `(cw, ch) = geometry.capture`. This catches
   the tall/boat-eye case: with a physical monitor (`virtualOutput: false`) the
   capture is the 1080-row band, so an `eCounter` at the framebuffer top or a
   `pie` at the framebuffer bottom is outside the capture and is skipped; with a
   virtual output (`geometry.capture == geometry.window`, `origin == (0, 0)`)
   both are capturable. It also catches a 3840 px window whose side columns are
   outside the 1920 px monitor band.

Rules:

- `Axes`, `Band`, `Centred`: compute the rect first, then require **overlap**
  with the window **and** with the capture:
  - no overlap with the window (`rect` wholly left/right/above/below
    `[0, W] × [0, H]`) → `visible = false`, reason
    `"outside the 384×16384 window"`;
  - no overlap with the capture (`rect + origin` wholly outside
    `[0, cw] × [0, ch]`) → `visible = false`, reason
    `"outside the 1920×1080 capture"`;
  - partial overlap → `visible = true`, `reason = Some("clipped: …")`; the
    caller keeps the rect and `control`/the apply path clips it. This is the
    existing “partly visible panes are clipped” behaviour and must not turn a
    partly visible `eyeZoom` (a 1300 px strip in a 1080 px band) into a skipped
    widget;
  - fully inside both → `visible = true`, `reason = None`.
- `Centred` (`eyeZoom`): additionally `W >= 30`; otherwise `visible = false`.
- **Open / unresolved**: when the geometry cannot answer (zero-sized window or
  capture), return `visible = false` with `reason = "open: geometry
  unavailable"`. The caller skips the widget/mode instead of setting a guessed
  rect.
- Whether Minecraft draws a particular F3 column/row at a given window size is
  not modelled beyond the geometric checks above: the F3 layout is not a
  projector input. This remains a documented **open** point (§10); the
  geometric check keeps the common “right column / bottom pie does not fit”
  cases from being set blindly. It is never treated as visible by assumption.

`widget_specs` drops reference-driven widgets that are not visible and reports
them through `widget_specs_with_skips` so the runtime can log
`widget <name> skipped: <reason>`. A clipped-but-visible widget stays and is
clipped by `control` as today. Legacy widgets (no reference) keep the old
behaviour.

## 6. Core API and data flow

- `ReferenceFrame` moves its canonical constants into core:

  ```rust
  impl ReferenceFrame {
      pub const WIDTH: u32 = 1920;
      pub const HEIGHT: u32 = 1080;
      pub const GUI_SCALE: u32 = 3;
      /// The one fixed picker frame; only `band` depends on the mode.
      pub fn canonical(geometry: &Geometry) -> Self { … }
  }
  ```

  The GUI’s `REFERENCE_WIDTH` / `REFERENCE_HEIGHT` / `REFERENCE_GUI_SCALE`
  constants become references to these, so the numbers exist once.

- `widget_specs(setup, geometry, gui_scale)`: for each widget, if a reference is
  present (widget field first, then the custom definition), build the canonical
  `ReferenceFrame`, call `map_reference_region` with the stored or default
  policy, and use the returned rect. Otherwise keep today’s path (explicit
  `src`, else computed default). `game`/`eyeZoom` use their recompute classes.
  No caller has to change: `modes.rs`, `projector_calc`, the preview and the
  editor all read the same function result. After `widget_specs`, placement
  goes through `projector_flow::effective_flow` (stored or automatic flow; legacy
  `place` only for `manualMode`) so runtime, calculator and preview agree.
  For a custom reference-driven widget, `WidgetSpec` also carries the reference
  selection size; `flow_base_size` uses that 1080p baseline (× any explicit
  zoom) instead of the mode-window `src` crop, so the token-flow output size
  stays uniform across modes and scales with output height/1080. The
  reference-region built-ins (`coords`, `chunkCoords`, `blockCoords`, `facing`)
  use their `default_reference` selection size the same way with base zoom
  `[k, k]`; the other built-ins keep their source-rect × base-zoom baseline.
  Explicit zoom/token-size overrides still win.

- `widget_specs_with_skips(...) -> (Vec<WidgetSpec>, Vec<String>)`: the runtime
  and the picker use this to log/report skipped reference widgets with a reason.
  `widget_specs` is the wrapper that discards the skip list.

- `ProjectorWidget.src` is written on Apply (effective cache) but is ignored for
  a reference-driven widget. If a mode grows/shrinks or the GUI scale changes,
  the next `widget_specs` call produces the new `src`; no Apply is needed.

## 7. Policy table

`RegionMapping::for_widget(name)` is authoritative; `SourceAnchor::for_widget`
is the GUI-preset view of it.

| Widget | Class | x metric / anchor | y metric / anchor | band |
|---|---|---|---|---|
| `eCounter` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `cCounter` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `coords` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `chunkCoords` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `blockCoords` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `facing` | Axes | `guiScale` / `start` | `guiScale` / `start` | no |
| `pie` | Axes | `framebufferPixels` / `end` | `framebufferPixels` / `end` | no |
| `piePercent` | Axes | `framebufferPixels` / `end` | `framebufferPixels` / `end` | no |
| `game` | Band | — | — | yes |
| `eyeZoom` | Centred | — | — | — |
| custom / unknown | Axes | `guiScale` / `start` | `guiScale` / `start` | no |

New or unmapped custom selections (`reference` without `referenceMapping`, or
a fresh custom widget in the picker) default to `guiScale` / `start` /
`band: false`. The picker’s **Source mapping** dropdown still exposes
**Fixed pixels** (`framebufferPixels` / `start` / `band: true`) alongside GUI
scale, right/bottom margin and centred, so an explicit fixed crop remains
selectable.

**Automatic F3 line-band resolution.** A legacy stored custom fixed+band
mapping (`framebufferPixels` / `start` / `band: true`) whose reference selection
matches the left F3 debug-line row grid is resolved to `guiScale` / `start` /
`band: false`. `projector::is_f3_line_band` checks the grid against
`ReferenceFrame.gui_scale`: height `9 * s`, top `(1 + 9 * i) * s`, wholly in the
left half of the reference. `resolve_reference` / `resolve_custom_reference`
return this effective mapping, so runtime, calculator, preview and the region
picker agree; the picker shows and applies the resolved policy. A genuinely
non-F3 crop such as `[100, 300, 80, 40]` explicitly stored with fixed+band
keeps that policy.

The picker’s existing **Source mapping** dropdown stays and maps to a policy
(so an advanced user can still choose):

| Dropdown choice | Mapping |
|---|---|
| Fixed pixels | `Axes` start `framebufferPixels`, band = true |
| GUI scale | `Axes` start `guiScale`, band = false |
| Right/bottom margin | `Axes` end `framebufferPixels`, band = false |
| Centred | `Centred` |

`ModeFraction` is part of the model and tested, but no built-in default uses it;
it is available for hand-edited policies and future presets.

## 8. Canonical reference and sanity numbers

The reference selections of the built-ins are exactly
`sources(1920, 1080, 3)` and are exposed by `projector::default_reference`
(the canonical reference regions are also what the region-picker guides use,
without inverse-rounding drift); this is what makes the drift test possible.

| Widget | Reference selection (1920×1080 @ s3) |
|---|---|
| `eCounter` | `[42, 114, 69, 21]` |
| `cCounter` | `[42, 87, 141, 21]` |
| `coords` | `[72, 273, 566, 26]` |
| `chunkCoords` | `[106, 327, 256, 28]` |
| `blockCoords` | `[96, 300, 289, 27]` |
| `facing` | `[111, 354, 684, 26]` |
| `pie` | `[1590, 680, 319, 169]` |
| `piePercent` | `[1828, 860, 11, 31]` |
| `eyeZoom` | `[945, 0, 30, 1080]` |
| `game` | `[0, 0, 1920, 1080]` |

Worked forward mappings:

`eCounter` (`guiScale`/`start`):

| Mode | Mapped `src` |
|---|---|
| 1920×1080 s1 | `[14, 38, 23, 7]` |
| 1920×1080 s2 | `[28, 76, 46, 14]` |
| 384×16384 s1 | `[14, 38, 23, 7]` |

`pie` (`framebufferPixels`/`end`; margins 11 right, 231 bottom):

| Mode | Mapped `src` | Visibility |
|---|---|---|
| 1920×1080 | `[1590, 680, 319, 169]` | visible |
| 1920×420 | `[1590, 20, 319, 169]` | visible |
| 350×750 | `[20, 350, 319, 169]` | visible |
| 300×750 | `[-30, 350, 319, 169]` | visible, clipped (x −30) |
| 384×16384, virtual output | `[54, 15984, 319, 169]` | visible |
| 384×16384, physical monitor | `[54, 15984, 319, 169]` | hidden (outside 1920×1080 capture) |

`eyeZoom` (`Centred`): `[945, 0, 30, 1080]` → 384×16384 `[177, 7542, 30,
1300]`, 350×750 `[160, 0, 30, 750]`, 1920×420 `[945, 0, 30, 420]`.

Custom default (`guiScale`/`start`, band=false), selection `[100, 300, 80, 40]`:
1920×1080 s3 → `[100, 300, 80, 40]`; tall 384×16384 s1 → `[33, 100, 27, 13]`.
An explicit Fixed pixels selection (`framebufferPixels`/`start`, band=true) is
still available: the same selection on Boat Eye virtual (`band_y = 7652`) →
`[100, 7952, 80, 40]`.

Reference-region built-ins (`guiScale`/`start`, band false) use the same
formula: `coords` `[72, 273, 566, 26]` maps at s1 to `[24, 91, 189, 9]`,
`chunkCoords` `[106, 327, 256, 28]` to `[35, 109, 85, 9]`, `blockCoords`
`[96, 300, 289, 27]` to `[32, 100, 96, 9]` and `facing` `[111, 354, 684, 26]`
to `[37, 118, 228, 9]`; at s3 they keep the reference values. Their 1080p
token-flow natural sizes are the reference sizes (566×26, 256×28, 289×27,
684×26), scaled with output height.

F3-lined custom `ChunkCoords` (old fixed+band mapping auto-resolved to
`guiScale`/`start`, band false): tall selection `[107, 327, 278, 27]` at s1 →
`[36, 109, 93, 9]`; Boat Eye `[98, 327, 277, 27]` at s1 → `[33, 109, 92, 9]`;
normal 1920×1080 s3 → `[98, 327, 277, 27]`. Its 1080p token-flow natural size
is the reference size (278×27 / 277×27), not the scaled source crop.

Right F3 column as a `guiScale` custom selection `[1600, 60, 40, 20]` on a
384×16384 s1 mode → `[533, 20, 13, 7]`, hidden (x beyond 384).

## 9. GUI flow

- **Seed**: if the widget has `reference`, the form shows it verbatim. Otherwise
  the form maps the current effective `src` back with
  `mode_to_reference_region` and the widget’s default policy (legacy widget).
- **Apply (all modes)**: the reference + policy are the **same** for every mode
  (they are reference-frame coordinates). Built-in preset widgets are read-only
  except for `eyeZoom` columns (`overlayWidth`), which apply to every mode that
  shows `eyeZoom`. The picker does not edit output placement: existing widgets
  and custom definitions keep their `anchor`/`offset`/`zoom`/`size`/`cursor`/
  `overlayWidth`, while new custom widgets default to anchor `center` with no
  offset/zoom/size. `game` is not editable in the picker; it is automatic from
  the effective virtual output. For new/custom widgets and each mode of the
  current profile that shows the widget:
  - read the selection, run `map_reference_region`, and require `visible`; if
    it is not visible (no overlap with window/capture), refuse with the reason
    instead of storing a blind rect;
  - map with that mode’s geometry and GUI scale;
  - if visible, write the same `reference` + `reference_mapping` and that
    mode’s computed `src` (clipped when partly visible and reported);
  - else skip and report the reason (not shown, name already used, outside
    window/capture, `open`).
  Renaming a custom widget fans out to every mode where that custom widget
  exists (custom definition, widget entry and flow token widget/uid
  references), checking name collisions in every affected mode.
- **Guides** use `mode_to_reference_region` and must highlight reference-driven
  widgets at their stored reference, so the guide no longer drifts after a
  geometry change.
- **Details form / preview** show the effective `src` from `widget_specs`, so a
  changed mode size or GUI scale is reflected without re-applying.

The GUI draws only; every rect and every visibility decision still comes from
`crates/core/src/projector.rs`.

## 10. Decisions and remaining open points

1. **RegionMapping shape — decided: tagged enum**
   (`kind: axes | band | centred`). `game`/`eyeZoom` stay explicit recompute
   classes so the `30`/`min(1300,H)` and `min()` constants exist once.
2. **Visibility — decided: overlap + clip, not strict containment.** A wholly
   outside rect is skipped with a reason; a partly visible one is kept and
   clipped (existing `control` behaviour). This keeps a partly visible
   `eyeZoom` strip in a non-virtual Boat-Eye band.
3. **First edit of a legacy `src` — accepted.** The picker seeds from the
   inverse mapping; Apply makes it reference-driven. Non-integer GUI-scale
   factors round by ≤1 px; default-policy built-ins are unaffected.
4. **F3 layout beyond geometry — partly modelled.** The left F3 line row grid
   (`is_f3_line_band`) auto-resolves old custom fixed+band mappings; otherwise
   only geometric window/capture checks are modelled and the right F3 column
   existence at a given scale is not.
5. **ModeFraction — kept.** Implemented and tested; no built-in default uses
   it, it is available for hand-edited policies.

## 11. Test plan

Core (`cargo test -p hyprmcsr-core projector` and config tests):

1. **Drift/source test**: for every built-in, assert `default_reference` equals
   `sources(1920, 1080, 3)`, map that selection through its default policy into
   `(1920×1080 s1, 1920×1080 s2, 384×16384 s1, 350×750 s1, 1920×420 s1)` and
   assert the result equals `sources(mode)`. This is the guard against a second
   formula.
2. **Anchors/metrics**: Start/End/Center for `GuiScale`,
   `FramebufferPixels`, `ModeFraction`; negative margins; rounding.
3. **Band**: explicit fixed custom selection in a Boat Eye band; wide-window
   horizontal band; default custom mapping is `guiScale`/`start`/band=false.
4. **Visibility**: right F3 column wholly outside the window (skip); pie wholly
   outside the capture on a physical monitor but visible on a virtual output;
   a partly visible `eyeZoom` strip is `visible` and clipped; `eyeZoom` with
   `W < 30` hidden; `open` on zero geometry.
5. **Recomputation**: build a reference-driven pie/counter, change mode size and
   `gui_scale`, assert `widget_specs` changes without touching the profile.
6. **Backward compatibility**: a widget without `reference` keeps a changed
   explicit `src`; old JSON (no new fields) round-trips unchanged.
7. **Config round-trip**: `reference` + each `RegionMapping` variant serialize
   and deserialize equal; unknown fields preserved; invalid reference size is a
   validation error.

GUI (`crates/gui` tests next to the existing picker tests):

8. Apply writes `reference` + policy + computed `src`.
9. Apply-all writes the same reference into every same-named widget, computes
   each mode’s `src`, and reports the skip list.
10. Seeding prefers the stored reference over the inverse of `src`.

## 12. Docs and verification

- Update `docs/CONFIG.md` §Projector with the new fields, policy table,
  visibility rules, compatibility and the `src`-cache rule.
- Update `docs/ARCHITECTURE.md` canonical table: region ↔ mode becomes
  `map_reference_region` / `mode_to_reference_region` (+ `RegionMapping`);
  `SourceAnchor` is the GUI preset view only.
- `just check` from the repo root (fmt, clippy `-D warnings`, tests,
  `scripts/check-canonical.sh`).
- Manual check: draw a region on a custom widget, apply it, then change the
  mode size / `guiScale` and confirm all modes follow; record the resulting
  rects and skip reasons.
- No commit or push; `ISSUES.md` / `ISSUES_DRAFT.md` stay untouched.
