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
| `r_supersample` | `1` | Our own; in the GL renderer works only with `r_fbo 1` (the wgpu renderer needs no `r_fbo`). `2` draws the frame at twice the window's width and height, and the present pass averages each 2x2 block down to one pixel. This smooths what multisampling cannot: texture shimmer and alpha-tested edges such as grates and foliage. The game sees the larger size, so `glConfig` and screenshots use it too, and screenshots come out at double size. The console font is drawn in pixels, so it looks half as large. Latched. |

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

## The wgpu renderer

`q3-renderer-wgpu` is a second renderer (our own): the same front end as
the OpenGL one, with the drawing done through wgpu (Metal on macOS). It
always draws into an off-screen half-float scene, as `r_fbo 1` does, and
presents it through a shader. Turn it on with

```
quake3 +set cl_renderer wgpu
```

or put `seta cl_renderer "wgpu"` in `q3config.cfg` or `autoexec.cfg`. The
renderer is made before the configs run, so the game reads `cl_renderer`
from them ahead of time; a change takes effect at the next start of the
game, and `vid_restart` keeps the current renderer (it says so). `gl` is
the default.

Settings it reads:

- the shared ones above: `r_ext_multisample`, the anisotropy cvars,
  `r_picmip`, `r_tonemap`, `r_bloom`, `r_bloom_threshold`,
  `r_bloom_intensity`, `r_ssao`, `r_ssao_radius`, `r_ssao_intensity` and
  `r_supersample`, with the same meaning and look as in GL with `r_fbo 1`.
  `r_fbo` itself is not needed. `r_supersample 2` works without it: the
  scene is drawn at twice the window's size and the present pass averages
  each 2x2 block. `r_ssao` and `r_bloom` work with multisampling.
- four of its own, archived, which the GL renderer ignores for now:

