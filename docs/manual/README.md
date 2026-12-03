# hyprmcsr guide

User-facing guide for **hyprmcsr (Rust)**, the Rust rewrite of the hyprmcsr
toolkit for Minecraft speedrunning on Linux + Hyprland.

The pages in this batch are adapted from the archived
[Relacibo/hyprmcsr documentation](https://github.com/Relacibo/hyprmcsr/tree/main/docs)
(MIT). Commands, paths, flags and configuration keys have been updated for the
Rust CLI, the per-profile daemon and the native Iced GUI. Paragraphs that still
describe the older Bash-era workflow are marked **historical / needs updating**.
See [ATTRIBUTION.md](./ATTRIBUTION.md) for the source and the full license
notice.

## Ported pages

- [000 - Hyprland setup](./000-hyprland-setup.md) — required compositor,
  logging in and distribution notes.
- [001 - Installation and setup](./001-install-and-setup.md) — requirements,
  installing the Rust build, first profile and PATH.
- [002 - hyprmcsr CLI](./002-cli.md) — the current commands and global flags.
- [003 - Usage](./003-usage.md) — dependencies, sessions, binds, worlds, JARs,
  audio splitting and updates.
- [004 - Configuration](./004-configuration.md) — the two configuration files,
  command syntax, environment variables and launcher settings.

Later batches will add the remaining archived guide pages (PrismLauncher,
audio splitting, keybinds and modes, OBS, Kanata, JAR tools, boat-eye,
troubleshooting, links, comparison and Flatpak). Those pages do not exist in
this repository yet.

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
- [../../README.md](../../README.md) — project overview, build and quick start.

## GUI

The project ships a native Iced GUI (`hyprmcsr-gui`) alongside the CLI. It has
a compact main window for the profile, live session state and Start/Stop, plus a
separate Settings window with Profile, Modes, Programs, Monitors, Tools & Repos,
Advanced and System tabs. The GUI is a client of the same daemon as the CLI; it
does not replace the CLI. See [../DAEMON.md](../DAEMON.md) for the flows.

There is no embedded manual and no `man` subcommand: this guide and the
reference documents above are the documentation.
