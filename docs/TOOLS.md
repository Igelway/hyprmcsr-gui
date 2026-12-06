# Tools for 1.16.1 Any% RSG and MCSR Ranked

> **Snapshot:** 2026-12-05 · **Rules v8** (`mc.sr/rules`) · legal-mod list
> `mods.tildejustin.dev` · Research issue:
> [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69)
>
> “Legal” below means *legal according to Rules v8 / the legal-mod list at this
> snapshot*. Re-check before a run: mod legality and rules move. Platform and
> version notes are part of the claim.

Related: [GLOSSARY.md](GLOSSARY.md) · [DOMAIN.md](DOMAIN.md) ·
[COMPLIANCE.md](COMPLIANCE.md).

---

## 1. Landscape

### 1.1 In-game mods (legal set)

| Tool | Role | Rule / version note | Link |
|---|---|---|---|
| **SeedQueue** | One-client world queue + wall; replaces multi-instancing | max **30** queued seeds; one SeedQueue instance + one resetting instance (§A.9.4 `rules.typ:550`); resetting mod (§A.8.13) | <https://github.com/contariaa/seedqueue> |
| **Atum** | World create/reset/preview, F3-pause on load | resetting mod (§A.8.13 `rules.typ:520`) | <https://github.com/DuncanRuns/atum> |
| **SpeedrunAPI** | Config API + Fabric modules for SeedQueue/StandardSettings | dependency; **Fabric API is not allowed** (§A.8.2.c `rules.typ:488`) | <https://github.com/contariaa/SpeedrunAPI> |
| **StandardSettings** | Reset settings per world; F3 pause; pie directory | §A.6.2.d (F3 marking) `rules.typ:399` | <https://github.com/KingContaria/StandardSettings> |
| **SpeedRunIGT** | RTA/IGT timer, `record.json` | §A.5.13 `rules.typ:345`; file reading §A.8.14 | <https://github.com/RedLime/SpeedRunIGT> |
| **Hermes** | Raw state output (`state.json`, logs) | “no interpretation”; file use §A.8.14.a | <https://github.com/DuncanRuns/Hermes> |
| **WorldPreview** | World preview | resetting mod §A.8.13; file §A.8.14 | — |
| **Jingle** | Single-instance utilities (clear worlds, borderless, submission packaging, OBS link, PaceMan, safe/quick reset) | player-input resets only (§A.10.5) | <https://github.com/DuncanRuns/Jingle> |
| **ModCheck** | Installs/updates the legal mod set | §A.8.5 | <https://github.com/tildejustin/modcheck> |
| **MCSR Ranked** | Ranked match mod | **not legal for speedrun.com**; separate instance | <https://mcsrranked.com/> |

Performance mods (Sodium/Lithium/Krypton, …) are legal only if the exact build
is in `legal-builds.csv` (§A.8.5 `rules.typ:504-505`).

### 1.2 External tools

| Tool | Role | Platform | Legal basis / relation |
|---|---|---|---|
| **Ninjabrain Bot** | Stronghold calculator (eye throws, confidence, boat mode, API) | Win/Linux/macOS | **≤ v1.5.2**, API display-only (§A.11.7.a `rules.typ:597-598`) |
| **waywall** | Nested Wayland compositor: resize, region mirrors, sensitivity, Ninjabrain hosting, rebinds | Linux/Wayland | GLFW patch explicitly allowed (§A.8.4.e.ii `rules.typ:498`); **closest prior art** |
| **resetti** | X11 predecessor to waywall | Linux/X11 | allowed Linux tooling |
| **Toolscreen** | Windows mirror/overlay/EyeZoom/modes/rebinds via DLL injection | Windows 10/11 only | author states legal SRC + Ranked (README:5); rests on resize/overlay + DLL rules (§A.10.4, §A.8.16), **not** the A.11.7 calculator whitelist; not portable |
| **SlackowWall** | Wall/reset window helper | Windows | listed legal by Ranked wiki |
| **xEyeSee** | X11 eye-measuring projector (overlay PNG, no OBS) | Linux/X11 | prior art for an eye pane |
| **MCSR Launcher** | MCSR-tailored launcher | Win/Linux/macOS | allowed launcher (§A.1.1.g); `minecraft.launcher: "mcsr"` supported (`docs/CONFIG.md:130`) |
| **PaceMan** | Live pace/stats | — | limited Hermes data §A.8.15.a |
| **OBS** | Recording / verification | — | required video (§A.2); Linux uses game-capture/`vkcapture` |

