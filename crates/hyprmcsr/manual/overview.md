# hyprmcsr manual

hyprmcsr is a Rust rewrite of the Bash `hyprmcsr` toolkit for Minecraft
speedrunning on Linux with Hyprland. It manages profiles, window modes,
Hyprland binds, session state, launcher integration and related tools through a
CLI and a per-profile daemon.

## Reading this manual

```bash
hyprmcsr man              # this index
hyprmcsr man --list       # topic ids and titles
hyprmcsr man <topic>      # one topic
```

Topic ids are lowercase and hyphenated so they stay stable. Aliases resolve to
the canonical topic, for example `boateye` resolves to `boat-eye`.

With no topic, `hyprmcsr man` prints this index. An unknown topic prints the
topic list and exits with status 2.

## Topics

- `cli` - command-line interface
- `configuration` - profile, repository and state files
- `modes` - window modes and switching
- `boat-eye` - the boat-eye mode
- `audio` - PipeWire audio splitting
- `troubleshooting` - common problems

This is the first slice of the manual. The full port of the archived Bash
manual follows in later changes.
