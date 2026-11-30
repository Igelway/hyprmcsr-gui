# Packaging

Artifacts: `packaging/dist/`.

```bash
./packaging/package.sh
```

The script:

1. `cargo build --release` for `hyprmcsr` and `hyprmcsr-daemon`.
2. Builds the Svelte frontend and the Tauri binary
   (`apps/gui/src-tauri/target/release/hyprmcsr-gui`) when npm is available.
3. Stages `/usr/bin/{hyprmcsr,hyprmcsr-daemon,hyprmcsr-gui}`,
   `/usr/share/applications/hyprmcsr.desktop`, the icon and docs.
4. Produces a `.deb` with `dpkg-deb`.
5. If `appimagetool` is installed, produces an AppImage from the same tree.

Runtime dependencies for the GUI: WebKitGTK 4.1 and GTK 3. The `.deb` declares
them; AppImage users may still need the host WebKitGTK. The CLI and daemon have
no GUI dependency and can be packaged alone.

## Release checklist

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cd apps/gui && npm run check && npm run build`
- [ ] `(cd apps/gui/src-tauri && cargo check)`
- [ ] `./packaging/package.sh`
- [ ] Install the `.deb` in a clean VM; run `hyprmcsr --help`,
      `hyprmcsr version --json`, `hyprmcsr deps --json`.
- [ ] Launch the GUI; verify the wizard, profile switch and dashboard against a
      real Hyprland session (legacy and Lua config providers).
- [ ] Update `CHANGELOG.md` and `VERSION`.

## Notes

- The wrapper command written into PrismLauncher contains the absolute path of
  the running binary. After installing to `/usr/bin`, start a session once so
  the wrapper is rewritten.
- Flatpak PrismLauncher needs host access to the state dir and the
  `hyprmcsr` binary (FlatSeal). This is the same limitation as the Bash
  reference.
- `HYPRMCSR_BIN` overrides the CLI path used by the GUI backend to start the
  daemon.
