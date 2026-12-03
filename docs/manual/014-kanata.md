# Kanata

Kanata is a user-configured input-remapping program
([jtroo/kanata](https://github.com/jtroo/kanata)). It is **not** a bundled
dependency of hyprmcsr: `hyprmcsr deps` does not list it, and nothing starts it
unless you add it to the profile.

hyprmcsr can start and stop Kanata as part of session automation. The common
pattern is to launch Kanata in `onStart` and stop it in `onDestroy`.

## GUI Input tab (recommended)

**Settings → Input** is the guided setup. It writes one config per profile to
`$CONFIG_ROOT/kanata/<profile>.kbd` and manages only its own `onStart` and
`onDestroy` entries. It never touches your global
`~/.config/kanata/kanata.kbd`.

- Edit the visible low-risk starter remaps or add your own physical key → key
  rows. **Load full guide example** adds the letter/arrow remaps from the
  manual example to the remap layer.
- The generated config always contains a **default layer** (active at startup)
  and a **remap layer**. The toggle key (default `f8`, always present and
  editable) switches between them, so remaps only apply while the remap layer
  is on.
- **Validate config** runs `kanata --check` and keeps the exact error inline.
- **Apply to this profile** writes the config and adds the start/stop pair. The
  process is tracked as `$STATE_DIR/hyprmcsr-kanata.pid`.
- **Export a copy** saves the preview to a path you choose and refuses to
  overwrite an existing file.
- **Disable and remove** deletes only the generated file and its managed
  commands; your other commands stay.

The generated config enables `process-unmapped-keys yes`, so keys outside the
remap list keep working. The toggle key must differ from every trigger key.
Applying refuses if `onStart` already starts `kanata`; remove that manual entry
first. Import of an existing KDL file is not part of this screen.

Kanata needs access to `/dev/input` and `/dev/uinput`. Add your user to the
`input` and `uinput` groups, install the uinput udev rule
(`KERNEL=="uinput", MODE="0660", GROUP="uinput"`), and log in again. The daemon
has no terminal, so `sudo` only works with a `NOPASSWD` rule.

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
  path is correct. Check that your user is in the `input` and `uinput` groups
  and that the uinput udev rule is installed; log in again after a group change.
  See the permission note above.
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
