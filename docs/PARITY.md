# Parity report

Reference: `Relacibo/hyprmcsr` 0.10.1 at `/home/christian/hyprmcsr`
(read-only). This file records what matches, what is intentionally different,
and what is still open.

## Exact by construction

- Profile/repository paths and names; name validation regex.
- State directory resolution and every state file name.
- Atomic write-before-validate and unknown-field preservation.
- Deprecated `observeLog`, `prismWrapperCommand`, `minecraft.prismPrefix`.
- Prism prefix priority and Flatpak launcher/kill commands.
- Wrapper command strings, `instanceIdScript` precedence, first `WrapperCommand=`
  line, `[General]` field rewrite (idempotent, duplicate target removal).
- Bind command text for legacy and Lua IPC, `ni` flags, long-bracket strings,
  `unbind` ordering in `destroy` (toggle, custom, modes).
- Mode toggle math, per-field `modeSwitch.default` fallback, whole-array
  `onEnter`/`onExit` fallback, no-op when previous == next.
- State machine order and actions (wall entry, world change, loading screens,
  in-world safety net, cursor centering).
- Wall lock (`HYPRMCSR_WALL_LOCK_MS`, default 1000) and invalid JSON blocking.
- Legacy state transitions and source selection from the mods folder.
- `onStart`/`onDestroy`/`onToggleBinds` command forms, detached `setsid
  bash -lc` for start/hooks, synchronous `bash -lc` for destroy.
- JAR repo lookup (case-insensitive exact, unique prefix), download lock,
  HTTP status, ZIP verification, atomic install, old-version cleanup, fallback
  to local, `JAR_WORKDIR`.
- Audio template text and target substitution; world cleanup ordering.
- Sensitivity saved once and restored on destroy.
- Persistent instance files survive destroy.

## Intentional deviations

1. **Daemon as the single writer.** The Bash scripts race through separate
   processes. The Rust daemon serializes observer actions and user RPCs under
   one mutex. The observable behavior on disk/Hyprland is the same; timing is
   more deterministic. A per-profile daemon socket lives in the profile's state
   dir, as required by the task.
2. **Observer watch strategy.** Instead of watching the file and re-arming on
   `move_self`/`delete_self`, the Rust observer watches the Minecraft root
   recursively. Atomic replacement, deletion and `hermes/state.json` creation
   are all observed; raw-state dedupe and parse-before-commit are unchanged.
3. **JAR asset selection.** The reference takes the first `.jar` asset. The
   Rust code prefers an asset containing `universal`, then `1.16.1`, then the
   first `.jar`, as required by this task.
4. **`run-jar` argument parsing.** `name.jar` is accepted as a name only when
   it already matches a repository key/prefix; the reference's filename
   heuristics are not reproduced. Machine names from `repositories.json` are
   the supported interface.
5. **CLI `run` keepalive.** Sudo is validated at session start and refreshed
   with `sudo -n true` every 60 s. When it expires the session is stopped. The
   shell version re-prompts interactively with `sudo -v`; the daemon cannot own
   a TTY prompt.
6. **`setup` prompting.** The CLI asks a reduced set of questions (Flatpak,
   instance, observe, autolaunch, wrapper, inner command). The GUI Profile tab is
   the full first-run flow.
7. **`profiles.default` metadata.** The GUI's default-profile choice is stored
   in `$CONFIG_ROOT/.default-profile`. This is app metadata, not a profile JSON
   key, so no new config contract is introduced.
8. **`update` tarball fallback** requires `HYPRMCSR_UPDATE_REPO=owner/repo`.
   This prevents an installed Rust package from being overwritten by the Bash
   upstream by accident. Git checkouts update to the newest tag as before.
9. **Unsupported custom bind value types.** A `binds.custom` value that is
   neither a string nor a string array is preserved in JSON, ignored at runtime
   and reported as a validation warning; the reference's jq wrapper silently
   queries nothing.
10. **Unknown modes.** Like jq's `//`, a mode name that is not in
    `modeSwitch.modes` uses `modeSwitch.default`; it is not rejected. The GUI
    does not list or switch modes; modes are configured in the profile JSON and
    triggered only by Hyprland hotkeys.
11. **MCSR Launcher backend.** The Bash reference only knows PrismLauncher. The
    Rust build adds `minecraft.launcher: "mcsr"` with `minecraft.mcsrLauncher`,
    reads `<baseDir>/launcher/instances/*/instance.json`, launches the CLI with
    `--launch <id>` from `baseDir`, and (optionally) writes the Prism wrapper
    string into the instance's `options.wrapperCommand` with
    `useLauncherWorkarounds=false`. Prism behaviour and config keys are
    unchanged; profiles without `launcher` stay on Prism.

## Open items before claiming full product parity

- M3 GUI is a native Iced app: a compact non-scrolling main window plus a
  separate Settings window. Tabs cover Profile, Modes, Programs, Monitors,
  Tools & Repos, Advanced and System. Modes are hotkey-only; the JSON editor
  remains available for expert fields. Profile editing is locked while a
  session runs.
- Packaging script is written but not exercised in this environment; AppImage
  requires `appimagetool`.
- `autoDestroyOnExit` is exact for `hyprmcsr run`: SIGINT/SIGTERM stop the
  session, and a connection lease makes SIGKILL also destroy it. The lease is
  only used by foreground `run`; GUI/daemon-managed sessions stop explicitly.
- No real-Hyprland end-to-end run was performed here; both IPC dialects are
  golden-tested and the daemon/session flow was smoke-tested with fake tools.
