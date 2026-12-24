# Kanata

Kanata is a user-configured input-remapping program
([jtroo/kanata](https://github.com/jtroo/kanata)). It is **not** a bundled
dependency of hyprmcsr: `hyprmcsr deps` does not list it, and nothing starts it
unless you add it to the profile.

hyprmcsr can start and stop Kanata as part of session automation. The common
pattern is to launch Kanata in `onStart` and stop it in `onDestroy`.

## GUI Input tab (recommended)

**Settings → Input** is the guided setup. It writes **one shared config** to
`$CONFIG_ROOT/kanata/hyprmcsr.kbd` for all profiles and manages only its own
`onStart`/`onDestroy` pair in the current profile. It never touches your global
`~/.config/kanata/kanata.kbd`.

### What is shared and what is per profile

- **Shared (all profiles):** `$CONFIG_ROOT/kanata/hyprmcsr.kbd`. Every profile
  reads the same file, so a remap saved from one profile is active for all.
- **Per profile:** only hyprmcsr's managed `onStart`/`onDestroy` pair in the
  current profile. Apply replaces exactly that pair and leaves your other
  commands untouched.
- **Apply** checks that the shared file still matches the version the editor
  loaded, backs up the previous managed file to
  `$CONFIG_ROOT/kanata/hyprmcsr.kbd.bak`, then writes the shared config. It
  refuses to overwrite an unmanaged file at the shared path. If the file was
  edited outside the GUI, Apply aborts without touching the file or backup and
  shows a conflict banner with **Reload from disk**; the draft is kept and only
  discarded after you confirm the reload. Starting a session also reloads the
  shared config from disk and refreshes the editor's baseline/hash.

The Input tab shows this shared/per-profile summary next to **Apply**.

While a session runs, the compact main window shows a small keyboard icon beside
the profile name: a neutral dim keyboard with tooltip **Binds on** when the
Hyprland/hyprmcsr binds are active, and an amber slashed keyboard with tooltip
**Binds off** otherwise. When Kanata is actually active (configured, enabled and
applied), a fine accent line appears under the icon and its tooltip gains a
**Kanata on** line. When Kanata is not configured, disabled or not applied, no
Kanata indicator is shown. The icon updates with the normal status refresh and
shows no layer name.

The tab is ordered for the common flow: **Use Kanata → (only on problems) status
→ Keyboard → Remaps → Apply → Import / Export / Advanced**.

The visual editor intentionally builds only a **simple two-layer config** for
common remaps. For other layer formats, macros, `deflocalkeys`, tap-hold or other
advanced constructs, use **Advanced / raw config**, the manual profile
integration below, or Kanata outside this tab. **Apply** affects only the managed
shared file (the previous managed copy is backed up) and hyprmcsr's own
start/stop pair in the current profile; it does not touch your global
`~/.config/kanata/kanata.kbd`, other profiles, or unmanaged files.

- **Use Kanata** is a single global toggle with a one-line note. When it is off,
  the editor is paused and hidden. Turning it on applies the current setup to
  the active profile immediately (creating the shared config if needed) so the
  profile starts Kanata with the next session; later remap edits still use
  **Apply changes**. Turning it off pauses Kanata: the managed start/stop
  commands are removed and the running process is stopped, but the shared
  config is kept. **Remove permanently** deletes the shared config as well; the
  old per-profile file is still kept.
- **Checks only appear when something is wrong.** With a working installation,
  the tab shows a single subtle status line (`Kanata ready · version · via …`)
  and **Re-check**; there are no permanent executable/permission cards. If
  Kanata is missing, permissions are incomplete, or there are warnings, a
  compact warning block appears with **Re-check**, a **Show setup** disclosure
  (install hint, group/`/dev/uinput` checks and one-time commands) and
  **Copy diagnostics**. The custom executable path lives under **Advanced**.
- **Detected executable**: hyprmcsr checks `PATH`, then known locations, then an
  optional custom path. A failed detection is not fatal; set the path and
  re-check.
- **Permissions** are checked for `input` group membership, the `/dev/uinput`
  device and read/write access to `/dev/uinput`. A separate `uinput` group is
  not required; access can come from the `input` group or a udev ACL. The
  one-time setup commands must be run in a terminal; `sudo` is only for that
  setup, never for the session. The details are reachable through **Show setup**.
- **Keyboard**: a generic ANSI-style keyboard (QWERTY/QWERTZ/AZERTY labels)
  shows bound keys and scales to the window width. A **Numpad** toggle adds
  `kp0`–`kp9`, `kp.`, `kp+`, `kp-`, `kp*`, `kp/` and `kprt`. Clicking a key
  opens the binding editor. Bound keys that are not on the keyboard (or in a
  hidden numpad) are listed below it. The legend and numpad toggle only change
  the on-screen view, never the stored Kanata name.
- **Binding editor**: the dialog stages one remap in the draft and shows the
  **Trigger (physical key)** and **Send (target)** sections side by side.
  Nothing changes in the remap list until **Save binding**; **Cancel** discards
  the dialog draft. Clicking outside the card or on blank areas inside the card
  keeps the form open; close it only with **Cancel** or **Escape**. To set the
  trigger, press **Record key** first: the dialog shows a waiting state, the
  next key press becomes the trigger, and recording stops. Pressing **Escape**
  while recording only cancels recording and keeps the editor open; otherwise
  **Escape** closes the editor. An unsupported key press is reported inline
  instead of being ignored. Typing in the target field or elsewhere in the
  dialog never changes the trigger without recording. Then search the target
  list (human label and Kanata name both match), or turn on **Manual key names**
  to type another built-in Kanata key name (for example `kp+`, `lctl`, `S-1` or
  `Enter`); with Manual key names on, the trigger is typed in the Trigger field
  and key presses no longer set it. Suggested targets sit in fixed-width slots,
  so the row does not jump while you filter. The same known-key check applies
  with Manual key names on or off: unknown tokens are rejected inline and Save
  binding does not change the remap list. Names defined with `deflocalkeys`,
  macros and layer actions belong in **Advanced / raw config** (the managed
  visual config does not define `deflocalkeys`). Invalid rows are blocked inline
  before Apply.
- **Clear list** asks for confirmation before removing all remaps from the
  draft. **Cancel** keeps the list unchanged; **Confirm** empties the draft,
  which does not change the saved config until **Apply**. **Refresh** reloads
  the saved shared config; if the editor has unsaved Kanata changes it asks
  **Discard unsaved Kanata changes and reload the saved config?** first, and
  **Cancel** keeps the draft.
- The generated config always contains a **default layer** (active at startup)
  and a **remap layer**. The toggle key (default `f8`) switches between them,
  so remaps only apply while the remap layer is on. The toggle field validates
  inline that it is a known physical Kanata key and differs from every trigger;
  Apply stays blocked until the error is fixed. Auto-switching on Minecraft
  focus is not part of this version; the manual toggle stays available.
- **Validate config** runs `kanata --check`. A valid result is a short line; a
  failure keeps the exact error inline with a copy button.
- **Apply** first verifies the on-disk config still matches the loaded hash
  (see above), then validates, backs up a previous managed config, writes the
  shared file and manages the start/stop pair. The process is tracked as
  `$STATE_DIR/hyprmcsr-kanata.pid`. Apply refuses to overwrite an unmanaged
  file at the shared path and refuses if `onStart` already starts `kanata`.
  The generated config preview and **Copy preview** are behind a disclosure.
- **Stop Kanata now** ends the tracked process immediately without changing
  the profile. It stays visible in the Apply section while the setup is applied.
- **Import** is a secondary, collapsed section. It loads an existing `.kbd`;
  **Browse…** opens a path picker. The status line shows the source path and
  states that the file enters the editor only — nothing is written until you
  **Apply**. If the editor already has unsaved changes, Import asks for
  confirmation before replacing them. If the file uses only the generated
  default/remap structure it opens in the visual editor; anything else (macros,
  extra aliases, `deflocalkeys`) opens in the raw view and is written unchanged
  apart from the managed marker.
- **Switching profiles** reloads the shared config because it is not
  profile-scoped. The tab reports whether the shared config was unchanged or the
  editor was reloaded from it. If the editor has unsaved changes, they are kept
  with a note instead of being dropped, since the config is shared by all
  profiles.
- **Advanced / raw config** is a secondary, collapsed section that holds the raw
  config text, the custom executable path and the documentation links. It is the
  escape hatch for other layer formats, macros, `deflocalkeys` and tap-hold,
  which do not belong in the simple visual editor. You can also use the manual
  profile integration below. The visual and raw views are alternatives, not
  merged: **Edit raw config** switches visibly to the raw editor (with an inline
  raw-mode note), and **Switch to visual editor** returns to the visual editor
  when the text maps back. A raw config the visual editor cannot represent stays
  in the raw view and says why inline. Switching back to raw regenerates the
  preview from the current visual list; switching views without edits does not
  mark the draft as changed.
- **Export a copy** is a secondary, collapsed section. The export field shows an
  editable default inside the config directory:
  `$CONFIG_ROOT/kanata/hyprmcsr-export.kbd`. Leaving the field empty uses that
  default; **Browse…** picks another location explicitly, and the success message
  shows the actual path. Export refuses to overwrite an existing file.

The generated config enables `process-unmapped-keys yes`, so keys outside the
remap list keep working. The toggle key must be a known physical key and differ
from every trigger key; triggers must be unique. Built-in Kanata key names are
validated before saving, including output chords such as `S-1` for targets.
Local `deflocalkeys` names are only supported in **Advanced / raw config** or a
manual Kanata config that defines them.


Older hyprmcsr versions wrote `$CONFIG_ROOT/kanata/<profile>.kbd`. That file is
still read for migration (the Input tab shows its setup and a note) and is left
in place; Apply writes the shared config. The daemon has no terminal, so `sudo`
only works with a `NOPASSWD` rule.

## Manual profile integration

- Add the Kanata start command to `onStart`.
- Add the matching stop command to `onDestroy`.
- Start with `--cfg /path/to/your/config.kbd` when you use a custom config.
- Kanata itself usually does **not** require root on Linux. Only add an
  `NOPASSWD` sudoers rule for a command that actually needs root.
- Track the process with a PID file under `$STATE_DIR` so `onDestroy` stops the
  same process that `onStart` started.

## Example profile integration

```json
{
  "onStart": [
    {
      "if": "[ \"$PROFILE\" = \"coop\" ]",
      "exec": "JAR_WORKDIR=\"$HOME/.config/NinjaLink\" $HYPRMCSR run-jar NinjaLink"
    },
    "$HYPRMCSR run-jar Ninjabrain-Bot",
    {
      "exec": "obs --startreplaybuffer",
      "if": "! pgrep -x obs >/dev/null"
    },
    "kanata --cfg ~/.config/kanata/kanata.kbd & echo $! > \"$STATE_DIR/kanata.pid\""
  ],
  "onDestroy": [
    "kill \"$(cat \"$STATE_DIR/kanata.pid\")\" >/dev/null 2>&1 || true"
  ]
}
```

- `onStart` and `onDestroy` entries are strings or objects with `exec` and an
  optional `if`; see [Configuration](./004-configuration.md).
- The PID file path in `onStart` and the path in `onDestroy` must match
  **exactly**. Use `$STATE_DIR/...` rather than a hardcoded `/tmp` path: the
  state directory differs per profile and per runtime environment
  ([../CONFIG.md](../CONFIG.md)).
- `$STATE_DIR` is provided by the daemon command environment.

## GUI Programs tab

The **Programs** tab calls `programs.preview` and appends the generated
`onStart` and optional `onDestroy` pair. Use it for a program that is not
managed by the **Input** tab. A raw program such as Kanata gets the same
`... & echo $! > "$STATE_DIR/<name>.pid"` start command and the matching
`kill "$(cat "$STATE_DIR/<name>.pid")"` cleanup. Removing the entry also removes
its generated PID cleanup. Do not add a second Kanata entry while the **Input**
tab manages one.

## Common Kanata commands

```bash
# Start with a config file (no root needed)
kanata --cfg ~/.config/kanata/kanata.kbd

# List devices / configuration information
kanata --list

# Stop Kanata safely
pkill -f '^kanata ' || true
```

## Troubleshooting

- If remaps do not apply, make sure Kanata is actually running and the config
  path is correct. Check that your user is in the `input` group and can read and
  write `/dev/uinput` (for example through the uinput udev rule); log in again
  after a group change. See the permission note above.
- If Kanata is not stopped when the session ends, the `onStart` and `onDestroy`
  PID paths differ. Always use `$STATE_DIR/<name>.pid`.
- If a command needs root, grant passwordless sudo for that exact command (see
  [Configuration](./004-configuration.md)). The daemon cannot prompt for a
  sudo password.

## Example Kanata keyboard configuration

The following is a concrete "QWERTZ" example you can use as a model. It defines
`deflocalkeys-linux` for the German physical keys and a matching
`defsrc`/`deflayer` setup for a default and an MCSR layer. To discover Linux
input codes for custom keys, use `evtest` and press the physical key while
monitoring the event output.

```lisp
(defcfg
  process-unmapped-keys yes
)

(deflocalkeys-linux
  ^    41
  ß    12
  ´    13
  ü    26
  +    27
  ö    39
  ä    40
  #    43
  <    86
  -    53
)

(defsrc
  esc  f1   f2   f3   f4   f5   f6   f7   f8   f9   f10  f11  f12
  ^    1    2    3    4    5    6    7    8    9    0    ß    ´    bspc
  tab  q    w    e    r    t    z    u    i    o    p    ü    +    ret
  caps a    s    d    f    g    h    j    k    l    ö    ä    #
  lsft <    y    x    c    v    b    n    m    ,    .    -    rshft
  lctl lmet lalt           spc            ralt rmet menu rctl
  ins  home pgup del  end  pgdn
  up   left down rght
)

(deflayer default
  esc  f1   f2   f3   f4   f5   f6   f7   @tog_on f9 f10 f11  f12
  ^    1    2    3    4    5    6    7    8    9    0    ß    ´    bspc
  tab  q    w    e    r    t    z    u    i    o    p    ü    +    ret
  caps a    s    d    f    g    h    j    k    l    ö    ä    #
  lsft <    y    x    c    v    b    n    m    ,    .    -    rshft
  lctl lmet lalt           spc            ralt rmet menu rctl
  ins  home pgup del  end  pgdn
  up   left down rght
)

(deflayer mcsr
  esc  ret  ret  f3   ret  f5   f6   f7   @tog_off f9 f4 f11  f12
  ^    1    2    3    4    5    6    7    8    9    0    ß    ´    bspc
  tab  q    w    e    r    f16  z    u    i    o    p    ü    +    ret
  ret  f15  s    d    f    g    f18  f17  k    l    ö    ä    #
  lsft <    y    x    c    f3   @b_fork n m    ,    .    -    rshft
  lctl 0    lalt           spc            ralt rmet ret  rctl
  ins  home pgup del  end  pgdn
  up   f19  f14  f23
)

(defalias
  tog_on     (layer-switch mcsr)
  tog_off    (layer-switch default)
  b_fork     (fork b ret (lsft))
)
```

The `@tog_on` / `@tog_off` aliases can be mapped to a key such as `F8` to
toggle the MCSR layer on and off.

---

Continue with [JAR download](./015-jar-download.md).
