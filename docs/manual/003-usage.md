# Usage

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

This page explains how to check dependencies, start and stop a session, and use
the helper commands after installation. The current flag reference is in
[CLI](./002-cli.md).

## CLI options

- `-h <profile>`, `--profile <profile>`: select the hyprmcsr profile (for
  example different setups or instances).
- `-p <profile>`: set `PROFILE` for command conditions (for example coop
  variants).

`-h` is the profile flag, not help; use `--help` for help.

## Check dependencies

```bash
hyprmcsr check-dependencies
hyprmcsr deps --json
```

- `check-dependencies` prints required and optional dependencies as text and
  exits non-zero when a required tool is missing.
- `deps --json` prints the same report for scripts and the GUI.
- **Required:** `hyprctl`.
- **Optional, depending on the profile:** `prismlauncher` or `flatpak` (Prism
  backend), `java` (run-jar, `.jar`/Java-command-based MCSR Launcher), `pactl`
  (audio splitter), `git` (self-update). The MCSR Launcher backend does not
  need PrismLauncher and is beta.

> **Historical / needs updating:** the archived guide lists `jq`, `hyprctl`,
> `curl`, `realpath`, `setsid`, `inotifywait` and `prismlauncher` as required,
> with `pactl`, `java` and `git` as optional. The Rust build replaces the shell
> helpers with native code: only `hyprctl` is required. Do not install `jq` or
> `inotifywait` for hyprmcsr itself.

The dependency list is also visible in the GUI **System** tab.

## Create or change a profile

```bash
hyprmcsr setup
hyprmcsr -h ranked setup
hyprmcsr setup --base-profile default
hyprmcsr setup --force
```

- Creates `repositories.json` if it does not exist.
- Creates `<profile>.profile.json` from the built-in profile template and asks
  for the backend first (PrismLauncher or MCSR Launcher). The default is
  preselected from launcher detection.
- PrismLauncher prompts: Flatpak, instance, state observation, auto-launch and
  wrapper command.
- MCSR Launcher prompts: base folder (contains `launcher/`), launcher
  `.jar`/start script/full command, instance, state observation, auto-launch
  and wrapper management. The base folder and launcher are detected from the
  current directory and common install paths and offered as defaults.
- The profile name comes from `-h <profile>` or prompts you otherwise.
- `--base-profile <name>` copies an existing profile as the starting point.
- `--force` skips the overwrite confirmation.

Configuration lives in `${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr`. Use the GUI
**Profile** tab to create, duplicate, select or delete profiles, or to configure
the MCSR Launcher backend; its **Detect** action finds the MCSR base folder and
entry point. See [Configuration](./004-configuration.md).

> **Historical / needs updating:** the archived guide says configuration files
> are created automatically on the first `hyprmcsr run`. In the Rust build the
> GUI creates a `default` profile on a fresh first start, while `run` still
> requires an existing profile; run `hyprmcsr setup` (or start the GUI once)
> first.

## Start all tools and automation

Foreground session:

```bash
hyprmcsr run
```

- Loads the selected profile and asks the daemon to start a session. The daemon
  is auto-started when its socket is missing.
- Applies the `monitors` layout first when the profile enables it, installs
  binds, prepares the launcher wrapper, runs `onStart`, optionally auto-launches
  the instance and finally starts the projector when a mode can show one.
- With `autoDestroyOnExit: true` (the default), Ctrl+C stops the session and
  cleans up. With it set to `false`, the session is left running and the CLI
  says so.
- If Minecraft crashes during a session, use **Start Minecraft** in the GUI to
  relaunch only the game. The session, binds, monitor layout and `onStart`
  tools stay as they are; you can also restart through the launcher yourself.

Alternative profile:

```bash
hyprmcsr -h coop run
```

Headless or background session:

```bash
hyprmcsr daemon start
hyprmcsr session start
hyprmcsr session status --json
hyprmcsr session stop
hyprmcsr daemon stop
```

