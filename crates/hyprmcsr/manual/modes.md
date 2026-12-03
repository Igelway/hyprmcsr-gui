# Window modes

A mode is a window size plus an optional input sensitivity and optional
`onEnter`/`onExit` hook commands. Modes are configured in the profile:

```jsonc
{
  "modeSwitch": {
    "default": {
      "size": "fullscreen",
      "sensitivity": "0.0"
    },
    "modes": {
      "normal": {},
      "tall": { "size": "350x750" },
      "boat-eye": { "size": "384x16384", "sensitivity": -0.9375 }
    }
  }
}
```

`size` is either `fullscreen` or `WxH`. A field missing from a named mode falls
back to `modeSwitch.default`.

## Switching

Mode-switch keys are configured in `binds.modeSwitch`. The shipped profile
template uses `,H` for `tall`, `,J` for `boat-eye` and `,Z` for `wide`. Pressing
the key of the active mode switches back to `normal`.

The CLI can also switch modes:

```bash
hyprmcsr mode get
hyprmcsr mode set boat-eye
hyprmcsr mode apply boat-eye
```

`mode set` is the normal user switch and honours the bind guard unless
`--force` is given. `mode apply` applies the mode exactly, without the "press
the active mode again for normal" behaviour, and is meant for explicit test
actions.

## Size limits

Minecraft renders in physical pixels under XWayland. A resize that would exceed
16384 physical pixels on either axis is rejected, because it crashes the game
instead of merely looking wrong. On a scaled monitor the logical size must also
stay a whole number.
