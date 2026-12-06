# Troubleshooting

Start with the current state:

```bash
hyprmcsr status --json
hyprmcsr deps --json
hyprmcsr config validate
```

- `status --json` shows the session, live state, mode, binds, window, Minecraft
  root and observer.
- `deps --json` shows the tool check. Only `hyprctl` is required; the launcher
  backend, Java, `pactl` and `git` are optional.
- `config validate` reports invalid fields and deprecated keys.

The daemon restarts itself when it notices that its executable was replaced, as
soon as no session is running. If new RPC methods still fail with `-32601
unknown method`, the daemon was started from a different binary; stop it
explicitly:

```bash
hyprmcsr -h <profile> daemon stop
```

## Minecraft window not found

Check the window match and the wrapper:

```bash
hyprctl clients -j
hyprmcsr instances --json
```

- `minecraft.windowClassRegex` / `minecraft.windowTitleRegex`: unset accepts any
  window, one set must match, and if both are set both must match.
- PrismLauncher: enable
  `minecraft.prismLauncher.autoReplaceWrapperCommand.enabled`, or set the
  wrapper manually.
- MCSR Launcher: enable `minecraft.mcsrLauncher.manageWrapper` and check
  `baseDir` and `launcher`.
- Close the launcher before a session starts, or use
  `hyprmcsr session start --close-prism`; a running launcher blocks the wrapper
  update.

The wrapper waits up to 20 seconds for the window. Restart the session after
Minecraft is visible.

## Audio is not split

```bash
pactl info
pactl list sinks short
pactl get-default-sink
hyprmcsr setup-audio-splitter enable <sink>
```

Use the sink name from `pactl`, not the display name. Re-run `enable` after
changing the default sink. See [Audio splitting](./011-audio-splitting.md).

## Binds or modes do not work

```bash
hyprmcsr binds list --json
hyprmcsr mode get --json
```

- Check for conflicts with Hyprland or system shortcuts.
- `mode set` can report `mode switch ignored: <reason>`, for example
  `binds disabled`, `wall lock active` or `live state unreadable`. Wait for the
  wall lock or toggle binds.
- `hyprmcsr mode apply <mode>` applies a mode exactly for testing.
- `mode set --force` bypasses the keypress/wall-lock guard only. It does not
  bypass the monitor-scale size check; choose a valid size for that scale.
- The GUI edits modes and binds, but switching is hotkey-only.

## Input remapping does not work

hyprmcsr only runs the commands in the profile. Install the remapper, make it
executable, start it from `onStart` and stop it from `onDestroy`. The daemon user
needs access to the input devices (often the `input` group); log in again after
changing groups. If the command uses `sudo`, grant a matching `NOPASSWD` rule.
See [Kanata](./014-kanata.md) and the "Commands and sudo" section in
[../CONFIG.md](../CONFIG.md).

## More

- [Configuration](./004-configuration.md) and [../CONFIG.md](../CONFIG.md)
- [../DAEMON.md](../DAEMON.md) for RPC methods and error kinds
- [Further reading and links](./021-links.md)
