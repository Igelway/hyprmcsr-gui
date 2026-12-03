# Troubleshooting

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

Start with the current state instead of the old shell tips. The Rust CLI, the
per-profile daemon and the GUI expose the same information, so you can check
what hyprmcsr thinks is happening before changing the profile.

## First checks

```bash
hyprmcsr status --json
hyprmcsr deps --json
hyprmcsr config validate
hyprmcsr config validate --json
```

- `status --json` asks the daemon for the session, live state, mode, binds,
  window address, Minecraft root and observer state. The CLI starts the daemon
  if its socket is missing.
- `deps --json` lists the required and optional tools. Only `hyprctl` is
  required; the launcher backend, Java, `pactl` and `git` are optional and
  profile-dependent. With the MCSR Launcher backend, PrismLauncher is not
  needed. See [Usage](./003-usage.md) and [../CONFIG.md](../CONFIG.md).
- `config validate` prints `valid` plus any warnings, or the validation errors
  and a non-zero exit code. Deprecated fields are reported as warnings. See
  [Configuration](./004-configuration.md) and [../CONFIG.md](../CONFIG.md).
- `hyprmcsr daemon status --json` shows the daemon pid, socket, profile and
  session. The GUI **System** tab can tail the daemon log.

After upgrading hyprmcsr, stop any old daemon for the profile:

```bash
hyprmcsr -h <profile> daemon stop
```

A long-lived old daemon does not gain new RPC methods, so calls can fail with
`-32601 unknown method` until it is restarted. See [../DAEMON.md](../DAEMON.md).

## Minecraft window not detected

If `status --json` reports no window, or the wrapper log says
`Minecraft window not found within 20s`, check the window match and the wrapper.

1. List the Hyprland clients and find the Minecraft window:

   ```bash
   hyprctl clients -j
   ```

2. Compare its `class` and `title` with the profile fields
   `minecraft.windowClassRegex` and `minecraft.windowTitleRegex`:

   - Neither set: any window is accepted.
   - One set: it must match.
   - Both set: both must match.

   A wrong second pattern rejects a window even when the first one matches. See
   [Configuration](./004-configuration.md) and [../CONFIG.md](../CONFIG.md).

3. Make sure the wrapper is configured. The wrapper records the window address
   that modes and the observer follow:

   - PrismLauncher: enable
     `minecraft.prismLauncher.autoReplaceWrapperCommand.enabled`, or set the
     wrapper manually in the launcher. See
     [PrismLauncher and Minecraft setup](./010-prismlauncher.md).
   - MCSR Launcher: enable `minecraft.mcsrLauncher.manageWrapper` (or configure
     the wrapper yourself). See the MCSR Launcher section in
     [Configuration](./004-configuration.md).

   If the launcher is running, hyprmcsr skips the wrapper update and reports
   `PrismLauncher is running and must be closed before updating the wrapper
   command`. Close the launcher and retry, or use `hyprmcsr session start
   --close-prism`.

4. For the MCSR backend, check `minecraft.mcsrLauncher.baseDir` and
   `minecraft.mcsrLauncher.launcher`. `hyprmcsr instances --json` lists what the
   active backend can see.

The wrapper waits up to 20 seconds for the window. If Minecraft starts later,
restart the session after the game window exists.

## Audio is not split

Audio splitting is disabled by default. Check PipeWire and the configured sink
first:

```bash
pactl info
pactl list sinks short
pactl get-default-sink
```

Then enable the splitter with the sink name (not the friendly display name):

```bash
hyprmcsr setup-audio-splitter enable <device>
hyprmcsr setup-audio-splitter enable --restart
hyprmcsr setup-audio-splitter disable
```

- `enable` without a device uses the current default output sink.
- If the default sink changes later, re-run `enable` with the new sink.
- `pactl` is required for sink detection. The daemon reports audio failures with
  the `Audio` error kind. See [../DAEMON.md](../DAEMON.md).
- The detailed setup and the GUI controls are in
  [Audio splitting](./011-audio-splitting.md).

## Keybinds or mode switching do not work

- Confirm that Hyprland is running and `hyprctl` works; it is the only required
  runtime dependency (`hyprmcsr deps --json`).
- Check the installed binds and the current mode:

  ```bash
  hyprmcsr binds list --json
  hyprmcsr mode get --json
  ```

- Look for conflicts with your Hyprland configuration or with other system
  shortcuts.
- `mode set` can report `mode switch ignored: <reason>` instead of an error. The
  common reasons are `binds disabled`, `wall lock active`, and
  `live state unreadable` or `live state invalid or mid-write`. The wall lock is
  the short guard after entering the SeedQueue wall; wait for it to expire or
  toggle binds. See [Keybinds and modes](./012-keybinds-and-modes.md).
- Use `hyprmcsr mode apply <mode>` to apply a mode exactly for testing, without
  the toggle semantics.
- `mode set --force` (or `HYPRMCSR_FORCE_MODE=1`) bypasses the keypress and
  wall-lock guard only. It does **not** bypass the monitor-scale size check. If
  a size is rejected because it exceeds the physical-pixel limit or has a
  non-integer logical size at the monitor scale, choose a valid size for that
  scale instead.

Mode switching in the GUI is deliberately hotkey-only; the GUI edits modes and
binds but has no mode-switch buttons.

## Input remapper not working

hyprmcsr does not run an input remapper itself. It runs the commands in your
profile, so the remapper must be installed, executable, started from `onStart`
and stopped from `onDestroy`. The archived guide's tip still applies: check
group membership and permissions for the user that runs the daemon. For example,
evdev-based tools usually need access to the input devices and may require the
`input` group; log out and back in after changing groups.

The daemon has no controlling terminal, so a remapper command that calls `sudo`
only works with a matching `NOPASSWD` rule. See [Kanata](./014-kanata.md) and the
"Commands and sudo" section in [../CONFIG.md](../CONFIG.md).

## Old tips

> **Historical / needs updating:** the archived troubleshooting page is a short
> Bash-era list: check `windowClassRegex`, make sure PipeWire is running and the
> virtual sink exists, check that `hyprctl` works and binds do not conflict, and
> check group membership for the input remapper. Those checks are still useful
> directions, but the old shell commands, script names and error strings do not
> apply to the Rust build. Use the CLI/daemon checks above, and see the error
> kinds and codes in [../DAEMON.md](../DAEMON.md) instead.

## More

- [CLI](./002-cli.md) — commands and flags.
- [Usage](./003-usage.md) — session lifecycle and helper commands.
- [Configuration](./004-configuration.md) — profile fields and launcher
  settings.
- [../CONFIG.md](../CONFIG.md) — full profile/repository contract.
- [../DAEMON.md](../DAEMON.md) — RPC methods, events and error kinds.
- [Further reading and links](./021-links.md) — external documentation.
