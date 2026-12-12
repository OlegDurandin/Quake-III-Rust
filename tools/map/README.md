**English** · [Русский](README.ru.md)

# Map tools

Compiling Quake III maps with the Rust port of the GPL map compiler
(crate [`q3-map`](../../crates/q3-map)): `q3map` (BSP, vis, light) and
`bspc` (bot navigation, `.aas`). Both take the command lines of the C tools.
macOS only.

## A new map, step by step

1. **Draw the map** in any editor that saves Quake III `.map` files:
   NetRadiant-custom, GtkRadiant 1.5 or TrenchBroom (game "Quake 3").
   Point the editor at your retail `baseq3` so it sees the textures.
   A map that compiles needs:
   - a sealed hull, so that no entity can see the void. Otherwise the map
     leaks and vis and light are skipped;
   - at least one `info_player_deathmatch`; place several for FFA;
   - light: `light` entities, or a sky shader with `q3map_sun`, plus
     `_ambient` in worldspawn if you want no pitch-black corners;
   - a short name such as `mymap.map`. The map name is what players type
     after `map`.

2. **Compile it.** For a quick check, skip the light supersampling:

   ```sh
   LIGHT_ARGS= bash tools/map/compile-map.sh ~/maps/mymap.map
   ```

   Run it without `LIGHT_ARGS=` for the final build (`-extra`). If the
   map leaks, the script stops and names `mymap.lin`. That file is the
   path from an entity to the void; load it in the editor (pointfile or
   leak file) to see where the hole is.

3. **Try it in the game.** Put the output in a folder layout that mirrors
   `baseq3`:

   ```text
   mymap/
     maps/mymap.bsp
     maps/mymap.aas
     scripts/mymap.arena        menu entry (optional)
     levelshots/mymap.jpg       menu preview (optional)
     scripts/mymap.shader       your shaders (optional)
     textures/mymap/...         your textures (optional)
   ```

   Zip it into a pk3 and copy it into `baseq3`:

   ```sh
   (cd mymap && zip -qr ../zz-mymap.pk3 .)
   cp zz-mymap.pk3 ~/Library/Application\ Support/Quake3/baseq3/
   ```

   In the console, `devmap mymap` loads the map with cheats enabled, and
   `addbot sarge` adds a bot, which uses the `.aas`. Without the `.aas`
   bots do not move.

4. **List it in the menus** (Skirmish and Start Server) with
   `scripts/mymap.arena`:

   ```text
   {
   map "mymap"
   longname "My Map"
   fraglimit 20
   type "ffa tourney"
   bots "sarge doom"
   }
   ```

   The menu shows the map name in capitals. The preview is
   `levelshots/mymap.jpg` at 256×256. The menu brightens it with the
   game's overbright, about ×2. A screenshot taken in the game therefore
   needs to be darkened to half brightness before you save it.

5. **Your own textures and shaders.** Put the images under
   `textures/mymap/` in the pk3. Also copy them into the work directory
   (`target/maps/quake3/baseq3/textures/mymap/`, as TGA), because q3map
   reads their size and colour while compiling. Pass each shader script
   with `-s mymap.shader`. The script adds it to `shaderlist.txt`, which
   q3map reads. The game reads every `.shader` under `scripts/` in the
   pk3, so pack the script there too.

## Compile a map

```sh
bash tools/map/compile-map.sh mymap.map
bash tools/map/compile-map.sh -s mymap.shader -o ~/out mymap.map other.map
```

For each map the script runs the full chain and stops if the map leaks:

```sh
q3map mymap.map                 # BSP; mymap.lin shows the leak path
q3map -vis mymap.bsp            # potentially visible set
q3map -light -extra mymap.bsp   # lightmaps and light grid
bspc -bsp2aas mymap.bsp         # .aas for bots
```

The `.bsp` and `.aas` go to `target/maps/out/baseq3/maps` (or `-o`).
Logs for each stage are written next to the map in the work directory
(`mymap.bsp.log`, `.vis.log`, `.light.log`, `.aas.log`).

Pack the result together with any shaders, textures and models of your own.
Put the pk3 in `baseq3`. The Skirmish menu lists the map once an
`.arena` file names it. A 256×256 `levelshots/<map>.jpg` gives it a preview.

### What the script needs

- **Retail paks.** By default it looks in `../Quake-III-Arena/build/baseq3`;
  set `Q3_BASEQ3` to use another directory. q3map reads shader scripts and
  textures from them. On first use they are extracted into the work
  directory `target/maps/quake3/baseq3`, set by `Q3_WORK`. q3map finds the
  game directory from the `quake3/baseq3` part of that path. Nothing from
  the paks is written into the repository.
- **TGA textures.** q3map 1.0s loads only TGA images outside Windows. The
  script gives each JPEG texture a TGA copy with `sips`. Without it,
  surfaces get NaN texture coordinates.
- **Tools.** The script runs `cargo build --release -p q3-map --bins`.
  `Q3_TOOLS=dir` uses binaries from another directory instead.
- **Light options.** `LIGHT_ARGS` sets them; the default is `-extra`.
  Use `LIGHT_ARGS=` for a quick preview without supersampling.
