# Further reading and links

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

This page collects the project's own guide and reference documents first, then
the external resources the archived guide recommended. External projects are
not maintained by hyprmcsr; their content and URLs can change.

## This guide

- [Guide index](./README.md) — all ported pages.
- [Hyprland setup](./000-hyprland-setup.md) — the required compositor and
  distribution notes.
- [Installation and setup](./001-install-and-setup.md) — requirements,
  installation, first profile and PATH.
- [hyprmcsr CLI](./002-cli.md) — current commands and global flags.
- [Usage](./003-usage.md) — dependencies, sessions, binds, JARs and audio.
- [Configuration](./004-configuration.md) — the two configuration files,
  command syntax and launcher settings.
- [PrismLauncher and Minecraft setup](./010-prismlauncher.md) — PrismLauncher
  native/Flatpak and the MCSR Launcher alternative.
- [Audio splitting](./011-audio-splitting.md) — the PipeWire splitter.
- [Keybinds and modes](./012-keybinds-and-modes.md) — binds, modes and
  sensitivity.
- [OBS setup](./013-obs-setup.md) — capture and the obs-vkcapture wrapper.
- [Kanata](./014-kanata.md) — running a user-configured input remapper.
- [JAR download and optional tools](./015-jar-download.md) —
  `repositories.json`, `run-jar`, ModCheck and helper tools.
- [Boat Eye](./016-boateye.md) — the stretched mode and its OBS projection.
- [Troubleshooting](./020-troubleshooting.md) — first checks and common
  problems.
- [Comparison](./022-comparison.md) — hyprmcsr next to Jingle, Resetti and
  Waywall.
- [Flatpak](./030-flatpak.md) — PrismLauncher/OBS Flatpak limitations.

## Reference documents

- [../CONFIG.md](../CONFIG.md) — profile/repository schema, defaults,
  deprecated fields and state files.
- [../DAEMON.md](../DAEMON.md) — RPC protocol, daemon methods, events and GUI
  flows.
- [../MIGRATION.md](../MIGRATION.md) — switching from the Bash toolkit and
  rollback.
- [../PACKAGING.md](../PACKAGING.md) — `.deb`/AppImage build and release
  checklist.
- [../JINGLE.md](../JINGLE.md) — what was reviewed in Jingle and which resize
  and mode behaviour was adopted or deliberately not copied.
- [../../README.md](../../README.md) — project overview, build and quick start.

## Linux MCSR and Hyprland

- [linux-mcsr documentation](https://its-saanvi.github.io/linux-mcsr/) — a
  general Linux Minecraft speedrunning guide. hyprmcsr handles several of its
  steps itself, so read it as background and prefer the pages above for the
  current commands.
- [Hyprland Wiki](https://wiki.hyprland.org/) — installation, configuration,
  binds, monitors and IPC.
- [PipeWire](https://pipewire.org/) — the audio server behind the splitter.

## Launchers

- [PrismLauncher](https://prismlauncher.org/) — one supported launcher backend.
- **MCSR Launcher** — the other supported backend
  (`minecraft.launcher: "mcsr"`). See
  [PrismLauncher and Minecraft setup](./010-prismlauncher.md) for the fields.

## Capture, audio and tools

- [OBS Studio](https://obsproject.com/) — capture and streaming.
- [obs-vkcapture](https://github.com/nowrep/obs-vkcapture) — Vulkan/OpenGL
  capture used by the `obs-gamecapture` wrapper.
- [obs-cli](https://github.com/pschmitt/obs-cli) — command-line OBS control for
  profile hooks and binds.
- [Kanata](https://github.com/jtroo/kanata) — keyboard remapping; hyprmcsr runs
  it as a user-configured program.

## Minecraft speedrunning tools

- [Ninjabrain-Bot](https://github.com/Ninjabrain1/Ninjabrain-Bot) — stronghold
  calculator.
- [NinjaLink](https://github.com/DuncanRuns/NinjaLink) — Ninjabrain-Bot
  integration for remote/coop play.
- [modcheck](https://github.com/tildejustin/modcheck) — mod and tool downloads
  for an instance.
- [PaceMan-Tracker](https://github.com/PaceMan-MCSR/PaceMan-Tracker) — pace
  tracking for PaceMan.

## Videos

- [Osh's MCSR setup guide](https://youtu.be/OEpZlv6cQsI?si=Pv2prKsP1xYSzXIc) —
  launcher, Java and JVM settings.
- [Montage's Boat Eye guide](https://youtu.be/l1Z2t9e6Qko?si=M0Wj0HwR8vvN87H1) —
  Boat Eye settings and sensitivity.

## Upstream documentation

The archived source of this guide is the
[Relacibo/hyprmcsr documentation](https://github.com/Relacibo/hyprmcsr/tree/main/docs).
The ported pages are adapted for the Rust CLI, daemon and GUI. See
[ATTRIBUTION.md](./ATTRIBUTION.md) for the MIT licence.
