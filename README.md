# hyprmcsr (Rust)

A Rust rewrite of the Bash `hyprmcsr` toolkit for Minecraft speedrunning on
Linux + Hyprland. It is built and tested against the 1.16.1 MCSR Ranked setup,
but the Minecraft version is not hard-coded; see
[Minecraft versions](#minecraft-versions). The GUI is a first-class part of the
project; the CLI still runs headless.

Configuration files, state paths, profile names, bind syntax, state-machine
timing and the PrismLauncher wrapper contract are compatible with the Bash
reference.

## Status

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

## Architecture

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

## Build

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
separate **Settings** window. The main window only shows the profile, the live
session state and Start/Stop. The Settings window has Profile, Modes, Input,
Programs, Monitors, Tools & Repos, Advanced and System tabs. The Advanced tab is always
available and holds the full profile JSON plus expert fields. Modes and custom
binds are edited (including their hotkeys) but switching is deliberately
hotkey-only. The
Monitors tab combines a drag-and-drop layout canvas (per-monitor mode, position
and scale) with an advanced JSON view.

The GUI code is split into `app.rs` (shared state and routing),
`main_screen.rs`, `settings.rs` with one module per tab under `settings/`, and
`monitor_editor.rs` for the canvas. The RPC client lives in `crates/core`; UI
modules only hold view state.

While a session is running, profile switching and all profile editing are
locked in both the GUI and the daemon. Stop the session to edit.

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

## Releasing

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
`cliff.toml`; there are no hand-written entries. See `docs/PACKAGING.md`.

## Quick start

```bash
# create/configure a profile (interactive; the GUI profile form is richer)
hyprmcsr -h default setup

# start a session in the foreground; Ctrl+C destroys it
hyprmcsr -h default run

# headless / background
hyprmcsr -h default daemon start
hyprmcsr -h default session start
hyprmcsr -h default status --json
hyprmcsr -h default session stop
hyprmcsr -h default daemon stop
```

`-h/--profile` selects the hyprmcsr profile exactly like the Bash reference;
`--help` is the help flag. `-p PROFILE` sets `PROFILE` for command conditions.

Machine-readable commands: `status --json`, `profiles --json`,
`instances --json`, `deps --json`, `version --json`, `config validate|get|set`,
`daemon start|stop|status`, `session start|stop`, `binds list|set|remove`,
`mode get|set`, `state get|watch`.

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

- Hyprland's legacy and Lua IPC dialects are golden-tested but were not run
  against a live Hyprland session during development; they can drift between
  Hyprland releases.
- Lua bind commands are embedded in `[==[ ... ]==]` strings, matching the Bash
  reference. A command containing `]==]` would break the generated script.
- The built-in `monitors` session layout replaces the old `mcsr-monitors.sh`
  helper; do not run both for the same profile.

## Tests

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

## Migrating from the Bash version

See [docs/MIGRATION.md](docs/MIGRATION.md). In short: stop the Bash session,
run `hyprmcsr destroy`, install the Rust build, start the same profile. Do not
run both implementations against one profile at the same time. The Rust
`session start` rewrites the PrismLauncher wrapper command to the new binary
path when needed.

## License

MIT. The reference project's documentation and assets are not copied.
