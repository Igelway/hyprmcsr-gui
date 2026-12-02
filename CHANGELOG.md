# Changelog

All notable changes are documented here. Versions come from git tags.

## [Unreleased]

### Added

- **gui:** Add stop-daemon-on-exit setting

### Changed

- **core:** Debounce the state observer with notify-debouncer-mini
- **core:** Report launch backends as optional dependencies

### Fixed

- **core:** Strip Linux " (deleted)" suffix from current_exe paths
- **daemon:** Correct JSON-RPC 2.0 request handling and live state
- **daemon:** Keep engine lock out of long-running I/O
- **gui:** Keep raw MCSR profile field text while typing
- **core:** Re-detect Hyprland IPC mode instead of pinning legacy at startup
- **core:** Anchor fullscreen mode at the monitor's top-left corner
- **gui:** Sync profile after bind and monitor reloads
- **gui:** Keep unsaved advanced edits on bind and monitor reload
- **gui:** Preserve mode config when renaming a mode
- **server:** Reply to daemon stop before shutting down
- **gui:** Do not keep failed saves in memory
- **gui:** Ignore stale profile config responses
- **gui:** Guard monitor toggle and align GUI defaults
- **gui:** Save advanced JSON without Profile roundtrip

### Miscellaneous

- **ci:** Run just check on push and pull requests
- **ci:** Install pactl for audio tests

### Testing

- **core:** Wait for detached command marker instead of a fixed sleep

## [0.2.0] - 2026-12-01

### Added

- **gui:** List run-jar programs as toggles
- **gui:** Allow disabling world cleanup
- **gui:** Add and edit repositories
- **gui:** Snap monitor layout dragging
- **gui:** Offer detected monitor modes and hide repo editing in simple mode
- **gui:** Add Modes tab for editing modes and hotkeys
- **gui:** Migrate to Iced and add monitor layout editor
- **gui:** Add quick launch for run-jar tools
- **gui:** Simplify the main screen
- **monitors:** Follow the focused monitor and simplify the UI
- **mcsr:** Add MCSR Launcher backend
- **build:** Derive the version from git tags

### Changed

- **core:** Simplify the crate layout
- **core:** Add a typed RPC protocol
- **core:** Move daemon logic into core
- **gui:** Split into per-screen components
- **gui:** Use typed profile config in settings tabs

### Documentation

- Clean up documentation
- Fix crate/test facts

### Fixed

- **gui:** Decode monitor geometry as floats
- **deps:** Only report tools hyprmcsr actually invokes
- **jars:** Run launched jars in the jars workdir
- **mcsr:** Require only the selected launcher and fix floating IPC

### Miscellaneous

- Initial import of hyprmcsr Rust workspace

### Testing

- **hyprmcsr:** Keep socket tests transport-only


