# Installation and setup

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

This page explains how to install the Rust build of hyprmcsr and create the
first profile. For switching an existing Bash installation, see
[../MIGRATION.md](../MIGRATION.md). For the exact build/release flow, see
[../PACKAGING.md](../PACKAGING.md).

## Requirements

### Building from source

- Rust **1.85** or newer (edition 2024). CI/latest is newer.
- `cargo` and the usual build tools.
- Optional: `just` for the workspace recipes (`just check`, `just package`).
- Optional for packaging: `dpkg-deb` (`.deb`) and `appimagetool` (AppImage).

### Running

- **Required:** `hyprctl` (Hyprland IPC). It is the only hard runtime
  dependency of the Rust build.
- **Optional, depending on the profile:**
  - `prismlauncher`, or `flatpak` when PrismLauncher is installed via Flatpak.
  - **MCSR Launcher** as a beta alternative to PrismLauncher
    (`minecraft.launcher: "mcsr"`, audited against 0.9.0-beta). It does not
    need PrismLauncher.
  - `java` for `run-jar`, for a `.jar`-based MCSR Launcher, and for
    `MCSRLauncher.jar`.
  - `pactl` for the audio splitter and sink detection.
  - `git` for self-updating a git checkout.

Both backends support instance discovery, optional auto-launch, wrapper
management and the observer. The MCSR Launcher backend is beta: its on-disk
schema and launch flags can change between launcher releases, so re-check the
fields after updating it. On Linux the launcher commonly needs its JavaFX start
script (`--module-path`, `-Dprism.order=sw`); see
[PrismLauncher and MCSR Launcher](./010-prismlauncher.md). The exact fields and
defaults are documented in [../CONFIG.md](../CONFIG.md) under the
`minecraft.launcher` and `minecraft.mcsrLauncher` sections.

Run `hyprmcsr check-dependencies` (text) or `hyprmcsr deps --json` to see the
current status. The `deps` report is also shown in the GUI System tab.

> **Historical / needs updating:** the archived Bash guide lists `jq` and
> `inotifywait` as requirements. Neither is a runtime dependency of the Rust
> build, which replaces them with native code. Do not install them for hyprmcsr
> itself; keep them only if another tool in your profile needs them.

## Install

### Option A: packaged release

