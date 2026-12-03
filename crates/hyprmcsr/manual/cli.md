# Command-line interface

Run `hyprmcsr` without a subcommand to print help. `-h`/`--profile` selects the
hyprmcsr profile exactly like the Bash reference; it is not the help flag
(`--help` is). `-p PROFILE` sets `PROFILE` for command conditions.

## Quick start

```bash
# create/configure a profile (interactive)
hyprmcsr -h default setup

# start a session in the foreground; Ctrl+C destroys it
hyprmcsr -h default run

# headless / background
hyprmcsr -h default daemon start
hyprmcsr -h default session start
hyprmcsr -h default status --json
hyprmcsr -h default session stop
hyprmcsr -h default daemon stop
```

The CLI auto-starts the per-profile daemon when its socket is missing.

## Machine-readable output

These commands accept `--json`:

`status`, `profiles`, `instances`, `deps`, `version`, `config validate`,
`daemon status`, `session start`, `session stop`, `session status`,
`binds list`, `mode get`, `mode apply`, `state get`, `state watch` and
`observe`.

## Other commands

- `setup` writes a profile after an interactive prompt.
- `run` starts a session and waits for Ctrl+C.
- `destroy` ends the current session.
- `delete-old-worlds <regex> <keep>` deletes matching Minecraft worlds.
- `run-jar <name> [args...]` downloads and runs a JAR from `repositories.json`.
- `setup-audio-splitter` enables or disables PipeWire audio splitting; see
  `hyprmcsr man audio`.
- `check-dependencies` prints the dependency report.
- `config validate|get|set` reads or edits profile values without discarding
  unknown fields.
- `mode get|set|apply` reads or changes the current window mode; see
  `hyprmcsr man modes`.
- `man [topic]` prints this manual; `man --list` lists the topics.
- `version [--json]` prints the version and optional git commit.
