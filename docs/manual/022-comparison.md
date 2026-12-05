# Comparison

A rough overview, not a feature guarantee. The other projects change; check
their documentation before relying on it.

| | hyprmcsr (Rust) | Jingle | Resetti | Waywall |
|---|---|---|---|---|
| Platform | Linux + Hyprland | Java app; platform support not stated upstream | Linux reset macro | Nested Wayland compositor |
| Launchers | PrismLauncher (native/Flatpak) and MCSR Launcher | Vanilla, MultiMC/Prism, ColorMC | Tested with MultiMC/Prism; no Flatpak | Not stated upstream |
| Window/modes | Yes: modes, sensitivity, monitor layouts | Borderless and window features | Resolution/stretching options | Compositor-level |
| Audio | PipeWire splitter via `setup-audio-splitter` | Not documented upstream | Manual; no built-in splitter | Not documented upstream |
| Input | Not built-in; run Kanata or similar via hooks | Hotkeys and scripts | Hooks and keybinds | Key rebinding |
| OBS | No scene control; wrapper and hooks | OBS Link plugin | Not built-in | Not documented |
| Interface | Native Iced GUI + CLI | GUI | Terminal/config | No GUI documented |

hyprmcsr is not a reset macro. It automates the Hyprland session: launcher,
window modes, binds, audio, helper tools and state observation. Jingle and
Resetti focus on resetting and instance handling; Waywall is a compositor.

MCSR Launcher is a supported beta backend and does not need PrismLauncher or
Flatpak. The Rust build ships a native Iced GUI next to the CLI.

Links: [Jingle](https://github.com/DuncanRuns/Jingle) ·
[Resetti](https://github.com/tesselslate/resetti) ·
[Waywall](https://github.com/tesselslate/waywall) ·
[../JINGLE.md](../JINGLE.md)
