# hyprmcsr guide

User-facing guide for **hyprmcsr (Rust)**, the Rust rewrite of the hyprmcsr
toolkit for Minecraft speedrunning on Linux + Hyprland.

The pages in this directory are adapted from the archived
[Relacibo/hyprmcsr documentation](https://github.com/Relacibo/hyprmcsr/tree/main/docs)
(MIT). Commands, paths, flags and configuration keys have been updated for the
Rust CLI, the per-profile daemon and the native Iced GUI. Paragraphs that still
describe the older Bash-era workflow are marked **historical / needs updating**.
See [ATTRIBUTION.md](./ATTRIBUTION.md) for the source and the full license
notice.

## Ported pages

### Batch 1: core setup

- [000 - Hyprland setup](./000-hyprland-setup.md) — required compositor,
  logging in and distribution notes.
- [001 - Installation and setup](./001-install-and-setup.md) — requirements,
  installing the Rust build, first profile and PATH.
- [002 - hyprmcsr CLI](./002-cli.md) — the current commands and global flags.
- [003 - Usage](./003-usage.md) — dependencies, sessions, binds, worlds, JARs,
  audio splitting and updates.
- [004 - Configuration](./004-configuration.md) — the two configuration files,
  command syntax, environment variables and launcher settings.

### Batch 2: launchers, audio, modes, capture and tools

- [010 - PrismLauncher and Minecraft setup](./010-prismlauncher.md) — native
  and Flatpak PrismLauncher, instance selection, wrapper and the MCSR Launcher
  alternative.
- [011 - Audio splitting](./011-audio-splitting.md) — the PipeWire splitter, the
  `setup-audio-splitter` command and the daemon/GUI controls.
- [012 - Keybinds and modes](./012-keybinds-and-modes.md) — `binds.*`,
  `modeSwitch.*`, sizes, sensitivity and hotkey-only switching.
- [013 - OBS setup](./013-obs-setup.md) — capture, the obs-vkcapture wrapper,
  window matching and profile hooks.
- [014 - Kanata](./014-kanata.md) — running a user-configured Kanata through
  `onStart`/`onDestroy` and the `$STATE_DIR` PID pattern.
- [015 - JAR download and optional tools](./015-jar-download.md) —
  `repositories.json`, `run-jar`, ModCheck and helper tools.
- [016 - Boat Eye](./016-boateye.md) — the `384x16384` mode, sensitivity,
  bind and user hooks.

### Batch 3: troubleshooting, links, comparison and Flatpak

- [020 - Troubleshooting](./020-troubleshooting.md) — current status/dependency/
  config checks, window detection, audio, binds and input remapping.
- [021 - Further reading and links](./021-links.md) — the guide index,
  reference documents and external resources.
- [022 - Comparison](./022-comparison.md) — hyprmcsr next to Jingle, Resetti and
  Waywall, with the archived claims marked where they are stale or unverified.
- [030 - Flatpak](./030-flatpak.md) — PrismLauncher/OBS Flatpak limitations,
  data-directory priority and host access.

All archived guide pages (`000`-`004`, `010`-`016`, `020`-`022` and `030`) are
now ported. The source archive has no other numbered pages; nothing in this
guide links to a page that does not exist.

## Reference documentation

The guide is intentionally shorter than the reference material and links to it
instead of duplicating it:

- [../CONFIG.md](../CONFIG.md) — profile/repository schema, defaults,
  deprecated fields, state files and atomic writes.
- [../DAEMON.md](../DAEMON.md) — typed RPC protocol, daemon methods, events and
  GUI flows.
- [../MIGRATION.md](../MIGRATION.md) — switching from the Bash toolkit and
  rollback.
- [../PACKAGING.md](../PACKAGING.md) — `.deb`/AppImage build and release
  checklist.
- [../JINGLE.md](../JINGLE.md) — what was reviewed in Jingle and which resize
  and mode behaviour was adopted or not copied.
- [../../README.md](../../README.md) — project overview, build and quick start.

## GUI

The project ships a native Iced GUI (`hyprmcsr-gui`) alongside the CLI. It has
a compact main window for the profile, live session state and Start/Stop, plus a
separate Settings window with Profile, Modes, Programs, Monitors, Tools & Repos,
Advanced and System tabs. The GUI is a client of the same daemon as the CLI; it
does not replace the CLI. See [../DAEMON.md](../DAEMON.md) for the flows.

There is no embedded manual and no `man` subcommand: this guide and the
reference documents above are the documentation.