`session start` accepts `--no-tools` (skip `onStart`) and `--close-prism`
(close PrismLauncher when the wrapper must be updated). It prints warnings as
`warning: ...`.

Session hooks (`onStart`, `onDestroy`, mode hooks) run in the login environment.
The daemon captures that environment once on the first hook and reuses it, so
restart the daemon after editing your shell profile (`hyprmcsr -h <profile>
daemon stop`; it starts again on demand). If the capture fails, it
falls back to per-hook `bash -lc`. See [Configuration](./004-configuration.md)
and [../CONFIG.md](../CONFIG.md).

The Rust build writes its own wrapper command,
`hyprmcsr -h <profile> instance-wrapper [inner]`, into the PrismLauncher or
MCSR Launcher instance configuration. If the launcher is running, the wrapper
update is skipped with a warning; close it and retry, or use `--close-prism`.

For MCSR Launcher the wrapper stays in `instance.json` permanently (the same
model as PrismLauncher). The previous values are saved in
`<instance>/.hyprmcsr-wrapper.json`; to put them back, stop the launcher and
run:

```bash
hyprmcsr -h <profile> wrapper restore
```

MCSR wrapper management also sets `options.useLauncherWorkarounds=false`, which
makes that instance use its own pre/post-launch, GPU, MangoHud, Zink and
environment workarounds instead of `launcher/options.json`. hyprmcsr warns when
global workarounds would be shadowed; copy them into the instance if needed.
The MCSR Launcher backend is beta (audited against 0.9.0-beta).

While a session is running, profile switching and profile editing are locked in
both the GUI and the daemon. Stop the session to edit.

> **Historical / needs updating:** the archived guide refers to
> `instance_wrapper.sh` and to wrapper steps handled by that shell script. The
> Rust build uses the `hyprmcsr ... instance-wrapper` command instead; the old
> script name is no longer part of the workflow.

> **Important:** do **not** press keys or mouse buttons while Kanata or another
> input-remapping tool is applying or removing remaps. Otherwise unexpected
> input-device errors or malfunctions can occur.

## Stop a session and remove keybinds

```bash
hyprmcsr destroy
```

- If the daemon is running, `destroy` stops the session through it. Otherwise it
  runs the cleanup directly.
- Removes the installed binds, runs `onDestroy` (which normally stops the
  remapping programs the profile started), stops the observer, restores
  sensitivity and the monitor layout, and removes transient state.
- The same cleanup runs automatically on a normal foreground exit when
  `autoDestroyOnExit` is true.

You can also use `hyprmcsr session stop` and then `hyprmcsr daemon stop`.

## Delete old Minecraft worlds

```bash
hyprmcsr delete-old-worlds <regex> <keep>
```

- Looks in the `saves` folder of the current instance and deletes matching
  worlds, keeping the `<keep>` newest.
- Minecraft worlds created by this setup typically use the prefix
  `Random Speedrun `. For example:

  ```bash
  hyprmcsr delete-old-worlds "^Random Speedrun " 50
  ```

  This keeps the 50 newest matching worlds and deletes the rest.
- You can still call it from `onDestroy` in the profile. The command environment
  provides `$HYPRMCSR`:

  ```json
  "onDestroy": ["$HYPRMCSR delete-old-worlds \"^Random Speedrun \" 50"]
  ```

- The GUI **System** tab stores automatic cleanup as the profile's structured
  `worldCleanup` object and can run a confirmed cleanup immediately:

  ```json
  "worldCleanup": {
    "enabled": true,
    "regex": "^Random Speedrun ",
    "keep": 50
  }
  ```

  The daemon reads this object directly on session stop, so automatic cleanup
  does not depend on `$HYPRMCSR` or a generated shell command. Profiles that
  still have the old managed `onDestroy` command keep working; saving in the
  GUI migrates the values to `worldCleanup` and removes the legacy entry.
  The regex is saved exactly as typed (including spaces), and `keep` must be a
  non-negative integer; `0` is allowed but deletes every matching world, so the
  GUI warns about it and says so in the immediate-delete confirmation.

