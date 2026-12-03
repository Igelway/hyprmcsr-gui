# Comparison with other tools

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

> **Warning:** the archived comparison table was generated with the help of an
> AI and is partly outdated. This version keeps the warning and only states
> what this repository or the other projects' own descriptions support. Some
> cells are explicitly marked **historical / unverified**. Always check each
> project's current documentation before relying on a comparison, and do not use
> this page for critical decisions.

hyprmcsr is not the same kind of tool as the others: it automates a Linux +
Hyprland session (launcher, window modes, binds, audio, tools and state
observation). Jingle and Resetti are reset macros with broader instance
management, and Waywall is a nested Wayland compositor. The table therefore
compares capabilities, not interchangeable products.

## At a glance

| Aspect | hyprmcsr (Rust) | Jingle | Resetti | Waywall |
|---|---|---|---|---|
| Platform | Linux + Hyprland (Wayland) | Java application; the archived table says Windows only, while the current upstream README does not list Linux support | Linux (upstream README calls it a Linux-compatible reset macro) | Linux Wayland compositor, nested in an existing Wayland session |
| Window/compositor integration | Hyprland through `hyprctl`; built-in modes and monitor layouts | Own application/window features (for example borderless); the upstream README does not state supported platforms | Works with the window manager; the archived table's "i3/X11" cell is not stated in the current upstream docs (**historical / unverified**) | Provides its own nested compositor |
| Automated window management | Yes: per-mode sizes, sensitivity, monitor layouts | Yes: borderless and window features; the old Resizing script moved to Toolscreen in Jingle v2 | Yes: configuration options for resolutions and stretching | Yes, at the compositor level |
| Audio splitting | Built-in PipeWire splitter via `setup-audio-splitter` | The archived table says yes; the current upstream README does not document audio splitting (**historical / unverified**) | Manual; the docs discuss moving audio, but not a built-in splitter | Not documented in the upstream README; the archived table says manual (**unverified**) |
| Input remapping | Not built-in; run Kanata or another tool through profile hooks | Hotkey and script system; the archived "built-in remapping" claim is not verified | Hook and keybind system | Key rebinding is a documented feature |
| OBS integration | No built-in scene control; wrapper plus `obs-vkcapture` and hooks | OBS Link plugin switches "Playing"/"Walling" scenes | Not built-in; the docs discuss OBS issues only | Not documented upstream |
| Mod/tool downloads | `hyprmcsr run-jar` with `repositories.json` | Plugins and scripts; mod auto-download is not documented in the upstream README | Uses ModCheck manually; no built-in downloader documented | Not documented upstream |
| Launch backends | PrismLauncher (native or Flatpak) and MCSR Launcher (`minecraft.launcher: "mcsr"`) | Vanilla, MultiMC (and forks such as Prism) and ColorMC are detected | Tested with MultiMC and forks such as PrismLauncher; Flatpak is not supported per its setup docs | Not stated in the upstream README (**unverified**) |
| Interface | Native Iced GUI plus CLI and daemon | GUI | Terminal/configuration; no GUI documented | No GUI documented |

## Stale claims from the archived table

The archived table predates the Rust rewrite and the MCSR Launcher backend.
These entries are no longer accurate:

- **"Launcher agnostic: No (Prism required)"** — stale. hyprmcsr supports
  PrismLauncher and MCSR Launcher as first-class backends. MCSR Launcher does
  not need PrismLauncher or Flatpak. The project is still not agnostic across
  arbitrary launchers: only these two backends are supported.
- **"User-friendly GUI: No"** — stale. The Rust build ships a native Iced GUI
  (`hyprmcsr-gui`) next to the CLI, with a compact main window and a separate
  settings window. The GUI remains a client of the same daemon.
- **"Special requirements: must be set as wrapper command in PrismLauncher"** —
  incomplete. PrismLauncher uses the wrapper, but the MCSR backend can manage
  the wrapper through `minecraft.mcsrLauncher.manageWrapper`. Hyprland and
  `hyprctl` remain required.
- **Jingle, Resetti and Waywall cells** — several claims in the archived table
  are not supported by the projects' current descriptions (for example Jingle
  audio splitting and YAML profiles, Resetti's exact display-manager support,
  and Waywall's PrismLauncher requirement). They are marked unverified above
  instead of being repeated as facts.

## What the other projects describe

- [Jingle](https://github.com/DuncanRuns/Jingle) — an all-inclusive Java
  speedrunning application for a single instance, with hotkeys, scripts,
  plugins and OBS scene switching through OBS Link.
- [Resetti](https://github.com/tesselslate/resetti) — a Linux-compatible reset
  macro with flexible keybinds, hooks and several reset styles.
- [Waywall](https://github.com/tesselslate/waywall) — a Wayland compositor
  designed to be nested inside an existing Wayland session, with key rebinding
  and Ninjabrain Bot support; it is described as a successor to Resetti and is
  still under development.

## More

- [PrismLauncher and Minecraft setup](./010-prismlauncher.md) — launcher
  backends and the wrapper.
- [Audio splitting](./011-audio-splitting.md) — PipeWire splitting.
- [Keybinds and modes](./012-keybinds-and-modes.md) — modes, sensitivity and
  hotkey-only switching.
- [OBS setup](./013-obs-setup.md) — capture and hooks.
- [../JINGLE.md](../JINGLE.md) — what this project adopted from Jingle and what
  it deliberately did not copy.
