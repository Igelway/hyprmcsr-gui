# Audio splitting

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

hyprmcsr uses PipeWire loopback modules to split Minecraft audio into separate
virtual devices. Splitting is **disabled by default**.

The command writes a PipeWire configuration fragment under
`${XDG_CONFIG_HOME:-$HOME/.config}/pipewire/pipewire.conf.d/` and needs `pactl`
to detect sinks. See [../CONFIG.md](../CONFIG.md) for the general path rules.

## Enabling audio splitting

```bash
hyprmcsr setup-audio-splitter enable
```

With no device, hyprmcsr detects the current default output sink and configures
PipeWire to create the virtual devices. To target a specific playback sink:

```bash
hyprmcsr setup-audio-splitter enable <device>
```

`<device>` is a PipeWire/PulseAudio sink name as reported by `pactl`, not a
friendly display name. Use `pactl list sinks short` to inspect your system.

After the change, the command asks whether to restart PipeWire. Pass
`--restart` to restart without asking, or `--no-restart` to never restart:

```bash
hyprmcsr setup-audio-splitter enable --restart
hyprmcsr setup-audio-splitter disable --no-restart
```

## Usage

- When Minecraft starts, its audio is moved to the virtual device **GameSound**.
- In OBS, select **GameSound** as the audio source for clean game audio.
- In Discord, set your output device to **DiscordSound** to route Discord audio
  into its own virtual output.
- This lets you record or stream game audio and Discord audio as separate
  sources in OBS.

## Disabling audio splitting

```bash
hyprmcsr setup-audio-splitter disable
```

This removes the virtual outputs (`GameSound`, `DiscordSound` and the generated
PipeWire configuration fragment).

You can switch the playback target at any time by running
`hyprmcsr setup-audio-splitter enable <new-device>`.

## Daemon and GUI

The daemon exposes the same operation as `audio.status`, `audio.enable` and
`audio.disable`; see [../DAEMON.md](../DAEMON.md) for the method signatures.
The GUI **System** tab offers the enabled/disabled state, sink selection and the
enable/disable actions, including the PipeWire restart prompt.

## Troubleshooting

If audio is not split, check that PipeWire (and `pipewire-pulse`/`pactl`) is
running and that the configured target sink exists. A dedicated troubleshooting
page is part of a later documentation batch; the daemon error kinds are listed
in [../DAEMON.md](../DAEMON.md).

> **Historical / needs updating:** the archived guide describes the splitter as
> a shell-script workflow. The Rust build performs the same change through
> `hyprmcsr setup-audio-splitter` and the daemon `audio.*` methods; do not
> copy the old shell commands.

---

Continue with [Keybinds and modes](./012-keybinds-and-modes.md).