- **Ambient occlusion.** `LIGHT_ARGS="-extra -dirty"` darkens inner
  corners, the feet of walls and narrow gaps in the lightmaps. It is our
  own extension: q3map 1.0s has no such option. The option names follow
  q3map2: `-dirtdepth N` sets how far the rays look (default 128 units),
  `-dirtscale F` the strength (1), `-dirtgain F` an exponent on the result
  (1; above 1 is darker). Each lightmap sample traces 24 more rays, so the
  light stage takes several times longer. Only lightmaps are affected:
  vertex light and the light grid are not. Keep the map's light in the
  range the game shows unclipped. With the default `r_overBrightBits 1`
  the game doubles a lightmap and doubles the picture again in the gamma
  pass: a lightmap value of 64 shows the texture at full brightness, up
  to 128 is brighter than the texture, and above 128 is clipped, so
  darkening there is invisible. With `r_overBrightBits 0` the lightmap is
  multiplied by 4 and clipped at 64.
- **Bounced light.** `LIGHT_ARGS="-extra -bounce 1"` adds light reflected
  off walls and the ground: shadows and inner rooms get a soft fill,
  tinted by the surfaces around them. It is our own extension, like
  `-dirty`, and combines with it. Each pass shoots 32 rays from every
  luxel of every flat lightmapped surface. A ray that lands on another
  such surface takes the light of the luxel it hits, times the average
  colour of that surface's texture. `-bounce N` runs N passes (each
  bounces only what the last one added; 1 or 2 is usually enough), and
  `-bouncescale F` scales what each pass gathers (1). The worldspawn
  `ambient` is not reflected. Only flat lightmapped surfaces send and
  receive bounced light: patches, triangle soups, vertex light and the
  light grid do not. Surfaces with `surfaceparm trans` are invisible to
  the light tracer, so they neither cast shadows nor reflect light.

### Generated content

A generator may write `.map` files, models and textures straight into
`$Q3_WORK`, and then call the script on `$Q3_WORK/maps/*.map`. Running the
script with no maps only prepares the work directory.

### Limits

The Rust tools keep the C limits and behaviour, including q3map 1.0s's
lack of `modelscale` on `misc_model`. Not ported: terrain entities
(terrain.c), volume lighting and sound (`-vlight`, `-vsound`: lightv.c, soundv.c) and bspc's
other conversions (only `-bsp2aas`). Some cases slow lighting down a lot:

- Large open maps made mostly of detail brushes put every surface into
  one leaf, so each light ray tests every surface. Mark flat ground and
  distant scenery `surfaceparm trans` so they cast no shadow.
- A sky shader with `q3map_surfacelight` on a large sky box becomes
  thousands of area lights. Give the sky a `q3map_sun` and set
  `_ambient` in worldspawn instead.

## Performance

`bench.sh` compiles the same maps with the C and the Rust tools, each in
its own copy of the work directory with default threads (all cores). It
reports wall time and peak memory per stage and compares the output files
byte for byte:

```sh
bash tools/map/bench.sh ~/maps/mymap.map
```

rq3dm3 is a large outdoor map (a city square with about 700 m of city
around it), 28 MB of BSP.
Times on an Apple M2 Pro with 12 cores, macOS:

| Stage | C, s | Rust, s | Speed-up | C peak, MiB | Rust peak, MiB | Output |
|-------|-----:|--------:|---------:|------------:|---------------:|--------|
| bsp | 4.0 | 4.3 | 0.93× | 127 | 176 | identical |
| vis | 9.7 | 9.6 | 1.01× | 62 | 78 | identical |
| light -extra | 243.2 | 64.6 | 3.76× | 52 | 94 | identical |
| bspc -bsp2aas | 29.4 | 22.4 | 1.31× | 157 | 129 | identical |
| **Total** | **286.3** | **100.9** | **2.84×** | | | |

- **Light** is where the time goes. The Rust tracer runs 3.8× faster on
  the same algorithm and gives the same lightmaps.
- **Vis** fell from 20.3 to 9.6 s on rq3dm3. Reusing winding and flow
  buffers preserves the serial C portal order. Rust produces the same BSP
  at 1, 2, 4, 8 and 12 threads on rq3dm1–3. Concurrent C runs can differ on rq3dm2.
  [Thread scaling and wait measurements](../../crates/q3-map/src/light/PARITY.md#full-vis-profile).
- **Small maps** (rq3dm1, rq3dm2) compile in under 2 s with either tool.
  There the difference is noise, except for bspc memory: 10 MiB against
  78 MiB.

## Reference C tools

`build-c-tools.sh` builds the original C q3map and bspc from
`../Quake-III-Arena` (`Q3_SRC`) into `target/map-tools/bin`. They are built
with clang `-O2` on arm64. The `q3-map` parity tests compare the Rust output
with them byte for byte, and skip when the binaries are absent. The script
copies the sources and patches the copy: 64-bit pointer fixes, pthreads
workers (`threads-posix.c`), POSIX shims (`compat.h`) and raised compiler
limits. Its header lists every change.

```sh
bash tools/map/build-c-tools.sh
cargo test -p q3-map
```

Parity notes: [light and vis](../../crates/q3-map/src/light/PARITY.md),
[bspc](../../crates/q3-map/src/aas/PARITY.md).
