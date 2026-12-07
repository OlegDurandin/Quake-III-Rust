# Quake III Arena → Rust

Goal: a 100% Rust rewrite of the Quake III Arena engine **and** game code
(original C: `../Quake-III-Arena`, GPL). No C in the final build.

Approach: hand-written idiomatic Rust, module by module. Behaviour follows
the C source; data formats (pk3, bsp, md3, qvm, network protocol 68) stay
compatible so original assets, servers and clients interoperate.

## Architecture

| Crate        | Replaces (C)                         | Status |
|--------------|--------------------------------------|--------|
| `q3-shared`  | game/q_shared.c, q_math.c            | done: strings, parser, info strings, vector math |
| `q3-common`  | qcommon: cvar, cmd, files, md4, unzip| done: cvar, cmd buffer/tokenizer/registry, pk3 filesystem, MD4 checksums |
|              | qcommon: msg, huffman, net_chan, net | done: bit-exact with C (golden tests), UDP + loopback; interop-tested against the C server |
|              | qcommon: cm_* (collision)            | done: BSP load, PVS, areas, box/capsule traces, patches; bit-exact with C on 3000 golden traces |
|              | qcommon: common.c (frame loop, zone) | done in `quake3`: Com_Init, Com_Frame, Cmd_ExecuteString, rcon redirect |
| `q3-vm`      | vm.c, vm_interpreted.c               | done: loader + interpreter; runs real qagame.qvm |
| `q3-server`  | server/*                             | done: runs retail qagame.qvm; clients connect, spawn, play; bots via q3-botlib |
| `q3-botlib`  | botlib/*                             | done: AAS (load incl. stripped 1.32 files, routing, reachability, movement prediction), AI (chat, goals, movement, weapons, weights, characters, EA), script parser; retail bots play on q3dm17 |
| `q3-client`  | client/* (sound in q3-sound)         | done (headless): cl_main, parse, netchan, input, keys, console, scrn, cgame + ui VM interfaces, RoQ cinematics; `dedicated 0` connects to a local server over loopback and runs the retail cgame/ui QVMs with the null renderer/sound |
| `q3-sound`   | client/snd_* (dma, mix, mem, adpcm, wavelet) | done: 96 channels with the 1.32 override rules, looping sounds (merging, doppler), spatialization, raw samples (cinematics, WAV music streaming), integer mixer into the `SoundDevice` ring buffer (`SNDDMA_*` contract), WAV loading/resampling with the chunk budget and LRU paging, ADPCM/wavelet/mu-law codecs, play/music/s_list/s_info/s_stop; ioq3 fixes |
| `q3-renderer`| renderer/*                           | done: OpenGL 1.x fixed-function (own qgl bindings), shaders, images (tga/jpg/bmp/pcx), BSP world + PVS, patches, md3/md4 models, sky, flares, fonts, marks, shadows; the retail cgame draws q3dm17 in a window |
| `q3-platform`| unix/, macosx/, sdl/ (ioq3)          | window + GL context (`GlWindow`: NSOpenGL legacy 2.1 on macOS, glutin compatibility elsewhere), winit input → key/char/mouse events, mouse grab (`IN_Frame`), winit event loop runner; `glwindow` smoke bin. Sound output: `CpalDevice` (`SNDDMA_*`, ioq3 sdl_snd.c ring buffer + callback) and `beep` smoke bin |
| `quake3`     | binary                               | dedicated server, or client + local server (`dedicated 0`: winit owns the main thread, window + input via q3-platform, renderer q3-renderer, sound q3-sound through cpal); `q3probe` test client |
| `q3-game`, `q3-cgame`, `q3-ui` | game/, cgame/, q3_ui/ | phase 2: native Rust modules |

Conventions:
- `Com_Error` → `Result<T, ComError>` propagated with `?`.
- Quake byte strings ↔ `String` via lossless Latin-1 (`q3_shared::latin1`).
- Engine-wide printing via `com_printf!` / `com_dprintf!`.
- Cvars are `Rc<Cvar>` handles with interior mutability (like `cvar_t *`).
- `unsafe` only at real boundaries (GL, OS audio).

## Phases

1. **Foundation** — shared, common (cvar/cmd/fs), VM. ✅
2. **Network layer** — msg, huffman, netchan, net (UDP). ✅
3. **Collision** — cm_load, cm_trace, cm_patch, cm_test, cm_polylib. ✅
4. **Server** — sv_* with game QVM; dedicated server runs a map. ✅
5. **Botlib** — AAS, AI, chat, weights, script parser. ✅
6. **Client** — cl_*, cgame/ui QVM interfaces, input, console. ✅ (headless; drawing needs phase 7)
7. **Renderer** — tr_* (shaders, bsp, md3, curves, sky, flares, fonts). ✅
8. **Sound** — snd_* mixer, wav/adpcm, cpal output. ✅
9. **Platform + binary** — winit window/input, GL context, main loop. ✅ (sound output with phase 8)
10. **Game modules in Rust** — game, cgame, ui (replace QVMs; QVM stays for mods).

## Verification

- Unit tests per module; golden values from the C engine (e.g. pak0.pk3
  checksum 1566731103 matches retail 1.32).
- Original QVMs (`../Quake-III-Arena/build/baseq3`) exercise each engine
  subsystem on real game code before the native ports exist.
- Network compatibility: Rust client ↔ C server and vice versa.

Examples: `cargo run -p q3-common --example fsinfo -- <basepath>`,
`cargo run -p q3-vm --example qagame_smoke -- <basepath>`,
`cargo run -p quake3 --bin quake3 -- +set fs_basepath <dir> +set sv_pure 0 +map q3dm17` (dedicated server),
`cargo run -p q3-platform --bin glwindow -- [seconds] [--glutin]` (opens the window, prints the GL strings, echoes input events),
`cargo run -p quake3 --bin q3probe -- <host:port> [seconds]` (test client: connects, enters the game, chats; works against the C and Rust servers).
