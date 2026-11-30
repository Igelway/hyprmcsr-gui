# Migration from the Bash version

The Rust project uses the same configuration and state files, so migration is
about stopping the old session cleanly and pointing the wrapper at the new
binary.

1. **Stop the Bash session.** In the old checkout/session:
   ```bash
   hyprmcsr destroy
   ```
   This unbinds its keys, runs `onDestroy`, restores sensitivity and removes
   transient state. Do not skip this: the Rust daemon and the Bash scripts must
   not manage the same profile at the same time.
2. **Install the Rust build.**
   ```bash
   cargo build --release
   install -m755 target/release/hyprmcsr ~/.local/bin/hyprmcsr
   install -m755 target/release/hyprmcsr-daemon ~/.local/bin/hyprmcsr-daemon
   ```
   Keep `~/.local/bin` in `PATH`. The GUI backend looks for `hyprmcsr` in
   `PATH` (or `HYPRMCSR_BIN`).
3. **Start the same profile.**
   ```bash
   hyprmcsr -h default status --json
   hyprmcsr -h default run
   ```
   `session start` rewrites the PrismLauncher `WrapperCommand` to the new
   binary path if it differs. If PrismLauncher is running, the CLI asks to close
   it (GUI shows `PrismRunning`); close it and retry, or use
   `--close-prism` with `session start`/the GUI action.
4. **Verify.**
   ```bash
   hyprmcsr -h default deps --json
   hyprmcsr -h default mode get --json
   hyprmcsr -h default state get --json
   ```
5. **Optional:** remove `jq`, `inotify-tools` and other shell-only helpers once
   no Bash profiles remain. They are no longer required by the Rust runtime.

## Rollback

Run `hyprmcsr destroy` with the Rust build, then start the Bash `hyprmcsr run`
again. The Bash version will rewrite the wrapper command back to its own
`instance_wrapper.sh`. Because the wrapper is the only persistent change, this
is safe.

## Rename the old “planar-abuse” mode (optional)

New profiles ship the mode as **`wide`** (same purpose, your own size). Existing
profiles are still valid with the old key. To rename one, edit its JSON so both
places use the new name:

- `binds.modeSwitch["planar-abuse"]` → `binds.modeSwitch["wide"]`
- `modeSwitch.modes["planar-abuse"]` → `modeSwitch.modes["wide"]`

Keep the size and `onEnter`/`onExit` values unchanged. Start a new session after
the rename so the Hyprland bind is registered with the new command. There is no
automatic rewrite: profiles are user data.

## Things to know

- The Rust daemon socket is `<stateDir>/daemon.sock`. `destroy` keeps
  `window_address`, `prism_instance_id`, `minecraft_root` and daemon files; all
  other transient files are removed, exactly like the Bash destroy.
- `profiles.default` (GUI convenience) is stored in `$CONFIG_ROOT/.default-profile`.
  It is not a profile JSON key and the Bash version ignores it.
- If both versions are installed, always invoke the one whose wrapper is
  currently configured. The Prism instance config is the source of truth for
  which wrapper starts Minecraft.