The Linux stack is waywall-centric (mirrors, resize, sensitivity, Ninjabrain),
with resetti on X11 and xEyeSee for X11 eye projection. Custom GLFW builds must
be tracked in `legal-dlls.csv`; the waywall patch is allowed.

---

## 2. Toolscreen tall-mode mechanics

> **Code basis:** `github.com/jojoe77777/Toolscreen` at commit
> `d25b158ad0e94d73f11c718fff6b84e33bd193a8` (2026-11-12), cloned read-only to
> `/tmp/opencode/mcsr-research/Toolscreen`. Paths below are relative to that
> clone. Toolscreen is **Windows-only, DLL injection**; this section is
> reference material for the hyprmcsr projector (#64), **not** portable code.

### 2.1 What “tall mode” is in Toolscreen

Toolscreen has no mode literally named `tall`. The tall/boat-eye composition is
its **EyeZoom** mode (`src/config/default.toml:499-510`) and its **Preemptive**
mode (`:537-548`). Both set the Minecraft client to **width 384, height 16384**
and do **not** stretch the game to the monitor (`stretch.enabled = false`):

```toml
# default.toml:499-510 (EyeZoom)
[[mode]]
id = 'EyeZoom'
width = 384
height = 16384
stretch = { enabled = false, ... }
sources = [
  { type = 'Mirror', id = 'E Counter' },
  { type = 'MirrorGroup', id = 'Preemptive Pie' },
  { type = 'Image', id = 'Ninjabrain Bot' },
]
```

```toml
# default.toml:537-548 (Preemptive) — same geometry, no Ninjabrain image
id = 'Preemptive'
width = 384
height = 16384
sources = [ { type = 'Mirror', id = 'E Counter' },
            { type = 'MirrorGroup', id = 'Preemptive Pie' } ]
```

384×16384 is the single out-of-bounds resolution permitted by Rules v8
§A.10.4.b (`rules.typ:562`); hyprmcsr calls the same resolution `boat-eye`
(`docs/CONFIG.md:172`). hyprmcsr's separate `tall` mode is **350×750**
(`docs/CONFIG.md:171`) — do not conflate the two.

### 2.2 Game-window geometry and stretching

- The mode's `width/height` are the **client/render size** of the game. The mode
  editor syncs `eyezoom.windowWidth/Height` from the EyeZoom mode
  (`src/gui/tabs/tab_modes.inl:108-109`).
- `stretch` controls presentation: Fullscreen stretches the internal render to
  the live client area (`src/common/mode_dimensions.cpp:103-112`;
  `default.toml:459-469`). EyeZoom/Preemptive leave `stretch` **off**, so the
  game rect stays 384×16384 and is centred on the monitor
  (`src/render/render.cpp:6140-6150`; `GetCenteredAxisOffset`). The visible
  screen shows only a 384-wide slice; the rest is off-screen. This is why
  mirrors are needed to bring the top-left E-counter and the bottom-right pie
  into view.
- **Mirror output scale** is `scale`, or `scaleX`/`scaleY` when
  `separateScale = true` (`src/render/mirror_thread.cpp:1237-1248`,
  `src/common/utils.cpp:3157-3172`). Output pixel size = `fbo_w*scaleX ×
  fbo_h*scaleY`, where `fbo_*` = capture size + 2×dynamic-border
  (`mirror_thread.cpp:2512-2524`).
- **EyeZoom magnifier** (separate from mirrors): it samples a
  `cloneWidth × cloneHeight` strip (defaults **30×1300**) centred in the game
  image (`src/render/vulkan/vulkan_renderer.cpp:2199-2210`;
  `src/render/render.cpp:6540-6546`) and draws it as a panel whose size is
  derived from the screen and `windowWidth` (`vulkan_renderer.cpp:5250-5274`;
  `render.cpp:6438-6474`). `cloneWidth` sets the per-texel column width and the
  label count (`vulkan_renderer.cpp:5372-5376`), `overlayWidth` caps labelled
  columns per side (`:5375-5376`). `stretchWidth = 810` (`default.toml:97`) is
  declared but unused in the inspected render paths; the panel comes from the
  screen and the window, not from it. With `useCustomSizePosition = false`
  (`vulkan_renderer.cpp:5250-5274`) on a 1920x1080 monitor and the 384x16384
  window:

  ```
  viewportX = (screenW - windowW) / 2 = (1920 - 384) / 2 = 768
  marginX   = viewportX / 10          = 76   (integer division)
  marginY   = screenH / 8             = 135
  panel     = (marginX, marginY)  (viewportX - 2*marginX) x (screenH - 2*marginY)
            = (76, 135) 616x810
  source    = cloneWidth x cloneHeight = 30x1300, centred = (177, 7542, 30, 1300)
  ```

  So the strip is magnified **20.53x horizontally and 0.62x vertically**
  (non-integer, squashed vertically), nearest-neighbour. hyprmcsr's automatic
  `eyeZoom` widget reproduces this panel and source (CONFIG.md).

### 2.3 Capture regions: E-counter, pie, legend

Anchors are resolved by `GetRelativeCoords` (`src/common/utils.cpp:3082-3107`)
and the mirror-thread variant (`src/render/mirror_thread.cpp:2366-2387`). After
stripping a trailing `Viewport`/`Screen`, with container `W×H`, capture size
`w×h`, offset `(x,y)`:

| Anchor | Position |
|---|---|
| `topLeft` | `(x, y)` |
| `topRight` | `(W−w−x, y)` |
| `center` | `((W−w)/2+x, (H−h)/2+y)` |
| `pieLeft` | `(W−92+x, H−220+y)` |
| `pieRight` | `(W−36+x, H−220+y)` |
| `bottomLeft` | `(x, H−h−y)` |
| `bottomRight` | `(W−w−x, H−h−y)` |

The pie constants are literal: `PIE_Y_TOP = 220, PIE_X_LEFT = 92,
PIE_X_RIGHT = 36` (`utils.cpp:3099-3102`, `mirror_thread.cpp:2377-2382`).

**E-counter** (`default.toml:305-317`) — the example to verify:

```toml
captureWidth = 23
captureHeight = 7
input  = [ { relativeTo = 'topLeftViewport', x = 14, y = 38 } ]
colors = { output = [255,255,255], targetColors = [[221,221,221]] }
output = { relativeTo = 'centerViewport', scale = 8.0, x = 362, y = 169 }
```

So it captures a **23×7** rect whose top-left is **`(14,38)`** inside the
384×16384 game viewport, keys on the light-grey F3 text (`[221,221,221]`,
sensitivity `0.001`), and draws it at **8×** (184×56) with its centre at
`screenCenter + (362,169)`. Verified against
`captureWidth=23, captureHeight=7, x=14, y=38`.

**Pie** (`default.toml:424-448`) — the vanilla **debug-profiler** pie:

```toml
captureWidth = 319
captureHeight = 169
input  = [ { relativeTo = 'pieLeft', x = -238, y = -180 } ]
colorPassthrough = true          # keep original pie colours
colors = { targetColors = [[70,206,102],[236,110,78],[228,70,196],
                           [204,108,70],[70,76,70]] }
output = { relativeTo = 'centerViewport', scale = 1.14, scaleX = 0.76,
           scaleY = 1.5, separateScale = true, x = 410, y = 31 }
border = { type = 'Static', staticShape = 'Circle', staticWidth = 238,
           staticHeight = 235, staticRadius = 171, staticThickness = 3,
           staticOffsetX = 1, staticOffsetY = -7 }
```

At `W=384, H=16384` the capture rect is
`x = 384−92−238 = 54`, `y = 16384−220−180 = 15984` → a **319×169** region at
`(54,15984)`, i.e. the bottom-right profiler area. It keeps matching pixels in
their original colours (`colorPassthrough`) and otherwise discards them.

**Legend** — small colour-keyed strips around the pie:

| Mirror | Capture | Anchor/offsets | Output |
|---|---|---|---|
| `Mapless` (`:331-348`) | **19×7** | `pieRight`, y = 0/8/16/24 | ×8, `bottomRightViewport (71,242)` |
| `blockentities left` (`:362-379`) | **11×7** | `pieLeft`, y = 0/8/16/24 | ×8, `centerScreen (0,0)` → group overrides |
| `unspecified left` (`:393-410`) | **11×7** | `pieLeft`, y = 0/8/16/24 | ×8, `centerViewport (0,0)` → group overrides |

Each mirror lists **four candidate input rects** (y = 0, 8, 16, 24). All inputs
are drawn as instances into one target (`glDrawArraysInstanced`,
`mirror_thread.cpp:1930-1931`); colour keying makes only the candidate that
contains the target colour survive (`mirror_thread.cpp:159-258`). So a legend
mirror tracks a swatch regardless of which legend row it is on. `Mapless` is a
source only in Fullscreen/Thin, not in the tall modes.

All three are **fixed pixel rects** in `default.toml`, tuned to the preset's GUI
scale and layout; they do not adapt, so a different GUI scale or mode width
moves the text and the crop misses. The projector can compute them instead;
see §2.9.

### 2.4 Magnification and placement

- **Nearest-neighbour**: every capture/filter path forces `GL_NEAREST`
  (`mirror_thread.cpp:1037-1038, 1634-1635, 1823`); the Vulkan sampler is
  `VK_FILTER_NEAREST` (`vulkan_renderer.cpp:3091-3092`). No smoothing — pixels
  stay sharp when scaled 8×.
- **Colour key** (GL filter shader `mirror_thread.cpp:159-208`; Vulkan
  `src/render/vulkan/shaders/mirror.frag:250-351`): sample the source rect,
  convert to linear, compare to up to 8 `targetColors`; distance `< sensitivity`
  ⇒ draw `outputColor` (or the original pixel if `colorPassthrough`), else
  discard. A `Dynamic` border is produced by probing neighbours
  (`mirror.frag:339-346`).
- **Placement** (`CalculateFinalScreenPos`, `utils.cpp:3157-3192`): a
  `…Screen` anchor is relative to the **monitor** (`fullW×fullH`); a
  `…Viewport` anchor is relative to the **game rect** `finalX/Y + finalW/H`.
  In the tall modes the game rect is 384×16384 and centred
  (`render.cpp:6145-6150`), so `centerViewport` resolves to the **screen
  centre**: a centre-anchored pane's centre = `screenCenter + (x,y)`. That is
  why the E-counter at `(362,169)` appears to the right of and below the eye.

### 2.5 Tall mode vs separate mirrors

There is one shared set of **named mirrors**; a mode is just an ordered
`source` list that composes them (`Default.toml` modes; `sources` at `:503`,
`:541`). The tall modes reuse the same `E Counter`/`Preemptive Pie` definitions
used elsewhere. “Separate mirror” is not a mode-specific copy — the difference
is which sources a mode lists and whether it stretches the game. In tall mode
the game is not stretched and the mirrors are the only way the off-screen F3
corners become visible.

### 2.6 mirrorGroup, border, ruler

- **mirrorGroup** (`default.toml:450-457`): a named group with its own output
  anchor/offset/scale. `BuildGroupedMirrorConfig`
  (`src/render/render.cpp:303-333`) **overrides** each member's own output
  position with `group.output.(x,y) + item.offsetX/Y`, re-anchors it to the
  group's anchor, and sets `scale = item.widthPercent/heightPercent`
  (multiplied by the member's own scale when
  `outputScaleAppliesInGroups`, default **true** —
  `src/config/config_toml.cpp:1003`). The shipped `Preemptive Pie` group
  (`default.toml:450-457`) is anchored at `centerViewport (0,0)`:
  - `Pie` → offset `(360,0)`, scale `0.76×/1.5×` (its own scales), centre =
    `screenCenter + (360,0)`.
  - `blockentities left` → `(416,−38)`, ×8 → 88×56 strip.
  - `unspecified left` → `(416,23)`, ×8 → 88×56 strip.
  A member's own `output.x/y` (e.g. Pie's `(410,31)`) is **ignored** inside a
  group.
