# hyprmcsr (Rust)

A Rust rewrite of the Bash `hyprmcsr` toolkit for Minecraft 1.16.1 speedrunning
on Linux + Hyprland. The GUI is a first-class part of the project; the CLI still
runs headless.

The reference implementation lives untouched at `/home/christian/hyprmcsr`.
Configuration files, state paths, profile names, bind syntax, state-machine
timing and the PrismLauncher wrapper contract are compatible.

## Status

| Area | State |
|---|---|
| M1 core config + state engine + Hyprland IPC + CLI + tests | done |
| M2 session/destroy, Prism wrapper, window discovery, audio move, sensitivity restore | done |
| M3 GUI (native Iced) | compact main window (profile, session state, start/stop) plus a separate tabbed settings window; profile editing locked while a session runs; Hyprland float option |
| M4 profile setup surface, dependency check, JAR downloads, audio splitter, world cleanup | core done, GUI tabs present |
| M5 packaging scripts, docs, migration, parity | done (packaging script; not run in CI) |

See [docs/FEATURE_INVENTORY.md](docs/FEATURE_INVENTORY.md),
[docs/PARITY.md](docs/PARITY.md) and [docs/RISKS.md](docs/RISKS.md).

## Architecture

```
crates/core       GUI-free library: config, paths, state engine, Hyprland IPC,
                  Prism integration, commands, observer, modes, binds, monitors,
                  JARs, audio, world cleanup, wrapper, session lifecycle and the
                  daemon socket client
crates/hyprmcsr   hyprmcsr binary: CLI commands + the per-profile daemon server
                  over <stateDir>/daemon.sock
crates/gui        native Iced desktop GUI (Rust): main window + settings window
```

- One daemon per profile; the daemon owns mode, binds, observer and session
  state. CLI and GUI are clients and never parse shell output.
- The observer watches the Minecraft root recursively (inotify through
  `notify`), parses before committing, dedupes on the raw state and re-arms
  automatically on atomic replacement.
- The CLI auto-starts the daemon when the socket is missing.
- No `jq`, `curl`, `realpath`, `setsid` or `inotifywait` runtime dependency.

## Build

MSRV: Rust **1.85** (edition 2021). CI/latest toolchain is newer.

```bash
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

GUI (native Iced):

```bash
cargo build -p hyprmcsr-gui
cargo build --release          # CLI, daemon and GUI together
```

The GUI is split into a compact, deliberately non-scrolling main window and a
separate **Settings** window. The main window only shows the profile, the live
session state and Start/Stop. The Settings window has Profile, Modes, Programs,
Monitors, Tools & Repos, Advanced and System tabs. The Advanced tab is always
available and holds the full profile JSON plus expert fields. Modes are edited
(including their hotkeys) but switching is deliberately hotkey-only.

While a session is running, profile switching and all profile editing are
locked in both the GUI and the daemon. Stop the session to edit.

The System tab has a **floating windows** option: when enabled, hyprmcsr asks
Hyprland (through its IPC, supporting both the legacy and Lua providers) to set
its windows floating instead of tiled. The choice is stored in
`$XDG_CONFIG_HOME/hyprmcsr/gui.json` and re-applied when a window opens.

The GUI finds the `hyprmcsr` CLI in `PATH` (or `HYPRMCSR_BIN`) so it can
auto-start the daemon. During development it prefers the workspace-built
`target/debug|release/hyprmcsr` over an older installed binary.

After upgrading, restart any running per-profile daemon (`hyprmcsr -h <profile>
daemon stop`); a long-lived old daemon does not gain new RPC methods.

## Releasing

Releases are tag-driven; the git tag is the version source. The `justfile`
wraps the flow:

```bash
just check            # fmt --check, clippy -D warnings, cargo test
just package          # ./packaging/package.sh (.deb and AppImage)
just release 0.2.0    # clean tree + checks + annotated tag v0.2.0 + push
```

Pushing a `v*` tag runs the GitHub Actions release workflow, which builds the
packages and attaches them to a GitHub release with `git-cliff` release notes.
See `docs/PACKAGING.md`.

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

## Tests

- Core unit tests: config round-trip incl. unknown/deprecated fields, profile
  names, mode math, sensitivity types, wall lock timing, world reset, loading
  transitions, Hyprland legacy/Lua golden commands, instance.cfg editing,
  JAR/repo lookup, world retention.
- 4 integration tests with fake `HOME`/XDG and fake `hyprctl`, `prismlauncher`,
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
