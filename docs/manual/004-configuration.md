# Configuration

hyprmcsr uses two configuration files under
`${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr` (called `CONFIG_ROOT` below):

- `repositories.json` — JAR download sources.
- `<profile>.profile.json` — all profile-specific settings.

The full contract (every field, default, deprecated key, state file and the
atomic-write rules) lives in [../CONFIG.md](../CONFIG.md). This page is the
guide-level overview; use the reference when you need exact semantics.

## JAR repositories: `repositories.json`

- Located at `$CONFIG_ROOT/repositories.json`.
- Maps JAR names to GitHub repositories under the `jar` key.
- JARs are downloaded automatically by `hyprmcsr run-jar`.

Example:

```json
{
  "jar": {
    "modcheck": "tildejustin/modcheck",
    "ninjabrain-bot": "Ninjabrain1/Ninjabrain-Bot"
  }
}
```

Lookup is case-insensitive exact first, then a unique case-insensitive prefix.
The GUI **Tools & Repos** tab adds, renames/edits and deletes `jar` entries
through the daemon; it preserves unknown top-level fields.

> **Historical / needs updating:** the archived guide points to an
> `example.repositories.json` file in the repository. The Rust project has no
> such example file; `hyprmcsr setup` writes the built-in template (and can
> migrate a legacy `config.json`).

## Profile config: `<profile>.profile.json`

- Located at `$CONFIG_ROOT/<profile>.profile.json`, for example
  `default.profile.json`.
- Created by `hyprmcsr setup`; on a fresh GUI start the `default` profile is
  created automatically from the built-in template (and further profiles can be
  created in the GUI Profile tab).
- Unknown fields are preserved at every object level. Deprecated fields are
  still accepted and produce a validation warning.

> **Historical / needs updating:** the archived guide points to an
> `example.default.profile.json` file in the repository. That file is not part
> of the Rust project; use the built-in template from `hyprmcsr setup` and
> [../CONFIG.md](../CONFIG.md) for the current schema.

### Key fields

- **`onStart`**: commands to run in the background when a session starts (for
  example helper tools, OBS or Kanata).
- **`onDestroy`**: commands to run when a session stops. They run in order
  before transient state is removed.
- **`onToggleBinds`**: commands to run whenever binds are toggled. The
  environment variable `BINDS_ENABLED` is `1` or `0`.
- **`binds.toggleBinds`**: key combination to toggle binds.
- **`binds.modeSwitch`**: key combinations for switching window modes.
- **`binds.custom`**: your own keybinds mapped to a command string or a list of
  command strings.
- **`modeSwitch.default`**: the default mode (window size, optional sensitivity
  and optional `onEnter`/`onExit` hooks).
- **`modeSwitch.modes`**: per-mode overrides for size, sensitivity and hooks,
  plus an optional `virtualOutput` and `projector` widget selection (see
  [../CONFIG.md](../CONFIG.md)).
- **`projector`**: optional projector settings (monitor, frame cap, default
  widgets, overrides, custom widgets). Usually absent: places and sizes are
  computed, see [../CONFIG.md](../CONFIG.md).
- **`minecraft`**: launcher backend, window matching, state observation and the
  post-start `onStart` hooks.
- **`downloadRoot`**: optional JAR download root. Default:
  `$XDG_DATA_HOME/hyprmcsr/downloads` (usually
  `~/.local/share/hyprmcsr/downloads`).
- **`autoDestroyOnExit`**: when true (default), clean up when the foreground
  `run` exits.
- **`stateDir`**: optional state directory override.
- **`monitors`**: optional session monitor layout added by the Rust rewrite; see
  [../CONFIG.md](../CONFIG.md).
- **`worldCleanup`**: optional automatic cleanup on session stop
  (`enabled`, `regex`, `keep`); see [../CONFIG.md](../CONFIG.md).

### Modes and sizes

A mode's `size` is either a resolution `WIDTHxHEIGHT` (for example `350x750`)
or `"fullscreen"`. A mode without a size is an error. `sensitivity` accepts a
string or a number and is only sent to Hyprland when configured.

