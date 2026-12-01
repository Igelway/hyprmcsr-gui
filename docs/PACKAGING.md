# Packaging

Artifacts: `packaging/dist/`.

```bash
./packaging/package.sh
```

The script:

1. `cargo build --release` for `hyprmcsr`, `hyprmcsr-daemon` and the native
   Iced GUI (`target/release/hyprmcsr-gui`).
2. Stages `/usr/bin/{hyprmcsr,hyprmcsr-daemon,hyprmcsr-gui}`,
   `/usr/share/applications/hyprmcsr.desktop`, the icon and docs.
3. Produces a `.deb` with `dpkg-deb` (falls back to a `.tar.gz` when it is not
   installed).
4. If `appimagetool` is installed, produces an AppImage from the same tree.

The Iced GUI uses Vulkan through wgpu plus the usual Wayland/X11 client
libraries. The `.deb` declares `libvulkan1`, `libxkbcommon0`,
`libwayland-client0`, `libx11-6` and `libxcb1`; AppImage users still need the
host's Vulkan driver. The CLI and daemon have no GUI dependency and can be
packaged alone.

## Automated release

Releases are tag-driven: the git tag is the version source. The `justfile`
holds the short recipes:

```bash
just check            # fmt --check, clippy -D warnings, cargo test
just build            # release build of CLI, daemon and GUI
just package          # ./packaging/package.sh (.deb and AppImage)
just release 0.2.0    # clean tree + checks + annotated tag v0.2.0 + push
```

`just release` refuses a dirty worktree and an existing tag, runs `just check`,
then creates the annotated tag and pushes it. Pushing the tag starts
`.github/workflows/release.yml`, which builds the packages and attaches them to
a GitHub release. Release notes are generated with `git-cliff` from the
Conventional Commits between tags (`cliff.toml`).

`just changelog` regenerates `CHANGELOG.md` from the tags with `git-cliff`
(requires `git-cliff` to be installed). `scripts/release.sh` has been removed.

## Release checklist (manual)

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cargo build -p hyprmcsr-gui`
- [ ] `./packaging/package.sh`
- [ ] Install the `.deb` in a clean VM; run `hyprmcsr --help`,
      `hyprmcsr version --json`, `hyprmcsr deps --json`.
- [ ] Launch the GUI; verify the compact main window and the separate Settings
      window against a real Hyprland session (legacy and Lua config providers).
- [ ] Verify that profile switching/editing is disabled while a session runs.
- [ ] Verify the floating-window option keeps the windows out of the tiling
      layout.
- [ ] Run `just changelog` (or rely on the generated release notes).

## Notes

- The wrapper command written into PrismLauncher contains the absolute path of
  the running binary. After installing to `/usr/bin`, start a session once so
  the wrapper is rewritten.
- Flatpak PrismLauncher needs host access to the state dir and the
  `hyprmcsr` binary (FlatSeal). This is the same limitation as the Bash
  reference.
- `HYPRMCSR_BIN` overrides the CLI path used by the GUI backend to start the
  daemon.
