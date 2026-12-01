# Feature inventory and reference mapping

Reference: `/home/christian/hyprmcsr` (read-only, version 0.10.1). Every shell
entry point below maps to a Rust module. "Parity" means behavior is copied; any
intentional deviation is marked **deviation** and repeated in
[PARITY.md](PARITY.md).

## CLI surface

| Reference command (`bin/hyprmcsr`) | Rust module / API | Milestone |
|---|---|---|
| `setup [--base-profile]` | `cli::setup`, `core::config`, GUI profile form | M2/M4 |
| `check-dependencies` | `core::deps::check` | M4 |
| `run` | `core::session::start` (+ Ctrl+C → stop) | M2 |
| `destroy` | `core::session::destroy` | M2 |
| `delete-old-worlds <regex> <keep_n>` | `core::worlds::delete_old_worlds` | M4 |
| `run-jar <name> [args]` | `core::jars::run` | M4 |
| `setup-audio-splitter enable\|disable [sink]` | `core::audio` | M4 |
| `update` | `core::update` (self-update; stubbed M5) | M5 |
| `version` | `core::version` + `cli` | M1 |
| `-h/--profile`, `-p PROFILE` global flags | `cli` global args | M1 |
| `instance-wrapper` (internal wrapper) | `cli::instance_wrapper` | M2 |
| `toggle_mode`, `toggle_binds`, `observe_state` (internal scripts) | daemon methods / `core` | M1 |

New machine-readable commands required by the GUI: `status --json`,
`profiles --json`, `instances --json`, `deps --json`, `version --json`,
`config validate|get|set`, `daemon start|stop|status`, `session start|stop`,
`binds list|set|remove`, `mode get|set`, `state watch`.

## Reference scripts → Rust

| Reference file | Responsibility | Rust location |
|---|---|---|
| `bin/hyprmcsr` | argument parsing, dispatch, version | `crates/hyprmcsr/src/main.rs` |
| `util/env_core.sh` | config root/profile validation/state-dir resolution | `core::paths` |
| `util/env_prism.sh` | Prism prefix priority, instance config paths, MC root | `core::prism` |
| `util/env_runtime.sh` | read `window_address`, `current_mode`, `binds_enabled` | `core::state` |
| `util/export_env.sh` | child process environment | `core::commands::ChildEnv` |
| `util/hypr_compat.sh` | legacy vs Lua IPC, bind/unbind/resize/center/sensitivity/focus/props/cursor | `core::hyprland` |
| `util/run_conditional_command.sh` | string or `{if,exec}` command, detached `setsid bash -lc` | `core::commands` |
| `util/binds_guard.sh` | live wall check + `HYPRMCSR_WALL_LOCK_MS` | `core::state_machine::binds_allowed` |
| `util/center_cursor.sh` | monitor-center cache + `movecursor` | `core::session::center_cursor` |
| `util/custom_bind_wrapper.sh` | custom bind lookup + guard | `core::binds::run_custom` |
| `util/instance_cfg_util.sh` | idempotent `instance.cfg` [General] edit | `core::prism::instance_cfg` |
| `scripts/setup.sh` | interactive profile creation | `cli::setup`, GUI profile form |
| `scripts/check_dependencies.sh` | required/optional tools | `core::deps` |
| `scripts/run.sh` | session start orchestration | `core::session::start` |
| `scripts/destroy.sh` | session teardown | `core::session::destroy` |
| `scripts/observe_state.sh` | Hermes/legacy selection, inotify watch, state machine | `core::observer`, `core::state_machine` |
| `scripts/toggle_mode.sh` | mode toggle math, resize/sensitivity, hooks | `core::modes` |
| `scripts/toggle_binds.sh` | write flag, run `onToggleBinds` | `core::binds` |
| `scripts/instance_wrapper.sh` | Prism env persistence, window discovery, audio move, MC hooks, exec | `core::wrapper` |
| `scripts/run_jar.sh` | repo lookup, GitHub release download, verify, run | `core::jars` |
| `scripts/setup_audio_splitter.sh` | PipeWire loopback config | `core::audio` |
| `scripts/delete_old_worlds.sh` | world retention | `core::worlds` |
| `scripts/update.sh` | git/tarball update | `core::update` (M5) |
| `example.*.json`, `templates/*` | defaults, templates | `core::config::templates`, `assets/` |

## Behavior parity checklist

### Session (`run.sh`)
- [x] profile must exist; CLI prompts/opens the setup flow instead of shell `setup`
- [x] clear stale `window_address`/`prism_instance_id`/`minecraft_root` when the
      stored window no longer exists in `hyprctl clients`