Modes are edited in the GUI **Modes** tab (with their hotkeys) or in the profile
JSON. Switching is deliberately hotkey-only; the GUI has no mode-switch
buttons.

Bind specs (`binds.toggleBinds`, values in `binds.modeSwitch`, keys in
`binds.custom`) use Hyprland's `MODIFIERS,KEY` syntax: optional space-separated
modifiers (`SHIFT`, `CTRL`, `ALT`, `SUPER`, `MOD1`–`MOD5`, …), a comma, then an
XKB key name such as `h`, `F9`, `Return` or `HOME`, a mouse key or `code:<n>`.
Examples: `",h"`, `",F9"`, `"SUPER,Return"`, `"SUPER SHIFT, Q"`, `",HOME"`.
Invalid specs (for example `bad hotkey`, `not a hotkey!`, `,,`, newlines or
unknown modifiers/keys) are rejected by validation, `binds.set` and the GUI;
the GUI keeps the form values and leaves the profile unchanged. A mode hotkey is
optional: leaving it empty saves the mode without a `binds.modeSwitch` entry
and the Modes tab shows `no hotkey`. See [../CONFIG.md](../CONFIG.md) for the
full syntax.

### Command syntax: string or object

All command fields (`onStart`, `onDestroy`, `onToggleBinds`,
`modeSwitch.*.onEnter`, `modeSwitch.*.onExit`, custom binds and
`minecraft.onStart`) accept:

- **String:** always executed.
- **Object:** `exec` is the command; the optional `if` is a shell condition.
  The command runs only when `if` succeeds. A missing/empty `if` means true.

```json
"onStart": [
  "$HYPRMCSR run-jar Ninjabrain-Bot",
  { "exec": "obs --startreplaybuffer", "if": "! pgrep -x obs >/dev/null" }
]
```

An object must contain a non-empty `exec`; the Rust validator rejects an empty
command.

> **Historical / needs updating:** the archived guide says an object without
> `exec` is ignored. The Rust profile validator rejects an empty command
> instead, so fix such an entry rather than relying on it being skipped.

### Environment variables in commands

Commands run with the profile and state context. The daemon sets these where a
value is known:

- `HYPRMCSR_PROFILE`, `PROFILE` — the selected profile name.
- `HYPRMCSR` — the absolute path of the running `hyprmcsr` binary.
- `SCRIPT_DIR` — the directory containing that binary.
- `STATE_DIR` — the profile's state directory.
- `CONFIG_ROOT`, `REPOSITORIES_FILE`, `PROFILE_CONFIG_FILE`.
- `WINDOW_ADDRESS`, `PRISM_INSTANCE_ID`, `MINECRAFT_ROOT` — when known.
- `BINDS_ENABLED` — `1` or `0`.
- `CURRENT_MODE`, `PREVIOUS_MODE` — when a mode is active.

Additional variables:

- `PRISM_PREFIX` — available to session `onStart` and to `instanceIdScript`.
- `NEXT_MODE` — available in mode `onEnter`/`onExit` hooks, together with
  `PREVIOUS_MODE` and `WINDOW_ADDRESS`.

`minecraft.onStart` runs from the wrapper monitor and receives the profile and
state context, not `PRISM_PREFIX`.

The source guide also listed `$SCRIPT_DIR`, `$PROFILE`, `$HYPRMCSR_PROFILE`,
`$WINDOW_ADDRESS`, `$PRISM_INSTANCE_ID`, `$MINECRAFT_ROOT` and `$BINDS_ENABLED`;
all of those are still valid. `$NEXT_MODE` is valid only in mode hooks.

### Login shell environment

`onStart`, `onDestroy`, `onToggleBinds`, mode `onEnter`/`onExit` and
`minecraft.onStart` run in a login-shell environment. On the first such command
the daemon captures the exported login environment once
(`bash -lc 'env -0'`) and reuses it for later hooks via `bash -c`. The
per-command variables above still override the captured values.

- **Restart the daemon after editing a shell profile.** Profile changes are not
  picked up per hook.
- **Only exported environment survives.** Aliases, functions not exported with
  `export -f`, `ulimit`, `umask` and `cd` from the profile are not replayed.
