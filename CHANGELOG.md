# Changelog

All notable changes are documented here. Versions come from git tags.

## [0.3.3] - 2026-12-05

### Added

- **gui:** Merge input tools into tabs and add onDestroy editor
- **helper:** Float run-jar helper windows
- **viewer:** Capture a virtual output the size of the mode
- **updater:** Add verified install-kind aware updates
- **gui:** Edit onDestroy commands and use edit/delete icons
- **mcsr:** Finish first-class MCSR Launcher support
- **gui:** Seed the Kanata input tab with the MCSR starter config
- **gui:** Edit mode commands, viewer settings and the virtual output in the Modes tab (#86)

### Documentation

- Add domain, tools and Rules-v8 compliance documentation
- **glossary:** Correct blind travel and divine usage
- **tools:** Compute capture regions from GUI scale instead of hard-coding
- **tools:** Fixed GUI scale convention and ceiling clamp
- **tools:** Drop 1440p GUI scale aside

### Fixed

- **core:** Request logical window size for scaled monitors
- **gui:** Polish profile list, audio status and system tab
- **gui:** Keep Start Minecraft button visible while starting
- **gui:** Float GUI windows before they map
- **core:** Resolve the login shell environment once for hooks
- **gui:** Polish main window size, profile rows and program actions (#87)

## [0.3.2] - 2026-12-04

### Added

- **viewer:** Per-mode viewer via wlr-screencopy

## [0.3.1] - 2026-12-04

### Added

- Per-mode viewer via hyprmcsr-viewer (vkcapture, EGL DMA-BUF)
- **viewer:** Capture via wlr-screencopy instead of the vkcapture socket
- **viewer:** Preload once, toggle between image and black
- **gui:** Per-mode viewer settings in the modes tab
- **viewer:** Generate the measuring ruler as the default overlay
- **viewer:** "second monitor" as the default viewer target
- **viewer:** Keep the viewer below other windows
- **viewer:** "primary" monitor, optional window size and position
- **viewer:** Fixed crop, so resizing the viewer keeps the field of view

### Changed

- **gui:** Drop the per-mode capture picker

### Fixed

- **viewer:** Draw the ruler's vertical centre line
- **viewer:** Ruler centre line spans the full height
- **core:** React to state changes without a debounce delay

## [0.3.0] - 2026-12-04

### Added

- **gui:** Add stop-daemon-on-exit setting
- **gui:** Replace global error banner with contextual notices
- **gui:** Add guided Kanata input setup
- **gui:** Make Kanata remaps toggleable
- **gui:** Enlarge raw JSON editors
- **gui:** Simplify monitor session and restore modes
- **gui:** Make Kanata input setup approachable
- **gui:** Make Kanata diagnostics copyable
- **gui:** Scale Kanata keyboard and add numpad toggle
- **gui:** Capture trigger keys and list off-keyboard bindings
- **gui:** Open the Kanata binding editor as a modal
- **gui:** Add Kanata config pickers and keep scroll position
- **gui:** Clarify manual key names and accept local key tokens
- **gui:** Add contextual help and doc links
- **gui:** Add Start Minecraft action
- **config:** Move world cleanup into the profile

### Changed

- **core:** Debounce the state observer with notify-debouncer-mini
- **core:** Report launch backends as optional dependencies
- **protocol:** Return typed reports from the daemon
- **gui:** Decode typed RPC reports
- **core:** Make edition 2024 drop order explicit
- **gui:** Remove Kanata input presets
- **gui:** Use one full Kanata keyboard view
- **gui:** Compact Kanata input layout
- **gui:** Clarify Kanata config scope and apply
- **gui:** Clarify Kanata shared vs profile state
- **gui:** Use icon actions and trim redundant copy
- **gui:** Move world cleanup to the profile tab
- **gui:** Replace help links with button tooltips
- **gui:** Keep world cleanup in the system tab

### Documentation

- Clarify Minecraft version support
- Port manual batch 1
- **migration:** Drop planar-abuse rename note
- Port manual batch 2
- Port manual batch 3
- Tighten manual batch 3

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
- **server:** Map monitors.set validation to invalid params
- **core:** Guard mode switch on scaled monitors
- **gui:** Merge run-jar toggle into a single switch
- **core:** Remove requireSudo and fail sudo commands clearly
- **gui:** Reflow monitors header on narrow widths
- **gui:** Render Input notices as corner toasts
- **gui:** Keep toast actions inside the toast
- **gui:** Center key labels inside the rendered keyboard
- **session:** Preserve Prism autolaunch behavior
- **gui:** Move Start Minecraft and align toast close
- **gui:** Hide Start Minecraft while launch is pending

### Miscellaneous

- **ci:** Run just check on push and pull requests
- **ci:** Install pactl for audio tests
- **workspace:** Adopt Rust edition 2024
- **workspace:** Document and serialize unsafe env access
- **gui:** Upgrade to iced 0.14

### Style

- **gui:** Use dark dropdowns with light-blue accents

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


