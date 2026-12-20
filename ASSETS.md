**English** · [Русский](ASSETS.ru.md)

# Assets

Every image, model, map and sound of the new content, with its source and
licence. The rule: no Quake III asset or trademark goes into our content;
each one is either original or CC0, and is listed here before it is
committed or built.

## Where the content comes from

So far all of it is **original, made in code**: the functions below
compute every texel and vertex, and nothing is copied from an image,
model or map. The crate is [`q3-content`](crates/q3-content).
`cargo run --release -p q3-content --bin refroom -- target/refroom` writes
the files under `target/refroom/quake3/baseq3/`. The generated files are
not checked in; the code is the source. Like the rest of the repository,
the code and its output are under GPL-2.0-or-later.

| Files | Made by | Licence |
|---|---|---|
| `textures/refroom/concrete.tga`, `_n.png`, `_orm.png` | `materials::concrete`: value-noise blotches, grain and pits | original, GPL-2.0-or-later |
| `textures/refroom/plaster.*` | `materials::plaster`: noise clouds, trowelled relief | original, GPL-2.0-or-later |
| `textures/refroom/tiles.*` | `materials::tiles`: 4 x 4 glazed tiles, recessed grout | original, GPL-2.0-or-later |
| `textures/refroom/metal_panel.*` | `materials::metal_panel`: brushed steel, seams, rivets | original, GPL-2.0-or-later |
| `textures/refroom/wood.*` | `materials::wood`: planks, grain, gaps | original, GPL-2.0-or-later |
| `textures/refroom/painted_metal.*` | `materials::painted_metal`: worn red paint, ribs | original, GPL-2.0-or-later |
| `env/refroom/sky_*.tga` | `room::sky_images`: a sky gradient | original, GPL-2.0-or-later |
| `models/refroom/crate.glb` | `props::crate_box` (wood maps embedded) | original, GPL-2.0-or-later |
| `models/refroom/barrel.glb` | `props::barrel`: a lathe profile (painted metal) | original, GPL-2.0-or-later |
| `models/refroom/lamp.glb` | `props::lamp`: shade, cord, bulb (`materials::enamel`) | original, GPL-2.0-or-later |
| `models/refroom/sphere_d0..4.glb`, `sphere_m0..4.glb` | `props::sphere`: material spheres (factors only) | original, GPL-2.0-or-later |
| `scripts/refroom.shader` | `room::shader_text`: the sky and the lamp bulb | original, GPL-2.0-or-later |
| `maps/refroom.map`, `.bsp` | `room::map_text`, compiled by the Rust q3map (BSP, vis, light) | original, GPL-2.0-or-later |

### Ferrovane (stage 5)

The data of the original game ([GAME.md](GAME.md)) is made the same way,
by the crate [`fv-content`](crates/fv-content):
`cargo run --release -p fv-content --bin fvdata -- <base path>` writes
`<base path>/ferrovane/`. The game reads nothing else.

