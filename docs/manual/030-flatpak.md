# Flatpak setup (PrismLauncher and OBS)

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

> **Warning:** Flatpak is **not recommended** for PrismLauncher or OBS Studio.
> File access, integration and wrapper handling are more fragile than with
> native packages. Use the native installation if possible. The MCSR Launcher
> backend avoids PrismLauncher and therefore this Flatpak setup entirely.

## Why Flatpak is problematic

- File access is restricted by default. Custom Java versions, wrapper tools and
  scripts may not work out of the box.
- The sandbox needs explicit host access for the files and programs hyprmcsr
  uses: the state directory, the `hyprmcsr` binary, the launcher data and
  instance folders, and any custom Java you use.
- `obs-gamecapture` and `obs-vkcapture` are harder to set up through the
  sandbox and may not work reliably.
- Automation that relies on the launcher wrapper, state observation or external
  tools can require additional permissions or workarounds.

These limitations are the same as in the Bash reference. The Rust build does
not add a Flatpak-specific integration layer.

## PrismLauncher

Install PrismLauncher from Flathub:

```bash
flatpak install flathub org.prismlauncher.PrismLauncher
```

Set the Flatpak switch in the profile:

```json
"minecraft": {
  "prismLauncher": {
    "flatpak": true
  }
}
```

With this switch, hyprmcsr uses `flatpak run org.prismlauncher.PrismLauncher`
and the Flatpak data directory. The data-directory priority is:

1. `minecraft.prismLauncher.prismPrefix` (if set)
2. `minecraft.prismLauncher.flatpak` →
   `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`
3. `minecraft.prismPrefix` (deprecated)
4. `~/.local/share/PrismLauncher`

A custom `prismPrefix` wins over the Flatpak default, so do not set both unless
you intend to point at a different data directory. See
[../CONFIG.md](../CONFIG.md) and
[PrismLauncher and Minecraft setup](./010-prismlauncher.md).

### Host access

Use [FlatSeal](https://flathub.org/apps/com.github.tchx84.Flatseal) (or
`flatpak override`) to grant PrismLauncher access to:

- The state directory hyprmcsr uses (`stateDir`, or the per-profile runtime
  fallback described in [../CONFIG.md](../CONFIG.md)), so the wrapper and the
  daemon can share state.
- The host `hyprmcsr` binary, because the wrapper command written into the
  instance points at the absolute path of the running binary. Without execute
  access the launcher cannot start the wrapper.
- The PrismLauncher data directory and the Minecraft instance folder, plus any
  custom Java installation you selected.

The same limitation is noted in [../PACKAGING.md](../PACKAGING.md). If the
launcher is running when a session starts, hyprmcsr skips the wrapper update;
close the launcher and retry, or use `hyprmcsr session start --close-prism`.

> **Historical / needs updating:** the archived guide also suggests placing a
> JRE under
> `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/java/<name>/bin/java`.
> That path is not part of the Rust contract and was not re-verified for this
> build. Configure Java in PrismLauncher as usual and make sure the Flatpak can
> read the installation; do not rely on the old path recipe.

## OBS Studio

Install OBS Studio from Flathub:

```bash
flatpak install flathub com.obsproject.Studio
```

`com.obsproject.Studio` is the Flatpak ID. OBS is not configured by hyprmcsr;
the profile hooks only start or control it. Flatpak makes capture and
`obs-vkcapture`/`obs-gamecapture` more complicated, so native OBS is
recommended. See [OBS setup](./013-obs-setup.md).

## Requirements

The Rust build does not need the Bash-era shell helpers. In particular, `jq`,
`curl`, `realpath`, `setsid` and `inotifywait` are **not** hyprmcsr runtime
dependencies. Do not add them for Flatpak either.

- `hyprctl` is the only required runtime dependency.
- `pactl` is optional and only needed for the audio splitter.
- `java` is optional and depends on the launcher and on `run-jar`.
- PrismLauncher or `flatpak` is optional and only relevant to the Prism backend.

See [Usage](./003-usage.md), [Installation and setup](./001-install-and-setup.md)
and [../CONFIG.md](../CONFIG.md).

> **Historical / needs updating:** the archived Flatpak page lists `jq` and
> other host tools as prerequisites for its shell scripts. The Rust build
> replaces those scripts with native code; keep such tools only if another
> program in your profile needs them.

## MCSR Launcher instead of Flatpak PrismLauncher

The MCSR Launcher backend does not use PrismLauncher or Flatpak. Set
`minecraft.launcher` to `"mcsr"` and fill in `minecraft.mcsrLauncher`
(`baseDir`, `launcher`, optional `instanceId`, `autoLaunch` and
`manageWrapper`). This avoids the sandbox and wrapper complications described
on this page. See [Configuration](./004-configuration.md),
[PrismLauncher and Minecraft setup](./010-prismlauncher.md) and
[../CONFIG.md](../CONFIG.md).

## Troubleshooting

If something does not work under Flatpak, try the native package first. Check
the dependency report, validate the profile and inspect the window:

```bash
hyprmcsr deps --json
hyprmcsr config validate
hyprctl clients -j
```

See [Troubleshooting](./020-troubleshooting.md) for the general checks and
[../PACKAGING.md](../PACKAGING.md) for the packaging note.
