# Map tools

Compiling Quake III maps with the Rust port of the GPL map compiler
(crate [`q3-map`](../../crates/q3-map)): `q3map` (BSP, vis, light) and
`bspc` (bot navigation, `.aas`). Both take the command lines of the C tools.
macOS only.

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

### Generated content

A generator may write `.map` files, models and textures straight into
`$Q3_WORK`, and then call the script on `$Q3_WORK/maps/*.map`. Running the
script with no maps only prepares the work directory.

### Limits

The Rust tools keep the C limits and behaviour, including q3map 1.0s's
lack of `modelscale` on `misc_model`. Some cases slow lighting down a lot:

- Large open maps made mostly of detail brushes put every surface into
  one leaf, so each light ray tests every surface. Mark flat ground and
  distant scenery `surfaceparm trans` so they cast no shadow.
- A sky shader with `q3map_surfacelight` on a large sky box becomes
  thousands of area lights. Give the sky a `q3map_sun` and set
  `_ambient` in worldspawn instead.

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
