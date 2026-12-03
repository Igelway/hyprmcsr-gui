# Audio splitting

The audio splitter writes a PipeWire configuration with loopback modules for a
game output and a Discord output. It requires `pactl` from PipeWire's PulseAudio
compatibility layer.

```bash
hyprmcsr setup-audio-splitter enable
hyprmcsr setup-audio-splitter disable
hyprmcsr setup-audio-splitter enable my-sink-name
```

Without an action the command prompts for enable or disable. The optional
device is the PipeWire sink to use as the playback target; when omitted the
current default sink is used.

The configuration is written to:

```text
${XDG_CONFIG_HOME:-$HOME/.config}/pipewire/pipewire.conf.d/split-audio.conf
```

Disabling removes that file. After a change, hyprmcsr can restart PipeWire when
you confirm the prompt, or you can pass `--restart` to restart immediately or
`--no-restart` to skip the question.
