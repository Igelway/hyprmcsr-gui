# JAR download and optional tools

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

hyprmcsr can download and update the JAR tools for a speedrun setup with
`hyprmcsr run-jar`.

## How it works

- JARs are defined in `repositories.json` under the `jar` object.
- `hyprmcsr run-jar <jar-name>` downloads the JAR from the latest GitHub release
  when it is missing.
- Updates happen automatically: when a newer release is available, hyprmcsr
  downloads it and removes the old version.
- `repositories.json` lives next to the profiles in
  `${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr`. The JARs are stored under
  `downloadRoot`, which defaults to
  `$XDG_DATA_HOME/hyprmcsr/downloads` (usually
  `~/.local/share/hyprmcsr/downloads`). See [../CONFIG.md](../CONFIG.md).

## Configuration format

```json
{
  "jar": {
    "modcheck": "tildejustin/modcheck",
    "Ninjabrain-Bot": "Ninjabrain1/Ninjabrain-Bot",
    "NinjaLink": "DuncanRuns/NinjaLink",
    "PaceMan-Tracker": "PaceMan-MCSR/PaceMan-Tracker",
    "Map-Check": "cylorun/Map-Check"
  }
}
```

`hyprmcsr setup` writes this built-in template when `repositories.json` does not
exist (and migrates a legacy `config.json` when present). Unknown top-level
fields are preserved.

Name lookup is case-insensitive exact first, then a unique case-insensitive
prefix. This is what allows short names:

```bash
hyprmcsr run-jar ninja      # error: the prefix is ambiguous
hyprmcsr run-jar ninjal     # matches NinjaLink, the only match
hyprmcsr run-jar ninjabrain # matches Ninjabrain-Bot
```

An ambiguous prefix is an error rather than a guess.

## Starting tools in a session

Reference the JAR names from `repositories.json` in `onStart`. Use the
`$HYPRMCSR` variable so the running binary is used:

```json
"onStart": [
  "$HYPRMCSR run-jar Ninjabrain-Bot",
  "$HYPRMCSR run-jar NinjaLink"
]
```

The GUI **Programs** tab lists run-jar programs and toggles them in `onStart`.
The GUI **Tools & Repos** tab adds, renames/edits and deletes `jar` entries
through the daemon and shows the installed JARs and their GitHub links.

## Ninjabrain Bot, NinjaLink, PaceMan-Tracker

[Ninjabrain Bot](https://github.com/Ninjabrain1/Ninjabrain-Bot),
[NinjaLink](https://github.com/DuncanRuns/NinjaLink) and
[PaceMan-Tracker](https://github.com/PaceMan-MCSR/PaceMan-Tracker) are examples
of JARs you may want in the `onStart` section of your profile.

## ModCheck

[ModCheck](https://github.com/tildejustin/modcheck) downloads and updates the
mods of your Minecraft instance. Run it at any time with:

```bash
hyprmcsr run-jar modcheck
```

This launches the ModCheck GUI. `run-jar` needs `java`; see
[Installation and setup](./001-install-and-setup.md).

## Optional tools

You can use additional tools in `onStart`, `onEnter`, `onExit` or custom binds,
for example:

- [**razer-cli**](https://github.com/lolei/razer-cli) — command-line tool to
  set DPI and other settings for Razer mice.
- [**obs-cli**](https://github.com/pschmitt/obs-cli) — command-line client for
  OBS Studio to control scenes, sources and more.

These are user-installed programs, not hyprmcsr dependencies. Add them to the
profile commands as needed; see [Configuration](./004-configuration.md).

> **Historical / needs updating:** the archived guide points to an
> `example.repositories.json` file in the repository and shows bare
> `hyprmcsr run-jar …` commands. The Rust repository has no example files; use
> the built-in template written by `hyprmcsr setup` (or the GUI Tools & Repos
> tab), and prefer `$HYPRMCSR run-jar …` in profile commands.

---

Continue with [Boat Eye](./016-boateye.md).