## Run JAR files

```bash
hyprmcsr run-jar <jar-name> [args...]
```

- Runs a JAR configured in `repositories.json`.
- Downloads the latest release from GitHub when the JAR is missing, and updates
  it when a newer version is available.
- Supports unique prefix matching: `hyprmcsr run-jar ninja` matches
  `Ninjabrain-Bot` when it is the only match. An ambiguous prefix is an error.
- `--float` floats the helper window once it maps, without tiling it next to
  Minecraft. It is best effort and Hyprland-only: a missing window or absent
  IPC leaves the window as it is.
- Example: `hyprmcsr run-jar modcheck`.
- Example: `hyprmcsr run-jar --float Ninjabrain-Bot`.

The GUI **Programs** tab lists run-jar programs and toggles them in `onStart`.
The per-program **Float** switch writes `--float` into the generated `onStart`
command.

### Helper windows during a session

Overlay-style helpers (Ninjabrain Bot, NinjaLink) work best when they are
started by `onStart` and stopped by `onDestroy`, so nothing spawns in the middle
of a run:

```json
{
  "onStart": [
    "$HYPRMCSR run-jar --float Ninjabrain-Bot",
    "$HYPRMCSR run-jar --float NinjaLink"
  ],
  "onDestroy": [
    "pkill -f 'Ninjabrain-Bot'",
    "pkill -f 'NinjaLink'"
  ]
}
```

`--float` only changes the floating state. Picking a specific monitor through a
per-spawn Hyprland exec rule is intentionally not done: on Hyprland 0.57 an
`exec` rule with `monitor = ...` and `no_initial_focus = true` moves monitor
focus and warps the cursor (upstream issue #9365). Start helpers before the run
instead. The projector (`hyprmcsr-viewer`) is separate and already floats on its own
monitor without stealing focus.

## Set up audio splitting

```bash
hyprmcsr setup-audio-splitter enable [device]
hyprmcsr setup-audio-splitter disable
```

- `enable` sets up the PipeWire audio-splitting configuration. It detects the
  default output when no device is given.
- `disable` removes the configuration.
- `--restart` restarts PipeWire after the change; `--no-restart` never asks.
  Without either flag the CLI asks whether to restart.
- If you omit the action, the CLI prompts based on the current state.

The daemon exposes the same operation as `audio.status`/`audio.enable`/
`audio.disable`; see [../DAEMON.md](../DAEMON.md). The detailed guide is in
[Audio splitting](./011-audio-splitting.md).

## Update hyprmcsr

Check for a newer release, then update the way you installed it:

```bash
hyprmcsr update --check
hyprmcsr update
```

`hyprmcsr update` detects a git checkout, AppImage, `.deb`, package-manager
install or unknown layout. It updates a clean checkout, atomically replaces a
verified AppImage, and only prepares a verified `.deb` unless you also pass
`--install` (explicit `pkexec`). Package-manager installs are only instructed,
never overwritten. Every download needs a matching SHA-256 in the release's
`SHA256SUMS`, and apply refuses while a session is running; an idle daemon
restarts itself after the binary was replaced.

Use `--prerelease` to opt into prereleases, `--pin <version>` or
`--skip <version>` to control which release is selected, and `--refresh` to
bypass the ten-minute check cache. See
[Updating hyprmcsr](./017-updates.md) for the JSON output, rollback and the
release trust contract.

> **Historical / needs updating:** the archived guide says the update helper
> requires `curl`, `tar` and `jq` and always falls back to a release tarball.
> The Rust command uses native HTTP code and verified downloads.

## More

- [Configuration](./004-configuration.md) — files, commands and launcher
  settings.
- [../CONFIG.md](../CONFIG.md) — full profile/repository contract.
- [../DAEMON.md](../DAEMON.md) — RPC methods and GUI flows.
- [../MIGRATION.md](../MIGRATION.md) — switching from the Bash version.
- [../PACKAGING.md](../PACKAGING.md) — packaging and releases.

See the [guide index](./README.md) for all pages.