- [x] write `stateDir/profile`
- [x] save `original_sensitivity` once per session (crash-safe: never overwrite)
- [x] install mode-switch binds with `ni` flags and toggle-binds bind
- [x] wrapper auto-replace for `prismLauncher.autoReplaceWrapperCommand`,
      deprecated `prismWrapperCommand` fallback
- [x] `instanceIdScript` takes precedence over `instanceId`
- [x] never rewrite the wrapper while PrismLauncher is running (typed
      `PrismRunning` instead of the shell prompt; CLI can prompt)
- [x] custom binds use an internal wrapper that reads the profile, values are
      `string` or `string[]`
- [x] `onStart` commands run detached with logs under
      `$XDG_CACHE_HOME/hyprmcsr/logs`
- [x] autolaunch after a 2 s delay (`prismlauncher -l <id>` / flatpak)
- [x] MCSR Launcher backend: instance discovery, `--launch <id>` autolaunch
      with `baseDir` cwd, optional per-instance wrapper with restore data
- [x] state observer started when `observeState.enabled` (or deprecated
      `observeLog.enabled`); daemon owns it
- [x] monitor centers cached as `monitor_center_<id>`
- [x] `requireSudo` and `autoDestroyOnExit` semantics (M2)
- [x] `destroy` unbinds, runs `onDestroy` synchronously, stops observer,
      restores sensitivity, removes transient files but keeps
      `window_address`, `prism_instance_id`, `minecraft_root`

### State observation
- [x] source selection from `mods/hermes-*.jar` excluding `hermes-core*`
- [x] if Hermes jar: wait (indefinitely) for `hermes/state.json`
- [x] otherwise prefer `state.json` when present, else `wpstateout.txt`
- [x] inotify modify/close_write/move_self/delete_self, re-arm on replacement
      (implemented by watching the parent directory and filtering by name)
- [x] dedupe on the full raw state
- [x] invalid/partial JSON is not remembered as `LAST_STATE`; retry next event
- [x] wall entry: force normal, binds off, center cursor
- [x] wall updates do not undo a deliberate change
- [x] world change (any different `world.path`, including `null → world` and
      `world → different world`) forces normal; binds on when world is non-null
- [x] loading screens `class_435`, `class_3928`, `class_434`, `ProgressScreen`,
      `LevelLoadingScreen`, `ReceivingLevelScreen` with world: normal + binds on
- [x] in-world without screen: binds on (safety net)
- [x] cursor centered only on gameplay→screen and wall entry
- [x] legacy: `wall` → normal/binds off/center; `generating,0` → normal/binds on;
      `inworld,paused` and `inworld,gamescreenopen` → center

### Hyprland
- [x] detect `configProvider: lua` from `hyprctl systeminfo`
- [x] legacy and Lua equivalents for bind/unbind/focus/resize exact/center/
      sensitivity/floating/setprop/movecursor
- [x] `fullscreen` mode resolves monitor `width/scale` and `height/scale`
- [x] negative sensitivity passed with `--` on legacy
- [x] Lua long-bracket strings `[==[ ... ]==]`

### Binds and modes
- [x] pressing the active mode key selects `normal`
- [x] no-op when previous mode == next mode
- [x] `onExit` previous (mode array if non-empty, else default), write mode,
      focus/resize/center/(sensitivity)/focus, `onEnter` next
- [x] `onEnter`/`onExit` fallback is whole-array fallback, never concatenation
- [x] user switches guarded by binds_enabled + live wall + wall lock;
      observer force reset bypasses the guard
- [x] custom binds guarded, run in parallel via `bash -c`

### Auxiliary
- [x] repositories key lookup: case-insensitive exact then unique prefix
- [x] GitHub latest release, HTTP status checked, ZIP verified, atomic install,
      old versions removed after success, installs serialized, fallback to
      existing jar, run from `JAR_WORKDIR`
- [x] audio splitter template (game + discord loopbacks), own sink target,
      disable removes file
- [x] world cleanup sorts oldest-first, keeps newest N matching worlds
- [x] dependency check reflects the selected backend: PrismLauncher/Flatpak
      for Prism, Java for MCSR `.jar` launchers (the other launcher is not
      required); flatpak vs native and observation still reflected
- [x] version from `VERSION` plus git commit; JSON form

## Not carried over
- Repo-specific documentation, screenshots, logo, tab completions (new CLI
  generates completions via clap; docs are rewritten).
- `jq`, `curl`, `realpath`, `setsid`, `inotifywait` are no longer external
  dependencies: JSON, HTTP, path resolution, detaching and inotify are internal.
