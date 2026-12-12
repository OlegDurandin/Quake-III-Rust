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
| `r_tonemap` | `0` | Our own: a soft shoulder in the gamma ramp instead of the hard clip of overbright light. Below three quarters of full brightness the picture is unchanged. Above it, light that used to flatten to white rolls off smoothly and keeps its gradients and hue. Takes effect at once. Retail maps rarely clip (under 0.5% of the pixels in our test shots), so it matters most on brightly lit custom maps. It needs overbright (`r_overBrightBits 1`) and the shader or hardware gamma. |
| `r_bloom` | `0` | Our own, named as in Quake3e: a glow around the bright parts of the 3D view, such as flames, lamps and lit skies. The HUD, console and menus do not glow. Takes effect at once. Needs GLSL 1.20 and framebuffer objects. |
| `r_bloom_threshold` | `0.6` | What counts as bright for `r_bloom`, as displayed brightness: 1 is white, and overbright light goes above it. |
| `r_bloom_intensity` | `0.5` | Strength of the glow. |
| `r_ssao` | `0` | Our own: screen-space ambient occlusion. Darkens corners, creases and the ground under items and players in the 3D view, from its depth buffer, on any map and on models too. Takes effect at once. `2` shows the occlusion alone, for tuning. Needs GLSL 1.20 and framebuffer objects. |
| `r_ssao_radius` | `24` | How far the occlusion reaches, in world units. |
| `r_ssao_intensity` | `1.5` | Strength of the occlusion. |
| `r_fbo` | `0` | Our own, named as in Quake3e: the frame is drawn into an off-screen half-float buffer and presented through a shader, instead of straight into the 8-bit window. Light above white survives until the present pass, which applies overbright, gamma and `r_tonemap` to it. `r_ssao` and `r_bloom` read the buffer directly. The multisampling of `r_ext_multisample` goes to this buffer. Latched. Needs GLSL 1.20 and framebuffer objects; without them the game draws to the window as usual. |
| `r_supersample` | `1` | Our own; works only with `r_fbo 1`. `2` draws the frame at twice the window's width and height, and the present pass averages each 2x2 block down to one pixel. This smooths what multisampling cannot: texture shimmer and alpha-tested edges such as grates and foliage. The game sees the larger size, so `glConfig` and screenshots use it too, and screenshots come out at double size. The console font is drawn in pixels, so it looks half as large. Latched. |

The first four, `r_fbo` and `r_supersample` are latched and archived. The game applies
them after `vid_restart`. Without `r_fbo` the window's multisample count
changes only after the game restarts, because the window and its GL
context survive a `vid_restart`; with `r_fbo` it changes at
`vid_restart`.

For the best picture:

```
seta r_ext_multisample 4
seta r_ext_texture_filter_anisotropic 1
seta r_ext_max_anisotropy 16
seta r_picmip 0
seta r_tonemap 1
seta r_bloom 1
seta r_ssao 1
seta r_fbo 1
```

Cost on an Apple Silicon Mac, `timedemo` of `demo four` at `r_mode 4`
with 4x multisampling, the median of three runs: about 710 fps without
`r_fbo`, with or without `r_ssao` and `r_bloom`, and about 510 fps with
`r_fbo 1`, again with or without them. The scene buffer costs about
0.6 ms a frame. `r_supersample 2` on top of that, which draws at
3200x2400, runs at about 175 fps.

## Fixes

- **Multisampling on macOS.** The macOS window (NSOpenGL) did not ask
  its pixel format for samples, so `r_ext_multisample` did nothing
  there. It now asks for a multisampled format first and falls back to
  one without samples.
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
