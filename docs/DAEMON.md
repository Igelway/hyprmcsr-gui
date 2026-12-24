# Daemon RPC and GUI flows

## Transport

- One daemon per profile.
- Unix domain socket: `<stateDir>/daemon.sock` (mode 0600).
- The daemon matches typed `core::protocol::Request` values (serde-tagged by
  `method`, with `params`) and encodes typed responses; the domain logic lives
  in `core`. There is no string-request dispatch and no ad-hoc `Value` handling
  on request paths.
- Newline-delimited JSON-RPC 2.0: one JSON object per line, one response per
  request. Requests may carry `"id": string|number`; notifications have no id.
- Server notifications use `"method": "event.<name>"` and `"params": {...}`.
- The CLI auto-starts the daemon when the socket is absent. Concurrent starts
  are serialized with `<stateDir>/daemon.lock` (fs2 advisory lock).
- The daemon is the only writer of mode/binds/session state. CLI/GUI never
  parse shell output and never touch state files directly.

The daemon is long-lived and watches the executable it was started from
(`$APPIMAGE`, otherwise the executable path resolved once at startup). Once a
replacement has been stable for two seconds it emits `event.daemon` with
`{"state": "restarting"}` and `exec`s the new binary in place: same pid, same
arguments, same environment. A running session keeps the old binary; the daemon
restarts as soon as the session is `Stopped` and no lease is held. A manual
`hyprmcsr -h <profile> daemon stop` after an upgrade is therefore no longer
needed (it still ends the daemon itself). The GUI compares the daemon's
`version`/`commit` with its own build and shows a dismissible banner when they
differ.
When the GUI runs from a Cargo target directory it prefers the workspace-built
CLI (`target/debug|release/hyprmcsr`) over an older `PATH` install;
`HYPRMCSR_BIN` still overrides both.

## Methods

Profile context is implicit: each daemon serves exactly one profile (chosen when
it is started). Config-level methods still accept `profile` for read-only
inspection of other profiles.

