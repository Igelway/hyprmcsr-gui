# Configuration contract

Paths, profile names and state files match the Bash reference.

## Paths

```
CONFIG_ROOT = ${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr
PROFILE_FILE = $CONFIG_ROOT/<profile>.profile.json
REPOSITORIES = $CONFIG_ROOT/repositories.json
```

Profile names: `^[A-Za-z0-9._-]+$` and not `.` / `..`. Invalid names are a typed
error before any path is built.

### State directory

```
stateDir = profile.stateDir                     (if present and non-empty)
         | ${XDG_RUNTIME_DIR:-/run/user/$UID}/hyprmcsr/profile/<profile>
           if that base directory exists and is writable
         | /tmp/hyprmcsr-$UID/profile/<profile>
```

The daemon socket is per profile: `<stateDir>/daemon.sock`. This keeps the
single source of truth scoped to the profile whose state files it owns.

### State files (names are part of the contract)

| File | Content | Lifetime |
|---|---|---|
| `profile` | active profile name | session |
| `window_address` | Hyprland window address (e.g. `0x55…`) | persistent |
| `prism_instance_id` | Prism instance folder name | persistent |
| `minecraft_root` | instance `minecraft/` directory | persistent |
| `current_mode` | mode name | session |
| `binds_enabled` | `1` or `0` | session |
| `original_sensitivity` | pre-session `input:sensitivity` | session |
| `last_monitor` | last monitor id | session |
| `monitor_center_<id>` | `"<x> <y>"` cursor center | session |
| `projector.pid`, `projector.log`, `projector.args`, `projector.json` | running projector window, its arguments and the panes it draws (`projector.json` is the control file) | session |
| `observe_state.pid` | observer process group (legacy compatibility) | session |
| `daemon.sock`, `daemon.pid`, `daemon.lock` | daemon | daemon lifetime |

### Managed Kanata config (GUI Input tab)

The GUI **Input** tab writes **one shared Kanata config for all profiles**:

```
$CONFIG_ROOT/kanata/hyprmcsr.kbd
```

The file is managed by hyprmcsr: it starts with the marker comment
`;; Managed by hyprmcsr (Settings > Input)`. Applying refuses to overwrite an
existing file without that marker, so a user-owned config is never replaced.
Export writes a copy to a path you choose and refuses to overwrite an existing
file. A previous managed config is copied to `hyprmcsr.kbd.bak` before it is
replaced. Reading the setup — opening the Input tab, switching profiles, or
seeding the starter list into the editor — never writes; only an explicit
**Apply** replaces the file.

A small GUI-only metadata file stores the global **Use Kanata** state and the
optional custom executable path:

```
$CONFIG_ROOT/kanata/settings.json   # {"enabled": bool, "executable": "..."?}
```

This feature adds no profile key. Applying refuses an existing `onStart` entry
that starts `kanata` outside this feature, then replaces only its own managed
`onStart`/`onDestroy` pair in the current profile:

```
kanata --cfg "$CONFIG_ROOT/kanata/hyprmcsr.kbd" & echo $! > "$STATE_DIR/hyprmcsr-kanata.pid"
kill "$(cat "$STATE_DIR/hyprmcsr-kanata.pid")" >/dev/null 2>&1 || true
```

The lifecycle stays profile-scoped even though the config is shared: only the
active profile starts and stops the managed process, so no duplicate pairs are
added to every profile. Pausing (the master toggle off) removes those commands
and stops the tracked process but keeps the config. Permanent removal deletes
the shared config (when it has the marker) and those commands; other commands
and files are left alone. The generated KDL enables `process-unmapped-keys yes`
and contains a default layer (active at startup) plus a remap layer. The
configured toggle key (default `f8`) switches between them, so the visible
remap list only applies while the remap layer is on. The toggle key is always
part of the config and must differ from every trigger key.

Older hyprmcsr versions wrote `$CONFIG_ROOT/kanata/<profile>.kbd`. It is still
read for migration and is **not deleted** automatically; Apply writes the shared
file and leaves the old file in place.

### App metadata (not profile JSON)

| File | Content |
|---|---|
| `$CONFIG_ROOT/.default-profile` | GUI default profile name (see `profiles.default`) |

This file is a convenience for the GUI. It is not a new profile key and the
Bash reference ignores it.

`destroy` deletes every regular file in `stateDir` except `window_address`,
`prism_instance_id`, `minecraft_root` (exact reference behavior).

## Profile JSON

Unknown fields are preserved at every object level (serde
`#[serde(flatten)] extra: BTreeMap<String, Value>`). Fields below are the
current contract.

```jsonc
{
  "downloadRoot": "",                  // optional string, JAR download root
  "autoDestroyOnExit": true,           // optional bool, default true
  "stateDir": "",                      // optional string
  "monitors": {                        // optional session monitor layout
    "enabled": false,
    // The only named role: the output where Minecraft should run. Every other
    // output is addressed by name in startLayout/restoreLayout.
    "gameMonitor": "DP-1",
    "startLayout": {
      "outputs": {
        "DP-1": { "mode": "1920x1080@144", "position": "2560x0", "scale": 1.0 },
        "HDMI-A-1": { "mode": "1920x1080@60", "position": "4480x0", "scale": 1.0 }
      }
    },
    "restoreLayout": {
      "outputs": {
        "DP-1": { "mode": "2560x1440@144", "position": "2560x0", "scale": 1.0 },
        "HDMI-A-1": { "mode": "1920x1080@60", "position": "5120x246", "scale": 1.0 }
      }
    }
  },

  "worldCleanup": {                    // optional automatic cleanup on stop
    "enabled": false,
    "regex": "^Random Speedrun ",
    "keep": 50
  },

  "onStart":       [ Command, ... ],
  "onDestroy":     [ Command, ... ],
  "onToggleBinds": [ Command, ... ],

  "binds": {
    "toggleBinds": ",HOME",            // optional key spec
    "modeSwitch": { "tall": ",H", "boat-eye": ",J" },
    "custom": {
      ",F1": "notify-send hi",
      ",F2": ["cmd1", "cmd2"]
    }
  },

  "modeSwitch": {
    "default": {
      "size": "fullscreen",            // "WxH" game pixels | "fullscreen"
      "sensitivity": "0.0",            // string OR number, optional
      "onEnter": [ Command, ... ],
      "onExit":  [ Command, ... ],
      "projector": {                   // optional per-mode setup, see "Projector"
        "widgets": [{ "name": "game", "anchor": "center" }],
        "background": "/home/me/bg.png",
        "custom": []
      },
      "projectorLayout": "auto",       // optional: auto, leftRight or aboveBelow
      "virtualOutput": true            // optional, see "Virtual output"
    },
    "modes": {
      "normal": {},
      "tall": { "size": "350x750" },
      "boat-eye": { "size": "384x16384", "sensitivity": -0.9375 }
    }
  },

  "minecraft": {
    "onStart": [ Command, ... ],
    "windowClassRegex": "Minecraft",   // optional
    "windowTitleRegex": "Minecraft",   // optional
    "observeState": { "enabled": true },
    "launcher": "prism",               // "prism" (default) | "mcsr"
    "prismLauncher": {
      "flatpak": false,
      "prismPrefix": "",               // optional, highest priority
      "instanceId": "1.16.1",
      "instanceIdScript": "echo $PROFILE",
      "autoLaunch": true,
      "autoReplaceWrapperCommand": {
        "enabled": true,
        "innerCommand": "obs-gamecapture"
      }
    },
    "mcsrLauncher": {                  // used when launcher == "mcsr"
      "baseDir": "~/mcsr",             // folder that contains launcher/
      "launcher": "MCSRLauncher.jar",  // jar path or command
      "instanceId": "rsg",
      "autoLaunch": true,
      "manageWrapper": false,
      "wrapperInnerCommand": ""        // optional, e.g. obs-gamecapture
    },

    // deprecated, still accepted and written only if present
    "observeLog": { "enabled": true },
    "prismPrefix": "~/.local/share/PrismLauncher",
    "prismWrapperCommand": {
      "autoReplace": true,
      "innerCommand": "obs-gamecapture",
      "prismMinecraftInstanceIds": ["1.16.1"]
    }
  }
}
```