| Files | Made by | Licence |
|---|---|---|
| `default.cfg` | `DEFAULT_CFG`: key bindings and settings written for the game | original, GPL-2.0-or-later |
| `gfx/2d/bigchars.tga` | `font::sheet`: our own 5×9 dot-matrix glyphs, square lamp dots | original, GPL-2.0-or-later |
| `gfx/fv/console.tga`, `glow.tga` | `console_image`, `glow_image`: steel panels, rivets, furnace glow | original, GPL-2.0-or-later |
| `gfx/fv/menuback.tga` | `menuback_image`: a casting hall in silhouette against the pour's glow | original, GPL-2.0-or-later |
| `scripts/fv_engine.shader` | `SHADERS`: the console, the menu background, the character sheet, white | original, GPL-2.0-or-later |
| `models/players/drone/*`, `scripts/fv_drone.shader` | `drone`: the maintenance drone's three MD3 parts, poses, `animation.cfg`, skins, body textures and icons, the lens shaders | original, GPL-2.0-or-later |
| `models/fv/weapons/*`, `models/fv/items/*`, `models/fv/*.tga`, `models/gibs/*`, `icons/fv/*`, `scripts/fv_kit.shader` | `kit`: the weapons' flashes, the default hand, the slag glob, the pickups, the scrap, metal and flash textures, icons, shaders | original, GPL-2.0-or-later |
| `textures/fv/concrete.*`, `metal_panel.*`, `painted_metal.*` | the reference room's `materials` (above) | original, GPL-2.0-or-later |
| `textures/fv/scorched_steel.*` | `arena::scorched_steel`: temper-coloured bands, soot, hammered relief | original, GPL-2.0-or-later |
| `textures/fv/slag.tga`, `lamp.tga` | `arena::slag`: a melt under a cracked crust; `arena::lamp`: a diffuser behind a wire guard | original, GPL-2.0-or-later |
| `env/fv/sky_*.tga` | `arena::sky_images`: a pale, cold overcast | original, GPL-2.0-or-later |
| `scripts/fv_arena.shader` | `arena::shader_text`: the sky, the slag, the lamp, the jump pads' trigger | original, GPL-2.0-or-later |
| `maps/fv_pour_hall.bsp` | `arena::map_text` (the Pour Hall), compiled by the Rust q3map (BSP, vis, light) | original, GPL-2.0-or-later |
| `models/fv/weapons/<weapon>{,_barrel,_hand}.md3`, `models/fv/gun/*` (colour, `_n`, `_orm`), `scripts/fv_guns.shader` | `guns` and `sdf`: the six weapons sculpted from distance fields, the Pulse Carbine's turning coil, animated first-person mounts, the Coil Lance's charge, eighteen PBR materials made from noise (six muted paints, phosphated steel, slotted heat-shield steel, black polymer, gunmetal, worn edge steel, copper windings, brass, rubber, hazard stripes, ceramic, braided cable, soot) | original, GPL-2.0-or-later |
| `sound/**/*.wav` (147 files), `music/fv_theme.wav`, `music/fv_arena.wav` | `sound`: every sound and both music tracks, synthesized from oscillators, noise, filters and envelopes; the music composed for Ferrovane | original, GPL-2.0-or-later |
| `models/weaphits/{bullet,ring02,boom01}.md3` | `effects`: flat impact cards the cgame's explosions are drawn on | original, GPL-2.0-or-later |
| `maps/fv_pour_hall.aas` | the bots' navigation, compiled from the `.bsp` by the Rust bspc | original, GPL-2.0-or-later |
| `botfiles/*`, `scripts/bots.txt` | `bots`: the weapon and item configs, `fv_bot.h`, the drones' characters, weapon and item weights and chat lines, written for this game | original, GPL-2.0-or-later |
| `gfx/2d/numbers/*_32b.tga`, `gfx/2d/crosshaira..j.tga` | `hud`: the HUD numbers in the dot-matrix glyphs, ten crosshairs | original, GPL-2.0-or-later |
| `menu/art/font1_prop*.tga`, `font2_prop.tga`, `menu/tab/*.tga`, `menu/art/skill1..5.tga`, `menu/art/unknownmap.tga`, `gfx/2d/{select,net,defer,backtile,colorbar}.tga`, `icons/noammo.tga`, `gfx/fv/{detail,disconnected,lagometer,medal_*}.tga`, `scripts/fv_hud.shader` | `hud`: the proportional and banner fonts in the dot-matrix glyphs (cells laid out by the cgame's `PROP_MAP`), the scoreboard headings, skill marks, medals, the loading screen and lag icons | original, GPL-2.0-or-later |
| `gfx/fv/mark_*.tga`, `smoke.tga`, `tracer.tga`, `sparks.tga`, `droplet.tga`, `view_oil.tga`, `bubble.tga`, `balloon.tga`, `lance_core.tga`, `ring*.tga`, `arc.tga`, `spark_cyan.tga`, `slag_burst.tga`, `scripts/fv_effects.shader` | `effects`: wall marks, shadows, oil, smoke, the tracer, hit sparks, the chat balloon, the Coil Lance beam and rings, the Arc Welder's arc, the Slag Lobber's burst | original, GPL-2.0-or-later |

## Tools the content goes through

These are code libraries, not assets: the `gltf` crate (MIT or Apache-2.0)
reads glTF, and the `png` crate (MIT or Apache-2.0) reads and writes PNG.

## Not ours yet

The reference room is played on top of the retail `baseq3`, which still
supplies the game's own files: player models, weapons, items, the HUD,
sounds and menus. Those are not part of the room and are not
redistributed. Stage 5 replaces them with an original game.

## Adding an asset

1. Make it, or take it only from a CC0 source (for example Poly Haven,
   ambientCG or Kenney).
2. Add a row above: the files, the source URL or the generating function,
   the author and the licence.
3. Keep third-party CC0 files under `assets/<source>/` with the licence
   text next to them.
