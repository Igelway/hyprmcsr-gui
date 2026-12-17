# Updating hyprmcsr

hyprmcsr can check GitHub releases, compare versions with semver and update the
way the current installation was packaged. It is explicit: it never checks in
the background and never installs an unverified download.

```bash
hyprmcsr update --check            # human-readable check
hyprmcsr update --check --json     # stable machine-readable result
hyprmcsr update                    # apply, according to the install kind
```

The GUI has a **Check for updates** button on the main window. When a newer
release exists it shows a sticky **Update available** toast card; applying an update is
still done with the CLI so the install kind and consent are explicit.

## What the check reports

`--check --json` returns at least:

| Field | Meaning |
|---|---|
| `current` | Version embedded at build time (`git describe`/Cargo). |
| `latest` | Highest release allowed by the channel, pin and skip settings. |
| `available` | `latest` is newer than `current` (semver). |
| `prerelease` | Whether `latest` is a prerelease. |
| `install_kind` | `git`, `appimage`, `deb`, `package-manager` or `unknown`, with the detected path/package. |
| `asset` | Release asset that would be installed, when one applies. |
| `checksum_asset` | Whether the release ships `SHA256SUMS`. |
| `release_url` | Release page, when GitHub provides one. |
| `note` | Pin/skip explanation, when relevant. |
| `recommendation` | Next action for this install kind. |

The check only calls `https://api.github.com`. Results are cached for ten
minutes to stay well below the unauthenticated GitHub API rate limit; pass
`--refresh` to force a request. A rate-limit response produces an explicit
error instead of a generic HTTP failure.

### Options

| Option | Effect |
|---|---|
| `--prerelease` | Include prereleases. Stable releases are the default. |
| `--pin <version>` | Never offer a version newer than `<version>`. |
| `--skip <version>` | Ignore that exact version and fall back to the next lower one. |
| `--refresh` | Ignore the check cache. |
| `--install` | For a detected `.deb`, run the explicit `pkexec` install. Without it the verified file is downloaded and an exact command is printed. |

The same settings can be supplied through the environment:
`HYPRMCSR_UPDATE_PRERELEASE=1`, `HYPRMCSR_UPDATE_PIN=0.3.0`,
`HYPRMCSR_UPDATE_SKIP=0.4.0`, and `HYPRMCSR_UPDATE_REPO=owner/repo` (the last
one also selects a fork's releases). An optional `GITHUB_TOKEN` or
`HYPRMCSR_GITHUB_TOKEN` raises the API rate limit; it is sent only to
`api.github.com` and is never printed.

## Install kinds and what apply does

### Git checkout

The existing fetch-and-checkout flow is kept:

1. Refuse if the worktree has local changes.
2. `git fetch --tags origin`.
3. Check out the release tag.
4. Tell you to rebuild with `cargo build --release`; idle daemons restart
   themselves once the new binary is in place.

An installed binary that is not inside a checkout is never treated as source.

### AppImage

1. Download the matching `.AppImage` asset to a temporary file next to the
   current AppImage.
2. Verify its SHA-256 against the release's `SHA256SUMS` asset.
3. Set the executable bit.
4. Replace the AppImage atomically with `rename(2)`.
5. Keep the previous file next to it as `.<name>.previous`.

If verification or replacement fails, the current AppImage is left untouched.
To roll back after a bad update:

```bash
mv .hyprmcsr.AppImage.previous hyprmcsr.AppImage
```

### `.deb`

1. Download the matching `.deb` to
   `${XDG_CACHE_HOME:-$HOME/.cache}/hyprmcsr/updates/`.
2. Verify its SHA-256 against `SHA256SUMS`.
3. **By default**, print the exact install command and stop.

With `--install`, and only then, hyprmcsr runs that command through `pkexec` so
the desktop asks for authorisation. It never calls `sudo` and never prompts from
the daemon. Debian/Ubuntu installs use `apt-get install -y <file>` so declared
dependencies are resolved; `dpkg -i` is the fallback.

### Package-manager installs

Installs owned by `pacman`, `rpm`/`dnf` or another package manager are never
modified. hyprmcsr prints the manager-appropriate upgrade command, for example
`sudo pacman -Syu hyprmcsr`.

### Unknown installs

If the binary is a plain file outside a checkout, an AppImage or a package
database, hyprmcsr only reports the release and tells you to install it
manually. It does not overwrite the file.

## Security and safety

- All downloads must be HTTPS.
- Every artifact must have a matching SHA-256 entry in the release's
  `SHA256SUMS`; a missing checksum is a hard error, not a warning.
- Downloads are written to a temporary file, verified, and only then moved into
  place. A failed verification removes the temporary file.
- No telemetry is sent. The only network requests are the GitHub release/API
  reads and the selected asset download.
- Secrets (tokens) are read from the environment and never logged or committed.
- Applying an update refuses to run while a hyprmcsr **session** is running;
  idle daemons are fine. End the session first
  (`hyprmcsr -h <profile> session stop`). Once the binary is replaced an idle
  daemon restarts itself; a running Minecraft session keeps using the old
  binary until the session is stopped.
- Offline or rate-limited checks report the network error and leave the install
  unchanged.

## Release trust root

Releases attach a `SHA256SUMS` file generated by `packaging/package.sh` and
published by the release workflow. The updater trusts the GitHub release over
HTTPS plus that checksum file. Detached signatures (minisign/GPG) are not
required yet; see [../PACKAGING.md](../PACKAGING.md) for the release contract.