| Cvar | Default | Effect |
|---|---|---|
| `r_fxaa` | `0` | `1`: FXAA on the presented frame. Smooths the edges multisampling misses (alpha-tested grates and foliage, edges inside textures) for almost no cost, at the price of a little softness. |
| `r_sharpen` | `0` | Contrast-adaptive sharpening (in the manner of AMD's CAS), `0` (off) to `1`. Brings back texture detail that FXAA, supersampling or `r_picmip 1` soften. |
| `r_saturation` | `1` | Colour saturation of the presented frame: `1` is unchanged, `0` grey, above 1 more vivid. |
| `r_contrast` | `1` | Contrast about mid grey: `1` is unchanged. |

All of these take effect at once, except the latched
`r_ext_multisample`, anisotropy cvars, `r_supersample` and `r_picmip`
(after `vid_restart`).

For the best picture with wgpu:

```
seta cl_renderer "wgpu"
seta r_ext_multisample 4
seta r_ext_texture_filter_anisotropic 1
seta r_ext_max_anisotropy 16
seta r_picmip 0
seta r_tonemap 1
seta r_bloom 1
seta r_ssao 1
seta r_fxaa 1
seta r_sharpen 0.5
seta r_dlightMode 1
seta r_normalMapping 1
seta r_normalMapStrength 1
seta r_deluxeLight 1
seta r_specular 1
seta r_specularScale 0.25
```

The last six are the [modern lighting](#modern-lighting-wgpu) below.

Cost on an Apple M2 Pro, `timedemo 1` of `demo four` at `r_mode 4`
(1600x1200) with `com_maxfps 0` and `r_swapInterval 0`, the median of
five runs. At these rates the game is limited by the CPU more than by the
GPU, so effects that only add GPU work cost little:

| Settings | fps |
|---|---|
| nothing (wgpu defaults) | 804 |
| `r_tonemap 1` | 813 |
| `r_bloom 1` | 715 |
| `r_ssao 1` | 802 |
| `r_fxaa 1` | 807 |
| `r_sharpen 0.5` | 809 |
| `r_saturation 1.1`, `r_contrast 1.05` | 809 |
| `r_ext_texture_filter_anisotropic 1`, `r_ext_max_anisotropy 16` | 818 |
| `r_ext_multisample 4` | 760 |
| `r_ext_multisample 4`, `r_ssao 1` | 505 |
| `r_ext_multisample 4`, `r_bloom 1` | 629 |
| `r_supersample 2` (3200x2400) | 783 |
| the "best picture" settings above without the lighting | 389 |
| the lighting settings alone (median of three) | 727 |
| the "best picture" settings above (median of three) | 365 |
| GL, `r_fbo 1` (for comparison) | 755 |
| GL, `r_fbo 1`, `r_bloom 1` | 753 |
| GL, `r_fbo 1` and the same "best picture" settings | 441 |

Bloom costs about 0.15 ms a frame, so its 13 small passes were kept as
they are. Multisampling makes SSAO and bloom dearer: wgpu does not
resolve depth, so for SSAO a pass copies one sample of each pixel's depth
out of the multisampled buffer, and after either effect another writes
the processed view back into the multisampled buffer, which the rest of
the frame keeps drawing into. Each of these passes costs about 0.15 ms,
and SSAO itself costs more on top of multisampling (about 0.4 ms), so
`r_ext_multisample 4` with `r_ssao 1` is the most expensive pair. GL is
somewhat faster with the same settings; it draws the rest of the frame
into the resolved buffer instead, and ignores FXAA and sharpening.

wgpu filters anisotropically only when the mipmap filter is linear too,
so with the anisotropy cvars on, the default `r_textureMode
GL_LINEAR_MIPMAP_NEAREST` is drawn as `GL_LINEAR_MIPMAP_LINEAR`; the
picture then matches GL's in that mode.

Not drawn yet by the wgpu renderer: the debugging views `r_showImages`,
`r_shownormals` and `r_measureOverdraw`.

### Modern lighting (wgpu)

Our extension, wgpu only, every part off by default (then the picture is
retail's, checked with `tools/parity`). All the cvars are archived.

| Cvar | Default | Effect |
|---|---|---|
| `r_dlightMode` | `0` | `1`: per-pixel dynamic lights. Each light covers the area retail's does, as brightly, and adds light the same way: in proportion to what is already on screen (additive lights add their colour). Its falloff is computed per pixel instead of projecting retail's 16x16 texture, which is only interpolated between vertexes. That falloff is a smoothstep fitted to the texture: full to 0.17 of the radius, none from 0.55, and the same total light. Nothing is lit from behind, and with `r_normalMapping` the bumps shade it. World surfaces take every light that reaches them, which also removes retail's hard cut-offs where a surface spans BSP leaves. Models keep retail's per-vertex lighting. |
| `r_normalMapping` | `0` | `1` (after `vid_restart`): normal maps generated at load from the brightness of each world and model texture (Sobel filter, mipmapped). Not for lightmaps, 2D art, fonts, skies, sprites or environment maps. Texture memory roughly doubles. On its own it changes nothing; the cvars below use it. |
| `r_normalMapStrength` | `1` | Height of the generated bumps (after `vid_restart`). |
| `r_deluxeLight` | `0` | `1` with `r_normalMapping`: bumps under the static light. Lightmaps have no direction, so one is taken per vertex from the light grid, and the lightmapped colour is scaled by the bumped over the flat shading (0.5 to 1.5): a flat texture looks exactly as before. |
| `r_specular` | `0` | `1`: Blinn-Phong highlights on opaque lightmapped world surfaces (light-grid direction, lightmap colour), on per-pixel dlights and on models (their light direction). Gloss follows the texture's brightness. |
| `r_specularScale` | `0.25` | Strength of the highlights. |

The tangent frame comes from screen-space derivatives in the fragment
shader, so no per-vertex tangents are stored. Its orientation follows
the handedness of the view, so bumps keep their side in mirrors. Cost (as
above, `demo four`, median of three): defaults 811 fps, the six settings
of the "best picture" 727.

Recommended: all on, `r_normalMapStrength 1` and `r_specularScale 0.25`
(the "best picture" above). On q3dm1, q3dm7, q3dm17 and q3tourney2 the
generated bumps read as relief on stone and metal at strength 1: local
contrast rises 5 to 17%, brightness falls about 1%. At 2 they look
embossed and noisy, and the image darkens 2 to 4%. The highlights are
faint either way, because the gloss is only guessed from the texture's
brightness. At 0.4 lit stone starts to look wet, for no visible gain on
metal, so 0.25 is the better value. Generated bumps are a guess as well:
painted detail, signs and lettering get relief they should not have. If
that bothers you, leave `r_normalMapping` and `r_deluxeLight` off;
`r_dlightMode 1` and `r_specular 1` still work without them.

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
