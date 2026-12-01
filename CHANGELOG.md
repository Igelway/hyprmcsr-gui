# Changelog

## [Unreleased]

### Added
- MCSR Launcher backend (`minecraft.launcher: "mcsr"`, `minecraft.mcsrLauncher`):
  instance discovery from `<baseDir>/launcher/instances/*/instance.json`,
  autolaunch via `--launch <id>` with `baseDir` as cwd, optional wrapper
  injection into the instance options (preserving unknown fields, idempotent,
  with restore data), and a launcher picker plus MCSR fields in the GUI Profile
  tab. PrismLauncher remains the default and is unchanged.
- `justfile` recipes (`check`, `build`, `package`, `changelog`, `release`) and a
  tag-triggered GitHub Actions release workflow that publishes the packages
  with `git-cliff` release notes.

### Changed
- Releases are tag-driven (`just release X.Y.Z`); `scripts/release.sh` was
  removed in favour of the justfile and the `v*` release workflow.
- The version is now derived from the git tag at build time
  (`git describe --tags --dirty`, falling back to `CARGO_PKG_VERSION`). The
  `VERSION` file is gone; packaging reads the latest tag, and self-update
  detects the repository by `.git` only.
- Replaced the Tauri v2 + Svelte/TypeScript GUI with a native Rust GUI built on
  Iced. No WebKitGTK/GTK or Node.js toolchain is needed to build or run it.
- The GUI is now split into a compact, non-scrolling main window (profile,
  live session state, start/stop) and a separate tabbed Settings window.
- Profile switching and profile editing are locked while a session is running,
  both in the GUI and in the daemon RPC (`config.*`, `binds.*`, `monitors.set`,
  `profiles.*`).
- Added a Hyprland option to keep the hyprmcsr windows floating instead of
  tiled. Stored in `$XDG_CONFIG_HOME/hyprmcsr/gui.json`.
- Updated packaging to build and ship the Iced binary; the GUI no longer needs
  WebKitGTK/GTK dependencies.
- The dependency report only requires the selected launcher: PrismLauncher (or
  Flatpak) for Prism profiles, Java for MCSR `.jar` launchers. The other
  launcher no longer makes the check fail.

### Fixed
- Fullscreen mode centered the window in the usable area instead of anchoring
  it at the monitor's top-left corner: with a top bar (waybar) the window's
  top edge landed behind the bar and its bottom edge hung off-screen (fix
  ported from the bash reference). Fullscreen now resizes to the full monitor
  and moves to the monitor's origin so the bar simply overlays the window.
  Sized modes keep being centered, and on Hyprland Lua IPC resize + placement
  now run as a single eval, so the window no longer flickers through an
  intermediate position between two dispatches.
- Hyprland Lua IPC: floating/tiling used the invalid `float` actions
  `"set"`/`"unset"`, which Hyprland treats as a toggle. Repeated calls (for
  example when the Settings window opens) flipped the main window between
  floating and tiled. The Lua dispatchers now use `"on"`/`"off"` (idempotent),
  which also stops the wrapper monitor from un-floating an already floating
  game window.
- Opening the Settings window now waits for all open hyprmcsr windows before
  applying the floating state instead of returning after the first window.

## [0.1.0] - 2026-11-30

Initial Rust rewrite.

### Added
- Cargo workspace `crates/core`, `crates/daemon`, `crates/cli` and
  `apps/gui` (Tauri v2 + Svelte/TypeScript).
- Config compatibility: unknown fields preserved, deprecated `observeLog`,
  `prismWrapperCommand`, `minecraft.prismPrefix` accepted, atomic validated
  writes.
- State engine with Hermes `state.json`/legacy `wpstateout.txt` selection,
  inotify observation, raw-state dedupe, partial-JSON retry, wall entry,
  world-change reset, loading/in-world transitions and cursor centering.
- Hyprland legacy and Lua IPC command builders with golden tests.
- Mode switching, binds, wall lock (`HYPRMCSR_WALL_LOCK_MS`), custom binds and
  `onToggleBinds`.
