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
| M3 GUI (Tauri v2 + Svelte/TS) | beginner redesign: Dashboard, Profile, Modes, Programs, Monitors, Tools & Repos, Settings; Advanced slider; profile wizard; mode editing but switching only via hotkeys |
| M4 wizard surface, dependency check, JAR downloads, audio splitter, world cleanup | core done, GUI screens present |
| M5 packaging scripts, docs, migration, parity | done (packaging script; not run in CI) |

See [docs/FEATURE_INVENTORY.md](docs/FEATURE_INVENTORY.md),
[docs/PARITY.md](docs/PARITY.md) and [docs/RISKS.md](docs/RISKS.md).

## Architecture

```
crates/core       GUI-free library: config, paths, state engine, Hyprland IPC,
                  Prism integration, commands, observer, modes, binds, monitors,
                  JARs, audio, world cleanup, wrapper, session lifecycle
crates/daemon     per-profile JSON-RPC daemon over <stateDir>/daemon.sock
crates/cli        hyprmcsr binary; drop-in-ish commands + machine-readable JSON
apps/gui          Tauri v2 backend + Svelte/TypeScript frontend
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

GUI:

```bash
cd apps/gui
npm install
npm run build          # frontend
npx tauri build        # desktop bundle (needs WebKitGTK/GTK; see packaging)
```

The GUI has Dashboard, Profile, Modes, Programs, Monitors, Tools & Repos and
Settings. Simple mode is the default; the persisted **Advanced** switch reveals
hooks, custom binds, raw commands, paths and the full JSON editor. Modes are
added/edited (including their hotkeys) in the Modes tab, but switching is
deliberately hotkey-only. The Monitors tab wraps the optional Rust `monitors`
layout (the former `mcsr-monitors.sh` behaviour).

The GUI backend needs the `hyprmcsr` CLI in `PATH` (or `HYPRMCSR_BIN`) so it can
auto-start the daemon.

After upgrading, restart any running per-profile daemon (`hyprmcsr -h <profile>
daemon stop`); a long-lived old daemon does not gain new RPC methods. In
`tauri dev` the GUI prefers the workspace-built `target/debug|release/hyprmcsr`
over a possibly older install in `PATH`.

## Quick start

```bash
# create/configure a profile (interactive; the GUI wizard is richer)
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
- PrismLauncher native and Flatpak.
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