Command is either a string or:

```json
{ "if": "<bash test>", "exec": "<command>" }
```

`if` is optional; an empty/missing `if` is `true`. An object without `exec` is
ignored (reference behavior).

### Commands and sudo

Commands run from the daemon, which has no controlling terminal, so `sudo` can
never prompt for a password. A command that calls `sudo` therefore only works
when an `NOPASSWD` sudoers rule covers it. There is no `requireSudo` switch;
grant passwordless sudo for the exact commands the profile runs, for example:

```
# /etc/sudoers.d/hyprmcsr
user ALL=(root) NOPASSWD: /usr/local/bin/input-remapper-control
```

A `sudo` command that fails is not silent. Commands run in wait mode (such as
`onDestroy`) return an actionable error, while detached commands (`onStart` and
mode hooks) log the same explanation. Alternatively, run the privileged command
outside the daemon from a terminal that can prompt.

### Login shell environment for commands

`onStart`, `onDestroy`, `onToggleBinds`, mode `onEnter`/`onExit` and
`minecraft.onStart` are login-shell commands. On the first such command the
daemon runs `bash -lc 'env -0'` once and caches the exported login environment
for its lifetime. Later commands run as `bash -c <script>` with that
environment overlaid on the daemon's inherited environment, so a hook sees the
same `PATH` and variables it would see under `bash -lc`. Per-command variables
(`WINDOW_ADDRESS`, `PREVIOUS_MODE`, `NEXT_MODE`, `CURRENT_MODE`, `PROFILE`,
`STATE_DIR`, …) still win. This removes the per-hook profile-sourcing cost
(about 33 ms with a typical desktop profile).

Caveats:

- Profile changes are picked up only when the daemon restarts, not per hook.
- Non-environment profile side effects are not replayed: aliases, functions
  that were not exported with `export -f`, `ulimit`, `umask` and `cd`. Exported
  environment variables and `export -f` functions are part of the capture.
- If the capture fails (spawn error, non-zero exit, unparsable or noisy
  stdout), the daemon logs a debug message and falls back to `bash -lc` for
  every login-shell command for the rest of its lifetime. A hook never blocks
  or fails because the capture failed.
- Custom binds and command `if` conditions are intentionally unchanged: they
  keep running through `bash -c` without the cached login environment.
- The captured values are neither logged nor persisted; they may contain
  secrets.

This deviates from the Bash reference implementation, which runs `bash -lc`
for every command.

Sensitivity accepts string or number and is re-emitted in the same JSON shape.
It is only passed to Hyprland when configured (not empty and not `null`).

### Mode sizes (`modeSwitch.*.size`)

`size` is the game's pixel size, not a Hyprland window size: `384x16384` means
the game renders into a 384x16384 framebuffer. Hyprland window geometry is in
logical layout pixels, and under XWayland with `xwayland:force_zero_scaling`
the game renders in physical pixels (`logical * monitor scale`). For a mode that
is not `fullscreen` the core therefore requests `size / monitor scale` from
Hyprland, so the game still renders exactly at `size`:

| `size` | scale 1 | scale 1.25 | scale 1.5 | scale 2 |
|---|---|---|---|---|
| `350x750` | 350x750 | 280x600 | refused | 175x375 |
| `384x16384` | 384x16384 | refused | refused | 192x8192 |

Two cases are refused with an error, and the game keeps running without a
resize:

- `size / scale` is not a whole logical size (350/1.5 = 233.33, 384/1.25 =
  307.2). Hyprland would round it, so the configured pixels could not be hit.
- `size` itself exceeds 16384 in either dimension (e.g. `384x20480`), the GL max
  texture size. Such a framebuffer cannot be created and crashes Minecraft.

Modes that need an exact pixel size (Boat Eye) therefore need a monitor with
scale 1.0, the monitor scale set to 1 for the session, or `virtualOutput: true`
(below), which moves the game to a scale-1 headless output. `fullscreen` is
unaffected: it fills the monitor and scales with it.

### Virtual output (`modeSwitch.*.virtualOutput`)

A Boat Eye window is 384x16384, but a monitor only ever shows a 1080-row band of
it, so a monitor capture cannot see the F3 HUD above or below that band (e.g.
the E counter at the top or the profiler pie at the bottom), and capturing the
window itself stops at the monitor height. `virtualOutput: true` avoids both:
the core creates a headless output exactly the size of the mode, moves the game
window onto it and the projector captures that output. The mode needs a real
pixel size; `virtualOutput` with `size: "fullscreen"` is an error.

In the GUI this per-mode switch lives on the Projector tab, next to that mode's
widgets and layout. The Modes tab edits only size, sensitivity and hotkey and
leaves an existing `virtualOutput` untouched, also when a mode is renamed.

The global projector switch (`projector.enabled`, below) also gates the virtual
output: while it is off no mode uses a virtual output, so the game stays on the
physical monitor even in a mode whose `virtualOutput` is `true`. The raw value
stays in the profile, so turning the projector back on restores the behaviour
without re-editing the modes.

