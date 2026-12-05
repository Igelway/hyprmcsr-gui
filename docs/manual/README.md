# hyprmcsr guide

User-facing guide for the Rust build of hyprmcsr: the CLI, the per-profile
daemon and the native Iced GUI.

Source and licence: [ATTRIBUTION.md](./ATTRIBUTION.md).

## Pages

### Setup

- [000 - Hyprland setup](./000-hyprland-setup.md)
- [001 - Installation and setup](./001-install-and-setup.md)
- [002 - hyprmcsr CLI](./002-cli.md)
- [003 - Usage](./003-usage.md)
- [004 - Configuration](./004-configuration.md)

### Launchers, capture and tools

- [010 - PrismLauncher and Minecraft setup](./010-prismlauncher.md)
- [011 - Audio splitting](./011-audio-splitting.md)
- [012 - Keybinds and modes](./012-keybinds-and-modes.md)
- [013 - OBS setup](./013-obs-setup.md)
- [014 - Kanata](./014-kanata.md)
- [015 - JAR download and optional tools](./015-jar-download.md)
- [016 - Boat Eye](./016-boateye.md)
- [017 - Updating hyprmcsr](./017-updates.md)

### Troubleshooting and reference

- [020 - Troubleshooting](./020-troubleshooting.md)
- [021 - Further reading and links](./021-links.md)
- [022 - Comparison](./022-comparison.md)
- [030 - Flatpak](./030-flatpak.md)

## Reference documentation

- [../CONFIG.md](../CONFIG.md) — profile/repository schema, defaults,
  deprecated fields and state files.
- [../DAEMON.md](../DAEMON.md) — RPC protocol, daemon methods, events and GUI
  flows.
- [../MIGRATION.md](../MIGRATION.md) — switching from the Bash toolkit.
- [../PACKAGING.md](../PACKAGING.md) — packaging and release.
- [../JINGLE.md](../JINGLE.md) — what was reviewed in Jingle.
- [../../README.md](../../README.md) — project overview and quick start.

## GUI

The native Iced GUI (`hyprmcsr-gui`) is a client of the same daemon as the CLI.
It has a compact main window for the profile, live state and Start/Stop, plus a
tabbed Settings window. See [../DAEMON.md](../DAEMON.md).

There is no embedded manual and no `man` subcommand.
