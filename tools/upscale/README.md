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
- `--ui` makes a pack of the 2D art instead: menus, HUD, icons,
  sprites and level shots (`menu/`, `gfx/`, `icons/`, `sprites/`,
  `levelshots/`). It uses `realesrgan-x4plus-anime`, which keeps flat
  colours and hard edges; the level shots use `realesrgan-x4plus`.
  Write it to its own pack, e.g. `zz_hires_ui.pk3`. The run takes about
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
- Writes each image under its original name and in its original
  format. TGA files are written uncompressed and bottom-up, as the
  retail ones are, because the game ignores the top-down header bit.
- Stores every file uncompressed. Inflating a 4 MB TGA took the game
  about 10 ms, so the pack is larger (about 1.4 GB) but loads faster.

To go back to the retail textures, delete `zz_hires.pk3`.
