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

`scripts/release.sh` wraps the checklist below. It can bump
`VERSION`/`Cargo.toml`/`CHANGELOG.md`, run fmt/clippy/tests, build the package
and optionally commit, tag and push. Nothing is committed, tagged or pushed
without the matching flag.

```bash
./scripts/release.sh --dry-run
./scripts/release.sh --bump patch --commit --tag
./scripts/release.sh --version 0.2.0 --commit --tag --push
```

Use `--skip-checks` or `--skip-package` to rerun only part of the flow.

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
- [ ] Update `CHANGELOG.md` and `VERSION` (or use `scripts/release.sh`).

## Notes

- The wrapper command written into PrismLauncher contains the absolute path of
  the running binary. After installing to `/usr/bin`, start a session once so
  the wrapper is rewritten.
- Flatpak PrismLauncher needs host access to the state dir and the
  `hyprmcsr` binary (FlatSeal). This is the same limitation as the Bash
  reference.
- `HYPRMCSR_BIN` overrides the CLI path used by the GUI backend to start the
  daemon.
