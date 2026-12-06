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
replaced.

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
    // The GUI writes per-monitor session/restore modes to startLayout and
    // restoreLayout (below). The legacy primary/secondary fields are still
    // read for older profiles; explicit layouts take precedence.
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
scale 1.0, the monitor scale set to 1 for the session, or
`viewer.source: "virtual"` (below), which moves the game to a scale-1 headless
output. `fullscreen` is unaffected: it fills the monitor and scales with it.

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

A mode can also use the virtual output *without* a viewer window:
`modeSwitch.modes.<mode>.virtualOutput: true` moves the game to the headless
output exactly like `viewer.source: "virtual"`, but starts no viewer. That is
what a projector-only Boat Eye setup uses (see below).

Because the viewer keeps its monitor occupied for the whole session, `monitor`
should point at a display you only use for the viewer — or `size`/`position`
should keep the window small enough to leave room. Preloading only happens when
every `viewer` block in the profile (including `modeSwitch.default`) is
identical. A mode with different arguments starts its own viewer on the switch,
as before.

```jsonc
"viewer": {
  "monitor": "DP-2",                   // output name/index, "secondary" = not the game's monitor, "primary" = the game's
  "capture": "DP-9",                   // output to capture; default = the game window's monitor ("virtual": ignored)
  "source": "monitor",                 // "monitor" (default) or "virtual", see below
  "virtualRefresh": 144,               // optional refresh rate of the virtual output; default = the viewer monitor's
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

#### Virtual output (`source: "virtual"`)

A Boat Eye window is 384x16384, but a monitor only ever shows a 1080-row band of
it. A monitor capture therefore cannot see the F3 HUD above or below that band
(e.g. the E counter at the top or the profiler pie at the bottom), and capturing
the window itself stops at the monitor height. `source: "virtual"` avoids both:
the core creates a headless output exactly the size of the mode (`size` must be
real pixels, not `fullscreen`), moves the game window onto it and captures that
output instead of a monitor. The capture then contains the whole window, and
`wlr-screencopy` reads any region of it at full rate.

- One output is reused for all virtual modes; a mode with a different size
  reconfigures it. It is placed to the right of every enabled output, with a gap
  so the pointer cannot walk onto it. Scale is always 1, so a mode size is
  reached exactly, including on scaled monitors (Boat Eye no longer needs a
  scale-1.0 monitor).
- The game window is moved to the output when the mode is entered and back to
  the last physical monitor when it is left. The output is removed when the
  session ends and stale ones are cleaned up when the daemon starts.
- `capture` is ignored (the virtual output is the source); `virtualRefresh`
  overrides the refresh rate, which otherwise comes from the viewer's monitor
  (a mode with `virtualOutput` and no viewer uses the game's physical monitor).
- A top bar on the new output (waybar) is drawn above the game window's top
  edge, where the E counter sits. Configure bars with `layer: bottom` or exclude
  the headless output.

The generated ruler assumes the Boat Eye crop: its band is 3/10 of the window
width and its 18 blocks are labelled `9..1 | 1..9`, which is exactly 18 of the
60 captured pixels. With a different `crop`/`zoom` the block labels no longer
match pixels; use a PNG overlay for such setups.

### Projector (`projector`)

A projector is one fullscreen `hyprmcsr-viewer` window on the bottom of the
window stack that draws **panes** of the game window: each pane copies a
rectangle of the game window, 1:1 or magnified, to a place in the projector
window. It is started once per session, when the game window appears; entering
or leaving a mode only rewrites a control file, so the window is never
re-mapped, never steals focus and never warps the cursor.

```jsonc
"projector": {
  "monitor": "primary",              // name, index, "primary" (default) or "secondary"; never a headless output
  "fps": 144,                        // optional frame cap, default uncapped (damage-driven)
  "layouts": {
    "boat-eye": [
      { "name": "game", "src": "band", "dst": "center", "cursor": true },
      { "name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "ruler" }
    ]
  }
}
```

A mode selects a layout with `modeSwitch.modes.<mode>.projector: "<layout>"`;
`modeSwitch.default.projector` is the fallback, like `viewer`. A mode without a
layout shows black. The projector is only started when at least one mode (or the
default) names a layout — a `projector` block alone starts nothing — and it is
never started, stopped or moved by a mode switch.

`monitor: "primary"` resolves to the Monitors tab's primary output when it is
connected, otherwise the game window's physical monitor (for a virtual mode the
monitor the game came from), otherwise the first enabled output. `secondary`
works like `viewer.monitor`. Headless outputs are never used.

A pane is:

| Field | Meaning |
|---|---|
| `src` | `[x, y, w, h]` in **game window pixels** (top-left of the window = `0,0`), or `"band"` |
| `dst` | `[x, y]` in projector window pixels, or `"center"` (centred in the window) |
| `scale` | two integers >= 1; the pane is drawn `src size * scale` pixels big (default `[1, 1]`) |
| `cursor` | include the compositor's pointer in this pane's capture (default `false`) |
| `overlay` | unset/`"none"`, `"ruler"` (the generated measuring ruler, stretched over the pane) or a PNG path |

`"band"` is `min(window, projector, capture)` in both axes, vertically centred
on the window: the part of the window a monitor of the projector's height would
show. For the Boat Eye window (384x16384) on a 1080-row monitor that is
`[0, 7652, 384, 1080]`; the E counter at the top and the profiler pie at the
bottom are reachable with explicit `src` rectangles (they need
`viewer.source: "virtual"` or `virtualOutput`, because a monitor capture cannot
see them).

The core writes `$STATE_DIR/projector.json` on every mode switch; the viewer
polls it (~16 ms) and starts or stops its capture threads accordingly:

```json
{
  "visible": true,
  "capture": "HEADLESS-1",
  "captureSize": [384, 16384],
  "panes": [
    { "name": "game", "src": [0, 7652, 384, 1080], "dst": [768, 0], "scale": [1, 1], "cursor": true },
    { "name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "ruler" }
  ]
}
```

`src` is then in capture-output pixels (game pixels plus the window's offset on
a monitor, unchanged on a virtual output). `visible: false`, an empty `panes`
list or no `capture` means black and nothing is captured. Panes inside another
pane's `src` share one capture region; panes later in the list are drawn on top.
An unreadable control file keeps the last valid state and prints one line to
`$STATE_DIR/projector.log`. Panes that a mode switch cannot show are logged:
parts outside the capture output are clipped, panes wholly outside it are
skipped, and a pane that extends past the projector window is clipped.

With `monitor: "primary"` the Boat Eye layout above shows the game band 1:1 in
the middle of a 1920x1080 projector (x 768..1152) and the 60x540 window centre
magnified 12x2 with the ruler at x 48..768.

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
per output. The legacy `primary`/`secondary` fields below are still read so
older profiles keep working; explicit layouts take precedence.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Apply/restore the layout with sessions |
| `primary` | string | `"DP-1"` | Legacy: output switched for the session |
| `primaryStartMode` | string | `"1920x1080@144"` | Legacy: mode on session start (`WxH` or `WxH@Hz`) |
| `primaryRestoreMode` | string | `"2560x1440@144"` | Legacy: mode on destroy |
| `primaryPosition` | string | `"2560x0"` | Legacy: position of the primary output (`XxY`) |
| `scale` | number | `1.0` | Legacy: scale applied to the primary output |
| `secondary` | string | `"HDMI-A-1"` | Legacy: output aligned next to the primary |
| `alignSecondary` | bool | `true` | Legacy: move the secondary to the right of the primary |
| `restoreSecondary` | bool | `true` | Legacy: remember/restore the secondary's Y position |
| `startLayout` | object | none | Per-monitor session layout |
| `restoreLayout` | object | none | Per-monitor restore layout |

Each layout has `outputs`, keyed by Hyprland output name:
`{ "mode": "WxH@Hz", "position": "XxY", "scale": 1.0 }`. Missing mode/position/
scale fields are filled from the connected monitor; an output that is not
connected must supply at least mode and position. An empty/absent layout falls
back to the legacy primary/secondary fields above.

When `enabled` is true, `session.start` applies every output in `startLayout`
before `onStart` and before Minecraft is launched, and `session.destroy` applies
every output in `restoreLayout`. Setting all monitors means the session mode is
already in place whichever monitor is focused when the game window appears, so
it does not matter that Minecraft launches later. If `startLayout`/`restoreLayout`
are absent, the legacy flow applies the primary mode/position/scale, remembers
the secondary's Y in `<stateDir>/monitors_restore`, and aligns the secondary
next to the primary; destroy restores both.

The GUI never edits the legacy fields and preserves them (and any unknown keys)
when it saves the per-monitor layouts. The `monitors.apply` / `monitors.restore`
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

The Rust project adds two profile keys: the optional `monitors` object and the
optional `worldCleanup` object described above. Both are documented with
defaults and are absent from existing profiles unless the GUI writes them.
Daemon metadata lives in separate runtime files listed above and is not written
into profile JSON.
