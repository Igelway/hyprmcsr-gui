# PrismLauncher and Minecraft setup

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

PrismLauncher is one supported way to manage your Minecraft instances.
**MCSR Launcher is a fully supported alternative**, selected with
`minecraft.launcher: "mcsr"`. Nothing on this page requires PrismLauncher when
you use the MCSR backend; instance discovery, optional auto-launch, wrapper
management and the observer all work with both backends. See
[Configuration](./004-configuration.md) and [../CONFIG.md](../CONFIG.md) for the
exact fields.

PrismLauncher works both natively and as a Flatpak. Native is recommended
because Flatpak adds file-access and integration limits. The full Flatpak guide
is part of a later documentation batch; until then, the supported switches are
described in [../CONFIG.md](../CONFIG.md) and the packaging note in
[../PACKAGING.md](../PACKAGING.md).

## Installation (native)

Install PrismLauncher with your distribution's package manager. For example:

```bash
# Fedora
sudo dnf install prismlauncher

# Arch Linux
sudo pacman -S prismlauncher

# Ubuntu/Debian
sudo apt install prismlauncher
```

For Flatpak, set `minecraft.prismLauncher.flatpak` to `true`. hyprmcsr then
uses `flatpak run org.prismlauncher.PrismLauncher`, the Flatpak data directory
and the matching launch command. Native installation remains the recommended
option.

## LWJGL version

For best compatibility with modern Linux systems, Wayland and input handling,
use the latest stable LWJGL (Lightweight Java Game Library) in your
PrismLauncher Minecraft instance.

1. Open PrismLauncher and select your Minecraft instance.
2. Click **Edit Instance**.
3. Go to **Version** → **LWJGL Version**.
4. Select the latest available LWJGL version (preferably 3.3.x or newer).
5. Save and launch Minecraft again.

This is launcher guidance. hyprmcsr does not read or enforce the LWJGL version.

## Java version and JVM flags

For performance and compatibility, the archived guide recommends:

- Open the instance settings in PrismLauncher.
- Enable a custom Java version for the instance.
- Disable the Java compatibility check.
- Use a preinstalled Java (preferably GraalVM or any modern JDK, Java 21+
  recommended). For the system Java use `/usr/bin/java`.
- For JVM flags, see the recommendations in
  [Osh's video at 4:40](https://youtu.be/OEpZlv6cQsI?si=Pv2prKsP1xYSzXIc&t=280).

These are user launcher settings, not hyprmcsr profile fields.

## Launcher backend and instance selection

`minecraft.launcher` selects the backend and defaults to `"prism"`:

- `"prism"` — PrismLauncher (native or Flatpak).
- `"mcsr"` — MCSR Launcher.

The GUI **Profile** tab has the same choice. It shows the PrismLauncher fields
for Prism and the MCSR fields (base folder, launcher JAR/command, instance,
auto-launch and wrapper switches) for MCSR.

### Instance ID and `instanceIdScript`

- **`minecraft.prismLauncher.instanceId`** is the instance folder name, for
  example `1.16.1` (as found under
  `~/.local/share/PrismLauncher/instances/`), not the display name shown in
  PrismLauncher.
- **`minecraft.prismLauncher.instanceIdScript`** is a shell command whose
  output is the instance ID. It wins over `instanceId`. It runs through
  `bash -lc` with the command environment plus `PRISM_PREFIX`. A script may
  print several instance IDs, one per line.

Use `instanceIdScript` when the instance depends on the profile or another
runtime condition.

### Data directory priority

hyprmcsr resolves the PrismLauncher data directory in this order:

1. `minecraft.prismLauncher.prismPrefix`
2. `minecraft.prismLauncher.flatpak` →
   `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`
3. `minecraft.prismPrefix` (deprecated)
4. `~/.local/share/PrismLauncher`

### Auto-launch

Set `autoLaunch: true` to start the instance when a session starts:

```json
"minecraft": {
  "prismLauncher": {
    "instanceId": "1.16.1",
    "autoLaunch": true
  }
}
```

This is equivalent to running `prismlauncher -l "1.16.1"` (or the Flatpak
equivalent) automatically on start. `autoLaunch` defaults to `false`.

### Wrapper command

hyprmcsr can configure the PrismLauncher wrapper command for the selected
instances. The wrapper is what lets the session follow the launched instance
and apply hooks.

**Automatic configuration (recommended).** Set
`autoReplaceWrapperCommand.enabled` to `true`:

```json
"minecraft": {
  "prismLauncher": {
    "autoReplaceWrapperCommand": {
      "enabled": true,
      "innerCommand": "obs-gamecapture"
    },
    "instanceId": "1.16.1"
  }
}
```

Without an inner command, use only the hyprmcsr wrapper:

```json
"minecraft": {
  "prismLauncher": {
    "autoReplaceWrapperCommand": {
      "enabled": true
    },
    "instanceId": "1.16.1"
  }
}
```

When automatic configuration is enabled, **do not** also set a wrapper script
manually in the PrismLauncher GUI; it will be overwritten.

**Manual configuration.** Omit `autoReplaceWrapperCommand` or set `enabled` to
`false`, then configure the wrapper in the PrismLauncher GUI. The wrapper chain
must include `hyprmcsr -h <profile> instance-wrapper`.

The wrapper is written as
`hyprmcsr -h <profile> instance-wrapper [innerCommand]`. If PrismLauncher is
running, the wrapper update is skipped with a warning. Close the launcher and
retry, or use `--close-prism` with `session start` (the GUI offers the same
action).

### MCSR Launcher alternative

To use MCSR Launcher instead, set `minecraft.launcher` to `"mcsr"` and fill in
`minecraft.mcsrLauncher`:

- **`baseDir`** (required): the folder that contains `launcher/`. Sessions run
  with this as the working directory because MCSR resolves its base directory
  from the process working directory.
- **`launcher`** (required): a `.jar` path (run as `java -jar …`) or a command
  such as `java -jar MCSRLauncher.jar`.
- **`instanceId`**: required when `autoLaunch` is `true`.
- **`autoLaunch`** (default `false`).
- **`manageWrapper`** (default `false`): write the
  `hyprmcsr … instance-wrapper` string into the instance's
  `options.wrapperCommand`.
- **`wrapperInnerCommand`**: optional command placed after `instance-wrapper`.

Instances are read from `<baseDir>/launcher/instances/<id>/instance.json`.
`hyprmcsr instances` lists the active backend's instances. See
[../CONFIG.md](../CONFIG.md) for the full contract.

> **Historical / needs updating:** the archived guide points to
> `example.default.profile.json` and the old `instance_wrapper.sh` script. The
> Rust project has neither: profiles come from `hyprmcsr setup` or the GUI, and
> the wrapper is `hyprmcsr … instance-wrapper`. The archived page also shows
> `prismLauncher` at the top level; in the current schema it lives under
> `minecraft.prismLauncher`.

## Download mods

You can download and update the recommended mods and helper tools for your
instance with [modcheck](https://github.com/tildejustin/modcheck). See
[JAR download](./015-jar-download.md) for `hyprmcsr run-jar` and the
`repositories.json` format.

---

Continue with [Audio splitting](./011-audio-splitting.md).