- **Border** (`default.toml:319-329` etc.; `MirrorBorderConfig`): `type =
  Dynamic` draws a 1–N px outline by dilating matching pixels
  (`dynamicThickness`, `mirror_thread.cpp:1645-1777`); `type = Static` draws a
  fixed shape — `staticShape = Rectangle|Circle` (rounded box / ellipse) with
  `staticWidth/Height/Radius/Thickness/Offset` (`mirror.frag:302-337`).
- **Ruler** (EyeZoom grid, `vulkan_renderer.cpp:5371-5465`): the magnified strip
  is split into one column per source texel (`pixelWidth = panelW / cloneW`);
  columns `−overlayWidth..+overlayWidth` (excluding 0) get alternating
  `gridColor1/2` boxes and absolute-distance labels, centred on a vertical
  centre line (`:5457-5459`). Precisely, with `labelsPerSide = cloneW / 2` and
  `visible = min(overlayWidth, labelsPerSide)`, for `offset` in
  `−visible..=visible` (`offset != 0`):

  ```
  boxIndex = offset + labelsPerSide − (offset > 0 ? 1 : 0)
  box.x    = panelX + boxIndex * pixelWidth,  width = pixelWidth
  boxHeight = fontSize * 1.2        (fontSize 42 → 50 px), vertically centred
  ```

  even `boxIndex` is pink `(255,182,193)`, odd is light blue `(173,216,230)`,
  opaque; the label is `abs(offset)` in black, fitted to
  `0.82 * min(pixelWidth, boxHeight)`. The centre line is white, 2 px, full
  panel height, at `panelX + panelW / 2`. For the 30→616 px strip that is 24
  boxes (`boxIndex` 3..26), labels `12..1 | 1..12`, centre line at x 308.
  `fontSizeMode` is `Auto` (one shared fitted size), `PerSquareAuto` (fit per
  column), or fixed; `linkRectToFont` makes the box height `fontSize×1.2`
  (`:5380-5443`). This is the boat-eye alignment ruler; hyprmcsr's
  `overlay: "eyezoom"` implements it on the CPU with a 5x7 bitmap font.

