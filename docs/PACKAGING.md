# Packaging

Artifacts: `packaging/dist/`.

```bash
./packaging/package.sh
```

The script:

1. `cargo build --release` for `hyprmcsr` (CLI and daemon server), the
   native Iced GUI (`target/release/hyprmcsr-gui`) and the projector
   (`target/release/hyprmcsr-viewer`).
2. Stages `/usr/bin/{hyprmcsr,hyprmcsr-gui,hyprmcsr-viewer}`,
   `/usr/share/applications/hyprmcsr.desktop`, the icon and docs.
3. Produces a `.deb` with `dpkg-deb` (falls back to a `.tar.gz` when it is not
   installed).
4. If `appimagetool` is installed, produces an AppImage from the same tree.
5. Writes `packaging/dist/SHA256SUMS` over every `.deb`, AppImage and `.tar.gz`
   artifact. The release workflow publishes it with the other files.

The Iced GUI uses Vulkan through wgpu plus the usual Wayland/X11 client
libraries. The `.deb` declares `libvulkan1`, `libxkbcommon0`,
`libwayland-client0`, `libx11-6` and `libxcb1`; AppImage users still need the
host's Vulkan driver. The CLI and daemon have no GUI dependency and can be
packaged alone. The projector renders through EGL/GLES2 (dlopened, so nothing shows
up in `ldd`) and needs the host's EGL driver, hence the `libegl1` and
`libwayland-egl1` dependencies.

## Automated release

Releases are tag-driven: the git tag is the only version source. Cargo keeps
the placeholder version `0.0.0`; `just release` never edits it. Binaries embed
`git describe --tags --dirty` (falling back to `CARGO_PKG_VERSION`), so a
tagged build reports the tag and an edited worktree adds `-dirty`. The
`justfile` holds the short recipes:

```bash
just check            # fmt --check, clippy -D warnings, cargo test
just build            # release build of CLI, daemon and GUI
just package          # ./packaging/package.sh (.deb and AppImage)
just changelog 0.3.0  # regenerate CHANGELOG.md for the upcoming tag
just release 0.3.0    # clean tree + current changelog + checks + tag
just verify-version   # rebuild after touching a source file and check -dirty
```

`just release` refuses a dirty worktree and an existing tag. It runs
`just check`, regenerates `CHANGELOG.md` with `git-cliff --tag vX.Y.Z` and
aborts if the file changed, so the generated changelog belongs to the same
commit as the tag; commit it and rerun. It then creates the annotated tag and
pushes it. Pushing the tag starts `.github/workflows/release.yml`, which builds
the packages and attaches them to a GitHub release. Both `CHANGELOG.md` and the
release notes are generated with `git-cliff` from the Conventional Commits
between tags (`cliff.toml`); there are no hand-written entries. Release notes
cover all commits since the previous published stable GitHub release, so a
failed tag (for example a failed release check) does not hide its changes from
the next published release.

`just changelog` (without a version) regenerates `CHANGELOG.md` from the
existing tags. Both recipes require `git-cliff` to be installed.
`scripts/release.sh` has been removed.

## Update contract

`hyprmcsr update` reads the latest GitHub releases for
`Igelway/hyprmcsr-gui` (override with `HYPRMCSR_UPDATE_REPO=owner/repo`) and
compares them with the embedded `git describe` version using semver. Stable
releases are selected by default; `--prerelease` opts into prereleases. Release
assets are matched by suffix and architecture:

| Install kind | Asset | Apply behaviour |
|---|---|---|
| git checkout | none | `git fetch --tags` + checkout the release tag; dirty worktrees are refused. |
| AppImage | `*.AppImage` | Download to the same directory, verify, `chmod`, atomic replace, keep `.<name>.previous`. |
| `.deb` | `*.deb` | Download to the cache, verify, instruct; `--install` runs `pkexec apt-get`/`dpkg`. |
| package manager | none | Print the manager command only. |
| unknown | none | Print the release page; never overwrite. |

Every artifact other than an instructed package-manager update must have a
matching line in the release's `SHA256SUMS`. Missing checksums, a mismatch, a
non-HTTPS URL or an ambiguous asset selection aborts before anything is
replaced. The trust root is HTTPS + the GitHub-hosted `SHA256SUMS`; detached
minisign/GPG signatures are not part of the contract yet. If signatures are
added later, `SHA256SUMS` stays the primary checksum source.

The AppImage path is a plain atomic rename, not zsync/AppImageUpdate. Updates
refuse to run while a session is running; idle daemons restart themselves once
the binary is replaced. The check result is
cached for ten minutes to respect the GitHub API rate limit; `--refresh`
bypasses the cache. See [`docs/manual/017-updates.md`](manual/017-updates.md)
for the user-facing behaviour and rollback.

## Release checklist (manual)

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cargo build -p hyprmcsr-gui`
- [ ] `./packaging/package.sh`
- [ ] Check that `packaging/dist/SHA256SUMS` lists every artifact and that
      `sha256sum -c packaging/dist/SHA256SUMS` succeeds from that directory.
- [ ] Install the `.deb` in a clean VM; run `hyprmcsr --help`,
      `hyprmcsr version --json`, `hyprmcsr deps --json`.
- [ ] Check that `dpkg -L hyprmcsr` contains `hyprmcsr-viewer` and that
      `hyprmcsr-viewer --monitor <output> --control <path>` shows a projector
      window (start a session instead to see panes).
- [ ] Launch the GUI; verify the compact main window and the separate Settings
      window against a real Hyprland session (legacy and Lua config providers).
- [ ] Verify that profile switching/editing is disabled while a session runs.
- [ ] Verify the floating-window option keeps the windows out of the tiling
      layout.
- [ ] Run `just changelog X.Y.Z`, review and commit the regenerated
      `CHANGELOG.md`, then `just release X.Y.Z`.

## Notes

- The wrapper command written into PrismLauncher contains the absolute path of
  the running binary. After installing to `/usr/bin`, start a session once so
  the wrapper is rewritten.
- Flatpak PrismLauncher needs host access to the state dir and the
  `hyprmcsr` binary (FlatSeal). This is the same limitation as the Bash
  reference.
- `HYPRMCSR_BIN` overrides the CLI path used by the GUI backend to start the
  daemon.
