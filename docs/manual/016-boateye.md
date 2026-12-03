# Boat Eye

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

For "Boat Eye" the Minecraft window is stretched vertically and a separate
zoomed-in OBS projection shows the relevant strip. You can optionally change
the cursor speed as well.

In hyprmcsr this is a normal mode: a `size` of `384x16384`, a `sensitivity` of
`-0.9375`, a hotkey bind, and optional `onEnter`/`onExit` hooks. The doctor and a
deterministic OBS scene template are separate future tasks and are **not** part
of this page.

## Obtain the overlay

Create an overlay with an image editor, or generate one with a tool such as
[overlayGen](https://priffin.github.io/Pixel-Perfect-Tools/overlayGen.html) by
priffin.

## OBS configuration

See [OBS setup](./013-obs-setup.md) for general capture instructions. Creating
the Boat Eye scene manually:

1. Create a new scene in OBS (for example `BoatEyeScene`).
2. Add a Game Capture source for Minecraft.
3. Right-click the source → **Scale Filtering** → **Area**.
4. Increase the width by 32× so it matches the overlay scale (each overlay line
   is 32 pixels).

   Example for the tall macro window of 384 × 16384:

   - Right-click the source → **Transform → Edit Transform**
   - **Width:** 12288
   - **Height:** 10000

   `384 × 32 = 12288`. The height is reduced to 10000 so the image is
   vertically squashed, which makes pixel offsets easier to read.

5. Press **Ctrl+D** to center the window.
6. Add the overlay as an **Image Source** on top of the capture.
7. Project the scene to a separate monitor if you like. Alternatively, hover the
   magnifier projection window and use your Hyprland floating bind to float it,
   then move or resize it. This depends on your `hyprland.conf`; if `V` is a
   gameplay key, use a different bind.

The whole Minecraft window must be captured. On Linux, obs-vkcapture records the
full game window even while it is stretched vertically. See the obs-vkcapture
section in [OBS setup](./013-obs-setup.md).

> **Historical / needs updating:** the archived page describes these OBS steps
> for the Bash-era setup and names a specific floating key. The capture pattern
> is still a reasonable manual starting point, but a fixed, tested OBS scene is
> the future `#13` P5.3 task; this page does not ship scene JSON.

## Profile mode and bind

Add the mode under `modeSwitch.modes` and give it a key under
`binds.modeSwitch`:

```json
"binds": {
  "modeSwitch": {
    "boat-eye": ",J"
  }
},
"modeSwitch": {
  "modes": {
    "boat-eye": {
      "size": "384x16384",
      "sensitivity": -0.9375,
      "onEnter": [
        "~/.local/bin/obs-cli item show --scene BoatEyeScene GameCapture"
      ],
      "onExit": [
        "~/.local/bin/obs-cli item hide --scene BoatEyeScene GameCapture"
      ]
    }
  }
}
```

- When you switch to Boat Eye with the hotkey, the magnifier scene item becomes
  visible.
- When you leave the mode, it is hidden again.
- Adjust paths, scene and source names to your setup.
- Optionally add a `razer-cli` DPI change to `onEnter`/`onExit` (comment it out
  until you know your DPI values):

```json
"onEnter": [
  "~/.local/bin/razer-cli --dpi 100",
  "~/.local/bin/obs-cli item show --scene BoatEyeScene GameCapture"
],
"onExit": [
  "~/.local/bin/razer-cli --dpi 1800",
  "~/.local/bin/obs-cli item hide --scene BoatEyeScene GameCapture"
]
```

Create and edit the mode in the GUI **Modes** tab, which also captures the
hotkey. Switching is **hotkey-only**; the GUI has no mode-switch buttons. See
[Keybinds and modes](./012-keybinds-and-modes.md) and
[../JINGLE.md](../JINGLE.md).

## Mouse sensitivity for Boat Eye

A video explaining the settings:
[Boat Eye Setup Guide by Montage](https://youtu.be/l1Z2t9e6Qko?si=M0Wj0HwR8vvN87H1)

To calculate the pointer speed, use
[Pixel-Perfect-Tools/calc](https://priffin.github.io/Pixel-Perfect-Tools/calc.html).
The tool uses Windows cursor speed.

### Conversion table: Windows → Linux

The conversion is approximate. libinput sensitivity values are approximations,
so fine-tune them yourself. Boat Eye accuracy is not affected by sensitivity
changes, but matching your usual Windows cursor speed helps muscle memory.

| Windows | xinput  | libinput    |
|---------|---------|-------------|
| 1       | 0.03125 | ~ -0.96875  |
| 2       | 0.0625  | ~ -0.9375   |
| 3       | 0.125   | ~ -0.875    |
| 4       | 0.25    | ~ -0.75     |
| 5       | 0.375   | ~ -0.625    |
| 6       | 0.5     | ~ -0.5      |
| 7       | 0.625   | ~ -0.375    |
| 8       | 0.75    | ~ -0.25     |
| 9       | 0.875   | ~ -0.125    |
| 10      | 1       | 0           |
| 11      | 1.25    | ~ 0.25      |
| 12      | 1.5     | ~ 0.5       |
| 13      | 1.75    | ~ 0.75      |
| 14      | 2       | ~ 1         |

For hyprmcsr, set the libinput value directly as `sensitivity` in the mode (as
in the example above). It accepts a string or a number.

**Important:** also set mouse acceleration to `flat`.

- Permanently, in your Hyprland config:

  ```lua
  -- hyprland.lua (Hyprland 0.55+)
  hl.config({ input = { accel_profile = "flat" } })
  ```

  ```text
  # hyprland.conf (legacy, Hyprland 0.56 and older)
  input {
    accel_profile = flat
  }
  ```

- Dynamically:

  ```bash
  # Hyprland 0.55+ with a Lua config
  hyprctl eval 'hl.config({ input = { accel_profile = "flat" } })'

  # Legacy Hyprland
  hyprctl keyword input:accel_profile flat
  ```

---

Back to [OBS setup](./013-obs-setup.md).
