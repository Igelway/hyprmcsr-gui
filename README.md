<p align="center">
  <img src="docs/assets/logo.png" alt="hyprmcsr logo" width="520">
</p>

# hyprmcsr

Minecraft 1.16.1 speedrunning automation for Linux + Hyprland — profiles,
window modes, audio split and tool control, with a native GUI and a headless CLI.

[![Latest release](https://img.shields.io/github/v/release/Igelway/hyprmcsr-gui?label=release&sort=semver)](https://github.com/Igelway/hyprmcsr-gui/releases/latest)
[![License: MIT](https://img.shields.io/github/license/Igelway/hyprmcsr-gui)](LICENSE)
[![Platform: Linux / Hyprland](https://img.shields.io/badge/platform-Linux%20%2F%20Hyprland-informational)](https://hyprland.org/)
[![Minecraft 1.16.1 / MCSR Ranked](https://img.shields.io/badge/Minecraft-1.16.1%20%2F%20MCSR%20Ranked-green)](docs/DOMAIN.md)

## Contents

- [What is hyprmcsr?](#what-is-hyprmcsr)
- [Installing](#installing)
- [Quick start](#quick-start)
- [Requirements](#requirements)
- [Get help](#get-help)
- [Compatibility](#compatibility)
- [Minecraft versions](#minecraft-versions)
- [Known limitations](#known-limitations)
- [For contributors](#for-contributors)
- [License](#license)

## What is hyprmcsr?

hyprmcsr is a Rust rewrite of the Bash `hyprmcsr` toolkit for Minecraft
speedrunning on Linux + Hyprland. It is built and tested against the 1.16.1
MCSR Ranked setup, but the Minecraft version is not hard-coded; see
[Minecraft versions](#minecraft-versions). The GUI is a first-class part of the
project; the CLI still runs headless. Configuration files, state paths, profile
names, bind syntax, state-machine timing and the PrismLauncher wrapper contract
are compatible with the Bash reference.

- **Profiles** — one profile per setup (PrismLauncher or the MCSR Launcher
  backend), with modes, binds, commands and monitor layouts stored together.
- **Windows and layout** — session monitor layouts, per-mode sizes, sensitivity
  handling and a drag-and-drop monitor editor.
- **Audio split** — optional PipeWire loopback devices so game and Discord
  audio land on separate OBS sources.
- **Tool start/stop** — start and stop helper tools, JARs and commands with the
  session, alongside Hermes state observation and SeedQueue wall handling.
- **GUI + headless CLI** — a native Iced desktop GUI and a CLI with a per-profile
  daemon; the CLI runs fully headless.

> **Screenshots:** none are committed yet. The GUI needs a real Hyprland session
> to capture the main window and Settings. See the PR checklist for the capture
> and replacement steps; do not add generated or mock images.

## Installing

Releases are tag-driven. Download the `.deb`, the AppImage and `SHA256SUMS` from
the [latest release](https://github.com/Igelway/hyprmcsr-gui/releases/latest).
Every artifact has a matching line in `SHA256SUMS`.

### AppImage (x86_64, any distribution)

The AppImage bundles the GUI and still needs the host's Vulkan driver.

```bash
# after downloading hyprmcsr-<version>-x86_64.AppImage from Releases
chmod +x hyprmcsr-*-x86_64.AppImage
./hyprmcsr-*-x86_64.AppImage
```

The AppImage launches the GUI. Use the `.deb` or a source build if you want the
`hyprmcsr` CLI on your shell `PATH`.

### Debian / Ubuntu (`.deb`)

The package installs `/usr/bin/hyprmcsr` (CLI and daemon) and
`/usr/bin/hyprmcsr-gui`, and declares the Hyprland, Vulkan and Wayland/X11
dependencies.

```bash
# after downloading hyprmcsr_<version>_amd64.deb from Releases
sudo apt install ./hyprmcsr_*_amd64.deb
hyprmcsr-gui
```

### From source

Rust **1.85** or newer is required (edition 2024). `cargo build --release`
builds the CLI, the daemon, the GUI and `hyprmcsr-viewer`.

```bash
git clone https://github.com/Igelway/hyprmcsr-gui.git
cd hyprmcsr-gui
cargo build --release
mkdir -p ~/.local/bin
install -m755 target/release/hyprmcsr \
  target/release/hyprmcsr-gui \
  target/release/hyprmcsr-viewer ~/.local/bin/
```

Make sure `~/.local/bin` is on your `PATH`:

```bash
export PATH="$PATH:$HOME/.local/bin"
```

To build a `.deb` (and an AppImage when `appimagetool` is installed), run
`just package` or `./packaging/package.sh`. The artifacts land in
`packaging/dist/`.

## Quick start

With the GUI:

```bash
hyprmcsr-gui
```

Create or select a profile, then press **Start**. The GUI is a client of the
same per-profile daemon as the CLI.

With the CLI:

```bash
# create/configure a profile (interactive; the GUI profile form is richer)
hyprmcsr -h default setup

# start a session in the foreground; Ctrl+C destroys it
hyprmcsr -h default run
```

Headless / background:

```bash
hyprmcsr -h default daemon start
hyprmcsr -h default session start
hyprmcsr -h default status --json
hyprmcsr -h default session stop
hyprmcsr -h default daemon stop
```

`-h/--profile` selects the hyprmcsr profile exactly like the Bash reference;
`--help` is the help flag. `-p PROFILE` sets `PROFILE` for command conditions.

<details>
<summary>CLI reference</summary>

Machine-readable commands: `status --json`, `profiles --json`,
`instances --json`, `deps --json`, `version --json`, `config validate|get|set`,
`daemon start|stop|status`, `session start|stop`, `binds list|set|remove`,
`mode get|set`, `state get|watch`.

See the [CLI guide](docs/manual/002-cli.md) and the
[usage guide](docs/manual/003-usage.md) for the full command set.

</details>

## Requirements

- **Required:** Linux with Hyprland and `hyprctl` (its IPC). This is the only
  hard runtime dependency of the Rust build.
- **Launcher (one of):** PrismLauncher (native or Flatpak, native recommended)
  or the MCSR Launcher beta backend.
- **Optional:** `java` for JAR tools and a `.jar`-based MCSR Launcher, `pactl`
  for audio splitting and sink detection, `git` for self-updating a source
  checkout.
- **Source builds only:** Rust 1.85+, `cargo` and the usual build tools.
  `just` is optional. Packaging a `.deb` needs `dpkg-deb`; an AppImage needs
  `appimagetool`.

Run `hyprmcsr check-dependencies` (text) or `hyprmcsr deps --json` to check the
current system. The GUI shows the same report in the System tab.

Flatpak PrismLauncher needs host access to the state directory and the
`hyprmcsr` binary (for example through FlatSeal); see
[Flatpak](docs/manual/030-flatpak.md).

## Get help

- **User guide:** [docs/manual/README.md](docs/manual/README.md) — Hyprland
  setup, installation, CLI, usage, configuration, launchers, OBS and Kanata.
- **Reference documentation:** [docs/README.md](docs/README.md) — config
  contract, daemon RPC, domain model, glossary and compliance.
- **Troubleshooting / FAQ:** [docs/manual/020-troubleshooting.md](docs/manual/020-troubleshooting.md).
- **Issue tracker:** <https://github.com/Igelway/hyprmcsr-gui/issues>.

## Compatibility

- Config: `$XDG_CONFIG_HOME/hyprmcsr/<profile>.profile.json` and
  `repositories.json`, unknown fields preserved, deprecated keys accepted.
- State: `stateDir` or `$XDG_RUNTIME_DIR/hyprmcsr/profile/<profile>` (fallback
  `/tmp/hyprmcsr-$UID/profile/<profile>`), same file names.
- Hyprland: legacy `hyprctl keyword`/dispatchers and Lua IPC
  (`configProvider: lua`) both supported and golden-tested.
- PrismLauncher native and Flatpak, plus the MCSR Launcher (instance discovery,
  `--launch <id>` autolaunch and optional wrapper injection) via
  `minecraft.launcher: "mcsr"`.
- Writes are atomic and validated before replacement.

## Minecraft versions

The session, observer and Hyprland integration are not tied to a Minecraft
version. The instance is selected by the profile
(`minecraft.prismLauncher.instanceId` or `minecraft.mcsrLauncher.instanceId`),
and the state engine follows whichever instance the launcher starts.

- **1.16.1 / MCSR Ranked is the primary target.** The Bash reference, Hermes and
  the bundled JAR repositories (Ninjabrain-Bot, NinjaLink, PaceMan/Map-Check,
  modcheck) are 1.16.1-focused, which is why the project describes itself as a
  1.16.1 speedrunning toolkit.
- **The state source, not the game version, is what matters.** The observer
  watches `hermes/state.json` when it exists or a `hermes-*.jar` (excluding
  `hermes-core*`) is installed, and otherwise the legacy `wpstateout.txt`. Any
  version that emits one of these files in the same format works unchanged.
- **Window matching is regex-based** (`minecraft.windowClassRegex` /
  `minecraft.windowTitleRegex`), so it does not assume `Minecraft 1.16.1`.
- **JAR downloads** prefer a release asset whose name contains `universal` or
  `1.16.1`, then fall back to the first `.jar`. For another Minecraft version,
  point the repository at a matching release.

Versions other than 1.16.1 are not part of the test matrix. If one breaks,
report it with the instance layout and the state file (`hermes/state.json` or
`wpstateout.txt`) it produces.

## Known limitations

- Lua bind commands are embedded in `[==[ ... ]==]` strings, matching the Bash
  reference. A command containing `]==]` would break the generated script.

## For contributors

<details>
<summary>Project status</summary>

- Core: profile config, state engine, Hyprland IPC, session lifecycle,
  PrismLauncher and MCSR Launcher backends, JAR tools, audio splitter and world
  cleanup.
- CLI and per-profile daemon share a typed RPC protocol (`core::protocol`); the
  daemon owns session, mode and bind state.
- GUI: native Iced app with a compact main window and a separate tabbed
  settings window, including a drag-and-drop monitor layout editor.
- Packaging: `.deb` and AppImage build via `just package`; releases are
  tag-driven.

See the [ported user guide](docs/manual/README.md) for setup, CLI, usage and
configuration, and [docs/](docs/README.md) for the daemon, migration, packaging
and Jingle notes.

Contributing with an AI agent? Start with [AGENTS.md](AGENTS.md); it points to
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (canonical helpers, no duplicated
formulas).

</details>

<details>
<summary>Architecture</summary>

```
crates/core       GUI-free library: domain logic (config, paths, state engine,
                  Hyprland IPC, Prism/MCSR integration, commands, observer,
                  modes, binds, monitors, JARs, audio, world cleanup, wrapper,
                  session lifecycle), the typed RPC protocol and the socket client
crates/hyprmcsr   hyprmcsr binary: CLI commands plus the per-profile daemon
                  transport server over <stateDir>/daemon.sock
crates/gui        native Iced desktop GUI (Rust): shared app state and routing,
                  per-screen components and settings tabs
```

- One daemon per profile; the daemon owns mode, binds, observer and session
  state. CLI and GUI are clients and never parse shell output; RPC requests are
  typed in `core::protocol` while the wire format stays JSON.
- The observer watches the Minecraft root recursively (inotify through
  `notify`), parses before committing, dedupes on the raw state and re-arms
  automatically on atomic replacement.
- The CLI auto-starts the daemon when the socket is missing.
- No `jq`, `curl`, `realpath`, `setsid` or `inotifywait` runtime dependency.

</details>

<details>
<summary>Build</summary>

MSRV: Rust **1.85** (edition 2024). CI/latest toolchain is newer.

```bash
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

GUI (native Iced):

```bash
cargo build -p hyprmcsr-gui
cargo build --release          # CLI, daemon, GUI and viewer together
```

`hyprmcsr-viewer` (the boat-eye viewer used by `modeSwitch.modes.<mode>.viewer`)
is built from the same workspace. It is installed next to `hyprmcsr` (the core
prefers the binary beside the running executable, then `PATH`), so the `.deb`
and AppImage ship it.

The GUI is split into a compact, deliberately non-scrolling main window and a
separate **Settings** window. The main window has two states of the same window:

- **Stopped / setup**: profile chips on the left, bundled update and gear icon
  buttons on the right (hover: "Check for updates", "Settings"), one Start
  button, and quick-launch tiles. There is no large title/subtitle.
- **Running**: the same window becomes a small floating window on its current
  monitor, with the profile colour stripe, status dot and profile name, Stop,
  and the quick-launch bar. The expand control shows the full window
  again; there profile selection, Check for updates and Settings are visible but
  locked, with the hint "Stop the session to change settings". Settings,
  update checks and profile switching are rejected in the message handlers too,
  and the daemon keeps enforcing the same lock.

The quick-launch card and bar always put Minecraft first with its bundled icon
(restarting it when a crash closes the window); other run-jar tools are small
tiles with deterministic, unique two-letter codes derived from their repository
names (for example `Ninjabrain-Bot` → `NB`, `NinjaLink` → `NL`, `modcheck` →
`MO`; collisions take the next letter of the name). Clicking a tile launches it
and hovering shows the full name and repo. The full stopped/expanded window
(width 900, fitted heights about 400/350) always shows the complete quick-launch
card with all tiles. The **compact running window** (height 66) has three
persisted bar states that also select its fitted width (adjusted to the profile
name): **Expanded** (all tiles), **Collapsed** (default; Minecraft plus a `+N`
counter that reveals the tiles) and **Hidden** (only the Minecraft tile). A new
session starts with the bar collapsed; when opened to Expanded in the compact
window it folds back to Collapsed 5 seconds after the pointer leaves the
quick-launch bar (hovering keeps it open). Hidden has no inline restore
control; choose another state in Settings → System (or stop the session first).
Only one Start/Stop action is offered at a time. The full window cannot be
resized smaller than its layout (900×400 stopped, 900×350 running-expanded).
Layout changes keep the main window's top-left corner fixed: the compact bar
grows and shrinks from the right, and switching to/from the full running window
grows or shrinks down and right.

The Settings window has Profile, Modes, Input, Programs, Monitors, Tools &
Repos, Advanced and System tabs. The Advanced tab is always available and holds
the full profile JSON plus expert fields. Modes and custom binds are edited
(including their hotkeys) but switching is deliberately hotkey-only. The
Monitors tab combines a drag-and-drop layout canvas (per-monitor mode, position
and scale) with an advanced JSON view.

The GUI code is split into `app.rs` (shared state and routing),
`main_screen.rs`, `quick_launch.rs` (quick-launch code derivation and bar
state), `icons.rs` (bundled PNG icons embedded in the binary, avoiding
font-dependent glyphs), `settings.rs` with one module per tab under `settings/`,
and `monitor_editor.rs` for the canvas. The RPC client lives in `crates/core`;
UI modules only hold view state.

While a session is running, profile switching and all profile editing are
locked in both the GUI and the daemon. Stop the session to edit. The main
window's compact/expanded choice and the compact quick-launch bar state live in
`$XDG_CONFIG_HOME/hyprmcsr/gui.json` (`compact_main_window`, default `true`;
`quick_launch_bar`, default `"collapsed"`) and can also be changed in the System
tab's **Main window** card. The compact running window floats on its current
monitor through the existing Hyprland IPC helpers (no new monitor role), uses a
fixed non-resizable size fitted to the bar state and profile name, and restores
the configured `float_window` behaviour when the session stops. On Hyprland
(Lua IPC) the compact running window gets a runtime rule disabling Hyprland's
own border and shadow so the app's rounded frame stays clean even with square
compositor rounding; stopped/expanded and secondary windows keep the
compositor frame.

The System tab has a **floating windows** option: when enabled, hyprmcsr asks
Hyprland (through its IPC, supporting both the legacy and Lua providers) to set
its windows floating instead of tiled. The choice is stored in
`$XDG_CONFIG_HOME/hyprmcsr/gui.json` and re-applied when a window opens.

The GUI finds the `hyprmcsr` CLI in `PATH` (or `HYPRMCSR_BIN`) so it can
auto-start the daemon. During development it prefers the workspace-built
`target/debug|release/hyprmcsr` over an older installed binary.

A daemon notices when its executable was replaced and restarts itself as soon
as no session is running; a manual stop (`hyprmcsr -h <profile> daemon stop`)
is only needed to end the daemon itself.

</details>

<details>
<summary>Releasing</summary>

Releases are tag-driven; the git tag is the only version source. `Cargo.toml`
keeps the stable placeholder `0.0.0`, and `just release` never edits it;
binaries embed `git describe --tags --dirty`. The `justfile` wraps the flow:

```bash
just check            # fmt --check, clippy -D warnings, cargo test
just package          # ./packaging/package.sh (.deb and AppImage)
just changelog 0.3.0  # regenerate CHANGELOG.md for the upcoming tag
just release 0.3.0    # clean tree + current changelog + checks + tag
```

`just release` refuses a dirty worktree and an existing tag, runs `just check`,
regenerates `CHANGELOG.md` for the release tag and aborts if that changed, so
the generated changelog is committed with the tag. It then creates the
annotated tag and pushes it. Pushing a `v*` tag runs the GitHub Actions release
workflow, which builds the packages, writes `SHA256SUMS`, and attaches both to
a GitHub release. `hyprmcsr update --check` compares the installed version with
the latest release, and `hyprmcsr update` applies it according to the detected
install kind (git checkout, AppImage, `.deb` or package manager).
`CHANGELOG.md` and the release notes are both generated by `git-cliff` from
`cliff.toml`; there are no hand-written entries. See
[docs/PACKAGING.md](docs/PACKAGING.md).

</details>

<details>
<summary>Tests</summary>

- Core unit tests: config round-trip incl. unknown/deprecated fields, profile
  names, mode math, sensitivity types, wall lock timing, world reset, loading
  transitions, Hyprland legacy/Lua golden commands, instance.cfg editing,
  JAR/repo lookup, world retention.
- Integration tests with fake `HOME`/XDG and fake `hyprctl`, `prismlauncher`,
  `pactl`, `wpctl`, `java`, driving `hermes/state.json` and `wpstateout.txt`.

Run from the package directory, not the repo root:

```bash
cd crates/core && cargo test
```

(Or `cargo test --workspace` from the project root, which works because this is
its own workspace.)

</details>

<details>
<summary>Migrating from the Bash version</summary>

See [docs/MIGRATION.md](docs/MIGRATION.md). In short: stop the Bash session,
run `hyprmcsr destroy`, install the Rust build, start the same profile. Do not
run both implementations against one profile at the same time. The Rust
`session start` rewrites the PrismLauncher wrapper command to the new binary
path when needed.

</details>

## License

MIT. The reference project's documentation and assets are not copied.