- One output is reused for all virtual modes; a mode with a different size
  reconfigures it. It is placed to the right of every enabled output, with a gap
  so the pointer cannot walk onto it. Scale is always 1, so a mode size is
  reached exactly, including on scaled monitors (Boat Eye no longer needs a
  scale-1.0 monitor).
- The game window is moved to the output when the mode is entered and back to
  the last physical monitor when it is left. The output is removed when the
  session ends and stale ones are cleaned up when the daemon starts.
- The output uses the refresh rate of the monitor the game was on (60 when it
  cannot be read). `virtualOutput` also works on `modeSwitch.default`.
- A top bar on the new output (waybar) is drawn above the game window's top
  edge, where the E counter sits. Configure bars with `layer: bottom` or exclude
  the headless output.
- Recording: while the game is on the headless output, an OBS monitor capture
  records the projector instead of the game. See
  [OBS setup](./manual/013-obs-setup.md).

### Projector (`projector`)

A projector is one fullscreen `hyprmcsr-viewer` window on the bottom of the
window stack that draws **widgets** of the game window. The user chooses which
widgets they want; hyprmcsr computes where each one comes from in the game
window and where it goes on the projector for every mode, monitor and window
size. The daemon starts it once at the end of session start, without waiting
for the game window; entering or leaving a mode only rewrites a control file,
so the window is never re-mapped, never steals focus and never warps the
cursor.

The optional top-level `projector` block holds **only** the output, the frame
cap and the global on/off switch. Everything that belongs to the picture lives
in the mode:

```jsonc
"projector": {
  // "enabled": false,               // optional global switch: absent = on, false = off;
                                     // true is never written (turning it on drops the key)
  "monitor": "game",                 // "game" (default), "other", name or index; never headless
  "fps": 144                         // optional frame cap, default uncapped (damage-driven)
}
```

The monitor selector has exactly these targets; there is no `primary`/`secondary`
vocabulary for the projector:

| Value | Meaning |
|---|---|
| `game` (default) | The monitor the game runs on (or will run on): the Monitors tab's `gameMonitor` when it is connected, otherwise the game's physical output, otherwise the focused output before the game window exists, otherwise the first enabled output. |
| `other` | The first enabled, non-headless output, in Hyprland monitor order, that is not the resolved game monitor — the second screen. If there is no such output, no projector starts. |
| output name or index | Pins exactly that output. |

A headless output (`HEADLESS-*`, the virtual output) is never a valid target and
is rejected by validation.

`enabled` is the global on/off switch. It is optional and a missing key means
the projector is **on**, so profiles written before the switch keep working.
Only an explicit `false` is persisted; turning the projector back on removes the
key again. While it is `false`, no projector window starts and every mode's
setup looks absent to the runtime, but nothing is rewritten: widgets, positions,
`background` and `custom` widgets of every mode stay in the profile exactly as
they were. The same switch also disables every mode's effective virtual output
(see §Virtual output above): the game stays on the physical monitor even where
`virtualOutput` is `true`, and those raw values stay in the profile.

A mode owns its complete projector state with
`modeSwitch.modes.<mode>.projector`:

```jsonc
"modeSwitch": {
  "default": { "virtualOutput": true },
  "modes": {
    "boat-eye": {
      "size": "384x16384",
      "virtualOutput": true,
      "projectorLayout": "auto",
      "projector": {
        "background": "/home/me/bg.png",
        "widgets": [
          { "name": "game", "anchor": "center", "offset": [0, 0] },
          { "name": "eyeZoom" },
          { "name": "pie", "src": [54, 15984, 319, 169], "zoom": [1, 2] },
          { "name": "clock", "anchor": "topLeft", "offset": [10, 10] }
        ],
        "custom": [
          { "name": "clock", "src": [0, 0, 50, 20], "anchor": "topLeft",
            "offset": [10, 10], "zoom": [4, 4] }
        ]
      }
    }
  }
}
```

`widgets` is the draw order and the widget selection. Each entry names a
built-in or a custom widget and carries its own position and size fields
(see the field table below). `background` is a per-mode PNG drawn behind that
mode's widgets, aspect-fit with black letterbox bars; it is never stretched,
only PNG is read, and a missing or broken file is ignored by the viewer.
`custom` holds the mode's extra widget definitions. A new custom widget is
added to `custom` unchecked: it stays out of `widgets` (and is not shown) until
it is enabled in the widget checklist, and once enabled it joins the automatic
layout like a preset widget. Placement is controlled by the matching `widgets`
entry: an explicit `anchor`/`offset` pins it, while without one it stays in the
automatic layout.

There is **no global widget list and no second override layer**. A mode does not
inherit widgets, positions, a background or custom widgets from another mode or
from the top-level block. The only default inheritance is
`modeSwitch.default.virtualOutput`; a mode writes `virtualOutput` only when it
deviates from that default. Monitor, FPS and the on/off switch stay global per
profile; no other key is read from the top-level `projector` block.

A mode with no `projector` object, or with an empty `widgets` list, shows
nothing. The old bare widget list and `false` mode shapes are not read.

The GUI Projector tab edits one mode at a time: choose the mode, then its
widget preset, widget selection and virtual output. The tab's **Placement
editors** card holds the only two entry points, **Open editor** and **Open
region picker**. They open two real, separate top-level windows (not a modal
overlay over Settings): the projector editor for placement/output size and the
region picker for the source crop, placement and custom widgets. The region
picker is not reachable from inside the projector editor, so there is no second
entry point. The region picker is the **only** place to create, rename,
duplicate or delete a custom widget and to edit its `src`, placement, `cursor`
and `overlayWidth`, and it can remove a custom widget from the mode. Built-in
preset widgets cannot be deleted there; toggle them in the projector editor's
widget selection instead. Its **Edit widget** dropdown lists every shown widget
plus every custom definition, including one that is currently unchecked and
therefore not in the mode's widget list; `game` stays fixed. The projector
editor keeps only widget selection, the template, placement/size and the
per-widget `src`/`anchor`/`offset`/`zoom` details. `game` is centred and blocked in the picker, so its `cursor` stays an
editor-only capture option. The tab itself shows no inline preview, no layout
selector, no background field and no custom-widget form; those moved into the
two windows to keep the tab short. `projectorLayout` still exists in the schema
and is still edited in the projector editor. The **Save projector settings**
action is a sticky footer so it stays visible while the page scrolls.

