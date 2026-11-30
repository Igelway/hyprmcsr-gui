# Daemon JSON-RPC and GUI flows

## Transport

- One daemon per profile.
- Unix domain socket: `<stateDir>/daemon.sock` (mode 0600).
- Newline-delimited JSON-RPC 2.0: one JSON object per line, one response per
  request. Requests may carry `"id": string|number`; notifications have no id.
- Server notifications use `"method": "event.<name>"` and `"params": {...}`.
- The CLI auto-starts the daemon when the socket is absent. Concurrent starts
  are serialized with `<stateDir>/daemon.lock` (fs2 advisory lock).
- The daemon is the only writer of mode/binds/session state. CLI/GUI never
  parse shell output and never touch state files directly.

The daemon is long-lived. After upgrading `hyprmcsr`, stop the old daemon for
each profile (`hyprmcsr -h <profile> daemon stop`) so a daemon with the current
RPC methods is started; otherwise new calls fail with `-32601 unknown method`.
In `tauri dev` the GUI prefers the workspace-built CLI
(`target/debug|release/hyprmcsr`) over an older `PATH` install; `HYPRMCSR_BIN`
still overrides both.

## Methods

Profile context is implicit: each daemon serves exactly one profile (chosen when
it is started). Config-level methods still accept `profile` for read-only
inspection of other profiles.

| Method | Params | Result |
|---|---|---|
| `version` | `{}` | `{version, commit, protocol}` |
| `daemon.status` | `{}` | `{pid, profile, socket, startedAt, observing, session}` |
| `daemon.stop` | `{}` | `{stopping: true}` |
| `status` | `{}` | `{profile, session, liveState, mode, availableModes, bindsEnabled, window, minecraftRoot, instanceId, observer, wallLockMs}` |
| `profiles.list` | `{}` | `{profiles: [{name, path, isCurrent, valid}]}` |
| `profiles.get` | `{name}` | `{name, config, warnings}` |
| `profiles.create` | `{name, base?}` | `{name, path}` |
| `profiles.duplicate` | `{from, to}` | `{name, path}` |
| `profiles.delete` | `{name}` | `{deleted: true}` |
| `profiles.default` | `{name}` | `{default: name}` (app-local metadata) |
| `config.validate` | `{name?}` | `{valid, warnings, errors}` |
| `config.validateValue` | `{value}` | `{valid, warnings, errors}` (validates an editor value without writing) |
| `config.get` | `{name?, path?}` | `{value}` (`path` is dotted/JSON pointer) |
| `config.set` | `{name?, path, value}` | `{value}` |
| `config.replace` | `{name?, value}` | `{value}` (whole validated profile) |
| `instances.list` | `{}` | `{prefix, flatpak, instances: [{id, path, mcRoot, hasHermes}]}` |
| `deps.check` | `{}` | `{required, optional, ok}` |
| `session.start` | `{startTools?: bool, closePrism?: bool}` | `{session, warnings, bindsApplied, wrapperUpdated, autolaunch, monitorsApplied}` |
| `session.lease` | `{}` (connection is held open) | `{leased, owner, session}` |
| `session.stop` | `{}` | `{session, warnings, monitorsRestored}` |
| `session.status` | `{}` | `{session}` |
| `binds.list` | `{}` | `{toggleBinds, modeSwitch, custom}` |
| `binds.set` | `{kind: "toggle"|"mode"|"custom", key, value?}` | `{binds}` |
| `binds.remove` | `{kind, key}` | `{binds}` |
| `binds.toggle` | `{enabled?}` | `{enabled, changed}` |
| `binds.custom` | `{key}` | `{ran, key}` |
| `wrapper.configure` | `{closeIfRunning?}` | `{updated}` |
| `mode.get` | `{}` | `{mode, available}` |
| `mode.set` | `{mode, force?: false}` | `{previous, mode, changed, blocked}` |
| `mode.apply` | `{mode}` | `{applied, previous, mode, changed}` (exact, no toggle) |
| `state.get` | `{}` | `{liveState, raw, source, fileMtimeMs}` |
| `state.watch` | `{}` | `{subscribed: true}` → `event.state` |
| `observer.start` / `observer.stop` | `{}` | `{observing}` |
| `programs.preview` | `{name?, command, rememberPid?}` | `{name, onStart, onDestroy}` (Kanata PID pattern, no write) |
| `monitors.get` | `{}` | `{config, defaults, enabled, monitors, layouts, saved, error}` (each monitor includes `availableModes`) |
| `monitors.set` | `{config}` | `{config}` (whole validated `monitors` object or `null`) |
| `monitors.apply` | `{}` | `{enabled, applied, warnings}` (session-start layout) |
| `monitors.restore` | `{}` | `{enabled, applied, warnings}` (restore layout) |
| `repositories.add` | `{name, repository}` | `{repositories}` (validated, atomic write) |
| `repositories.update` | `{name, newName?, repository}` | `{repositories}` (rename/update, validates) |
| `repositories.remove` | `{name}` | `{repositories}` |
| `jars.list` | `{}` | `{repositories, installed}` |
| `jars.run` | `{name, args?}` | `{pid, jar}` |
| `audio.status` / `audio.enable` / `audio.disable` | `{target?}` | `{enabled, target, sinks}` |
| `worlds.delete` | `{regex, keep}` | `{deleted: [names]}` |
| `log.tail` | `{file, lines?}` | `{lines}` |
| `subscribe` | `{events: [name...]}` | `{subscribed}` |

## Events

