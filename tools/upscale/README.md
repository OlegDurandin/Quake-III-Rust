English | [Русский](README.ru.md)

# High-resolution textures

`upscale.py` makes `zz_hires.pk3`, a local pack of the retail world
textures, model skins and skies upscaled 4x by Real-ESRGAN
(`realesrgan-x4plus`). The game loads it in place of the retail images,
because it sorts after `pak*.pk3`. Both renderers use it.

The pack is made from retail data: keep it on your machine. Never
commit it or share it. Only the tool is in the repository.

## Setup

Download the official macOS build of `realesrgan-ncnn-vulkan` from the
[Real-ESRGAN releases](https://github.com/xinntao/Real-ESRGAN/releases)
(`realesrgan-ncnn-vulkan-20220424-macos.zip`). Unpack it, for example
into `target/realesrgan/bin`. The program runs on the GPU through
MoltenVK. It needs its `models/` folder next to it.

## Making the pack

```
/usr/bin/python3 -I tools/upscale/upscale.py \
    --base ../Quake-III-Arena/build/baseq3 \
    --bin target/realesrgan/bin/realesrgan-ncnn-vulkan \
    --out "$HOME/Library/Application Support/Quake3/baseq3/zz_hires.pk3"
```

- `--scale 2` writes the images at twice their size instead of four
  times. The pack is smaller and maps load faster.
- `--only <text>` limits the run to names containing the text.
- `--keep <dir>` keeps the intermediate files.
- `--net <model>` upscales every image with this model instead of the
  default (`realesrgan-x4plus`, the anime model for `--ui`), e.g.
  `realesrgan-x4plus-anime` or `realesr-animevideov3-x4`. With `--only`
  it makes a small pack of some images through another model, which
  replaces them when its name sorts after `zz_hires.pk3`, e.g.
  `zz_hires_players.pk3`.
- `--ui` makes a pack of the 2D art instead: menus, HUD, icons,
  sprites and level shots (`menu/`, `gfx/`, `icons/`, `sprites/`,
  `levelshots/`). It uses `realesrgan-x4plus-anime`, which keeps flat
  colours and hard edges; the level shots use `realesrgan-x4plus`.
  Write it to its own pack, e.g. `zz_hires_ui.pk3`, and run
  `hires-match` on it as on the main pack (below). The run takes about
  two minutes, and the pack is about 100 MB.

The full run takes about 20 minutes on an M2 Pro. With the pack, maps load in about 0.6 s instead of 0.16 s.

## What it does

- Takes every `.tga` and `.jpg` under `textures/`, `models/` and `env/`.
  HUD, menu, font and icon art is skipped, because the upscaler blurs
  flat 2D art.
- Pads each world texture with its own opposite edges before the
  upscale and crops the padding after. The network sees the wrap, so
  tiled surfaces have no seams. Model skins are padded with their edge
  pixels instead.
- Upscales the colour without the alpha channel. A varying alpha is
  enlarged separately with smooth resampling, not by the network. A
  constant alpha is copied. Two things went wrong before: `sips` crops an
  RGBA image premultiplied, which turned the colour under alpha 0 black
  (light flares, a face skin whose alpha only masks the glasses); and
  the network thinned alpha-tested grates. TGA sources are read by the
  script itself, because `sips` drops an alpha channel that is 0
  everywhere, and the game still reads it.
- Writes each image under its original name and in its original
  format. TGA files are written uncompressed and bottom-up, as the
  retail ones are, because the game ignores the top-down header bit.
- Stores every file uncompressed. Inflating a 4 MB TGA took the game
  about 10 ms, so the pack is larger (about 1.4 GB) but loads faster.

To go back to the retail textures, delete `zz_hires.pk3`.

## Matching the colours

Real-ESRGAN takes the bright speckle of a noisy texture (stone grain,
metal grit) for noise and wipes it out, so such textures come out darker
as a whole. In the first pack a fifth of the images were darker by more
than 3% of luminance, the worst by 10%. `hires-match` (crate `q3-hires`)
fixes that after `upscale.py`:

```
cargo build --release -p q3-hires
B="$HOME/Library/Application Support/Quake3/baseq3"
target/release/hires-match --base ../Quake-III-Arena/build/baseq3 \
    --pak "$B/zz_hires.pk3" --out "$B/zz_hires.matched.pk3"
mv "$B/zz_hires.matched.pk3" "$B/zz_hires.pk3"
```

Each image is shrunk to the retail size and compared with the retail
image. The difference is blurred over one retail texel and added back,
enlarged. The mean colour becomes the retail one, and the network's
fine detail stays. After it, the brightness shift of every image is
within 0.3%. The run takes a few seconds. JPEGs are written at quality
95 with the `jpeg-encoder` crate, TGAs with or without alpha as they
were.

## Normal maps

`hires-normals` (crate `q3-hires`) makes `zz_hires_n.pk3`, a pack of
normal maps for the textures of `zz_hires.pk3`. It also comes from
retail data, so keep it local too.

```
cargo build --release -p q3-hires
B="$HOME/Library/Application Support/Quake3/baseq3"
target/release/hires-normals --pak "$B/zz_hires.pk3" --out "$B/zz_hires_n.pk3"
```

- `--scale 4` says how many times larger the images are than the retail
  ones. Use the same value as `upscale.py --scale`.
- `--strength 1` scales the depth of the bumps.
- `--shrink 2` (the default) stores each map at half the size of the
  upscaled texture, never below the retail size. The normals of each 2x2
  block are averaged and renormalised, and the renderers enlarge the map
  bilinearly at load. `--shrink 1` keeps the full size.
- `--only <text>` limits the run to names containing the text.
- `--dump <dir>` also writes each map there as a file.
- Several `--pak` options are allowed. The last pak that has an image
  wins, as in the game.

The run takes about 15 s on an M5 Pro. The pack is about 750 MB: 1612
maps as uncompressed 24-bit TGAs. At full size it was 3 GB; on screen
the half size only softens the finest grain a little, and maps load as
fast.

Each world texture and model skin gets `<name>_n.tga` next to it. The
renderers load it as the texture's normal map when `r_normalMapping` is
on, so `r_quality` 1 and above. It replaces the map they would make at
load:

- The height is a band-pass of the luminance. Gaussian blurs one octave
  apart, from a quarter of a retail texel to eight texels, give six
  bands, each with its own weight. Detail finer than a retail texel is
  mostly the upscaler's invention, so it is weak. Rivets, cracks and
  brick joints are strong. Large bright or dark areas are colour, not
  shape, so they are dropped.
- The depth per texel is scaled by `--scale`, so the bumps are as deep
  in the world as with the retail textures.
- Steep slopes are compressed, so no texel faces away from the surface.
- World textures repeat, so the blurs wrap around their edges. Model
  skins are atlases, so their edges are clamped.
- Skies, environment maps (`env/`, `textures/skies/`,
  `textures/effects/`) and light maps get no normal map.

`r_normalMapStrength` does not apply to these maps. Rebuild the pack
with `--strength` to change their depth. To go back to the maps made at
load, delete `zz_hires_n.pk3`.

## Material maps

`hires-materials` makes `zz_materials.pk3`: an ORM map (`<name>_orm.tga`:
occlusion in red, roughness in green, metallic in blue) for each world
texture and model skin of the retail paks. It works with or without
`zz_hires.pk3`. The occlusion is a cavity map: texels darker than their
surroundings, at two scales, are taken to be joints and cracks and get
up to 45% less light. Lamp overlays and flares get none. A pack made
before the occlusion was added has red 255 everywhere: make it again.
The run takes about a second.

```
target/release/hires-materials --base ../Quake-III-Arena/build/baseq3 --out "$B/zz_materials.pk3"
```

`--list` instead of `--out` prints each image's kind (`metal` or `-`, the
base roughness) without making the pack: a check of the name rules.
Lamps' glow and blend overlays and flares are never metal, and on a
metal (but polished chrome) near-white or glowing patches are a lamp's
glass or paint, not metal.

