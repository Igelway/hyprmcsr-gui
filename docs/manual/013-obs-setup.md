# OBS setup

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

For capturing Minecraft, the archived guide uses
[obs-vkcapture](https://github.com/nowrep/obs-vkcapture). Native OBS Studio and
native PrismLauncher are recommended; the same capture works with the MCSR
Launcher backend. Flatpak adds file-access and integration limits for both OBS
and the launcher, so native packages are preferred.

hyprmcsr does not configure OBS scenes itself. It provides the wrapper hook that
starts Minecraft through `obs-gamecapture`, and you drive the rest from the
profile's session or mode hooks.

## Installation (native)

Install OBS Studio with your distribution's package manager:

```bash
# Fedora
sudo dnf install obs-studio

# Arch Linux
sudo pacman -S obs-studio

# Ubuntu/Debian
sudo apt install obs-studio
```

For obs-vkcapture, follow the installation instructions in the
[obs-vkcapture repository](https://github.com/nowrep/obs-vkcapture#installation).

## Minecraft capture

### Monitor recording (recommended)

Use monitor capture with PipeWire on the monitor where Minecraft runs. This
captures the cursor without extra wrapping and needs no obs-vkcapture setup.

### With obs-vkcapture

Set the wrapper `innerCommand` for the active launcher.

For PrismLauncher, under `minecraft.prismLauncher`:

```json
"minecraft": {
  "prismLauncher": {
    "autoReplaceWrapperCommand": {
      "enabled": true,
      "innerCommand": "obs-gamecapture"
    },
    "instanceId": "1.16.1"
  }
}
```

For MCSR Launcher, set `minecraft.mcsrLauncher.wrapperInnerCommand` to
`obs-gamecapture` and enable `minecraft.mcsrLauncher.manageWrapper`.

hyprmcsr then writes the wrapper
`hyprmcsr -h <profile> instance-wrapper obs-gamecapture` into the instance, so
Minecraft starts under obs-vkcapture. The wrapper update is skipped while the
launcher is running; close it and retry, or use `--close-prism` with
`session start`.

### Window matching

The observer and wrapper identify the Minecraft window with
`minecraft.windowClassRegex` and/or `minecraft.windowTitleRegex`. They are
optional and equivalent:

- Neither set: any window is accepted.
- One set: it must match.
- Both set: both must match.

Inspect candidates with `hyprctl clients -j`. See
[Configuration](./004-configuration.md) and [../CONFIG.md](../CONFIG.md).

### Hooks

OBS actions that should follow the session belong in the profile hooks:

- `onStart` — for example `obs --startreplaybuffer`, guarded with
  `"if": "! pgrep -x obs >/dev/null"`.
- `modeSwitch.*.onEnter` / `onExit` — for example `obs-cli` to show or hide a
  scene item when a mode is active.
- Custom binds — for example a scene-switch command.

See [Keybinds and modes](./012-keybinds-and-modes.md) and the command syntax in
[Configuration](./004-configuration.md). `obs-cli` is a user-installed tool, not
a hyprmcsr dependency.

> **Historical / needs updating:** the archived guide contains manual OBS
> capture steps and a limitation that the Minecraft monitor must sit at the
> top-left corner of the setup for the cursor to be recorded. These steps were
> written for the Bash-era workflow and have not been re-verified for the Rust
> build; treat them as historical and prefer monitor capture or a tested
> obs-vkcapture setup.

## Boat Eye

For the Boat Eye mode and its OBS projection, see
[Boat Eye](./016-boateye.md). A deterministic OBS scene template is tracked as a
separate future task (`#13` P5.3) and is **not** provided here; do not expect a
bundled scene JSON.

---

Continue with [Kanata](./014-kanata.md).
