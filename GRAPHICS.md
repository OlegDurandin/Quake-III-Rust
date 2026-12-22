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
presents it through a shader. The default renderer is `next`, built on
this one ([below](#the-new-renderer-next)); to go back to OpenGL run

```
quake3 +set cl_renderer gl
```

or put `seta cl_renderer "gl"` in `q3config.cfg` or `autoexec.cfg`. The
renderer is made before the configs run, so the game reads `cl_renderer`
from them ahead of time; a change takes effect at the next start of the
game, and `vid_restart` keeps the current renderer (it says so). `next`
is the default, `wgpu` picks this renderer alone. Its window is tagged Display P3 so macOS passes the
colours through unchanged, as it does for the GL window; tagged sRGB
they would look paler on a P3 panel.

Settings it reads:

- the shared ones above: `r_ext_multisample`, the anisotropy cvars,
  `r_picmip`, `r_tonemap`, `r_bloom`, `r_bloom_threshold`,
  `r_bloom_intensity`, `r_ssao`, `r_ssao_radius`, `r_ssao_intensity` and
  `r_supersample`, with the same meaning and look as in GL with `r_fbo 1`.
  `r_fbo` itself is not needed. `r_supersample 2` works without it: the
  scene is drawn at twice the window's size and the present pass averages
  each 2x2 block. `r_ssao` and `r_bloom` work with multisampling.
- seven of its own, archived, which the GL renderer ignores for now:

| Cvar | Default | Effect |
|---|---|---|
| `r_taa` | `0` | `1`: temporal antialiasing of the 3D view (see below). Smooths geometry edges about as well as `r_ext_multisample 4`, and also the edges inside textures, alpha-tested grates and shimmering highlights, for almost no cost; the picture is a little softer, and things that move on their own can leave a faint trail. |
| `r_fxaa` | `0` | `1`: FXAA on the presented frame. Smooths the edges multisampling misses (alpha-tested grates and foliage, edges inside textures) for almost no cost, at the price of a little softness. |
| `r_sharpen` | `0` | Contrast-adaptive sharpening (in the manner of AMD's CAS), `0` (off) to `1`. Brings back texture detail that FXAA, supersampling or `r_picmip 1` soften. |
| `r_saturation` | `1` | Colour saturation of the presented frame: `1` is unchanged, `0` grey, above 1 more vivid. |
| `r_contrast` | `1` | Contrast about mid grey: `1` is unchanged. |
| `r_hdr` | `1` | Extended dynamic range output on an HDR display (see below); `0`: SDR. Latched. |
| `r_hdrPeak` | `4` | With `r_hdr`: the most the brightest highlights may reach, in multiples of SDR white. |

**Temporal antialiasing (`r_taa 1`).** Each frame the main 3D view is
drawn shifted by a different fraction of a pixel (a 16-frame Halton
pattern), and blended with the frames before it, so a still picture
converges to one sampled 16 times per pixel. The earlier frames are
moved to where the camera now sees them, from the depth buffer and the
two cameras; the game has no motion vectors, so players, rockets and
other things that move on their own are reprojected as if they stood
still, and what would smear is pulled back to the colours around each
pixel (a clamp in YCoCg). On turns and strafes this keeps edges smooth
without visible trails, but textures lose some sharpness while the view
moves; a moving model can leave a faint, short trail. The history is
dropped on a teleport or another jump of the camera, a change of map or
resolution, `vid_restart`, and after any frame without a 3D view
(menus). Only the main view is blended: the HUD, the 3D heads of the
status bar, the menus and the inside of mirrors and portals are not;
the weapon is drawn without the shift and takes no history (as without
TAA). With `r_taa 1`, FXAA has little left to do; `r_sharpen` (about
0.4) is recommended to win back the softness. It works with and without
`r_ext_multisample`, and with `r_supersample 2` (not needed).

**HDR output (`r_hdr 1`).** Where the display has extended dynamic range
(the XDR panels of MacBook Pros, Pro Display XDR, an HDR monitor with
HDR on), the window is a half-float surface in extended Display P3, and
highlights can be brighter than white. Up to 0.75 the picture is the
same as on SDR; above it the `r_tonemap` shoulder rolls off to the
display's current headroom (polled once a second; macOS lowers it as
the screen brightness goes up) or `r_hdrPeak`, whichever is less, in
place of 1. Without `r_tonemap` values are cut at that peak, not at 1.
Overbright light (`r_overBrightBits`), bloom, sky and flares gain the
most. The console prints `...extended range output` at start when it is
on. Screenshots stay SDR, as without `r_hdr`. On an SDR display
`r_hdr` changes nothing.

All of these take effect at once, except the latched
`r_ext_multisample`, anisotropy cvars, `r_supersample`, `r_picmip` and
`r_hdr` (after `vid_restart`).

**`r_quality`** (our extension, archived) sets all of these at once:

| Level | What it turns on | fps (table below) |
|---|---|---|
| `0` | nothing: the retail picture | ~790 |
| `1` | full-size textures (`r_picmip 0`; retail's default 1 halves them) and trilinear filtering (`r_textureMode GL_LINEAR_MIPMAP_LINEAR`: no bands where the mip level changes), 16x anisotropy, `r_tonemap`, `r_hdr`, `r_fxaa`, `r_sharpen 0.3`, the [modern lighting](#modern-lighting-wgpu) (per-pixel dlights, bumps, specular) | ~750 |
| `2` | level 1 with `r_taa` in place of FXAA, `r_sharpen 0.4`, `r_bloom`, `r_ssao`, `r_sunShadows` (and `cg_shadows 0`), `r_dlightShadows`, [rounder curves and models](#rounder-curves-and-models) (`r_subdivisions 2`, `r_lodbias -2`, `r_smoothModels`) | ~220 |
| `3` (default) | level 2 with `r_ext_multisample 4`, `r_fxaa`, `r_sharpen 0.5`, `r_ssr`, `r_volumetric` and `r_subdivisions 1` | ~150 |

A level is applied once, when `r_quality` changes (the last level applied
is kept in `r_qualityApplied`, with the version of the table, e.g. `2.2`;
when a newer game adds cvars to the levels, a profile applied with an
older table gets only those at its next start). After that each of its cvars can be
changed on its own and stays changed. When the level is changed in the
game, the latched cvars (multisampling, anisotropy, `r_normalMapping`)
take effect after `vid_restart`. The GL renderer ignores the cvars it
does not have, and needs `r_fbo 1` for tonemap, bloom and SSAO.

High-resolution textures: `tools/upscale` makes a local pack of the
retail textures upscaled 4x with Real-ESRGAN
([README](tools/upscale/README.md)). A map's images are decoded on every
core before its shaders ask for them (our extension, both renderers), so
q3dm6 loads in about 0.6 s with the pack (1.55 s before), against 0.16 s
without it. `hires-normals` (same README) adds a pack of normal maps made
from the upscaled textures, used in place of the ones made at load. It
leaves the load time and the frame rate as they are: on `demo four` at
level 3, 2560x1440, the median was 125.9 fps without the packs, 122.8
with `zz_hires.pk3` and 132.1 with the normal maps too, all within the
run-to-run spread. `hires-materials` adds material maps (roughness and
metal) for the retail textures, from their names and colours: metal
shines in its own colour, stone stays matte. They are made at the retail
size and enlarged bilinearly at load (our extension; `ResampleTexture`
left steps a retail texel wide in the highlights), which adds about
0.05 s to a map's load.

By hand, level 3 without TAA and the sun shadows is:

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

An alternative for the antialiasing: `r_taa 1` and `r_sharpen 0.4` in
place of `r_ext_multisample 4`, `r_fxaa 1` and `r_sharpen 0.5`. In still
screenshots of q3dm17 and q3tourney2 geometry edges look about the same
as with multisampling and FXAA, and the edges inside textures and the
specular shimmer are steadier; it is much cheaper (multisampling makes
the post effects dearer, see below), but the picture is softer in motion
and models moving across the view may leave a faint trail. Using both
(`r_ext_multisample 4` with `r_taa 1`) works but costs the most.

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
| `r_taa 1` (median of three; 807 without it in the same series) | 785 |
| `r_ext_multisample 4` | 760 |
| `r_ext_multisample 4`, `r_ssao 1` | 505 |
| `r_ext_multisample 4`, `r_bloom 1` | 629 |
| `r_ext_multisample 4`, `r_taa 1` (median of three; 776 without TAA) | 471 |
| `r_supersample 2` (3200x2400) | 783 |
| the "best picture" settings above without the lighting | 389 |
| the lighting settings alone (median of three) | 727 |
| the "best picture" settings above (median of three) | 365 |
| everything: the "best picture" settings with `r_taa 1`, `r_sunShadows 1` and `cg_shadows 0` (median of three; 363 without those three in the same series) | 291 |
| the TAA alternative above (`r_taa 1`, `r_sharpen 0.4`, no multisampling or FXAA) with `r_sunShadows 1` and `cg_shadows 0` (median of three) | 490 |
| GL, `r_fbo 1` (for comparison) | 755 |
| GL, `r_fbo 1`, `r_bloom 1` | 753 |
| GL, `r_fbo 1` and the same "best picture" settings | 441 |

**Current costs (all levels and effects).** The same demo and size,
each configuration from a clean profile with its cvars set explicitly,
configurations alternated in five rounds. From level 2 on, the runs of
a configuration fall within a few percent and the table gives their
median. At levels 0 and 1 the frame rate is limited by the CPU and the
runs split between two clusters (for example about 790 and about 550
fps at level 0), whatever the configuration, so the table gives the
median of the upper cluster (runs within 10% of the best). Frame time
in ms is 1000 / fps.

| Configuration | fps | ms a frame |
|---|---:|---:|
| `r_quality 0` (the retail picture) | 793 | 1.26 |
| `r_quality 1` | 754 | 1.33 |
| `r_quality 2` | 220 | 4.55 |
| `r_quality 3` | 150 | 6.68 |
| level 3 with all the camera effects and the hires packs | 118 | 8.46 |
| GL, `r_quality 1` (with `r_fbo 1`) | 707 | 1.41 |
| GL, `r_quality 2` (with `r_fbo 1`; GL has no TAA, shadows from models or dlights, or HDR) | 594 | 1.68 |

What each effect costs at level 2 (its frame time with the effect
removed or added, against 4.55 ms):

| Effect | ms a frame |
|---|---:|
| `r_taa` | 0.08 |
| `r_ssao` | 0.73 |
| `r_bloom` | 0.84 |
| `r_sunShadows` (with `cg_shadows 1` instead) | 0.18 |
| `r_dlightShadows` | 0.39 |
| bumps and specular (`r_normalMapping`, `r_specular`, `r_deluxeLight`) | 0.20 |
| rounder curves and models (`r_smoothModels`, `r_subdivisions 2`, `r_lodbias -2`) | 0.01 |
| + `r_ext_multisample 4` | 1.09 |
| + `r_ssr` | 0.31 |
| + `r_volumetric` | 0.83 |
| + `r_dof 1` | 0.90 |
| + `r_motionBlur 1` | 0.34 |
| + vignette, grain and chromatic aberration | 0.20 |
| + the hires packs (`zz_hires.pk3`, `zz_hires_ui.pk3`) | 0.13 |

Level 2 costs 3.2 ms more than level 1; the effects it adds account for
2.2 ms of that, the rest is `r_sharpen` at its level 2 strength,
dropping FXAA for TAA and the work they share (the depth resolve for the
post effects). The comparison with the C engine is in
[PERFORMANCE.md](PERFORMANCE.md#c-rust-gl-and-wgpu).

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

The wgpu renderer draws the debugging views `r_showtris`,
`r_shownormals` and `r_showImages` as GL does. It does not draw
`r_measureOverdraw`, which counts overdraw in the stencil buffer.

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

### Sun shadows from models (wgpu)

Retail bakes the world's sun shadows into the lightmaps; players, items
and other moving models cast none. `r_sunShadows 1` (archived, default
`0`, wgpu only) makes MD3 models cast a sun shadow onto the world and onto
other models (and themselves).

- **The sun** is the `q3map_sun` of the map's sky shader, the same
  direction and colour q3map baked the map with. Maps without one (q3dm16,
  q3dm18 and some custom maps) get no sun shadows.
- **Shadow maps**: three cascades, 2048² depth maps along the sun,
  fitted to the first 320, 1000 and 3000 units of the view (at a 90°
  field of view a texel is about 0.4, 1.2 and 3.7 units) and snapped to
  whole texels, so shadows don't shimmer when you move. Each pixel uses
  the sharpest cascade that holds it; near a cascade's edge it blends
  into the next, so the seams don't show. Filtered with a 3x3 tent of
  bilinear comparisons (soft edges about 4 texels wide: under 2 units
  close up).
- **How dark**: a shadow takes away only the sun's part of the light.
  That part is estimated per pixel from the lightmap and the sun's
  intensity, so a model's shadow ends as dark as the baked shadows
  nearby. Where the baked light shows the world already shades the sun,
  or where a ray from the surface towards the sun doesn't reach the sky
  (indoors, under roofs; traced through the BSP once per vertex and
  cached), nothing more is darkened. At most 85% of the light is removed.
- `r_sunShadows 2` shows where and how much a shadow would darken: every
  surface in range is drawn fully shadowed. `r_sunShadows 3` tints every
  surface in range by its cascade (red, green, blue, nearest first) and
  draws the shadows at full strength.

Limits: only models drawn in the view cast, so a player just off screen
casts no shadow into it, and your own body casts none in first person
(use `cg_thirdPerson 1` to see it). Doors, platforms, sprites and
vertex-lit world surfaces neither cast nor receive. Shadows stop at 3000
units, fading out at the outer map's edge. `cg_shadows` blobs or stencil
shadows still draw on top; `cg_shadows 0` is recommended with it. Cost:
`demo four` (q3dm6) at `r_mode 4`, median of three, 778 fps off, 740 fps
on (about 5%). The three cascades cost no more than the single map they
replaced, within run-to-run noise (743 to 766 fps before, 751 to 768
after, same runs alternated): a cascade without casters is not drawn.

### Dynamic light shadows (wgpu)

Retail's dynamic lights (rockets, plasma, muzzle flashes, explosions)
ignore walls: a rocket in one corridor lights the other side of the
wall. `r_dlightShadows 1` (archived, default `0`, wgpu only, needs
`r_dlightMode 1`) makes the per-pixel lights of the world stop at walls,
doors and models.

- **Which lights**: up to four per view, those that reach into the view
  and light the most of it (largest radius for their distance). The
  others are drawn as before.
- **Shadow maps**: each of those lights gets a cube of six 512² depth
  maps, out to the corners of its footprint. A face that nothing casts
  into is not drawn.
- **Casters**: what is drawn in the view: world surfaces, brush
  entities (doors, platforms) and models. A model never casts for a
  light inside itself, so a rocket keeps its own light and a player the
  flash of its own gun; your gun in first person casts nothing.
- **Receivers**: world surfaces. Filtered with the sun's 3x3 tent, so
  edges are a few texels soft.
- `r_dlightShadows 2` draws the shadowed lights as fully shadowed (they
  add nothing), to show which lights have a map.

Limits: only surfaces drawn in the view cast, so a wall just off screen
casts nothing and some light can still leak in at the screen's edges.
Models and brush entities receive no dlight shadow (models keep retail's
per-vertex lighting). Cost: `demo four` (q3dm6) at `r_mode 4`, runs
alternated, 750 to 774 fps off, 726 to 742 fps on (about 3%).

### Screen-space reflections (wgpu)

`r_ssr 1` (archived, default `0`, wgpu only) makes the shiny surfaces
reflect what is on screen: chrome trim, polished metal walls, metal
floors and grates show the walls, lights, players and rockets around
them. Quake III has no material data, so the shiny surfaces are the
ones its artists gave a fake reflection:

- shaders with a `tcGen environment` stage (chrome, `*_shiny`, metal
  supports and doors) reflect 25% head-on;
- `surfaceparm metalsteps` (metal floors and grates) 15%.

Both reflect more at grazing angles, up to twice that (Fresnel, held
down because the surfaces are rough). The reflection is traced through
the depth buffer of the 3D view and blurred a little; it is blended in
before SSAO and bloom, so it is lit and glows like the rest.

Limits, as with any screen-space reflection: only what is on screen can
be reflected. Reflections fade out towards the screen's edges, and
where a ray finds nothing (it leaves the screen, turns back towards the
camera or reaches the sky) the shader's own fake reflection is all
that remains. Surfaces behind something in the view show nothing behind
it. Your gun is neither reflected nor a reflector. Mirrors and portals
are not traced. `r_ssr 2` shows the reflections alone: their colour
where a ray hit, dark red where a shiny pixel found nothing. Cost:
`demo four` (q3dm6) at `r_mode 4` with level 2 of `r_quality`, runs
alternated, 217 to 223 fps off, 200 to 206 fps on (about 0.4 ms a
frame, 8%); `r_quality 3` turns it on.

### Volumetric light (wgpu)

`r_volumetric 1` (archived, default `0`, wgpu only) lights the air where
the sun shines through it: a hazy glow over sunlit courtyards, strongest
looking towards the sun, cut by the shadows of walls, pillars and
arches, and shafts of light through openings into darker rooms.
`r_volumetricIntensity` (default `1`) scales it.

- **The sun** is the map's `q3map_sun`, as for the sun shadows; a map
  without one gets no volumetric light. Its colour tints the air.
- **Where the sun reaches**: once per map, the world is drawn into a
  2048² depth map along the sun, over the whole map. Glass, water and
  other translucent surfaces let the light through; grates and fences
  let it through their holes.
- **The air**: each pixel's view ray is marched at half resolution in 32
  steps, up to 3000 units (600 through the sky); its length in sunlight
  gives the light, more towards the sun (Henyey-Greenstein, g = 0.35:
  up to 3.2 times the mean). The sunlit air also dims what lies behind
  it by as much as it lights up (the view becomes `view · T + light ·
  (1 - T)`), so a bright sky or a lit courtyard keeps its contrast
  instead of turning milky; air in shadow changes nothing. Before bloom.

Limits: models (players, items, the gargoyles of q3dm7) and brush
entities don't shadow the air. Light from lamps and dlights doesn't
scatter; nor does the light of Quake III's fog volumes. Indoors without
openings to the sky there is nothing to see. `r_volumetric 2` shows the
light in the air alone. Cost: `demo four` (q3dm6) at `r_mode 4` with
level 2 of `r_quality`, runs alternated, 204 to 206 fps off, 186 to 190
fps on (about 0.45 ms a frame, 9%); `r_quality 3` turns it on.

### Rounder curves and models

Both renderers. Three cvars make round things look round; levels 2 and
3 of `r_quality` set them.

- **`r_subdivisions`** (retail, latched, default `4`): how finely the
  curved patches of the maps (arches, columns, pipes, the bowls of
  q3dm7) are cut into triangles, as the largest error in world units.
  Level 2 sets `2`, level 3 `1`.
- **`r_lodbias`** (retail, default `0`): `-2` always draws the most
  detailed version of a model, not the coarser ones it has for far away.
- **`r_smoothModels`** (our extension, latched, default `0`): rounds the
  models (players, weapons, items) at load. Each triangle is cut into
  four, and the new points are bent out along the model's normals
  (Phong tessellation), at most as far as a circle through the edge's
  ends would rise. Shoulders, heads, armour and health spheres lose
  their facets; flat sides stay flat. Edges where the faces meet at
  more than 50 degrees stay sharp, so weapons keep their shape, and so
  do the open borders where one part joins another (neck, waist).
  Boxy parts whose corner normals were averaged (a vertex normal more
  than 40 degrees off a face at it) stay straight too, and thin strips
  (a beam, a sight) stay thin. The 19 of the 700 retail surfaces that
  would pass the engine's limit of 1000 vertices a surface (the
  shotgun, Orbb's legs) are cut into several surfaces that fit, with
  the same name and shaders.

The latched ones take effect after `vid_restart`.

### Camera effects (wgpu)

Five archived cvars, all default `0` and wgpu only, make the main view
look shot through a camera. They apply after TAA and before the HUD,
which stays sharp, and no `r_quality` level turns them on: they are a
matter of taste.

- **`r_dof`**, depth of field. The camera focuses on what is under the
  crosshair; nearer and farther things blur the more the further they
  are from it, up to 8 pixels at `1` (at 1080 lines; up to `4`). A
  sharp object in front of a blurred background keeps its edge, and
  the weapon stays sharp.
- **`r_motionBlur`**, motion blur of the camera's own motion. The
  shutter is open `r_motionBlur`/60 s of game time, so the blur is the
  same at any frame rate; it is capped at 5% of the view's height.
  Teleports, respawns and frames without a world view don't smear.
  Moving players and the weapon aren't blurred.
- **`r_vignette`**: darkens the corners, by up to this fraction (0..1).
- **`r_filmGrain`**: noise of this amplitude, a new pattern each frame
  (`0.04` is subtle).
- **`r_chromaticAberration`**: red and blue drift apart towards the
  edges, by up to this many pixels at 1080 lines.

Cost (`demo four` at `r_mode 4`, level 2 of `r_quality`; the machine
was busier than for the numbers above, about 155 fps without them):
depth of field about 0.7 ms a frame, motion blur and the lens effects
about 0.3 ms each, all of them about 1.4 ms.

### The new renderer (next)

`cl_renderer next` (latched, the default) is the renderer of the modernisation
([DECISIONS.md](DECISIONS.md)). It starts as the wgpu renderer and takes
the frame over one step at a time; every setting of the wgpu renderer
works in it too. Steps so far:

| Cvar | Default | What it does |
|---|---|---|
| `r_toneMap` | `1` | How light above white reaches the screen. `0`: as the wgpu renderer (clip, or the `r_tonemap` shoulder, per colour channel). `1`: in linear light, after Khronos' "PBR Neutral" (without its toe, so the darks stay retail's): while every channel is below 0.76 of the peak (about 0.89 on screen) nothing changes; above it the brightest channel rolls off smoothly to white (or to the peak of an HDR display) and the colour keeps its hue and nearly all its saturation, so glowing orange stays orange instead of being clipped to yellow. `2`: the ACES curve, scaled so mid grey stays where it was: more contrast, deeper shadows. Takes effect at once. |
| `r_pbr` | `1` | With `r_specular 1` (as in `r_quality 2` and `3`): physically based highlights, Cook-Torrance with GGX, height-correlated Smith and Schlick's Fresnel, instead of Blinn-Phong. The material is still guessed from the texture's brightness, matched to the old highlights: same width, nearly the same strength head-on (60 to 88%); what is new is the soft GGX tail and the Fresnel rise at grazing angles. `0`: the wgpu Blinn-Phong. After `vid_restart`. |
| `r_softShadows` | `1` | Soft shadows (PCSS) for `r_sunShadows` and `r_dlightShadows`: a shadow is sharp where the caster meets the surface and softens with the distance between them, as from a light of real size (the sun as a disk about 1.1° across in radius, a dynamic light as a sphere of radius 4). Per pixel: a search for the blockers' mean depth (16 depth reads for the sun, 12 for a dlight), then a filter of that width (as many bilinear comparisons), between 1.5 texels (the old tent's reach) and 8 (sun) or 6 (dlight). `0`: the wgpu 3x3 tent, the same softness everywhere. About 3% at `r_quality 2` (257 to 248 fps). After `vid_restart`. |
| `r_taaMotion` | `1` | With `r_taa 1`: motion vectors for moving models (players, rockets, items, gibs). Without them TAA looks up every pixel's history as if the point stood still and only the camera moved, so moving models rely on the clamp and leave faint trails. With them, each model is drawn again into a motion texture (where each of its points was last frame) and TAA takes the history from there. Models are matched across frames by model, skin and nearest position; vertex animation is not included. Measured on fixed frames of `demo four`: the TAA error on moving models against a frame without TAA is 8% lower (5.66 to 5.23). About 3% (249 to 241 fps at `r_quality 2`). Takes effect at once. |
| `r_fogScatter` | `1` | Volumetric fog: the light of dynamic lights (rockets, plasma, explosions, muzzle flashes) scatters in the air towards the eye, so they glow around them: faintly in clear air, strongly inside the map's fog volumes. Integrated per pixel in closed form along the view ray, up to the scene's depth, so walls cut the glow; no shadows inside it. `0` off, larger values stronger. About 2% at `r_quality 2` (240 to 236 fps). Takes effect at once. |
| `r_fogHaze` | `0.0005` | The density of clear air for `r_fogScatter`, per unit; fog volumes add `1 / distanceToOpaque`. |
| `r_gtao` | `1` | Latched. Ambient occlusion of `r_ssao` by GTAO (horizon search in two screen slices, closed-form cosine-weighted visibility) instead of the hemisphere kernel: flat surfaces stay unoccluded at any angle, creases darken by how much of the hemisphere they hide. Same 16 depth reads, same radius, intensity and blur. `0` keeps the kernel. |
| `r_ssrGloss` | `1` | Latched. Glossy `r_ssr` reflections: each frame the ray is mirrored about a microfacet normal drawn from the GGX lobe (chrome α 0.05, metal floors 0.22) and TAA averages the frames, so a reflection is sharp near its object and spreads out with distance instead of a sharp, evenly blurred copy. Without `r_taa` the noise shows (`r_quality 3` turns on both). `r_quality 3`, AC power: 152 → 149 fps. `0` keeps the mirror. |
| `r_gi` | `1` | One bounce of the dynamic lights (rockets, plasma, explosions, muzzle flashes) off the walls around them; the static light's are baked at map load (`r_lightBounce`). Half-resolution rays, one per pixel per frame, averaged by TAA. `1`: ray queries against the world's opaque surfaces where the device has them (Apple M-series under wgpu 30; walls off screen reflect too, the lights cast shadows), else as `2`; `2`: a march through the depth buffer (on-screen only, no shadows); `0` off. Needs `r_taa`. Doors, platforms and models neither block nor reflect it. `demo four`, `r_quality 2`, AC power: 224 → 197 fps (`2`: 200). |
| `r_giStrength` | `1` | The bounce's strength. |
| `r_particles` | `1` | GPU particles of the map's `fx_particles` entities (stage 4): a compute pass moves them, and they are drawn as glowing quads into the HDR scene, softened where they meet surfaces. `kind dust`: motes drifting around `origin` within `radius`. `kind sparks`: every `period` seconds `count` sparks thrown from `origin`, falling under gravity and bouncing off whatever the depth buffer shows. They add light but are not lit or shadowed themselves. Retail maps have no emitters. Takes effect at once. |
| `r_decals` | `1` | Projected decals of the map's `fx_decal` entities (stage 4): grime, scorch marks and worn paint stripes laid over whatever surface is inside the decal's box, by the depth buffer; they fade on surfaces turned away and towards the ends of the box. A decal multiplies the lit colour (paint is tuned for mid-grey floors) and has no normal or roughness of its own. The patterns are computed in the shader. Retail maps have none; the game's own marks are unchanged. Takes effect at once. |
| `r_lightmapCubic` | `1` | Smooth lightmaps: at map load every lightmap page is made 4 times larger with a cubic B-spline, then read bilinearly as before. Retail lightmaps hold one texel per 16 units, and bilinear filtering shows the grid: static shadow edges step along it, and light pools and shaded columns crease at every texel where the slope of the light changes. The B-spline's slope is continuous, so the same texels give smooth gradients and rounded shadow edges, a little softer than before; the creases left are a quarter of a texel apart. Each texel is filtered only within its surface's lightmap block (q3map packs the blocks edge to edge), so no surface takes in its neighbour's light. Nothing changes per frame (the shaders are the wgpu renderer's); the lightmaps take 16 times the memory, 1 MB a page. `0`: retail lightmaps. Latched: after `vid_restart`, which loads the map again. |
| `r_lightBounce` | `2` | Bounced static light. Retail q3map lights each lightmap texel only from the lights and the sky it sees directly (Quake 2's radiosity was left out; q3map2 brought it back as `-bounce`), so a corridor next to a lit hall stays as dark as its own lights leave it. At map load every lightmap texel sends 64 cosine-weighted rays into the world's opaque surfaces (our own BVH, on every core); where a ray hits, the lightmap there times the mean colour of the hit shader's texture comes back. Their mean, smoothed within the texel's lightmap block, is added to the lightmap; the vertex-lit models get it per vertex and the light grid (players, items) a mean over the sphere in its ambient part. Sums are in linear light (gamma 2.2), rays hitting the back of a wall don't count. The value is the number of bounces (0–4); `0` retail lightmaps. Shadows and the light's direction stay; dark corners near lit rooms brighten (the darkest quarter of a frame by 10–80%). Nothing per frame: `demo four` 125 → 128 fps (noise); the load takes 0.3–0.9 s more (q3dm7: 253 000 texels, 36M rays, 0.89 s on an M5 Pro). Latched: after `vid_restart`. |
| `r_lightBounceScale` | `1` | What the bounced light is multiplied by (0–4); 1 is physical. Latched. |
| `r_occlusion` | `1` | How much the occlusion of the material maps (the ORM's red) darkens their textures, 0 to 1. Applied to the colour of every mip level when a texture loads, so it costs nothing per frame: the joints between bricks, cracks and the gaps around panels take less light. It darkens direct light too, because the retail lightmaps mix direct and ambient light (glTF's occlusion damps only the ambient). Only textures with an `_orm` map that has occlusion are affected; `hires-materials` makes it as a cavity map. Demo four at 2560×1440 on an M5 Pro: about 134 fps either way. Latched: after `vid_restart`. |
| `r_probes` | `1` | Reflection probes for `r_ssr`. Screen-space reflections only find what is on screen; a ray that leaves it, turns towards the eye or ends in nothing reflected nothing. At a map's first world view the front end places up to 64 probes on a grid in the map's open space (at least 24 units from walls; 31–46 on retail maps, 0.01–0.02 s), each with the box of its room (the walls along the six axes), and every 64-unit cell of the map is given the nearest probe it can see. Each probe's six 128x128 faces are rendered as world views without entities, dynamic lights or post effects, 12 faces a frame over the first frames (a frame has room for 65536 draw surfaces), and copied into a cube map array (`Rgba16Float`, about 1.5 MB a probe). From then on a reflection ray that misses takes the colour of its cell's probe along the ray corrected for the box (parallax-corrected cube maps), and a hit fades into it at the screen's edges and the ray's end instead of into nothing. `demo four`: 109.4–109.9 → 108.6–109.0 fps. `0`: none. Latched; from the next map. |
| `r_ssrMetals` | `1` | Shaders whose texture's material map (`_orm`) is mostly metal reflect in `r_ssr` too (reflectance 0.2), besides retail's chrome (`tcGen environment`, 0.25) and metal floors (`metalsteps`, 0.15). Latched. |
| `r_emissive` | `2` | Self-lit surfaces: the stages of shaders with `q3map_surfacelight` (not skies) that give light rather than take it are drawn brighter than white, so lamps, torch flames, lava and jump pads glow in the HDR scene, bloom picks them up and the tone curve keeps them bright. These are the additive stages that are not lightmaps (the glow over a lamp's lit texture), and in shaders without a lightmap (lava, flames) the opaque or additive stages not lit by the vertexes or the light grid. Their colour is multiplied by `1 + r_emissive × w`, where `w = log10(surfacelight) / 4` clamped to 0.5–1.25 (lava's 150 about half of a ceiling lamp's 10000). The light these surfaces give is in the lightmaps already (q3map's surface lights), so they light nothing more and do not feed `r_gi`. `0` as retail, up to 8. The brightness goes to the stage shader as a uniform, so lamps of any brightness share the stages' pipelines. Demo four at 2560×1440 on an M5 Pro: no difference beyond run-to-run noise (133.7 fps off, 133.5 on; BENCHMARKS.md). Takes effect at once. |
| `r_envReflect` | `1` | The lit shader's static pass reflects the reflection probes (`r_probes`) on lightmapped surfaces of the world and of brush models (doors, lifts, platforms, moving or not: the shader takes their local position, normal and view into the world with the draw's local-to-world axes, so that they shine like the walls around them): the mirror ray, corrected for the probe's box, samples a mip level of the cube map by roughness (the material map's, else from the texture's brightness, 0.4–0.8); the mip levels are 9-tap blurs of the level above, made once when every face is in (a compute dispatch per level: about 1 ms, where a render pass per face cost a 35–55 ms hitch). Dielectrics add Schlick's reflectance (0.04 head-on, more at grazing angles), metals of the material maps add half the reflection tinted by their albedo; the map's own light stays, and dark corners of the lightmap reflect less. Shows as a sheen on floors seen at a low angle. Models (the weapon in hand, players, items) are lit by the probes too, in the model specular pass (`r_specular`): the light grid's ambient is spread around the model by where the probe's light comes from (its mean kept), and they reflect the probe (metals at a quarter, tinted by their albedo; others by Schlick), faded by the model's own light from the grid so that a model in a dark corner does not shine with a brighter room's reflection. Demo four at 2560×1440 on an M5 Pro, 5 runs: no difference beyond run-to-run noise (128–135 fps either way). Latched. |
| `r_exposure` | `0` | Exposure in stops before the curve (`1` doubles the light, `-1` halves it), from -8 to 8. Takes effect at once. |

On retail maps with the default overbright the difference from `wgpu` is
small (within run-to-run noise in `tools/parity/compare.sh q3dm17
"wgpu next"`): it shows on items and lights that are brighter than white.
It costs nothing measurable (`benchmarks/renderers.sh`).

### Material maps (wgpu and next)

With `r_normalMapping 1` (on from `r_quality 1`) a texture may come with
material maps next to it, as files: `<name>_n` is a tangent-space normal
map in glTF's convention (green up the image) and `<name>_orm` holds
occlusion, roughness and metallic in red, green and blue, as glTF's
ORM texture. Each loads as `.tga`, `.jpg` or `.png` and is resampled to
the texture's size. The normal map replaces the generated one; the
roughness sets the width of the highlights (`r_pbr`: GGX with α the
roughness squared, at least 0.05; Blinn-Phong otherwise) and F0 is 0.04
for a dielectric. A metal (metallic over a half) takes F0 1 and highlights
in its own colour. `cl_renderer next` multiplies the texture's colour by
the occlusion when it loads (`r_occlusion`). Retail data has no material
maps, so retail maps look exactly as before. PNG images load too
(ioquake3's loader).

### glTF models and static props (all renderers)

A model name ending in `.glb` or `.gltf` loads a glTF 2.0 file (meshes of
the default scene with their node transforms, metallic-roughness
materials, embedded or neighbouring PNG and JPEG images) as a one-frame
MD3, so it is drawn and lit like any other model. One glTF metre is 32 map
units, glTF +Y up is Quake +Z, the asset's front (+Z) faces Quake +X. Each
material becomes the default model shader of its base colour (times its
factor), with its normal and roughness-metallic textures as the material
maps above; a shader script named `<model>_<material>` replaces it (for
blending, glow or two sides). A map places models with `misc_prop`
entities (`model`, `origin`, `angles` or `angle`, `modelscale`): the
renderer adds them to every view of the world, lit by the light grid,
casting the sun and dynamic light shadows. `r_staticProps 0` hides them.
The game ignores the entity.

## Fixes

- **Stutter at teleporters (wgpu and next).** A render pipeline is built
  the first time a combination of states is drawn, and with a cold
  shader cache (after a reboot or a new build) Metal takes tens to
  hundreds of milliseconds for one. A teleport shows a new room at once,
  so several came together: a 1 s frame just before the jump in the
  teleporter demo of q3dm7. `r_emissive` made it worse, as its brightness
  was a pipeline constant and each lamp brightness a pipeline of its
  own. The brightness is now a uniform (no pipeline per lamp), and the
  renderer keeps the list of the pipelines it built in
  `pipelines.cache` below `fs_homepath/<gamedir>`: written a few seconds
  after the last new one and at shutdown, and built while the renderer
  starts (33 pipelines in about 5 ms with a warm cache). Lines it cannot
  read, and keys the device rejects, are skipped; delete the file to
  start over. In the same demo the frames around the teleport now stay
  within the run-to-run spikes of the rest of it (12–20 ms at worst,
  median 6).
  The list helps only from the second session with the same profile, so
  the first one still stalled at the portal of the teleporter (615 ms:
  the static pass with the reflection probes and a clip plane). The
  renderer now also builds, when it starts, one pipeline of each shader
  variant that its settings can draw: the stages (`TEX_ENV` × `ATEST`)
  and the static, model specular, dlight and sun shadow passes, with
  and without the probes and the portal clip plane (76 at `r_quality 3`;
  1.2–1.6 s with a cold cache, about 20 ms with a warm one). A pipeline
  that differs from these only in blending or culling reuses the
  compiled shader and takes about a millisecond. On a first session with
  an empty profile the worst frame of that demo is now its first (23 ms).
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
- **Post-processing under the HUD's 3D models.** SSAO, bloom and TAA
  run once the world view is drawn, but used to wait for the next
  command that was not another view. The status bar's 3D heads and
  icons are views of their own, drawn right after the world, so the
  post-processing came after them and read their depth instead of the
  world's. In GL that spoiled only the rectangles of those icons; the
  wgpu renderer clears the whole depth buffer for each view, so SSAO
  and TAA's reprojection saw no world at all whenever the HUD was on. A
  view without the world now runs the pending post-processing first.

## Map compiler

- **Ambient occlusion (`q3map -light -dirty`).** Darkens inner corners,
  the feet of walls and narrow gaps in the lightmaps. See
  [tools/map/README.md](tools/map/README.md).
- **Bounced light (`q3map -light -bounce N`).** Light reflected off walls
  and the ground fills shadows with soft, tinted light. See the same
  README.
