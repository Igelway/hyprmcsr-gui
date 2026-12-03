# Boat-eye mode

Boat-eye is a very wide, very tall window mode used while travelling by boat.
The shipped profile template configures it as:

```json
{
  "size": "384x16384",
  "sensitivity": -0.9375
}
```

with the default mode-switch key `,J`.

The window mode is applied by the daemon like any other mode. It resizes and
places the Minecraft window and sets the configured sensitivity. The template
value `-0.9375` is only a starting point; adjust it in the profile to match
your own setup.

Use `hyprmcsr mode apply boat-eye` to apply the mode exactly, or use the
configured key. See `hyprmcsr man modes` for the mode configuration format and
size limits.