Selecting a template is a deterministic starting point: it rebuilds the mode's
`widgets` from the template defaults and discards any prior per-widget `src`,
`anchor`, `offset`, `zoom` or `size` override, so the same template produces the
same fields no matter what the mode held before. The editor preview and size
fields refresh immediately. The mode's `custom` definitions are kept (they can
be re-enabled from the checklist) while their widget entries leave the template
selection.

The **projector editor** opens on the **Open editor** button. It
has its own title bar so it can be moved and resized on its own, and it is a
normal window, not always-on-top. A custom widget created in the region picker
starts unchecked; enable it in the checklist and it joins the automatic layout
until a drag (or an explicit anchor in the picker) pins it. Opening it again focuses the existing window
instead of opening a second one. Drag widgets to move them, drag a corner
handle or type a width/height to change the output size. Resizing keeps the
widget's current width:height ratio: one axis drives the other, so a box is
never stretched. It never edits `src` (the crop); it only changes the output
size, which is stored as an explicit `size` in 1-pixel steps (the viewer can
draw fractional magnification). `game` is shown as a fixed, centred widget and
cannot be moved or resized; its size follows the mode geometry. Every other
widget can be resized, `eyeZoom` included: its computed compressed panel is the
starting size, and a resize is stored as an explicit `size`/`zoom` that the core
honours over the computed panel (the panel is not squared off by the resize).
Without such an override an explicit `anchor`/`offset` only moves the computed
panel, so it never falls back to the raw 30×1300 strip. The pie keeps its
current 1:2 ratio. Creating, renaming, duplicating and deleting custom widgets,
and editing their `cursor`/`overlayWidth`, live in the region picker; the editor
keeps custom widgets in its widget checklist and per-widget detail fields but
offers no separate custom-widget form. Every widget the core places is drawn at
the exact `widget_specs` + `place` result
(same `dst`, target size and source size); the editor has no separate preview
cascade and no built-in size table of its own. A widget the core drops (it does
not fit) is listed as **not placed by the core** and is not drawn with a
fabricated rect or made movable/resizable. The editor preview scales the whole
projector monitor at one uniform scale on both axes and centres the letterbox,
so resizing the window or moving the preview-size slider never stretches or
drifts the picture. The only intentional exceptions are `eyeZoom`'s Y
compression (`30x1300` -> `616x810` at 1080p) and the pie's fractional size.

The editor keeps two resolutions apart. **Session** is the game window/source
geometry; **Output** is the projector monitor from the Output section, where the
panes land. It shows both, for example `Session 1920×1080 · Output 2560×1440`.
The session resolution defaults from, in order: an explicit pixel
`modeSwitch.*.size`, the running game window's geometry, the game monitor's
**Session layout** mode under Monitors, the game monitor's current mode, and
only then the output. The session size therefore never silently becomes the
projector output. The output resolution likewise prefers that output's Session
layout mode over its current/restore desktop mode, so a 1080p session on a
1440p-capable monitor previews 1080p instead of the 1440p desktop mode. Because
the game monitor can still run a 1440p desktop mode while the session is 1080p,
the editor also has an explicit session width×height control; its **Apply**
button sets a UI-local preview override and **Auto** clears it. That override
is preview-only: it is never written into the mode or profile, and `Save` does
not persist it. The runtime still reads `guiScale` from `options.txt`, the
editor exposes no GUI-scale control, and no editor setting is written into the
mode. The background
`Choose...` button uses the desktop's file dialog (`kdialog` on KDE, otherwise
`zenity`/`qarma`/`matedialog` when present) and falls back to the in-app
picker, which stays inside the editor window.

The **region picker** is a second top-level window, opened only from the tab's
**Placement editors** card. Its
working surface is a **reference frame**: by default the synthetic session
frame, or an optional user-supplied PNG screenshot (a 1920×1080 capture at GUI
scale 3 is the default) chosen with **Choose image…**. The screenshot is
decoration and a visual aid only: the computed guide rectangles are
authoritative, and the screenshot pixels are never stored as coordinates. The
reference frame has a width, height and GUI scale; the scale is validated
against `1..max_gui_scale(W,H)` and a mismatch is shown inline. Its image and
dimensions are UI-local and are not written to the profile.

The canvas draws the reference image (or a grid when there is none), the
session/reference readout (`Session W2×H2 · GUI scale s2`, `Reference W1×H1 ·
s1`), and the synthetic guides for every built-in widget, mapped back into
reference pixels and labelled; the edited widget is highlighted. Scroll zooms
and the middle mouse button pans, so extreme aspect ratios (boat-eye 384×16384)
stay legible. Drag to draw a source rectangle, drag inside to move it, drag a
corner to resize, or nudge it with the arrow keys (Shift = 10 px).

A selection is made in reference pixels and then **converted to the current
mode's `src`** using its source mapping:

| Selection is … | Mapping (reference → mode `src`, game-window px) |
|---|---|
| fixed pixels | unchanged in every mode |
| GUI scale (top-left text, counters) | `rect · s2/s1`, independent of `W2,H2` |
| right/bottom margin (pie, percentages) | margins to the right/bottom are kept, the size never changes |
| centred (EyeZoom) | recomputed from the mode: `((W2-30)/2, (H2-min(1300,H2))/2, 30, min(1300,H2))` |

The picker also has fields for the placement (`anchor`, `offset`, `zoom` and
`size`), a live W×H readout and a small "raw output" preview of the chosen
crop. It edits any widget of the mode, including custom widgets (name, source
rect and placement); the mode's custom widgets can also be created, duplicated
and deleted there. Apply converts the reference selection into the mode draft's
`src` (creating a named custom widget when needed); a right/bottom selection
that would fall outside a narrow mode (e.g. a pie in a < 330 px window) is
warned and clipped.