Releases are tag-driven and publish `.deb` and (when the tooling is available)
AppImage artifacts on the
[releases page](https://github.com/Igelway/hyprmcsr-gui/releases).

A `.deb` installs `/usr/bin/hyprmcsr` (CLI and daemon) and
`/usr/bin/hyprmcsr-gui`. Its declared dependencies include Hyprland, Vulkan and
the usual Wayland/X11 client libraries; see
[../PACKAGING.md](../PACKAGING.md) for the full list.

```bash
sudo dpkg -i hyprmcsr_<version>_<arch>.deb
```

The AppImage bundles the GUI; it still needs the host's Vulkan driver. Make it
executable and run it:

```bash
chmod +x hyprmcsr-<version>-x86_64.AppImage
./hyprmcsr-<version>-x86_64.AppImage
```

### Option B: build from source

```bash
git clone https://github.com/Igelway/hyprmcsr-gui.git
cd hyprmcsr-gui
cargo build --release
```

This builds the CLI, the daemon and the GUI. Install the CLI into a directory on
your `PATH`, for example:

```bash
install -m755 target/release/hyprmcsr ~/.local/bin/hyprmcsr
```

To build only the GUI, run `cargo build -p hyprmcsr-gui`. To build a `.deb` (and
an AppImage when `appimagetool` is installed), run `just package` or
`./packaging/package.sh`. The artifacts land in `packaging/dist/`.

## Add hyprmcsr to your PATH

- A `.deb` install puts the binaries in `/usr/bin`, which is normally already on
  `PATH`.
- A manual install to `~/.local/bin` requires that directory on `PATH`:

  ```bash
  export PATH="$PATH:$HOME/.local/bin"
  ```

  Add the line to your shell profile (for example `~/.bashrc` or `~/.zshrc`) to
  make it permanent.

The GUI finds the `hyprmcsr` CLI in `PATH` (or via `HYPRMCSR_BIN`) so it can
auto-start the daemon. During development it prefers the workspace-built
`target/debug|release/hyprmcsr` over an older installed binary.

## Create the configuration files

Configuration lives in:

```
${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr
```

Create the repository file and a profile interactively:

```bash
hyprmcsr -h default setup
```

- `-h <profile>` selects the profile name (here `default`). Without it the
  default profile is used.
- `setup` writes `repositories.json` if it does not exist. It uses a built-in
  template and migrates a legacy `config.json` when present.
- It writes `<profile>.profile.json` from the built-in profile template and
  asks for the backend first: PrismLauncher or MCSR Launcher. The default is
  preselected from launcher detection, but you still choose.
- For PrismLauncher it prompts for Flatpak, instance, state observation,
  auto-launch and the wrapper command.
- For MCSR Launcher it prompts for the base folder (the folder that contains
  `launcher/`), the launcher `.jar`/start script/full command, the instance,
  state observation, auto-launch and wrapper management. The base folder and
  launcher are detected from the current directory and common install paths and
  shown as defaults; nothing is written silently.
- `--base-profile <name>` starts from an existing profile instead of the
  template.
- `--force` rewrites without asking first.

The GUI creates a `default` profile automatically from the built-in template
on a fresh first start (normal/fullscreen default, `tall`, `wide` and
`boat-eye` modes with their hotkeys). The profile is a normal, editable and
deletable profile. Further profiles created in the **Profile** tab start from
the same template; change modes or bindings in the GUI Modes/Advanced tabs or
the profile JSON. The Profile tab has a **Detect** action for the MCSR base
folder and entry point.

For MCSR Launcher, a start script used as the launch entry point must forward
its arguments (`"$@"`); otherwise MCSR ignores `--launch`. On Linux, either use
such a script or put the full JavaFX command in `minecraft.mcsrLauncher.launcher`
(see [../CONFIG.md](../CONFIG.md) and [PrismLauncher and MCSR
Launcher](./010-prismlauncher.md)).

> **Historical / needs updating:** the archived guide says configuration files
> are created automatically on the first `hyprmcsr run`. In the Rust build
> `run` expects an existing profile and fails if it is missing. Create the
> profile first with `hyprmcsr setup` or the GUI.

Use `-h <profile>` (or the GUI profile selector) for additional profiles. The
`-p <profile>` flag is different: it sets the `PROFILE` value used by command
conditions (for example coop variants).

## Updating hyprmcsr

Check whether a newer release exists:

```bash
hyprmcsr update --check
hyprmcsr update --check --json
```

Then update the way you installed it with `hyprmcsr update`. The command detects
a source checkout, AppImage, `.deb` or package-manager install and never
overwrites distro-managed files:

- **Source checkout:** fetch tags and check out the release tag. The worktree
  must be clean; rebuild with `cargo build --release`.
- **AppImage:** download, verify the SHA-256, set the executable bit and replace
  the AppImage atomically, keeping a `.previous` backup.
- **`.deb`:** download and verify it, then print the install command. Add
  `--install` to run it through an explicit `pkexec` prompt.
- **Package-manager install:** print the matching upgrade command only.
- **Unknown install:** download nothing automatically; use the release page.

Every download is HTTPS and must match the release's `SHA256SUMS`. Applying an
update refuses to run while a **session** is running; end it first with
`hyprmcsr -h <profile> session stop`. An idle daemon does not block the update:
it restarts itself once the new binary is in place. A manual stop is only needed
when the daemon was started from a different binary.

See [Updating hyprmcsr](./017-updates.md) for all options, the JSON fields and
rollback instructions.

> **Historical / needs updating:** the archived guide describes `hyprmcsr
> update` as a helper that downloads a release tarball and requires `curl`,
> `tar` and `jq`. The Rust command uses native HTTP code and verifies checksums;
> do not follow the old dependency note.

## Permissions

- Packaged binaries and files built by `cargo build` are already executable. No
  `chmod` step is needed.
- If you copy scripts or helpers yourself, make sure they are executable.
- The daemon has no controlling terminal, so `sudo` can never prompt for a
  password there. A profile command that calls `sudo` only works with a
  matching `NOPASSWD` sudoers rule, or when run outside the daemon from a
  terminal. See the "Commands and sudo" section in
  [../CONFIG.md](../CONFIG.md).

> **Historical / needs updating:** the archived guide asks you to run `chmod +x`
> over an extracted `bin/` directory. The Rust project has no such `bin/`
> directory; the package and Cargo build already set the executable bit.

## More

- [CLI](./002-cli.md) — the current commands and flags.
- [Usage](./003-usage.md) — starting, stopping and using hyprmcsr in practice.
- [Configuration](./004-configuration.md) — the two configuration files.
- [../MIGRATION.md](../MIGRATION.md) — coming from the Bash version.
- [../PACKAGING.md](../PACKAGING.md) — packaging and release details.
