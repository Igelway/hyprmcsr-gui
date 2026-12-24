# Changelog

All notable changes are documented here. Versions come from git tags.

## [0.5.1] - 2026-12-24

### Fixed

- **daemon:** Finish first-install bootstrap before binding the socket

## [0.5.0] - 2026-12-24

### Added

- **projector:** Copy widget layout between modes (#196) (#209)
- **projector:** Snap widget resize with alignment guides (#200) (#211)
- **projector:** Copy projector layout from another profile (#197) (#210)
- **gui:** Show audio splitter sink as dropdown (#217)
- **gui:** Redesign projector setup and unify settings UI (#215)

### Fixed

- **gui:** Hover-aware compact collapse and top-left anchored resize (#206) (#207)
- **gui:** Replace action glyphs with bundled icons (#165) (#208)
- **projector:** Resolve flow lock tokens by uid after zone migration (#212) (#213)
- **gui:** Unify toast notifications and error presentation (#201) (#214)
- **kanata:** Do not require a uinput group for input setup (#216)
- **gui:** Show virtual output status as derived, not a toggle (#222)
- **session:** Enable binds on session start (#236)
- **minecraft:** Configure wrapper for session and quick launch (#237)
- **gui:** Cancel stale layout resizes and restore stopped window (#238)
- **profile:** Add editable normal fullscreen mode to minimal profiles (#239)
- **system:** Preserve world cleanup regex and validate keep (#240)
- **validation:** Validate Hyprland bind specs for modes and custom binds (#241)
- **kanata:** Validate Kanata keys consistently (#243)
- **input:** Keep modifier keys from overwriting editor key fields (#245)
- **settings:** Keep confirm actions visible with long prompts (#246)
- **monitors:** Validate editor fields and reset only active layout (#247)
- **input:** Confirm Kanata clear and refresh, default export path (#248)
- **input:** Require explicit recording and protect remap dialog (#249)
- **kanata:** Detect on-disk config changes and reload at session start (#250)
- **gui:** Show binds and Kanata status in compact window (#251)
- **gui:** Use Success toast label and show lock hint only when locked (#252)
- **gui:** Clear stale settings banners and correct save error wording (#253)
- **gui:** Confirm discarding drafts on settings refresh and reload (#254)
- **gui:** Handle fresh install and create default profile (#257)

## [0.4.1] - 2026-12-16

### Fixed

- **gui:** Fold compact launcher and stabilize window resize (#204)
- **gui:** Avoid maximizing compact window on Hyprland 0.57 (#205)

## [0.4.0] - 2026-12-16

### Added

- **daemon:** Restart itself when its binary was replaced (#91)
- One projector window with computed Toolscreen-style widgets (#93)
- **core:** Replace primary/secondary monitor roles with a game monitor (#95) (#102)
- Per-mode projector layout and widgets cut at the real window position (#100)
- **session:** The daemon starts the projector at session start (#103) (#104)
- **monitors:** Show vendor and model on hover (#96) (#108)
- **gui:** Add a dedicated Projector tab (#97) (#112)
- **gui:** Add interactive projector widget editor (#106) (#114)
- **viewer:** Add a background image for the projector (#107) (#115)
- **gui:** Add projector editor popup with resize and preview scale (#120)
- **projector:** Land the editor window and fix EyeZoom and background (#128)
- **gui:** Add a region picker window for projector crops (#129)
- **gui:** Use one built-in 1080p reference in the region picker (#144)
- **projector:** Add a profile-independent geometry calculator (#146)
- **projector:** Add standalone geometry calculator CLI (#148)
- **projector:** Add symbolic other monitor target (#149)
- **gui:** Add in-app help links to settings tabs (#150)
- **gui:** Optional per-profile colour and a compact, mode-first projector tab (#152)
- **gui:** Redesign the projector tab layout and scope (#153) (#154)
- **gui:** Show the current profile colour in the settings header (#155)
- **gui:** Refine the projector editor and tab (#156) (#161)
- **projector:** Canonical reference region with per-axis mapping (#151) (#163)
- **gui:** Ask to save, discard or cancel when closing settings (#167) (#181)
- **projector:** Token-flow layout, locks and mouse editor (#153) (#186)
- **projector:** Streamline editor, region picker and settings close flow (#190)
- **projector:** Split tall/LeftRight sides into three areas (#192) (#194)
- **projector:** Add reference-region builtins and expose defaults in region picker (#195)
- **gui:** Compact running window and slimmer quick launch (#166) (#202)

### Changed

- **gui:** Make the projector setup per mode (#116) (#117)
- **projector:** Remove legacy projector config support (#118)
- **projector:** Source offset/anchor placement from the core (#136)
- **config:** Share the virtual_output inheritance rule (#137)
- **projector:** Centralize the game-reserve policy (#138)
- **gui:** Derive projector editor sizes from core placement (#145)

### Documentation

- Make the README newcomer-friendly (#110) (#113)
- Add project logo to README
- Lean AI router, ARCHITECTURE guide and canonical-helper guard (#140)
- **architecture:** Pin projector_calc boundary and Geometry assemblies (#147)
- **architecture:** Note the projector switch gates virtual output (#164) (#178)

### Fixed

- **gui:** Stop all GUI-started daemons on exit (#88)
- **session:** Always stop a session, even with an invalid profile (#94)
- **gui:** Make quick launch list scrollable (#92) (#101)
- **gui:** Make the monitor layout editor usable with vertical stacks (#98) (#109)
- **gui:** Streamline projector editor preview and file dialog (#124)
- **projector:** Review follow-ups for region picker and helpers (#139)
- **core:** Keep pause cursor centring on the virtual output (#141)
- **projector:** Map 1080p reference selections into the tall-mode band (#142) (#143)
- **viewer:** Throttle the FPS cap without dropping frames (#158) (#169)
- **gui:** Edit hidden custom widgets and protect built-in widgets in the picker (#168)
- **core:** Disable a mode's virtual output while the projector is off (#164) (#170)
- **viewer:** Pace captures per region without dropping frames (#177)
- **core:** Cut redundant Hyprland IPC in the mode switch (#180)
- **viewer:** Reuse capture threads across region-only changes (#179)
- **gui:** Keep opposite corner fixed when resizing projector widgets (#173) (#182)
- **gui:** Start new custom projector widgets unchecked in auto layout (#174) (#183)
- **projector:** Refresh control after save and invalidate background cache (#157) (#184)
- **projector:** Keep locked rows clear and drop mode sharing (#187)
- **projector:** Make fullscreen startup reliable on busy outputs (#188)
- **projector:** Align flow layout and resolve custom reference crops (#189)
- **projector:** Pack flow rows above locked widgets (#198) (#203)

### Miscellaneous

- **gui:** Shrink the embedded 1080p reference losslessly
- **gui:** Remove Learn more link from settings header (#193)

### Testing

- **core:** Prove the Kanata config is never overwritten on read (#99) (#105)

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