### 2.7 Why `pieLeft`/`pieRight` are hard-coded — and non-Ninjabrain pies

They are **not** read from Ninjabrain. They are fixed constants
(`W−92`/`W−36`, `H−220`) tuned to the **vanilla F3 debug-profiler** pie/legend
layout at the tall width. The name “pie” refers to the profiler pie, not a
Ninjabrain chart; Ninjabrain data reaches Toolscreen through a separate
API/overlay path (`[ninjabrainOverlay]` `default.toml:106-233`;
`src/features/ninjabrain_api.cpp:23-26` — `/api/v1/stronghold/events`,
`/information-messages/events`, `/boat/events`, `/blind/events`, default
`http://127.0.0.1:52533`). Consequences:

- A **vanilla** profiler pie at the expected GUI scale/layout is what these
  anchors target; they will miss if the GUI scale, resolution, or profiler
  layout changes (see §2.9 for computing them on Linux).
- A **non-vanilla/modded pie** needs its own anchors or explicit `(x,y)`
  regions; the built-ins do not generalise.
- Ninjabrain’s own data is display-only under §A.11.7.a.i; do not feed it
  through a pixel-keyed “pie” mirror.

### 2.8 Mapping to Linux / #64

| Toolscreen concept | Transfers to Linux? | Notes |
|---|---|---|
| Named region (`captureWidth/Height`, `input[]`) | **1:1 (data model)** | express as `{name, source_rect(s), anchor+offset}` |
| Anchor + offset (`topLeftViewport`, `centerViewport`, `pieLeft`, …) | **1:1 (semantics)** | re-implement the table in §2.3; keep `pie*` as configurable named anchors |
| Output (`relativeTo`, `x/y`, `scale`, `scaleX/Y`, `separateScale`) | **1:1** | pure geometry |
| Nearest-neighbour + colour key | **1:1** | do it in the compositor/shader, not in-game |
| `mirrorGroup` + per-item offsets/percent | **1:1** | same composition rule as `render.cpp:303-333` |
| FPS per mirror | **1:1** | |
| DLL injection / GL framebuffer capture | **No** | Windows-only; on Linux use compositor capture |
| In-game EyeZoom overlay/ruler | **No (as an in-game draw)** | must be a separate overlay layer; the *geometry* transfers |
| `bot` capture of the 16384 framebuffer | **No** | window capture cannot see all rows (issue #69 §5.3); use a virtual output + `wlr-screencopy` |

**waywall comparison.** waywall already exposes region `mirror` (source rect in
game coords → destination rect, plus resize, sensitivity, Ninjabrain hosting,
rebinds) over a nested compositor. Its model is the same “region → screen
rect”, so hyprmcsr should either cooperate with waywall or replicate its
semantics on Hyprland — not invent a third incompatible model.

**Virtual-output + region-capture (from #64).** A 384×16384 virtual output with
the game moved onto it, then region capture (`grim -o` / `wlr-screencopy`),
yields the full framebuffer including the top-left `E:` counter and the
bottom-right profiler pie/legend (issue #69 §5.3). The anchors/regions/scales
above transfer directly; the **capture backend does not** (no DLL injection, no
Windows capture). The projector is a **display** (magnified pixels), never a
screen-reader: see [COMPLIANCE.md](COMPLIANCE.md) §Open questions and §A.10.6.

### 2.9 Computing capture regions instead of hard-coding

Toolscreen ships **fixed pixel rects** tuned to one GUI scale/layout (E-counter
`23×7` at `(14,38)`; pie `319×169` at `pieLeft (-238,-180)`). They do not adapt.
For the projector the rects can be **computed** from values we already have:

- **Effective GUI scale.** The F3 overlay scales with the `GUI Scale` setting
  (1.16.1 has no separate debug scale; the `debugGuiScale` option only exists in
  newer versions, 26.3+). Runners normally use a **fixed** scale, not `Auto`:
  community convention is **3 at 1080p**; `Auto` is rare (practice, not rule). Read `guiScale` from `options.txt`; the option is a
  **ceiling** and the game stops below it on small framebuffers (it counts up
  while `W/scale ≥ 320` and `H/scale ≥ 240`). On the 384-wide boat-eye
  framebuffer the effective scale is therefore `1` — which is what the small
  `23×7` E-counter rect assumes.
- **Vanilla F3 layout.** Left margin, line height, the `E:` line index and the
  glyph box, parameterised per Minecraft version (from the debug renderer or
  empirically). The capture rect is `(x0·s, line·lineHeight·s, w·s, h·s)` for
  scale `s`.
- **Mode/framebuffer size** for anchors and clamps. The profiler pie/legend are
  bottom-right anchored and drawn in framebuffer pixels: they do **not** scale
  with the GUI (verified on 1.16.1 at GUI scales 1-3), so the pie is always
  `319×169` at `(W−330, H−400)`.
- **Output placement** (`screenCenter + (362,169)`) is an aesthetic profile
  setting, not derivable from the GUI; keep it configurable (optionally scaled
  with the window).

This stays **display-only**: deriving geometry from known settings is not pixel
analysis — keep the no-OCR / no-classification invariant (§A.10.6,
[COMPLIANCE.md](COMPLIANCE.md) §Open questions (iii)). Risks: version-specific
layout constants (1.16.1 vs. 26.x), `Auto` clamping, and mods that add/remove F3
lines. Sources: Minecraft Wiki *Debug screen*
<https://minecraft.wiki/w/Debug_screen> and *Options*
<https://minecraft.wiki/w/Options>.

---

## 3. References

- Rules v8: <https://mc.sr/rules> · source
  <https://github.com/Minecraft-Java-Edition-Speedrunning/rules>
- Legal mods: <https://mods.tildejustin.dev/>
- Toolscreen: <https://github.com/jojoe77777/Toolscreen> (commit `d25b158`)
- waywall: <https://github.com/tesselslate/waywall>
- Linux guide: <https://its-saanvi.github.io/linux-mcsr/>
- Research issue: [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69)