| Method | Params | Result |
|---|---|---|
| `version` | `{}` | `{version, commit, protocol}` |
| `daemon.status` | `{}` | `{pid, profile, socket, startedMs, uptimeMs, observing, session, lease, protocol}` |
| `daemon.stop` | `{}` | `{stopping: true}` |
| `status` | `{}` | `{profile, session, liveState, mode, availableModes, bindsEnabled, kanata, window, minecraftRoot, instanceId, minecraftLaunchable, observer, wallLockMs}` (`window.exists` is checked from the stored Hyprland address and is `false` after a crash; `kanata` is `{configured, enabled, applied}` from the lightweight managed-config/toggle/profile-pair check, without parsing setup or probing the executable) |
| `profiles.list` | `{}` | `{profiles: [{name, path, isCurrent, valid}]}` |
| `profiles.get` | `{name}` | `{name, config, warnings}` |
| `profiles.create` | `{name, base?}` | `{name, path}` |
| `profiles.duplicate` | `{from, to}` | `{name, path}` |
| `profiles.delete` | `{name}` | `{deleted: true}` |
| `profiles.default` | `{name}` | `{default: name}` (app-local metadata) |
| `config.validate` | `{name?}` | `{valid, warnings, errors}` (an unknown/invalid `name` is reported as `{valid: false}`, not an RPC error) |
| `config.validateValue` | `{value}` | `{valid, warnings, errors}` (validates an editor value without writing) |
| `config.get` | `{name?, path?}` | `{value}` (`path` is dotted/JSON pointer) |
| `config.set` | `{name?, path, value}` | `{value, refresh?}` |
| `config.replace` | `{name?, value}` | `{value, refresh?}` (whole validated profile) |
| `instances.list` | `{}` | `{launcher, base, prefix, flatpak, instances: [{id, name, path, minecraftRoot, hasHermes}]}` (`launcher` is `prism`/`mcsr`; `prefix`/`flatpak` stay for Prism compatibility) |
| `deps.check` | `{}` | `{required, optional, ok}` |
| `session.start` | `{startTools?: bool, closePrism?: bool}` | `{session, warnings, bindsApplied, bindsErrors, wrapperUpdated, autolaunch, observeState, monitorsApplied, kanataConfigHash?}` (also re-reads the managed Kanata config from disk so the loaded setup/hash follow external edits) |
| `session.lease` | `{}` (connection is held open) | `{leased, owner, session}` |
| `session.stop` | `{}` | `{session, warnings, bindsRemoved, monitorsRestored}` |
| `session.status` | `{}` | `{session}` |
| `minecraft.launch` | `{}` | `{instanceId, warnings}` (relaunches only Minecraft for a running session; fails when no session is running, the launcher profile is unusable or Minecraft is already running; no binds/monitors/`onStart`/observer changes) |
| `binds.list` | `{}` | `{toggleBinds, modeSwitch, custom}` |
| `binds.set` | `{kind: "toggle"|"mode"|"custom", key, value?}` | `{binds}` |
| `binds.remove` | `{kind, key?}` | `{binds}` |
| `binds.toggle` | `{enabled?}` | `{enabled, changed}` |
| `binds.custom` | `{key}` | `{ran, key}` |
| `wrapper.configure` | `{closeIfRunning?}` | `{updated}` |
| `mode.get` | `{}` | `{mode, available}` |
| `mode.set` | `{mode, force?: false}` | `{previous, mode, changed, blocked}` |
| `mode.apply` | `{mode}` | `{applied, previous, mode, changed}` (exact, no toggle) |
| `state.get` | `{}` | `{liveState, raw, source}` |
| `state.watch` | `{}` | `{subscribed: true}` → `event.state` |
| `observer.start` / `observer.stop` | `{}` | `{observing}` |
| `programs.preview` | `{name?, command, rememberPid?}` | `{name, onStart, onDestroy}` (Kanata PID pattern, no write) |
| `kanata.status` | `{}` | `{available, enabled, configPath, defaultExportPath, managed, applied, config?, configHash?, setup, warnings, installHint, permissionHint, executable?, executableSource, customExecutable?, version?, permissions, legacyConfig?}` (`configHash` is the SHA-256 of the currently on-disk shared config; raw managed configs return `setup.raw`) |
| `kanata.validate` | `{setup: {toggleKey, remaps, raw?}}` | `{available, valid, output, installHint}` (runs `kanata --check`; a visual `setup` renders default + remap layers, `raw` is checked unchanged) |
| `kanata.apply` | `{setup, configHash?}` | `{configPath, onStart, onDestroy, backupPath?, configHash}` (when `configHash` is supplied, re-reads the shared file and aborts with `-32014`/`Conflict` if its hash differs; omitting it keeps the legacy unchecked behavior. Empty `configHash` means "no shared file existed when loaded". After the check it validates, backs up the previous managed config, writes `$CONFIG_ROOT/kanata/hyprmcsr.kbd`, manages the PID pair and sets the global toggle on) |
| `kanata.disable` | `{}` | `{removed, configRemoved, stopped}` (removes managed commands, stops the tracked process and deletes the marked shared config; legacy per-profile files are kept) |
| `kanata.export` | `{path, setup}` | `{path}` (empty path uses `$CONFIG_ROOT/kanata/hyprmcsr-export.kbd`; refuses to overwrite an existing file) |
| `kanata.setEnabled` | `{enabled}` | `{enabled, removed, stopped}` (global toggle; enabling restores the managed pair from the existing shared config, disabling pauses: removes the pair and stops the process but keeps the config) |
| `kanata.setExecutable` | `{path}` | `{executable?, source, version?}` (empty path clears the custom executable) |
| `kanata.stop` | `{}` | `true`/`false` (stops only the process tracked by the managed PID file) |
| `kanata.import` | `{path}` | `{path, config, setup?, raw, warnings}` (never writes; `raw` is true when the visual editor cannot reproduce the file exactly) |
| `monitors.get` | `{}` | `{config, defaults, enabled, monitors, layouts, saved, error}` (each monitor includes `availableModes`) |
| `monitors.set` | `{config}` | `{config}` (whole validated `monitors` object or `null`; semantic errors are `-32602`/`invalid_params`) |
| `monitors.apply` | `{}` | `{enabled, applied, warnings}` (session-start layout, debugging/RPC) |
| `monitors.restore` | `{}` | `{enabled, applied, warnings}` (restore layout, debugging/RPC) |
| `repositories.add` | `{name, repository}` | `{repositories}` (validated, atomic write) |
| `repositories.update` | `{name, newName?, repository}` | `{repositories}` (rename/update, validates) |
| `repositories.remove` | `{name}` | `{repositories}` |
| `jars.list` | `{}` | `{repositories, installed}` |
| `jars.run` | `{name, args?}` | `{pid, jar}` |
| `audio.status` / `audio.enable` / `audio.disable` | `{target?}` | `{enabled, target, sinks}` |
| `worlds.delete` | `{regex, keep}` | `{deleted: [names]}` |
| `log.tail` | `{file, lines?}` | `{lines}` |
| `events.subscribe` | `{}` | `{subscribed: true}` (subscribes to all events; `state.watch` also enables the state stream) |