The run takes under a second. The pack is 143 MB, because the maps are
made at the retail size; the renderers enlarge them bilinearly to the
size of a hires texture when they load it.

Without these maps the renderers take the gloss from the luminance, so
every bright texel shines alike. With them:

- The kind of surface comes from the texture's name and folder:
  `metalbridge06` and `base_support/` are metal, `pitted_rust2` is
  rusted metal, `largeblockfloor3` and `gothic_wall/` are stone,
  `pewter_shiney` and `chrome_metal` are polished metal (plain pewter is dull). Each kind has a base roughness:
  polished metal 0.3, metal 0.42, rusted metal 0.55, painted panels 0.6,
  wood 0.7, stone 0.85.
- Local contrast (grime, pits, grain) and texels darker than their
  surroundings (dirt in joints) make a texel rougher.
- On a metal, patches of rust colour (orange to brown, saturated, not
  bright) are rust: not metal, and rough. The colour is blurred over two
  texels first, so worn metal does not turn into a speckle of mirror and
  rust. Gold and brass are not rust.
- Effects, liquids, skies and player skins get no map: they keep the
  retail look.

To go back to the gloss from the luminance, delete `zz_materials.pk3`.

## Checking a pack

`hires-check` compares each image of a pack with the retail image it
replaces. It shrinks the image back to the retail size and writes one
CSV line per image, the worst first: the colour error, the alpha error,
the shift of the mean luminance, and the share of texels that pass an alpha test (`GE128`) before and
after.

```
target/release/hires-check --base ../Quake-III-Arena/build/baseq3 --pak "$B/zz_hires.pk3" > report.csv
```

`--dump <dir>` also writes each pair as a TGA: the retail image and the
upscale side by side, colour above and alpha below. `--only <text>`
limits the run to names containing the text.
