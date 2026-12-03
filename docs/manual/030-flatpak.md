# Flatpak

> **Flatpak is not recommended** for PrismLauncher or OBS. File access,
> integration and wrapper handling are more fragile than with native packages.
> Use native packages if possible. The MCSR Launcher backend avoids
> PrismLauncher and this setup entirely.

## PrismLauncher

```bash
flatpak install flathub org.prismlauncher.PrismLauncher
```

Set `minecraft.prismLauncher.flatpak` to `true`. hyprmcsr then uses
`flatpak run org.prismlauncher.PrismLauncher` and the Flatpak data directory.

Data-directory priority:

1. `minecraft.prismLauncher.prismPrefix`
2. `minecraft.prismLauncher.flatpak` →
   `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`
3. `minecraft.prismPrefix` (deprecated)
4. `~/.local/share/PrismLauncher`

See [../CONFIG.md](../CONFIG.md) and
[PrismLauncher and Minecraft setup](./010-prismlauncher.md).

## Host access

Use [FlatSeal](https://flathub.org/apps/com.github.tchx84.Flatseal) or
`flatpak override` to grant access to:

- the state directory (`stateDir` or the runtime fallback in
  [../CONFIG.md](../CONFIG.md));
- the host `hyprmcsr` binary, because the wrapper points at its absolute path;
- the PrismLauncher data directory, the instance folder and any custom Java.

If the launcher is running, the wrapper update is skipped. Close it and retry,
or use `hyprmcsr session start --close-prism`. See
[../PACKAGING.md](../PACKAGING.md).

## OBS

```bash
flatpak install flathub com.obsproject.Studio
```

`com.obsproject.Studio` is the Flatpak ID. hyprmcsr does not configure OBS;
profile hooks only start or control it. Flatpak capture and
`obs-vkcapture`/`obs-gamecapture` are more complicated, so native OBS is
recommended. See [OBS setup](./013-obs-setup.md).

## Requirements

The Rust build does not need `jq`, `curl`, `realpath`, `setsid` or
`inotifywait`. Only `hyprctl` is required; `pactl`, `java`, PrismLauncher or
`flatpak` are optional and profile-dependent. See [Usage](./003-usage.md) and
[../CONFIG.md](../CONFIG.md).

## MCSR Launcher instead

Set `minecraft.launcher` to `"mcsr"` and fill in `minecraft.mcsrLauncher`
(`baseDir`, `launcher`, optional `instanceId`, `autoLaunch`, `manageWrapper`).
This avoids PrismLauncher and Flatpak. See
[Configuration](./004-configuration.md) and
[PrismLauncher and Minecraft setup](./010-prismlauncher.md).

## More

```bash
hyprmcsr deps --json
hyprmcsr config validate
hyprctl clients -j
```

See [Troubleshooting](./020-troubleshooting.md) for the general checks.
