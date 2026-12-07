# Quake-III-Rust

[![CI](https://github.com/OlegDurandin/Quake-III-Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/OlegDurandin/Quake-III-Rust/actions/workflows/ci.yml)

A 100% Rust rewrite of the Quake III Arena engine and game code.

**Original:** [id-Software/Quake-III-Arena](https://github.com/id-Software/Quake-III-Arena)
(GPL-2.0 source release by id Software). This project ports that C code by hand
into idiomatic Rust, function by function; doc comments name the original C
function each piece comes from. Bug and security fixes from
[ioquake3](https://github.com/ioquake/ioq3) are adopted where they apply.

No game data is included. To play or run the data-dependent tests you need the
retail `baseq3` paks (`pak0.pk3` … `pak8.pk3`) from your own copy of the game.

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
| ✅ | `q3-renderer` + `q3-platform` — OpenGL renderer and window/input: the game runs in a window |
| ✅ | `q3-sound` — sound mixer (spatialized channels, looping sounds, music) with cpal output |
| ✅ | `q3-game` + `q3-cgame` + `q3-ui` — game logic, client game and menus in Rust (bots included); all three run natively with `vm_game 0 vm_cgame 0 vm_ui 0` |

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

## Running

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

With `+set fs_game mymod`, each QVM supplied by the mod takes precedence
over its baseq3 built-in. Other modules use their baseq3 implementation.
Setting any `vm_*` selector to `1` or `2` explicitly selects bytecode.
All three selectors are archived. Existing values in `q3config.cfg` survive
an upgrade. To adopt the new defaults in an existing profile, run
`reset vm_game`, `reset vm_cgame` and `reset vm_ui` in the console and restart.

## License

GPL-2.0-or-later, the same as the original source release. See [COPYING.txt](COPYING.txt).

Quake III Arena is a trademark of id Software. This project is not affiliated
with or endorsed by id Software or ZeniMax.