With **Apply to all modes** ticked, the same reference selection is converted
into every mode that shows the widget. Each mode computes its own `src`
individually (including that mode's visible-band offset), so one selection
covers all modes without repeating it. A mode that does not show the widget, or
whose window cannot contain the selected region (the content is not in that
mode's picture), is skipped instead of being zoomed into a clamped 1×1 crop; the
skipped modes are reported. If no mode can take the selection, the picker stays
open with an error. Cancel restores the state from when the window opened,
Enter applies and Esc cancels. The real geometry stays in
`crates/core/src/projector.rs` (`map_reference_region` /
`mode_to_reference_region`); the window is pure configuration and only saves
through the normal profile save.

#### Reference selection and mapping policy

Apply stores the picker selection **canonically**, together with a per-axis
mapping policy, on the widget (and, for a custom widget, on its `custom`
definition). `src` stays as the effective cache for this mode:

```jsonc
{ "name": "pie",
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

`reference` is a selection on the one fixed 1920×1080 / GUI-scale-3 frame;
`referenceMapping` is one of `axes` (per-axis `scale` ∈ `guiScale`,
`framebufferPixels`, `modeFraction`; `anchor` ∈ `start`, `end`, `center`;
optional `band` offset), `band` (`game`) or `centred` (`eyeZoom`). The core
recomputes each mode's `src` from these on every `widget_specs` call, so a
changed mode size, window size or `guiScale` in `options.txt` follows without
re-applying.

Default policies (`RegionMapping::for_widget`):

| Widget | Class | x / y | band |
|---|---|---|---|
| `eCounter`, `cCounter`, `coords` | axes | `guiScale` / `start` | no |
| `pie`, `piePercent` | axes | `framebufferPixels` / `end` | no |
| `game` | band | — | — |
| `eyeZoom` | centred | — | — |
| custom | axes | `framebufferPixels` / `start` | yes |

Compatibility: a widget **without** `reference` is unchanged (`src` or the
computed default, no recompute). `reference` without `referenceMapping` uses
the default policy; `referenceMapping` without `reference` is ignored. Old
profiles load and round-trip unchanged; `src` remains the cache/fallback, the
reference is authoritative when present.

Visibility is decided in core: a mapped rect wholly outside the mode window
(`W×H`) or the capture (`cw×ch`, after `origin`) is skipped and reported as
`widget <name> skipped: <reason>`; a partly visible rect is kept and clipped;
`centred` also needs a window at least 30 px wide; zero-sized geometry reports
`open: geometry unavailable` instead of guessing. The automatic fixed-slot
placement is described under "The automatic placement" below.

Done or closing the editor window keeps the edits in the tab, Cancel restores
the state from when the editor was opened, and Save writes the profile. Closing
the Settings window also closes the editor window (with Done semantics, so
pending edits stay in the tab).

The **Geometry calculator** is a collapsible panel inside the Projector tab. It
takes free game-window and projector-output W×H values (prefilled from the
current monitor/mode when it opens), a GUI scale of `auto` or 1–4, the
Unicode-font, virtual-output and "game on this output" flags, the projector
layout and a widget selection. It returns the effective GUI scale, each
widget's source rect in game-window pixels, its placement kind and destination
rect on the projector, the free regions and the core's placement/capture
warnings. It is a read-only composition of the canonical core helpers
(`effective_gui_scale`, `reserved_game_rect`, `widget_specs`, `place`,
`control`) in `crates/core/src/projector_calc.rs`; the GUI computes no geometry
itself. All calculator inputs are UI-local: they are not written to the profile
and add no projector field. The calculator still runs with no profile loaded.

The same calculation is available from the CLI for support and debugging, with
no profile, daemon or monitor enumeration:

```sh
hyprmcsr projector calc --window 384x16384 --monitor 1920x1080 \
  --gui-scale auto --virtual-output
```

`--window`/`--monitor` take `WxH`; `--gui-scale` is `auto` (or `0`) or `1`–`4`;
`--force-unicode-font`, `--virtual-output` and `--game-on-this-output` feed the
matching `CalculatorInput` fields (`--game-on-this-output=false` disables it,
the default is `true`). `--layout` takes `auto`, `left-right` or `above-below`,
and a repeatable `--widget NAME` selects and orders widgets (omitted, the
built-in default set is used). The default output is a table of the effective
GUI scale, the reserved and free regions, each widget's source rect, placement
kind and destination (or `dropped`), plus the warnings. `--json` prints the
complete `CalculatorReport` instead (including warnings and free regions). Like
the GUI panel, the command composes the canonical core helpers and computes no
geometry of its own.

The Output section holds Monitor, FPS and the global on/off switch. Turning the
switch off hides the per-mode editor and writes only `enabled: false`; it never
clears or rewrites a mode setup. The built-in presets are a read-only GUI
convenience that prefill the mode fields; they add no config key. Editing a
preset makes the mode "Custom"; Save writes the full per-mode setup. The Modes
tab edits only size, sensitivity and hotkey and leaves the whole projector
state untouched, also when a mode is renamed.

`projectorLayout` sets where the widgets go relative to the middle (GUI:
projector editor, "Projector layout"):

| Value | Result |
|---|---|
| `auto` (default) | left and right when the middle is narrower than the monitor, above and below otherwise |
| `leftRight` | only left and right of the middle |
| `aboveBelow` | only above and below the middle, the full monitor width |

The middle is the game window when it is on the projector monitor. In a
virtual-output mode such as Boat Eye it is the `game` band, if that widget is
shown; without either, the whole monitor is free and is split at its centre
into left/right halves or equal above/below bands.

`auto` compares shapes, not pixels: a 350 px tall window and a 384 px Boat Eye
band are both narrower than a 1920 px monitor (`width/monitorWidth <
height/monitorHeight`), so the widgets use the left/right slots; a 1920x420
planar window is flatter, so they use the above/below slots. `standalone` from
earlier builds was the same thing and is still read as `auto`.

The game window's real position counts: Hyprland centres a mode window in the
area a bar (waybar) leaves free, so the projector reads the window position
from Hyprland instead of assuming the monitor centre.

A `fullscreen` mode always shows nothing, because the game covers the
projector. `session.start` only starts the projector window when the global
switch is not off and at least one mode can show a widget; it is never started,
stopped or moved by a mode switch.

The built-in widgets:

| Widget | Space | Source in game-window pixels | Placement |
|---|---|---|---|
| `game` | physical | the band: `min(window, projector, capture)` in both axes, centred | centred 1:1 in the projector; only on a virtual output, where the game is not on any monitor |
| `eyeZoom` | physical | a `30 x min(1300, H)` strip centred in the window | Toolscreen's EyeZoom panel in the left free region, vertically centred, with the generated ruler; in above-below it takes the top band's panel |
| `eCounter` | GUI·s | `(14s, 38s, 23s, 7s)`: the number after "E: " | right column, second slot from the top in left-right; top band, under `cCounter` at the left in above-below; `[8k, 8k]` |
| `cCounter` | GUI·s | `(14s, 29s, 47s, 7s)`: the number after "C: " | right column, top slot in left-right; top band, over `eCounter` at the left in above-below; `[8k, 8k]` (opt-in) |
| `pie` | framebuffer | `(W - 330, H - 400, 319, 169)` | right column, third slot (above the future facing slot) in left-right; bottom band, bottom right in above-below; `[k, 2k]` |
| `piePercent` | framebuffer | `(W - 92, H - 220, 11, 31)`: the whole-number part of the first percentage column in the first four legend lines | right of the `pie` slot in the same row, vertically centred; `[8k, 8k]` |
| `coords` | GUI·s | `(1s, 90s, 212s, 19s)`: the XYZ and Block lines, one pixel of padding on every side | right column, between `eCounter` and `pie` in left-right; top band, horizontally centred just above the game in above-below; `[2k, 2k]` (opt-in) |

`s` is the effective GUI scale: read `guiScale` from
`<minecraft_root>/options.txt` (`0` = auto = the window maximum
`max(1, min(⌊W/320⌋, ⌊H/240⌋))`, e.g. 4 at 1080p, 6 at 1440p, 9 at 4K; a
selected value is lowered while `W/s < 320` or `H/s < 240`), then raised to the
next even value when `forceUnicodeFont:true` is set, like
`calculateScaleFactor` in 1.16.1. At the 384 px Boat Eye width it is always
`1` unless the Unicode font is forced. The F3 text and the counters are drawn in
GUI·s space, so their rects scale with `s`; the profiler `pie`/`piePercent` and
`eyeZoom` are drawn in framebuffer/physical pixels and ignore `s`. The vanilla
pie ellipse bbox is `320×160`; the repo captures `319×169` (it clips ~1–2 px on
the right of the ellipse and includes ~9 px below it), which is a capture-margin
choice, not the vanilla bbox. The F3 lines are 9 GUI px apart from `y = 2`, so
C is line 3 (`29`), E line 4 (`38`) and XYZ line 10 (`92`; singleplayer, where
line 7 is `ServerChunkCache`). The profiler pie and its legend keep their size
and their distance to the bottom-right corner at every GUI scale. All rects were
checked on 1.16.1 screenshots at GUI scales 1-3 (Boat Eye, tall, 1920x420,
fullscreen). `coords` is 212 px wide so it stays
clear of the right F3 column ("Targeted Block" is on the XYZ line) in the
384 px Boat Eye window; very long coordinates are cut. `piePercent` is
Toolscreen's `pieLeft` percentage (`11` px wide at `W - 92`, rows 8 px apart):
Toolscreen shows only the row whose colour matches (orange `blockentities`,
green `unspecified`); the projector shows all four rows as they are and you
read the row by its colour (no colour keying). The rects are
**not** colour-keyed: panes show the raw pixels, including whatever is behind
the text and around the pie (display-only, no OCR or pixel classification).
Take `grim -o HEADLESS-<n> /tmp/headless.png` while Boat Eye is active and F3
plus the profiler pie (Shift+F3 in 1.16.1) are on; if a rect misses, set a
`src` override.

The automatic placement uses **fixed slots** per layout, so a widget always
lands in the same place regardless of which other widgets a mode selects.
In normal layouts a missing widget leaves its slot empty; the others do not
move into it. When a slot does not fit because of the game window's width or
height, all slots shrink uniformly by the same fractional factor, keeping
their order and anchors, down to a minimum readable factor of **0.5** of the
`k = 1` base slot size (half size keeps the fixed F3 text counters and the pie
readable; below that they are not). Below that floor the minimum-scale
fallback applies instead of shrinking further: it considers only the selected
automatic fixed slots (unselected empty slots no longer reserve space) and
repeatedly drops the largest selected slot by base area (ties keep the
fixed-slot table order), emitting `"<name> does not fit in mode <mode>"` for
each dropped widget, until the remaining slots fit at a factor `>= 0.5`.
Dropped slots free their space; remaining widgets keep their relative slot
order and anchors.

The base size of a slot is the widget table's zoom with `k = 1`; `k` is `2`
when the whole slot table fits 80 % of its free region/bands, e.g. on a 1440p
output. A widget's explicit `zoom`/`size` still
overrides its slot's size. The row gap and outer margin are
`round(24 * H / 1080)` projector pixels.

1. The `game` band (or, on the game's own monitor, the game window) reserves
   its rect; `projectorLayout` turns `auto` into left/right or above/below.
   `leftRight` puts the full monitor height on both sides of the middle;
   `aboveBelow` gives the top and bottom bands the same height, the smaller of
   the free space above and below the middle, adjacent to the game. Without a
   reserved middle the monitor is split at its centre into left/right halves
   or equal bands.
2. **Left-right:** `eyeZoom` takes the left free region with Toolscreen's panel
   formula (`marginX = regionW / 10`, `marginY = regionH / 8`, integer
   divisions) and stays vertically centred. The right free region holds a
   right column anchored at the bottom, horizontally centred in the region and
   left-aligned inside, with its bottom margin `gap`. Its slots run top to
   bottom: `cCounter`, `eCounter`, `coords`, the `pie` row (`pie` and
   `piePercent` to its right in the same row), and the future `facing` slot.
   On a 1920x1080 projector with Boat Eye that is the 616x810 EyeZoom panel at
   `(76, 135)` and the right column at x `1320`, with the default widgets `pie`
   at `(1320, 718, 319, 338)`, percentages at `(1663, 763, 88, 248)` and the
   E counter at `(1320, 576, 184, 56)`. With `cCounter` and `coords` enabled
   they sit at `(1320, 496, 376, 56)` and `(1320, 656, 424, 38)`.
3. **Above-below:** the top band has `cCounter` over `eCounter` at the left
   (the stack is vertically centred in the band) and `coords` horizontally
   centred on the game, just above it (`gap` from the game edge). The bottom
   band has the future `facing` slot horizontally centred on the game, just
   below it, and `pie` + `piePercent` anchored at the bottom right (`gap` from
   the right and bottom edges), with the percentages vertically centred beside
   the pie. Missing slots leave their space empty.
4. **Fallback:** when the fixed slot table is wider than 80 % of its region
   (or its bands), or too tall for them, every slot's widget (and empty-slot
   box) is scaled by the same fractional factor so the whole table still fits
   (also limited by the region minus its `gap` margins), down to the minimum
   readable factor **0.5** of the `k = 1` base slot size. At or above `0.5` the
   order, the right column's bottom anchor, EyeZoom's vertical centring and
   the above/below band edges stay fixed; the widgets just get smaller,
   emitted as `size` panes. If the factor would fall below `0.5`, the
   minimum-scale fallback considers only selected automatic fixed slots
   (unselected empty slots do not reserve space) and iteratively drops the
   largest selected slot by base area (ties in the fixed-slot table order),
   emitting `"<name> does not fit in mode <mode>"` for each dropped widget,
   until the rest fits at a factor `>= 0.5`. A dropped slot frees its space;
   remaining widgets keep their relative slot order and anchors. EyeZoom,
   `game`, explicitly anchored widgets and the unanchored custom-widget stack
   are unchanged.
5. Custom widgets and widgets with an `anchor` override bypass the fixed
   slots and are placed exactly as configured (unanchored custom widgets still
   join the generic automatic stack in the free region); they may overlap the
   fixed slots.

Each `widgets` entry accepts the same optional position/size fields, all scoped
to the mode that owns the entry:

| Field | Meaning |
|---|---|
| `name` | built-in widget name or a name from this mode's `custom` list |
| `src` | explicit `[x, y, w, h]` in game-window pixels; replaces the computed source |
| `anchor` | `center`, `topLeft`, `topRight`, `bottomLeft` or `bottomRight` of the monitor; takes the widget out of the automatic layout |
| `offset` | `[x, y]` in 1080p pixels, scaled by `monitorH / 1080` and rounded; only with `anchor` |
| `zoom` | integer `[x, y]`; without `anchor` the automatic place stays and only the size changes |
| `size` | explicit output `[w, h]` in projector pixels; takes precedence over `zoom` and allows fractional magnification, so the editor can resize in 1-px steps |
| `overlayWidth` | labelled EyeZoom columns per side, default `12` |
| `cursor` | include the compositor's pointer in this widget's capture |

A `custom` definition has a `name`, an explicit `src`, an `anchor` (kept in the
schema), an optional `offset`, `zoom`, `overlayWidth` and `cursor`. Its
effective placement comes from the matching `widgets` entry's `anchor` and
`offset`: without them the custom widget joins the automatic layout, and an
explicit anchor pins it. Unknown widget names, `zoom` or `size` values below 1
and empty `src` rects are configuration errors, reported like profile errors. `size` wins over `zoom` when both are present; the editor
writes `size` for a fine resize and clears the entry's `zoom`. In the GUI,
`overlayWidth` and `cursor` are edited in the region picker (the only custom
widget editor); `game`'s `cursor` is edited in the projector editor because the
picker does not touch `game`.

The `eyeZoom` ruler is generated for the pane's target size: one box per
magnified source column, alternating pink/light blue, labels 1..12 per side and
a white centre line. Box edges come from the same nearest-neighbour column
mapping as the image; box height is `round(50 * monitorH / 1080)`.

The core writes `$STATE_DIR/projector.json` on every mode switch; the viewer
polls it (~16 ms) and starts or stops its capture threads accordingly:

```json
{
  "visible": true,
  "capture": "HEADLESS-1",
  "captureSize": [384, 16384],
  "panes": [
    { "name": "game", "src": [0, 7652, 384, 1080], "dst": [768, 0], "scale": [1, 1], "cursor": true },
    { "name": "eyeZoom", "src": [177, 7542, 30, 1300], "dst": [76, 135], "size": [616, 810], "overlay": "eyezoom", "overlayBoxHeight": 50 },
    { "name": "pie", "src": [54, 15984, 319, 169], "dst": [1320, 718], "scale": [1, 2] },
    { "name": "piePercent", "src": [292, 16164, 11, 31], "dst": [1663, 763], "scale": [8, 8] },
    { "name": "eCounter", "src": [14, 38, 23, 7], "dst": [1320, 576], "scale": [8, 8] }
  ]
}
```

`src` in the control file is in capture-output pixels (game pixels plus the
window's offset on a monitor, unchanged on a virtual output). Each pane carries
`scale` or `size`, never both. `visible: false`, an empty `panes` list or no
`capture` means black and nothing is captured. Panes inside another pane's
`src` share one capture region; panes later in the list are drawn on top. An
unreadable control file keeps the last valid state and prints one line to
`$STATE_DIR/projector.log`. Panes that a mode switch cannot show are logged:
parts outside the capture output are clipped, panes wholly outside it are
skipped, and a pane that extends past the projector window is clipped.

Recording: with a virtual output the game is not on a physical monitor during
that mode, so an OBS **monitor capture records the projector** (a copy, about
one frame late) instead of the game. Record the game itself with
obs-vkcapture or an OBS window capture; `hyprmcsr config validate` warns when
a virtual output is used without `obs-gamecapture` in the wrapper (see
[OBS setup](./manual/013-obs-setup.md)).

### Deprecated-field semantics

- `minecraft.observeState.enabled` wins; `minecraft.observeLog.enabled` is the
  fallback. A present `observeLog` object produces a deprecation warning.
- Prism prefix priority:
  1. `minecraft.prismLauncher.prismPrefix`
  2. `minecraft.prismLauncher.flatpak` → `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`
  3. `minecraft.prismPrefix` (deprecated)
  4. `~/.local/share/PrismLauncher`
  `~` is expanded.
- Wrapper source: `prismLauncher.autoReplaceWrapperCommand.enabled` first; if
  false, `prismWrapperCommand.autoReplace`. `prismWrapperCommand` instance ids
  are used only in the deprecated path.

### MCSR Launcher backend (`launcher`, `mcsrLauncher`)

> **Beta:** MCSR Launcher is supported as a beta backend, audited against
> **0.9.0-beta**. The launcher's on-disk schema and launch flags can change
> between releases; re-check the fields after updating MCSR Launcher.

`minecraft.launcher` selects the backend. It defaults to `"prism"`, so profiles
without the key are unchanged. An unknown value falls back to PrismLauncher and
produces a validation warning.

When `launcher` is `"mcsr"`, `baseDir` and `launcher` are required and
`instanceId` is required when `autoLaunch` or `manageWrapper` is `true`.
`baseDir` is the folder that contains `launcher/`; because the MCSR Launcher
resolves its base directory from the process working directory, sessions are
started with `baseDir` as cwd.

- `hyprmcsr setup` asks for the backend and offers detection defaults. The
  detector checks the current directory, its parent and common install folders
  (`~/MCSRLauncher`, `~/Programme/MCSRLauncher`, `~/Programs/MCSRLauncher`,
  `~/Applications/MCSRLauncher`, `~/.local/share/MCSRLauncher`, `~/mcsr`). It
  only reports a candidate; the value is still confirmed. The GUI Profile tab
  has the same **Detect** action.
- Instances are read from `<baseDir>/launcher/instances/<id>/instance.json`
  (`id`/`displayName`); broken JSON is skipped.
- `launcher` is a `.jar` path (run as `java -jar …`), a start script such as
  `start-mcsrlauncher.sh`, or a full command such as
  `java -Dprism.order=sw --module-path /usr/lib/jvm/openjfx -jar …`;
  `--launch <instanceId>` is appended. A start script must forward its
  arguments (`"$@"`), otherwise it ignores `--launch`; hyprmcsr detects a
  script only as the preferred entry point when it forwards arguments.
- `manageWrapper` writes the same `hyprmcsr … instance-wrapper` string used for
  Prism into the instance's `options.wrapperCommand` and sets
  `options.useLauncherWorkarounds=false` (MCSR would otherwise read the global
  launcher option). **This is not wrapper-only:** MCSR Launcher then uses the
  instance's own `preLaunchCommand`, `postExitCommand`, `customGLFWPath`,
  `useSystemGLFW`, Feral GameMode, MangoHud, discrete GPU, Zink,
  `disableGlThreadedOpt` and environment variables instead of
  `launcher/options.json`. hyprmcsr reports a warning when global workarounds
  would be shadowed. Unknown fields are preserved, writes are atomic and
  idempotent.
- The wrapper stays in `instance.json` permanently, like the PrismLauncher
  wrapper. The previous values are kept in
  `<instance>/.hyprmcsr-wrapper.json`; `hyprmcsr wrapper restore` writes them
  back. Restore is refused while the launcher is running.
- Running detection reads the launcher's authoritative markers
  `launcher/_app.lock` (a POSIX record lock) and `launcher/_app.port`; `pgrep`
  is only a fallback. The wrapper is not rewritten while the launcher is
  actually running; the session reports a warning instead.
- The wrapper receives the MCSR environment (`INST_ID`, `INST_MC_DIR`), so the
  observer follows the launched instance. Without the wrapper, the selected
  instance's Minecraft root is written to state before launch.

### Automatic world cleanup (`worldCleanup`)

`worldCleanup` is optional and configures the retry-safe cleanup that runs once
when a session stops, after the ordinary `onDestroy` commands. It is not a
shell command: the daemon deletes directly through the same world-retention
logic as `hyprmcsr delete-old-worlds` and the `worlds.delete` RPC.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Run the cleanup on session stop |
| `regex` | string | `"^Random Speedrun "` | Rust regex matched against world directory names |
| `keep` | integer | `50` | Keep the `keep` newest matching worlds; `0` is allowed |

Only directories directly inside the instance's `saves` folder are considered.
The oldest matching worlds are deleted first. Invalid `regex` values and a
negative or too-large `keep` are typed profile validation errors.

Older profiles may still contain the managed legacy command
`$HYPRMCSR delete-old-worlds "<regex>" <keep>` in `onDestroy`. When
`worldCleanup` is absent, the daemon and GUI use that command as a read-only
fallback so the profile keeps cleaning up. The legacy command is skipped by the
ordinary `onDestroy` runner in that case, so cleanup still runs exactly once.
The GUI writes `worldCleanup` and removes the managed legacy entry on save.
When both forms are present, `worldCleanup` wins (including `enabled: false`).
Unrelated `onDestroy` commands are preserved in order.

### Defaults used by the code (matching the reference)

| Field | Default |
|---|---|
| `autoDestroyOnExit` | `true` |
| `observeState.enabled` (and `observeLog`) | `true` |
| `launcher` | `"prism"` |
| `worldCleanup.enabled` | `false` |
| `worldCleanup.regex` | `"^Random Speedrun "` |
| `worldCleanup.keep` | `50` |
| `prismLauncher.flatpak` | `false` |
| `prismLauncher.autoLaunch` | `false` |
| `mcsrLauncher.autoLaunch` | `false` |
| `mcsrLauncher.manageWrapper` | `false` |
| `modeSwitch.default.size` | none; a mode without size is an error |
| `minecraft.windowClassRegex` / `TitleRegex` | unset = accept any |

### Session monitor layout (`monitors`)

`monitors` is the only key added by the Rust rewrite. It is optional and has no
effect when absent, so existing profiles are unchanged. It implements the
behaviour of the user helper `~/.config/hypr/scripts/mcsr-monitors.sh` without
calling the script or parsing shell output.

The GUI's **Monitors** tab configures each detected monitor directly: a
*session* mode (applied when a session starts) and a *restore* mode (applied
when it ends). Both are written to `startLayout`/`restoreLayout`, with one entry
per output. There is deliberately no primary/secondary pair: with three or more
displays those roles stop making sense. `gameMonitor` is the only named role
and marks where Minecraft should run.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Apply/restore the layout with sessions |
| `gameMonitor` | string | none | Output where Minecraft should run (optional) |
| `startLayout` | object | none | Per-monitor session layout |
| `restoreLayout` | object | none | Per-monitor restore layout |

Each layout has `outputs`, keyed by Hyprland output name:
`{ "mode": "WxH@Hz", "position": "XxY", "scale": 1.0 }`. Missing mode/position/
scale fields are filled from the connected monitor; an output that is not
connected must supply at least mode and position. An empty/absent layout applies
nothing.

When `enabled` is true, `session.start` applies every output in `startLayout`
before `onStart` and before Minecraft is launched, and `session.destroy` applies
every output in `restoreLayout`. Setting all monitors means the session mode is
already in place whichever monitor is focused when the game window appears, so
it does not matter that Minecraft launches later. A missing
`startLayout`/`restoreLayout` applies nothing (the daemon reports a warning).

Old primary/secondary keys are ignored; as unknown fields they are preserved but
have no effect. The `monitors.apply` / `monitors.restore`
RPC methods remain available for debugging, but the GUI no longer exposes them
as normal actions. If a profile already runs `mcsr-monitors.sh` from
`onStart`/`onDestroy`, remove those entries when enabling the built-in layout to
avoid applying it twice.

## Repositories JSON

```json
{ "jar": { "Ninjabrain-Bot": "Ninjabrain1/Ninjabrain-Bot" } }
```

Unknown top-level fields are preserved. Key lookup is case-insensitive exact
first, then unique case-insensitive prefix. The GUI's Tools & Repos tab adds,
renames/edits and deletes `jar` entries through the daemon
(`repositories.add/update/remove`); it never rewrites unknown top-level fields.

## Atomic writes and validation

- Every write goes to `.<name>.tmp.<pid>.<counter>` in the same directory,
  is flushed, then `rename`d over the target.
- A profile is deserialized and validated before replacing the old file.
- New files inherit normal umask; the state directory is `chmod 700` best-effort
  as in the reference.
- `config set <dotted.path> <json>` edits only the addressed value and keeps
  every unknown field.

## New keys

The Rust project adds profile keys the reference does not have: the optional
`monitors` object, the optional `worldCleanup` object and the per-mode
`modeSwitch.*.projector` and `modeSwitch.*.virtualOutput` fields plus the
top-level `projector` block, all described above. These keys are documented with
defaults and absent from profiles unless the GUI or a JSON edit writes them.
Daemon metadata lives in separate runtime files listed above and is not written
into profile JSON.
