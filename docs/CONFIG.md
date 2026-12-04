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
| `monitors_restore` | secondary monitor Y before a layout switch (JSON) | session |
| `viewer.pid`, `viewer.log`, `viewer.args`, `viewer.visible` | running `hyprmcsr-viewer`, its arguments and whether it shows the image | session |
| `observe_state.pid` | observer process group (legacy compatibility) | session |
| `daemon.sock`, `daemon.pid`, `daemon.lock` | daemon | daemon lifetime |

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
  "requireSudo": false,                // optional bool, default false
  "autoDestroyOnExit": true,           // optional bool, default true
  "stateDir": "",                      // optional string
  "monitors": {                        // optional session monitor layout
    "enabled": false,
    "primary": "DP-1",
    "primaryStartMode": "1920x1080@144",
    "primaryRestoreMode": "2560x1440@144",
    "primaryPosition": "2560x0",
    "scale": 1.0,
    "secondary": "HDMI-A-1",
    "alignSecondary": true,
    "restoreSecondary": true,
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
      "size": "fullscreen",            // "WxH" | "fullscreen"
      "sensitivity": "0.0",            // string OR number, optional
      "onEnter": [ Command, ... ],
      "onExit":  [ Command, ... ],
      "viewer": { ... }                // optional, see "Mode viewer"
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

Sensitivity accepts string or number and is re-emitted in the same JSON shape.
It is only passed to Hyprland when configured (not empty and not `null`).

### Mode viewer (`modeSwitch.modes.<mode>.viewer`)

Any mode (or `modeSwitch.default`) may declare a `viewer`. The viewer process is
started once, when the game window is found at launch. Its window covers its
output as a normal floating window at the bottom of the stack (leaving fullscreen
right after mapping), so other windows — Ninjabrain, notes — stay visible on top
of it; `size`/`position` can also shrink or move it. While no mode with a
`viewer` is active it draws black; entering such a
mode makes it draw the captured image, leaving it makes it black again (a
one-byte state file, `$STATE_DIR/viewer.visible`). The window is never re-mapped
or moved: Hyprland would focus the monitor of a newly mapped window and warp the
cursor, which must not happen in the middle of a run. The process is stopped
when the session is destroyed. Nothing is tied to a mode name: Boat Eye is just
a mode with `zoom: [32, 2]`.

Because the viewer keeps its monitor occupied for the whole session, `monitor`
should point at a display you only use for the viewer — or `size`/`position`
should keep the window small enough to leave room. Preloading only happens when
every `viewer` block in the profile (including `modeSwitch.default`) is
identical. A mode with different arguments starts its own viewer on the switch,
as before.

```jsonc
"viewer": {
  "monitor": "DP-2",                   // output name/index, "secondary" = not the game's monitor, "primary" = the game's
  "capture": "DP-9",                   // output to capture; default = the game window's monitor
  "zoom": [32, 2],                     // horizontal, vertical, each >= 1, default [1, 1]
  "crop": [60, 540],                   // captured pixels (visible area); overrides zoom
  "size": "960x540",                   // optional; "50%x50%" or "50%" of the monitor; default = whole monitor
  "position": [100, 200],              // optional pixel offset from the monitor's top-left corner, default [0, 0]
  "overlay": "~/mcsr/measuring_overlay.png", // optional; unset = generated ruler, "none" = off
  "fps": 144                           // optional frame cap; default is uncapped, damage-driven
}
```

`monitor: "secondary"` resolves at start time: the Monitors tab's secondary
output when it is connected, otherwise the first enabled output that is not the
capture monitor. `monitor: "primary"` resolves the same way to the Monitors
tab's primary output (where the game usually runs), falling back to the capture
monitor and then to the first enabled output.

`size` and `position` are optional and only affect the window, not the capture:
without them the viewer fills its monitor from its top-left corner. Both are
clamped, so the window always stays on the monitor.

`zoom` and `crop` describe the same thing from two sides. `zoom` is the
magnification: the captured region is `window / zoom` (Boat Eye's `[32, 2]` on a
1920x1080 viewer shows 60x540 pixels). `crop` names that region directly, so the
magnification follows from whatever size the window has — `crop: [60, 540]` keeps
the same field of view when the viewer is smaller or moved. `crop` wins when both
are set. Without either, the viewer shows the capture 1:1.

`primary` is what a one-monitor Boat Eye setup uses: the game (the narrow
tall-res window) and the viewer share the output, the viewer is placed beside
the game window with `size`/`position`. Because the viewer sits at the bottom of
the stack, anything that covers the whole monitor — a fullscreen game — hides it.

The viewer (`hyprmcsr-viewer`, installed next to `hyprmcsr`) captures the centre
of the game window's monitor with `wlr-screencopy` (no portal, no picker) and
shows that region magnified with nearest-neighbour scaling. The capture region
is `crop`, or `viewerOutput / zoom`, centred on the capture monitor: the game
window must be centred there, which `modeSwitch` does for non-fullscreen sizes,
and the capture monitor must run at scale 1. The pointer is not captured.
Because the viewer does not touch the obs-vkcapture socket, OBS can record via
vkcapture at the same time. Startup failures are logged to `$STATE_DIR/viewer.log`
and never fail the mode switch.

The generated ruler assumes the Boat Eye crop: its band is 3/10 of the window
width and its 18 blocks are labelled `9..1 | 1..9`, which is exactly 18 of the
60 captured pixels. With a different `crop`/`zoom` the block labels no longer
match pixels; use a PNG overlay for such setups.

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

`minecraft.launcher` selects the backend. It defaults to `"prism"`, so profiles
without the key are unchanged. An unknown value falls back to PrismLauncher and
produces a validation warning.

When `launcher` is `"mcsr"`, `baseDir` and `launcher` are required and
`instanceId` is required when `autoLaunch` is `true`. `baseDir` is the folder
that contains `launcher/`; because the MCSR Launcher resolves its base directory
from the process working directory, sessions are started with `baseDir` as cwd.

- Instances are read from `<baseDir>/launcher/instances/<id>/instance.json`
  (`id`/`displayName`); broken JSON is skipped.
- `launcher` is either a `.jar` path (run as `java -jar …`) or a command such
  as `java -jar MCSRLauncher.jar`; `--launch <instanceId>` is appended.
- `manageWrapper` writes the same `hyprmcsr … instance-wrapper` string used for
  Prism into the instance's `options.wrapperCommand` and sets
  `options.useLauncherWorkarounds=false` (MCSR would otherwise read the global
  launcher option). Note that this single switch also makes the instance use
  its own pre/post-launch, GPU and environment workarounds instead of the
  global ones. Unknown fields are preserved, writes are atomic and idempotent,
  and the previous values are kept in
  `<instance>/.hyprmcsr-wrapper.json` for `restore_wrapper`.
- The wrapper will not be rewritten while a matching launcher process is
  running; the session reports a warning instead.
- The wrapper receives the MCSR environment (`INST_ID`, `INST_MC_DIR`), so the
  observer follows the launched instance. Without the wrapper, the selected
  instance's Minecraft root is written to state before launch.

### Defaults used by the code (matching the reference)

| Field | Default |
|---|---|
| `requireSudo` | `false` |
| `autoDestroyOnExit` | `true` |
| `observeState.enabled` (and `observeLog`) | `true` |
| `launcher` | `"prism"` |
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

| Field | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Apply/restore the layout with sessions |
| `primary` | string | `"DP-1"` | Hyprland output switched for the session |
| `primaryStartMode` | string | `"1920x1080@144"` | Mode on session start (`WxH` or `WxH@Hz`) |
| `primaryRestoreMode` | string | `"2560x1440@144"` | Mode on destroy |
| `primaryPosition` | string | `"2560x0"` | Position of the primary output (`XxY`) |
| `scale` | number | `1.0` | Scale applied to the primary output |
| `secondary` | string | `"HDMI-A-1"` | Output aligned next to the primary |
| `alignSecondary` | bool | `true` | Move the secondary to the right of the primary |
| `restoreSecondary` | bool | `true` | Remember/restore the secondary's Y position |
| `startLayout` | object | none | Optional explicit visual layout for session start |
| `restoreLayout` | object | none | Optional explicit visual layout for destroy |

When `enabled` is true:

1. `session.start` reads `hyprctl monitors -j`, remembers the secondary's Y in
   `<stateDir>/monitors_restore` (only if no file exists yet), applies the
   primary start mode/position/scale, re-reads the monitors and places the
   secondary at `primary.x + primary width` / `primary.y` with scale `1`.
2. `session.destroy` applies the primary restore mode/position/scale and moves
   the secondary back to the remembered Y (then removes the state file).

Each explicit layout has `outputs`, keyed by Hyprland output name:
`{ "mode": "WxH@Hz", "position": "XxY", "scale": 1.0 }`. Missing mode/position/
scale fields are filled from the connected monitor; an output that is not
connected must supply at least mode and position. An empty/absent layout falls
back to the primary/secondary fields above. Explicit layouts take precedence
over `primaryStartMode`/`primaryRestoreMode` and the automatic secondary
alignment.

The same layout can be applied and restored manually from the GUI's
**Monitors** tab or with the `monitors.apply` / `monitors.restore` RPC methods.
The GUI Monitors tab exposes these explicit layouts through its JSON editor.
If a profile already runs `mcsr-monitors.sh` from `onStart`/`onDestroy`, remove
those entries when enabling the built-in layout to avoid applying it twice.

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

The Rust project adds exactly one profile key: the optional `monitors` object
described above. It is documented with defaults and is absent from existing
profiles unless the GUI writes it. Daemon metadata lives in separate runtime
files listed above and is not written into profile JSON.
