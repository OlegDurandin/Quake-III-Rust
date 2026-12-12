**English** · [Русский](GRAPHICS.ru.md)

# Graphics improvements

These changes go beyond retail Quake III 1.32. The renderer runs only on
the client, so they don't touch the network protocol, demos or game
logic. With the default settings each change keeps the 1.32 picture, and
cvars turn the improvements on.

## Settings

| Cvar | Default | Effect |
|---|---|---|
| `r_ext_multisample` | `0` | Multisample antialiasing: samples per pixel (2, 4 or 8). Smooths polygon edges. From ioquake3, which allows up to 4. |
| `r_ext_texture_filter_anisotropic` | `0` | Anisotropic filtering of mipmapped textures. Keeps floors and walls sharp at grazing angles. From ioquake3. |
| `r_ext_max_anisotropy` | `2` | Degree of anisotropic filtering, clamped to the driver's maximum (16 on Apple Silicon). From ioquake3. |
| `r_picmip` | `1` | Retail setting: 1 halves every texture, 0 keeps full resolution. |

All four are latched and archived. The game applies them after
`vid_restart`, and the multisample count only after the game restarts,
because the window and its GL context survive a `vid_restart`.

For the sharpest picture:

```
seta r_ext_multisample 4
seta r_ext_texture_filter_anisotropic 1
seta r_ext_max_anisotropy 16
seta r_picmip 0
```

## Fixes

- **Screenshots under the shader gamma.** On macOS the gamma and
  overbright are applied by a shader pass at the end of the frame. A
  `screenshot` used to read the back buffer at the start of the next
  frame. That buffer still held the previous frame after its gamma
  pass, and the shot's own gamma correction brightened it a second time.
  With `r_gamma 1.8` a shot came out almost white. The shot is now taken
  at the end of the frame, before the gamma pass, and gets the
  correction once, so it matches the screen.

## Map compiler

- **Ambient occlusion (`q3map -light -dirty`).** Darkens inner corners,
  the feet of walls and narrow gaps in the lightmaps. See
  [tools/map/README.md](tools/map/README.md).
- **Bounced light (`q3map -light -bounce N`).** Light reflected off walls
  and the ground fills shadows with soft, tinted light. See the same
  README.