- Session lifecycle: binds, wrapper auto-config, autolaunch, `onStart`,
  observer, monitor centers, destroy/onDestroy, sensitivity restore, persistent
  instance files.
- PrismLauncher native/Flatpak, `instanceIdScript`, idempotent `instance.cfg`
  editing and Prism-running protection.
- JAR downloads (case-insensitive/prefix lookup, HTTP and ZIP verification,
  lock, atomic install, old-version cleanup), audio splitter and world cleanup.
- Per-profile daemon with JSON-RPC over `<stateDir>/daemon.sock`, typed errors,
  events, CLI auto-start and machine-readable commands.
- Foreground `run` session lease: SIGKILL of the CLI destroys the session when
  `autoDestroyOnExit` is true.
- Daemon socket integration test and legacy `config.json` JAR migration.
- Template mode `planar-abuse` renamed to `wide`; the dashboard now lists the
  modes actually present in the profile instead of a hardcoded list. The daemon
  reloads the profile on RPC so external edits (advanced JSON, renaming) show up
  without a restart.
- Bind edits made while a session is running now reinstall the Hyprland binds
  immediately. `mode.apply` (CLI/automation) applies a mode exactly without the
  toggle path.
- GUI MVP restructured: dashboard, profile editor with simple fields and
  Advanced JSON toggle, program list with optional PID tracking, binds with key
  capture/conflict detection, tools/repositories tab, first-run wizard,
  settings (audio, worlds, deps) and typed daemon errors. Mode switching and
  mode editing are intentionally not in the GUI (hotkeys + Advanced JSON only).
- GUI redesign for beginners (English UI): Dashboard, Profile, Modes, Programs,
  Monitors, Tools & Repos and Settings. Advanced mode is a persisted
  switch with mode sizes/hooks, custom binds, raw commands, paths and the full
  JSON editor; simple mode has switches, inline help and a profile wizard that
  selects the new profile immediately. GUI-created profiles start without
  preset modes/sizes. No mode switching controls anywhere.
- Optional `monitors` profile key implementing the `mcsr-monitors.sh` behaviour
  in Rust (typed errors, no shell-output parsing): primary start/restore mode,
  secondary alignment, saved secondary Y, session start/destroy integration,
  `monitors.*` RPC methods and a Monitors tab with apply/restore.
- Visual monitor layout editor in the Monitors tab: scaled SVG view of the
  start/restore layouts, drag to position monitors, edit mode/scale, capture the
  current layout, save explicit `startLayout`/`restoreLayout` entries, reset to
  automatic, and apply the start layout immediately.
- Programs tab simple mode now lists run-jar/repository programs as toggle rows
  (green when enabled) and writes/removes `$HYPRMCSR run-jar <name>`; raw
  programs, conditional commands and PID handling moved to Advanced mode.
- Settings: world cleanup can be switched off in simple mode. The switch
  adds/removes the `delete-old-worlds` onDestroy command; regex/keep editing and
  immediate cleanup remain in Advanced mode.
- Tools & Repos: simple mode lists repositories only; Advanced mode adds,
  edits/renames and deletes entries through new validated, atomic
  `repositories.add/update/remove` RPC methods.
- Monitor layout editor: snapping to a 10 px grid and to other monitors' edges,
  with a persisted snap switch and temporary free movement while holding Shift.
- Monitor layout editor: mode selection now combines a dropdown of Hyprland's
  detected `availableModes` (resolution/FPS) with free-form `WxH@Hz` input.
- Replaced the Hotkeys tab with a Modes tab: add/edit/rename/delete modes with
  size, optional sensitivity and hotkey capture; delete removes the mode and its
  bind. Switching remains hotkey-only.
- Jingle v1.3.0 Resizing review; see `docs/JINGLE.md`. No sizes/presets or GUI
  mode controls were shipped.
- Packaging script for `.deb`/tar and optional AppImage, desktop entry, docs,
  migration and parity report.

### Known limitations
- Real-Hyprland end-to-end validation still pending; IPC and state transitions
  are covered by golden/integration tests.
- GUI does not yet expose arbitrary config paths outside the provided screens;
  use the advanced JSON editor for unknown fields.