## Events

| Event | Payload |
|---|---|
| `event.state` | `{source, world, screen, pause, legacy, wallLockActive, actions, rawHash, modifiedMs}` |
| `event.mode` | `{previous, mode, forced}` |
| `event.binds` | `{enabled, reason}` |
| `event.session` | `{state: "stopped"|"starting"|"running"|"stopping"}` |
| `event.daemon` | `{state: "restarting"}` (the executable was replaced and the session is idle) |
| `event.log` | `{source, line}` |
| `event.error` | `{kind, message, details}` |

The observer never emits an `event.mode` for a forced reset unless the mode
actually changes (toggle math no-op is preserved).

Changing `binds.*` or `modeSwitch.*` through `binds.set`/`binds.remove`/
`config.set`/`config.replace` refreshes the installed Hyprland binds while a
session is running (old keys are unbound first). `config.set`/`config.replace`
also rewrite the active mode's projector control file so saved projector
settings and backgrounds apply without a manual mode switch. `mode.apply` applies a mode
exactly without the “same key again → normal” toggle and is used by
`hyprmcsr mode apply` (testing/automation).

`session.lease` keeps the requesting connection as the foreground-run lease.
When it closes (including client SIGKILL), the daemon destroys the session if
the profile has `autoDestroyOnExit: true`; with the flag false the session is
left running. `session.stop` clears the lease first so normal shutdown does not
run cleanup twice.

## Errors

JSON-RPC 2.0 error object plus typed `data`:

```json
{
  "code": -32000,
  "message": "Minecraft window not found",
  "data": { "kind": "WindowNotFound", "details": {...} }
}
```

Standard codes: `-32700` parse, `-32600` invalid request, `-32601` method not
found, `-32602` invalid params, `-32603` internal. Standard errors carry a
short `data.kind` (`parse_error`, `invalid_request`, `method_not_found`,
`invalid_params`, `internal_error`). Parameter validation errors such as an
unknown `binds.set` kind, a missing bind value or a semantically invalid
`monitors.set` config use `-32602` with `data.kind: "invalid_params"`.
`config.replace` still validates the whole profile and reports failures as
`-32002`/`Config`; `config.validate`/`config.validateValue` report problems as
`{valid: false, errors}` instead of an RPC error. Domain codes:

| code | kind | meaning |
|---|---|---|
| -32001 | `InvalidProfileName` | path-unsafe profile name |
| -32002 | `Config`, `ProfileNotFound`, `MissingHome` | read/parse/validation failure or missing profile/home |
| -32003 | `WindowNotFound` | no valid Hyprland client |
| -32004 | `Hyprctl` | IPC failure |
| -32005 | `Mode` | unknown/invalid mode or size |
| -32006 | `PrismRunning` | wrapper update needs Prism closed |
| -32007 | `Dependency` | missing tool |
| -32008 | `Jar` | download/verify/run failure |
| -32009 | `Audio` | PipeWire/pactl failure |
| -32010 | `WorldCleanup` | invalid regex/keep |
| -32011 | `Session` | lifecycle conflict |
| -32012 | `Daemon`, `Command`, `Io` | transport/startup, command or I/O failure |
| -32013 | `Monitor` | invalid monitor layout / Hyprland monitor failure |
| -32014 | `Conflict` | Kanata config changed on disk since it was loaded; reload before saving |

No `unwrap`/`expect` on request paths; every fallible path returns `Error`.

## GUI flows (Iced native)

The GUI is a native Rust binary (`crates/gui`, Iced) and calls the daemon
through the typed socket client in `crates/core/src/client.rs`. It is split into
`app.rs` (shared state and routing), `main_screen.rs`, `settings.rs` with one
module per tab under `settings/`, and `monitor_editor.rs` for the canvas; screens
hold only view state and never parse shell output. It is split into two windows:

