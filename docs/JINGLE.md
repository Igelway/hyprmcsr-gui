# What we took from Jingle

Source reviewed: `DuncanRuns/Jingle` tag **v1.3.0** (the last version with the
Resizing script) and **v2** (default branch, where Resizing was removed in
favour of Toolscreen).

Files:

- `src/main/resources/defaultscripts/Resizing.lua` (v1.3.0)
- `src/main/java/xyz/duncanruns/jingle/resizing/Resizing.java` (v1.3.0)
- Jingle v2 changelog/gist: Resizing script removed, Toolscreen takes over
  resizing/projector features.

## Jingle Resizing behavior (v1.3.0)

- Three resizing hotkeys, each with its own customizable size:
  - **Eye Measuring**: default `384x16384`
  - **Thin BT**: default `280x1000`
  - **Wide** (Jingle calls it “Planar Abuse”): default `1920x300`
- Sizes are validated with `^%d+x%d+$` in the customization dialog.
- `Undo Resizing after Reset` (default **true**): on `EXIT_WORLD` the previous
  window geometry is restored.
- Eye Measuring can set the Windows cursor speed to `1` while active and
  restore the previous (or a saved preferred) speed afterwards.
- Pressing the same resize hotkey again undoes it and restores the previous
  rectangle (`toggleResize` stores width/height/style before resizing).
- Resizing only runs for the active instance, and – without state-output –
  only while in world and not on an open game screen.

## What this project adopted

1. **Undo-on-reset equivalent**: the existing state machine already forces the
   `normal` mode when `world.path` changes (including `null → world` and
   `world → different world`), so a reset returns to the default layout even
   when loading screens are skipped. This is the same user-visible intent as
   Jingle's “Undo Resizing after Reset”.
2. **Per-mode sensitivity** remains supported (`sensitivity` is applied on mode
   entry and restored on `normal`; `destroy` restores the pre-session value).
3. **Hotkey-only mode switching.** Like Jingle's resize hotkeys, switching is
   done from Hyprland binds, not a GUI button. The GUI intentionally has no
   mode-switch buttons or mode editor.

## What was not copied, and why

- **GUI mode creation/switching.** Modes are configured in the profile JSON
  (`modeSwitch`) and triggered only by hotkeys. This keeps the GUI simple and
  avoids a second control path beside Hyprland binds.
- **Restoring the exact previous rectangle on a second press.** The hyprmcsr
  contract (and this rewrite's non-negotiable compatibility rule) is: pressing
  the active mode again selects `normal`, whose size is `modeSwitch.default`.
  Restoring the previous pixel rectangle would be a semantic change. It could
  be added later as an opt-in flag, but not silently.
- **Windows cursor-speed API and measuring projector.** Not applicable on
  Hyprland/Wayland; use the `sensitivity` field and OBS/scene hooks instead.
- **Built-in size presets.** Jingle's defaults were only used as research
  reference; every mode's size is entered by the user in the profile JSON.
- **Toolscreen.** It is Windows/GLFW-injection based. The Wayland equivalent
  here is Hyprland resize/center plus `onEnter`/`onExit` hooks.

## Practical recipe

1. Enable **Advanced** in the GUI header and edit the profile JSON. Add your
   modes under `modeSwitch.modes` with your own `size` (`WxH` or `fullscreen`),
   optional `sensitivity` and optional `onEnter`/`onExit` hooks.
2. Add the hotkeys under **Binds → mode binds** (or edit `binds.modeSwitch`) and
   capture/set the key.
3. Save. While a session is running, bind changes are reinstalled immediately;
   mode switching itself is only done with the Hyprland hotkeys.

The `normal` mode/default size is what a reset returns to. There are no
built-in Jingle size presets; each runner chooses the sizes.