- **Broken profile?** If the capture fails or prints noise to stdout, the
  daemon logs a debug message and falls back to `bash -lc` for every hook.
  Hooks still run.
- Custom binds and command `if` conditions are unchanged and keep using
  `bash -c` without the cached login environment.

This is a deliberate deviation from the Bash reference, which starts
`bash -lc` for every command. See the "Login shell environment for commands"
section in [../CONFIG.md](../CONFIG.md).

### Commands and sudo

Commands run from the daemon, which has no controlling terminal, so `sudo` can
never prompt for a password there. A command that calls `sudo` therefore only
works when an `NOPASSWD` sudoers rule covers it. There is no `requireSudo`
switch; grant passwordless sudo for the exact commands the profile runs, for
example:

```
# /etc/sudoers.d/hyprmcsr
user ALL=(root) NOPASSWD: /usr/local/bin/input-remapper-control
```

Alternatively, run the privileged command outside the daemon from a terminal
that can prompt. See the "Commands and sudo" section in
[../CONFIG.md](../CONFIG.md).

> **Historical / needs updating:** the archived guide documents a
> `requireSudo` field that prompts once and keeps a sudo session alive. That
> field was removed from the Rust build because the daemon cannot prompt. Use
> the `NOPASSWD` approach above instead.

### Input remapping (Kanata)

The GUI **Input** tab writes one shared Kanata config for all profiles to
`$CONFIG_ROOT/kanata/hyprmcsr.kbd` and adds its own start/stop commands to the
current profile's `onStart`/`onDestroy`. The generated config has a default
layer and a remap layer joined by an always-present toggle key. There is no new
profile key. Applying validates with `kanata --check` first and backs up a
previous managed config; pausing keeps the config, permanent removal deletes
it, and old per-profile files are kept. See [Kanata](./014-kanata.md) and
[../CONFIG.md](../CONFIG.md).

### Launcher backend: PrismLauncher or MCSR Launcher

`minecraft.launcher` selects the backend and defaults to `"prism"`:

- `"prism"` — PrismLauncher (native or Flatpak).
- `"mcsr"` — MCSR Launcher.

Both backends support instance discovery, optional auto-launch, wrapper
management and the observer follows the launched instance. The MCSR Launcher
backend is **beta** (audited against 0.9.0-beta); its schema and launch flags
can change. An unknown value falls back to PrismLauncher with a validation
warning.

#### PrismLauncher

- **`prismLauncher.flatpak`** (default `false`): use
  `flatpak run org.prismlauncher.PrismLauncher` and the Flatpak data directory.
- **`prismLauncher.prismPrefix`**: custom PrismLauncher data directory.
- **`prismLauncher.instanceId`**: static instance folder name.
- **`prismLauncher.instanceIdScript`**: shell command whose output is the
  instance ID; it wins over `instanceId`. It runs through `bash -lc` with the
  command environment plus `PRISM_PREFIX`.
- **`prismLauncher.autoLaunch`** (default `false`): start the instance when the
  session starts.
- **`prismLauncher.autoReplaceWrapperCommand`**: `enabled` and optional
  `innerCommand` (for example `obs-gamecapture`). New profiles default to
  `enabled: true`; `enabled: false` keeps a manual wrapper untouched.

Data directory priority:

1. `minecraft.prismLauncher.prismPrefix`
2. `minecraft.prismLauncher.flatpak` →
   `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`
3. `minecraft.prismPrefix` (deprecated)
4. `~/.local/share/PrismLauncher`

#### MCSR Launcher

Set `minecraft.launcher` to `"mcsr"` and fill in `minecraft.mcsrLauncher`.
`hyprmcsr setup` and the GUI Profile tab offer a backend choice and a **Detect**
action for the two paths:

- **`baseDir`** (required): the folder that contains `launcher/`. Sessions run
  with this as the working directory because MCSR resolves its base directory
  from the process working directory. Detection checks the current directory,
  its parent and common install folders; confirm the result.