| Event | Payload |
|---|---|
| `event.state` | `{source, world, screen, pause, wallLockActive, rawHash}` |
| `event.mode` | `{previous, mode, forced}` |
| `event.binds` | `{enabled, reason}` |
| `event.session` | `{state: "stopped"|"starting"|"running"|"stopping"}` |
| `event.log` | `{source, line}` |
| `event.error` | `{kind, message, details}` |

The observer never emits an `event.mode` for a forced reset unless the mode
actually changes (toggle math no-op is preserved).

Changing `binds.*` or `modeSwitch.*` through `binds.set`/`binds.remove`/
`config.set`/`config.replace` refreshes the installed Hyprland binds while a
session is running (old keys are unbound first). `mode.apply` applies a mode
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
found, `-32602` invalid params, `-32603` internal. Domain codes:

| code | kind | meaning |
|---|---|---|
| -32001 | `InvalidProfileName` | path-unsafe profile |
| -32002 | `Config` | read/parse/validation failure |
| -32003 | `WindowNotFound` | no valid Hyprland client |
| -32004 | `Hyprctl` | IPC failure |
| -32005 | `Mode` | unknown/invalid mode or size |
| -32006 | `PrismRunning` | wrapper update needs Prism closed |
| -32007 | `Dependency` | missing tool |
| -32008 | `Jar` | download/verify/run failure |
| -32009 | `Audio` | PipeWire/pactl failure |
| -32010 | `WorldCleanup` | invalid regex/keep |
| -32011 | `Session` | lifecycle conflict |
| -32012 | `Daemon` | transport/startup failure |
| -32013 | `Monitor` | invalid monitor layout / Hyprland monitor failure |

No `unwrap`/`expect` on request paths; every fallible path returns `Error`.

## GUI flows (Tauri v2 + Svelte/TS)

All screens call the daemon through the typed client in
`apps/gui/src/lib/daemon.ts`. No text parsing. The visible UI language is
English. **Advanced** is a persisted switch (slider), not a checkbox; simple
mode is the default. There is no mode switching in the GUI at all.

1. **Dashboard**
   - `status` + `state.get`; session start/stop, live wall/loading/in-world,
     mode, binds, observer, window.
   - No mode buttons or mode switching controls; changing modes is hotkey-only.
2. **Profile**
   - Profile selection and management, plus a creation wizard: name, Prism
     instance, Flatpak, observe state, auto-launch, wrapper. The new profile is
     selected immediately.
   - Simple fields are switches and inline help. No JSON in simple mode.
   - Advanced: `requireSudo`, `autoDestroyOnExit`, `stateDir`, `downloadRoot`,
     `prismPrefix`, `innerCommand`, `modeSwitch` JSON (sizes/sensitivity/hooks),
     raw `onStart`/`onDestroy`/`onToggleBinds`, deprecated-field warnings and the
     full profile JSON with Apply/Validate/Save/Reload (`config.replace`,
     `config.validateValue`).
3. **Modes**
   - Add, edit/rename and delete the profile's modes (`modeSwitch.modes`) with
     name, size, optional sensitivity and a Hyprland hotkey. Mode binds are
     written through `binds.set` and conflicts are detected before saving.
   - There are still no mode-switch buttons: the GUI only edits modes and their
     hotkeys. Advanced mode adds custom command binds (e.g. OBS).
4. **Programs**
   - Simple mode lists all run-jar programs (repository names from
     `repositories.json` plus already-configured run-jar commands) as
     click-to-toggle rows; enabled rows are green and write/remove
     `$HYPRMCSR run-jar <name>` in `onStart`.
   - Advanced mode shows every onStart entry plus the free-form program editor.
     “Remember PID” generates `... & echo $! > "$STATE_DIR/<name>.pid"` and the
     matching onDestroy kill command (Kanata pattern), with a command preview.
     Removing a raw program also removes its generated onDestroy entry.
5. **Monitors**
   - `monitors.get/set/apply/restore`: enable/disable, primary/secondary output
     selection, start/restore mode, apply/restore, current monitor list and the
     saved secondary position. `layouts` contains the effective start/restore
     layouts used by the visual editor.
   - The layout editor draws the monitors to scale; drag them to set positions,
     edit mode/scale, then save. The mode field offers the monitor's detected
     `availableModes` (resolution + FPS) as a dropdown while still accepting a
     free-form `WxH@Hz` value. Dragging snaps to a 10 px grid and to other
     monitors' edges; the snap switch (persisted in the GUI) disables it, and
     holding Shift while dragging moves freely. Edits become explicit
     `startLayout`/`restoreLayout` entries; “Reset to automatic” removes them.
     Position/scale/align switches and raw JSON remain available in Advanced mode.
6. **Tools & Repos**
   - `jars.list` → repository names/GitHub links and installed JARs. Links open
     in the system browser through the Tauri `open_url` command (`xdg-open`,
     http(s) only).
   - Simple mode only displays the repository list and GitHub links. In
     Advanced mode, add, edit/rename and delete repositories through
     `repositories.add/update/remove`. Writes are validated and atomic; unknown
     top-level fields in `repositories.json` are preserved.
7. **Settings**
   - `audio.*`, `worlds.delete`, `deps.check`, version, daemon log tail.
   - World cleanup has an on/off switch that adds/removes the
     `$HYPRMCSR delete-old-worlds "<regex>" <keep>` command in `onDestroy`;
     regex/keep editing and the immediate `worlds.delete` action are in
     Advanced mode.

Session start/destroy applies the `monitors` layout before `onStart` and
restores it after `onDestroy` when `monitors.enabled` is true. Failures are
reported as session warnings, not fatal errors.