- **Main window** — compact, deliberately not scrollable, with a stopped setup
  state and a running state of the same window: profile chips, Start/Stop (one
  state-reflecting action), bundled update/settings icon buttons (disabled and
  tooltip-locked during a run), and a quick-launch card/bar (Minecraft first
  with its icon, other tools as auto-coded two-letter tiles). The full
  stopped/expanded window always shows the complete quick-launch card; the
  compact running bar has persisted expanded/collapsed/hidden states in
  `gui.json` that also select its fixed fitted width. During a run the compact
  floating form (height 66, fitted width by bar state and profile name) shows
  the profile colour stripe, status dot/name, a small keyboard icon directly
  beside the profile name, Stop, the compact quick-launch bar (hidden keeps only
  the Minecraft tile; restore it in Settings → System), and an expand control.
  The keyboard icon has no chip or label: a neutral dim keyboard with tooltip
  `Binds on` while binds are active, and an amber slashed keyboard with tooltip
  `Binds off` otherwise. When Kanata is actually active (configured, enabled and
  applied), a fine accent line appears under the icon and the tooltip gains a
  `Kanata on` line; Kanata is hidden completely when not configured, disabled or
  not applied, and no layer name is shown. Both update with the normal
  two-second status refresh (they do not require opening Settings → Input) and
  stay visually separate from the green run dot. An active notice temporarily
  replaces the quick-launch bar with a single-line notice row; opening Settings,
  checking updates and switching profiles are rejected while running, and the
  expanded running view shows those controls disabled with the mockup's locked
  tooltips.
- **Settings window** — a separate OS window with tabs: Profile, Modes, Input,
  Programs, Monitors, Tools & Repos, Advanced and System. The window scrolls
  except while an expanded raw JSON editor fills it; the main window does not.

The **Advanced** tab is always available and holds the full profile JSON; there
is no separate simple/advanced switch. There are no mode-switch buttons:
switching is hotkey-only.

While a session is running, profile switching and all profile editing are
locked in the GUI. The daemon enforces the same rule: `config.set`,
`config.replace`, `binds.set`, `binds.remove`, `monitors.set` and the
`profiles.*` mutations return an error until the session is stopped.

1. **Main window**
   - `status` + `state.get` every two seconds; one Start/Stop action maps to
     `session.start`/`session.stop` depending on the session state. The first
     quick-launch tile maps to `minecraft.launch` (and is enabled only while a
     session is running, Minecraft is not detected and the profile has launcher
     configuration); the other tiles map to `jars.run`.
   - Shows state, world, screen, mode, binds and observer; notices appear as
     compact toast cards instead of full-width banners. Profile editing stays
     locked while `session.status == "running"`.
   - Watches its own executable on disk (`binary_watch`) on every two-second
     tick. When a rebuild or update replaced it, a dismissible sticky
     **hyprmcsr was updated on disk** toast asks to restart the window; it stays
     visible across profile switches. The daemon restarts itself, so no daemon
     version is compared.
2. **Profile tab**
   - Profile list with select, create (name field), duplicate, set default and
     delete. Delete asks for confirmation.
   - Launcher choice (PrismLauncher / MCSR Launcher) with the existing
     PrismLauncher fields unchanged. For MCSR it shows base folder, launcher
     JAR/command, instance picker, auto-launch and wrapper switches, plus
     “Save & load instances” (writes `config.replace`, then reloads
     `instances.list`). Save writes `config.replace`; reload re-reads
     `profiles.get`.
3. **Modes tab**
   - List/add/edit/delete the profile's modes with name, size, optional
     sensitivity and a Hyprland hotkey. Mode entries and binds are written
     through `config.replace` (`modeSwitch.modes`, `binds.modeSwitch`).
   - The custom-bind editor also writes through `config.replace`
     (`binds.custom`): a Hyprland key plus one command per line, stored as a
     string for one command and as an array for several. Deleting asks for
     confirmation.
   - The binds-toggle hotkey uses `binds.set` / `binds.remove`.
