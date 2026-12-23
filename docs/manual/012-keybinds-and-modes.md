# Keybinds and modes

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

hyprmcsr sets up the important keybinds for a speedrun session:

- **Mode switching:** change window size and sensitivity with a single
  keypress.
- **Custom binds:** define your own keybinds for scripts, OBS actions and so on.
- **Toggle binds:** quickly enable or disable the custom binds.

All binds live in the profile under `binds`; modes live under `modeSwitch`. The
full field list is in [../CONFIG.md](../CONFIG.md). Mode switching mirrors the
behaviour described in [../JINGLE.md](../JINGLE.md).

## Binds

```json
"binds": {
  "toggleBinds": ",HOME",
  "modeSwitch": {
    "normal": ",N",
    "tall": ",H",
    "boat-eye": ",J"
  },
  "custom": {
    ",F1": "notify-send \"Hello from hyprmcsr\"",
    ",F2": [
      "notify-send \"First command\"",
      "notify-send \"Second command\""
    ]
  }
}
```

- **`toggleBinds`**: key that enables or disables all custom binds.
- **`modeSwitch`** (inside `binds`): keys that switch between window modes. The
  key and the mode name must match a mode in `modeSwitch.modes`.
- **`custom`**: your own binds. The key is a Hyprland bind spec (for example
  `",F1"`); the value is either one command or a list of commands that run in
  parallel.

Bind syntax is the same as in Hyprland: optional space-separated modifiers
(`SHIFT`, `CAPS`, `CTRL`/`CONTROL`, `ALT`, `MOD1`–`MOD5`, `SUPER`/`WIN`/`LOGO`/
`META`), a comma, then an XKB key name (`h`, `Q`, `F1`–`F35`, `Return`, `HOME`,
`space`, `XF86…`), a mouse key (`mouse:272`, `mouse_left`, `mouse:wheel_up`) or
a keycode (`code:10`). Examples: `",h"`, `",F9"`, `"SUPER,Return"`,
`"SUPER SHIFT, Q"`, `",HOME"`. Empty specs, multiple commas, whitespace or
newlines in the key part and unknown modifiers or keys are rejected by profile
validation, the RPC and the GUI forms. See the
[Hyprland Wiki on binds](https://wiki.hyprland.org/Configuring/Binds/) and
[../CONFIG.md](../CONFIG.md#bind-specs-binds) for the full rules.

### Toggle-bind hooks

`onToggleBinds` runs whenever binds are toggled. The variable `BINDS_ENABLED`
is `1` or `0`:

```json
"onToggleBinds": [
  "notify-send \"Binds toggled: $BINDS_ENABLED\""
]
```

## Modes

```json
"modeSwitch": {
  "default": {
    "size": "fullscreen",
    "sensitivity": "0.0",
    "onEnter": [
      "notify-send \"Entering $NEXT_MODE\""
    ],
    "onExit": [
      "notify-send \"Leaving $PREVIOUS_MODE\""
    ]
  },
  "modes": {
    "normal": {},
    "tall": {
      "size": "350x750",
      "onEnter": [
        "notify-send \"Tall mode active\""
      ]
    },
    "boat-eye": {
      "size": "384x16384",
      "sensitivity": -0.9375
    }
  }
}
```

- **`size`** is either a resolution `WIDTHxHEIGHT` (for example `350x750`) or
  `"fullscreen"`. A mode with no size uses `modeSwitch.default.size`; if that
  is also missing, the switch is an error.
- **`sensitivity`** accepts a string or a number and is only sent to Hyprland
  when configured. It is applied on mode entry and restored on `normal`;
  `destroy` restores the pre-session value.
- **`onEnter` / `onExit`** run when entering or leaving a mode. They can be set
  per mode and fall back as a whole array to `modeSwitch.default`.
- Values in `modeSwitch.default` are used for every mode unless the mode
  overrides them.
- The **`normal`** mode is always available. Pressing the bind of the active
  mode again switches to `normal`.
- A new world always resets the mode to `normal`, so a reset returns to the
  default layout.
- Entering the SeedQueue wall disables binds and locks mode switching for about
  a second, so the muscle-memory press after a reset is ignored. After that,
  switching works again while binds are enabled.

Hooks receive the session environment, including `WINDOW_ADDRESS`,
`PREVIOUS_MODE` and `NEXT_MODE`. See [Configuration](./004-configuration.md)
for the full environment.

## Switching from the CLI

```bash
hyprmcsr mode get
hyprmcsr mode set tall
hyprmcsr mode set boat-eye --force
hyprmcsr mode apply tall --json
```

- **`mode set`** uses the same toggle semantics as the hotkey: setting the
  active mode again switches to `normal`. A blocked switch (for example during
  the wall lock) is reported, not raised as an error.
- **`mode apply`** applies a mode exactly, without the toggle. It is intended
  for testing and automation.
- **`--force`** (or `HYPRMCSR_FORCE_MODE=1`) bypasses the keypress and
  wall-lock guard. It does **not** bypass the monitor-scale size check, which
  rejects a size above the physical-pixel limit or with a non-integer logical
  size at the monitor scale. Choose a valid size for that scale instead.

## GUI

The **Modes** tab lists, adds, edits and deletes modes together with their
hotkeys. It also edits the binds-toggle key and the custom binds: the
custom-bind form takes a Hyprland key and one command per line (one line is
stored as a string, several as the array form). Invalid hotkeys are rejected
inline; the form keeps its values and the profile stays unchanged. A mode
hotkey is optional: leaving it empty saves the mode without a bind and the
list shows `no hotkey`. Switching itself is deliberately **hotkey-only**: the
GUI edits modes and binds but has no mode-switch buttons. This matches
[../JINGLE.md](../JINGLE.md).

While a session is running, bind and mode edits are reinstalled immediately by
the daemon; profile editing in the GUI stays locked until the session stops.

> **Historical / needs updating:** the archived guide links to the Bash
> `toggle_mode.sh` script and shows `modeSwitch` as a top-level block with the
> legacy shape. The Rust build uses the same `binds`/`modeSwitch` keys but the
> behaviour is implemented in the daemon; there is no `toggle_mode.sh`.

---

Continue with [OBS setup](./013-obs-setup.md).