- **`launcher`** (required): a `.jar` path (run as `java -jar …`), a start
  script such as `start-mcsrlauncher.sh`, or a full command such as
  `java -Dprism.order=sw --module-path /usr/lib/jvm/openjfx -jar …`.
  `--launch <instanceId>` is appended. A start script must forward `"$@"` or
  MCSR ignores `--launch`.
- **`instanceId`**: required when `autoLaunch` or `manageWrapper` is `true`.
- **`autoLaunch`** (default `false`).
- **`manageWrapper`** (default `false`): write the `hyprmcsr … instance-wrapper`
  string into the instance's `options.wrapperCommand` and set
  `options.useLauncherWorkarounds=false`. This switch is **not wrapper-only**:
  it also makes the instance use its own pre/post-launch, GPU, GameMode,
  MangoHud, Zink and environment workarounds instead of `launcher/options.json`.
  hyprmcsr warns when global workarounds would be shadowed. The previous values
  are backed up in `<instance>/.hyprmcsr-wrapper.json`; the wrapper stays in
  `instance.json` and is not rewritten while the launcher is actually running
  (`launcher/_app.lock` / `_app.port`; `pgrep` only as fallback). Use
  `hyprmcsr wrapper restore` after stopping the launcher to put the old values
  back.
- **`wrapperInnerCommand`**: optional command placed after `instance-wrapper`.

Instances are read from `<baseDir>/launcher/instances/<id>/instance.json`.
`hyprmcsr instances` lists the active backend's instances. See
[../CONFIG.md](../CONFIG.md) for the full details.

### Window matching and state observation

- **`minecraft.windowClassRegex`** and **`minecraft.windowTitleRegex`** are
  optional and equivalent. If neither is set, any window is accepted. If one is
  set, it must match. If both are set, both must match. Inspect candidates with
  `hyprctl clients -j`.
- **`minecraft.observeState.enabled`** (default `true`): prefer Hermes
  `hermes/state.json` when available, otherwise the legacy `wpstateout.txt`.

### Deprecated fields

These are still accepted and produce a warning:

- `minecraft.observeLog` → use `minecraft.observeState`.
- `minecraft.prismPrefix` → use `minecraft.prismLauncher.prismPrefix`.
- `minecraft.prismWrapperCommand` → use `minecraft.prismLauncher`.

If both the old and new fields are present, the new field wins. See
[../CONFIG.md](../CONFIG.md) for the exact precedence.

## Example `onStart` / `onDestroy`

The following example starts helper tools and a Kanata-style input remapper when
the session starts, and stops it when the session ends. It uses the Rust command
environment and contains no `requireSudo` field.

```json
"onStart": [
  {
    "if": "[ \"$PROFILE\" = \"coop\" ]",
    "exec": "JAR_WORKDIR=\"$HOME/.config/NinjaLink\" $HYPRMCSR run-jar NinjaLink"
  },
  "$HYPRMCSR run-jar Ninjabrain-Bot",
  {
    "exec": "obs --startreplaybuffer",
    "if": "! pgrep -x obs >/dev/null"
  },
  "kanata --cfg ~/.config/kanata/kanata.kbd & echo $! > \"$STATE_DIR/kanata.pid\""
],
"onDestroy": [
  "kill \"$(cat \"$STATE_DIR/kanata.pid\")\" >/dev/null 2>&1 || true"
]
```

The GUI **Programs** tab can generate the matching start/kill pair for a
run-jar or raw program, including the `$STATE_DIR/<name>.pid` handling.

## Flatpak

Flatpak PrismLauncher works but is **not recommended** because of file-access
and integration limits. Set `minecraft.prismLauncher.flatpak` to `true`; the
data directory and launch command follow automatically. Host access to the state
directory and the `hyprmcsr` binary (for example through FlatSeal) is still
needed. See [../PACKAGING.md](../PACKAGING.md) for the packaging note and
[Flatpak](./030-flatpak.md) for the dedicated guide.

## Next steps

- [Usage](./003-usage.md) — session lifecycle and helper commands.
- [../CONFIG.md](../CONFIG.md) — complete profile/repository schema.
- [../DAEMON.md](../DAEMON.md) — RPC methods, events and GUI flows.
- [../MIGRATION.md](../MIGRATION.md) — migrating from the Bash version.