4. **Input tab**
   - One global **Use Kanata** toggle plus a shared config, a default layer, a
     remap layer and an editable toggle key. `kanata.status` loads the setup,
     detection, version, permission checks and `configHash`;
     `kanata.setEnabled` pauses (removes the managed pair, keeps the config)
     while `kanata.disable` removes permanently; `kanata.setExecutable` stores
     an optional custom path; `kanata.validate` runs `kanata --check` (visual
     or raw) and shows the exact output inline; `kanata.apply` sends the
     editor's baseline `configHash`, refuses with a visible conflict banner and
     **Reload from disk** action when the file changed externally (file and
     `.bak` untouched until the check passes), then validates, backs up the
     previous managed config, writes the shared file and adds only its managed
     `onStart`/`onDestroy` pair to the current profile; `kanata.stop` ends only
     the tracked process; `kanata.import` loads a file without writing;
     `kanata.export` writes a copy without overwriting. A successful
     `session.start` refreshes the Input tab baseline/hash from disk; a dirty
     draft is kept and shows the conflict instead of being overwritten.
5. **Programs tab**
   - run-jar rows come from `jars.list` plus configured `run-jar` commands;
     toggling writes/removes `$HYPRMCSR run-jar <name>` in `onStart`.
   - The raw program editor calls `programs.preview` and appends its `onStart`
     and optional `onDestroy` entries. Removing a raw entry also removes its
     generated PID onDestroy command.
6. **Monitors tab**
   - `monitors.get/set`: enable/disable and the detected monitor list.
   - Each detected monitor has a **Session mode** and a **Restore mode** picker,
     written to `startLayout`/`restoreLayout` as one entry per output. The
     session applies all entries at start, so the mode is correct whichever
     monitor Minecraft opens on.
   - Advanced options hold a drag-and-drop canvas for positions and scale
     (session/restore), with snap-to-grid, “use current positions” and
     reset-to-automatic actions. Changes stay in the editor until Save. A raw
     JSON view exposes the full `monitors` object.
   - `monitors.apply`/`monitors.restore` remain RPC-only debugging helpers; the
     tab does not expose them as normal actions.
7. **Tools & Repos tab**
   - `jars.list` shows repository names/GitHub links and installed JARs. Open
     launches `xdg-open` (http(s) only) from the GUI.
   - Add, edit/rename and delete repositories through
     `repositories.add/update/remove`; writes stay validated and atomic.
8. **Advanced tab**
   - Deprecated-field warnings plus the full profile JSON editor with
     Validate (`config.validateValue`), Save (`config.replace`) and Reload.
9. **System tab**
   - Audio splitter (`audio.*`), world cleanup, dependency check, version and
     daemon log tail. Automatic cleanup is stored as the profile's structured
     `worldCleanup` object; the tab also runs a confirmed immediate
     `worlds.delete`. Saving removes the managed legacy
     `$HYPRMCSR delete-old-worlds "<regex>" <keep>` entry from `onDestroy`.
   - Hyprland option **floating windows**: stored in
     `$XDG_CONFIG_HOME/hyprmcsr/gui.json`. When a window opens (and when the
     option is toggled) the GUI finds its windows by pid and calls the core
     `Hyprland::set_floating`/`set_tiled` helpers, so it works with both the
     legacy and Lua IPC providers.

Session start/destroy applies the `monitors` layout before `onStart` and
restores it after `onDestroy` when `monitors.enabled` is true. When at least
one mode can show a projector widget or background, `session.start` also starts
`hyprmcsr-viewer` as its last step, without waiting for the game window (a
failed start leaves no viewer behind); mode changes only rewrite its control
file and `session.stop` stops it. On destroy, automatic world cleanup runs once
after the ordinary `onDestroy` commands when the profile's
`worldCleanup.enabled` is true (or a managed legacy
command is the fallback); an unresolvable Minecraft root is a warning, not a
failed stop. The immediate `worlds.delete` RPC is unchanged and remains explicit
(`regex`, `keep`, optional `minecraftRoot`). Failures are reported as session
warnings, not fatal errors.

Command hooks (`onStart`, `onDestroy`, `onToggleBinds`, mode `onEnter`/`onExit`
and `minecraft.onStart`) are login-shell commands. The daemon resolves the
login environment once, lazily, on the first hook (`bash -lc 'env -0'`) and
reuses it for later `bash -c` hooks. Profile edits therefore take effect only
after the daemon restarts. If the capture fails, the daemon falls back to
`bash -lc` per hook for the rest of its lifetime. See
[CONFIG.md](CONFIG.md#login-shell-environment-for-commands).
