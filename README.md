**English** · [Русский](README.ru.md)

# Quake-III-Rust

Every document of the project exists in English and Russian (`*.ru.md`). English is the main version.

[![CI](https://github.com/OlegDurandin/Quake-III-Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/OlegDurandin/Quake-III-Rust/actions/workflows/ci.yml)

A 100% Rust rewrite of the Quake III Arena engine and game code.

**Original:** [id-Software/Quake-III-Arena](https://github.com/id-Software/Quake-III-Arena)
(GPL-2.0 source release by id Software). This project ports that C code by hand
into idiomatic Rust, function by function; doc comments name the original C
function each piece comes from. Bug and security fixes from
[ioquake3](https://github.com/ioquake/ioq3) are adopted where they apply.

No game data is included. To play or run the data-dependent tests you need the
retail `baseq3` paks (`pak0.pk3` … `pak8.pk3`) from your own copy of the game.
See [Game data](#game-data) for setup instructions.

## Why Rust

The C engine is 1999 code. It has fixed-size pools, unchecked `strcpy` and
`memcpy`, and network input parsed straight into raw buffers. ioquake3 has
spent two decades patching it. A port to Rust keeps the game and the retail
protocol bit-compatible and removes whole classes of bugs instead of chasing
them one by one:

- **Memory safety.** We confirmed 219 defects of the C original in 212
  functions, all fixed in the port. 64 are out-of-bounds accesses, 18 are
  reads of uninitialized data and 4 are hangs. 16 can be reached from network
  input. During benchmarking, macOS aborted the native C server in
  `EasyClientName` on an overlapping `strcpy`. See [SAFETY.md](SAFETY.md).
- **Native game modules without the sandbox cost.** The C engine on Apple
  Silicon runs `qagame`, `cgame` and `ui` as interpreted QVM bytecode; 1.32
  has no arm64 JIT. Our own game modules are safe Rust, so they run natively
  by default. Third-party mods still run as sandboxed QVMs.
- **No hard-coded limits where they hurt.** With 32 bots the Rust server
  finished 30 of 30 runs. The C engine, native and QVM, exhausted the 256 KiB
  game pool in all 90 attempts.
- **Same behaviour.** Game state matches the retail QVM bit for bit (except
  for documented ioquake3 fixes). The sound mixer and 14 of 15 reference demo
  frames are bit-exact against the C build.

### Results (Apple M2 Pro, shipped configuration)

| | C 1.32 (retail QVMs) | Rust (native modules) |
|---|---:|---:|
| `four` demo, 1280×960 | 506 FPS | **790 FPS** (+56%) |
| `four` demo, 3024×1964 Retina | 364 FPS | **709 FPS** (+95%) |
| `four` demo, 1600×1200, retail picture, wgpu renderer | 477 FPS | **793 FPS** (+66%) |
| All 9 demo × resolution scenarios (OpenGL renderer) | — | **+14% … +95% FPS** |
| Server frame, q3dm17, 8 bots | 0.752 ms | **0.224 ms** (3.4× less CPU) |
| Map load to first frame | 1.00 | 0.87–0.91 |
| Map compile, rq3dm3 (bsp → vis → light -extra → aas) | 286.3 s | **100.9 s** (2.8× faster, identical files) |

What is still behind C:

- The worst single frame at low resolutions: about 14 ms against 7 ms.
  The time is spent in the macOS window server during buffer swap.
- 1% low FPS on two of the three demos at 1280×960 and 1920×1080.
- Client memory use: 1.09–1.33× the RSS of C.
- Native C modules (a build retail players never had) still use less CPU per
  server frame than native Rust.

Full comparison: **[COMPARISON.md](COMPARISON.md)**.
Methodology and raw numbers: [BENCHMARKS.md](BENCHMARKS.md) and
[PERFORMANCE.md](PERFORMANCE.md). Reproduce with `bash benchmarks/run.sh`.

## Status

Work in progress. See [PLAN.md](PLAN.md) for the architecture and phase table.

| Done | Module |
|------|--------|
| ✅ | `q3-shared` — q_shared / q_math: math, info strings, parser, shared state structs |
| ✅ | `q3-common` — cvars, commands, filesystem (pk3), MD4 |
| ✅ | `q3-vm` — QVM loader and interpreter (runs retail `qagame.qvm`) |
| ✅ | `q3-common` — msg / Huffman (bit-exact with C, protocol 68), net, netchan |
| ✅ | `q3-common::cm` — collision: BSP clip hulls, traces, curved patches, PVS, area portals (bit-exact with C) |
| ✅ | `q3-server` + `quake3` — dedicated server running native baseq3 or the retail `qagame.qvm`; clients connect and play |
| ✅ | `q3-botlib` — bot library: AAS navigation and bot AI; retail bots play on the Rust server |
| ✅ | `q3-client` — client: connection, snapshots, input, console, cgame / ui VM interfaces, RoQ cinematics (headless until the renderer) |
| ✅ | `q3-renderer` + `q3-platform` — renderer front end, the OpenGL back end and window/input: the game runs in a window |
| ✅ | `q3-renderer-wgpu` — the default back end (wgpu on Metal) with modern graphics: HDR, TAA, SSAO, shadows, reflections, volumetric light ([GRAPHICS.md](GRAPHICS.md)) |
| ✅ | `q3-sound` — sound mixer (spatialized channels, looping sounds, music) with cpal output |
| ✅ | `q3-game` + `q3-cgame` + `q3-ui` — game logic, client game and menus in Rust (bots included); all three run natively by default (`vm_game`/`vm_cgame`/`vm_ui` 1 or 2 = QVM) |
| ✅ | `q3-map` — map compiler: `q3map` (BSP, vis, light) and `bspc` (bot AAS), output byte-identical to the C tools |

## Building

```sh
cargo build --workspace
cargo test --workspace
```

Examples:

```sh
# list the contents of a baseq3 directory
cargo run -p q3-common --example fsinfo -- /path/to/quake3
# run qagame.qvm's GAME_INIT in the Rust VM
cargo run -p q3-vm --example qagame_smoke -- /path/to/quake3
# connect to a real Quake 3 server (protocol 68), fetch the gamestate, disconnect
cargo run -p q3-common --example q3probe -- 127.0.0.1:27960
```

### Compiling maps

`tools/map/compile-map.sh` compiles a `.map` with the Rust `q3map` and
`bspc`, producing `.bsp` and `.aas`. It needs the retail paks for their
shaders and textures. See [tools/map/README.md](tools/map/README.md).

```sh
bash tools/map/compile-map.sh mymap.map
```

## Running

### Game data

Use `pak0.pk3` through `pak8.pk3` from your own copy of Quake III Arena.
If you already have them, skip to the launch instructions below. The private
[Quake-III-maps](https://github.com/OlegDurandin/Quake-III-maps) backup is optional.

You need access to the private repository, a GitHub SSH key and
[Git LFS](https://git-lfs.com/) (`brew install git-lfs` on macOS with Homebrew).
Run these commands from the **Quake-III-Rust** root to clone the data alongside it.

```sh
git lfs install
git clone git@github.com:OlegDurandin/Quake-III-maps.git ../Quake-III-maps
git -C ../Quake-III-maps lfs pull
git -C ../Quake-III-maps lfs fsck
```

If you already have the clone, update it from the same engine directory.

```sh
git -C ../Quake-III-maps pull --ff-only
git -C ../Quake-III-maps lfs pull
```

Launch the game from **Quake-III-Rust**. Set `fs_basepath` to the **parent**
of `baseq3/`. The engine appends `baseq3` automatically.

```sh
cargo run --release -p quake3 --bin quake3 -- +set fs_basepath "$PWD/../Quake-III-maps"
```

For a Finder launch on macOS, copy only `pak0.pk3` through `pak8.pk3` from
`../Quake-III-maps/baseq3/` into `~/Library/Application Support/Quake3/baseq3/`.
Keep any existing settings and `zz_*.pk3` files in place.

### macOS on Apple Silicon

From the checkout, build the Finder application and launch it with

```sh
bash scripts/build-app.sh
open target/Quake3-Rust.app
```

Put your retail `pak0.pk3` through `pak8.pk3` in
`~/Library/Application Support/Quake3/baseq3/`, or put a `baseq3/` directory
beside `Quake3-Rust.app`. The app uses the Application Support directory for
writable data in both layouts. The bundle contains the arm64 executable and an
original icon. It targets macOS 11 or later and is ad-hoc signed locally.

In windowed mode the video dimensions are in points. On a 2× Retina display,
`r_mode 3` gives a 1280×960 drawable. To request 1920×1080, set `r_mode -1`,
`r_customwidth 960` and `r_customheight 540`, then run `vid_restart`.
The physical backquote key opens the console across keyboard layouts. The
console and native menu fields support Russian input. Network text and QVM
menu input retain the retail byte encoding. To mute sound when switching apps
or minimizing, set `s_muteWhenUnfocused 1` or `s_muteWhenMinimized 1`.

### Command-line launch

Point `fs_basepath` at the directory containing `baseq3/pak*.pk3`.

```sh
cargo run --release -p quake3 --bin quake3 -- +set fs_basepath /path/to/quake3
cargo run --release -p quake3 --bin quake3 -- +set fs_basepath /path/to/quake3 +set dedicated 1 +map q3dm17 +addbot Sarge
```

On a fresh profile, `vm_game`, `vm_cgame` and `vm_ui` all default to `0`.
Local baseq3 play and dedicated baseq3 simulation use the built-in Rust
modules. They require retail game assets and can run without standalone QVMs.
`sv_pure` defaults to `1`. A client joining a pure server over UDP loads
`cgame.qvm` and `ui.qvm` from the allowed PK3s, even at `127.0.0.1`.
A pure dedicated server therefore needs the client QVMs in its PK3s for
network play.

`--no-focus` (anywhere on the command line) starts the game without taking
the keyboard focus, for benchmarks and demos run from a script while you
work in another window: a key typed there cannot reach the game (Escape
would end the demo, as in retail). On macOS the game then never gets the
keyboard, even when clicked.

With `+set fs_game mymod`, each QVM supplied by the mod takes precedence
over its baseq3 built-in. Other modules use their baseq3 implementation.
Setting any `vm_*` selector to `1` or `2` explicitly selects bytecode.
All three selectors are archived. Existing values in `q3config.cfg` survive
an upgrade. To adopt the new defaults in an existing profile, run
`reset vm_game`, `reset vm_cgame` and `reset vm_ui` in the console and restart.

### Graphics

The game draws through wgpu (Metal) by default; `+set cl_renderer gl`
selects the OpenGL renderer. `r_quality` sets the picture in one step:
`0` is the retail look, `1` adds anisotropy, tonemapping, FXAA and
per-pixel lighting, `2` (the default) adds TAA, SSAO, bloom, sun and
dynamic light shadows and rounder models, and `3` adds multisampling,
screen-space reflections and volumetric light. On an M2 Pro, `four` at
1600×1200 runs at about 790, 750, 220 and 150 FPS at these levels.
Every setting, the camera effects and the local high-resolution texture
packs ([tools/upscale](tools/upscale/README.md)) are described in
[GRAPHICS.md](GRAPHICS.md).

The port as it was before the wgpu renderer, with OpenGL only, is kept
on the `original-port` branch.

## License

GPL-2.0-or-later, the same as the original source release. See [COPYING.txt](COPYING.txt).

Quake III Arena is a trademark of id Software. This project is not affiliated
with or endorsed by id Software or ZeniMax.
