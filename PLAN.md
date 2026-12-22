**English** · [Русский](PLAN.ru.md)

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
| `q3-common`  | qcommon: cvar, cmd, files, md4, unzip| done: cvar, cmd buffer/tokenizer/registry, pk3 filesystem, MD4 checksums. The collision patch builder uses the active grid dimensions. Its output matched the old builder on all 6,806 patches in 36 retail maps. [Collision measurements](PERFORMANCE.md#map-collision-geometry). |
|              | qcommon: msg, huffman, net_chan, net | done: bit-exact with C (golden tests), UDP + loopback; interop-tested against the C server |
|              | qcommon: cm_* (collision)            | done: BSP load, PVS, areas, box/capsule traces, patches; bit-exact with C on 3000 golden traces |
|              | qcommon: common.c (frame loop, zone) | done in `quake3`: Com_Init, Com_Frame, Cmd_ExecuteString, rcon redirect |
| `q3-vm`      | vm.c, vm_interpreted.c               | done: loader + interpreter; runs real qagame.qvm |
| `q3-server`  | server/*                             | done: runs retail qagame.qvm; clients connect, spawn, play; bots via q3-botlib. Protocol 68 master discovery uses the ioquake3 defaults in sv_master1 and sv_master2. The replay-tests feature makes the fixed game-init seed available to cross-crate match tests. |
| `q3-botlib`  | botlib/*                             | done: AAS (load incl. stripped 1.32 files, routing, reachability, movement prediction), AI (chat, goals, movement, weapons, weights, characters, EA), script parser; retail bots play on q3dm17 |
| `q3-client`  | client/* (sound in q3-sound)         | done (headless): cl_main, parse, netchan, input, keys, console, scrn, cgame + ui module interfaces (QVM or native, `modules.rs`), RoQ cinematics; `dedicated 0` connects to a local server over loopback and runs the retail cgame/ui QVMs with the null renderer/sound. The native Internet browser received and pinged servers from three public masters. The macOS engine replay comparison verifies snapshot alignment on 15 captures from four protocol 68 demos. |
| `q3-sound`   | client/snd_* (dma, mix, mem, adpcm, wavelet) | done: 96 channels with the 1.32 override rules, looping sounds (merging, doppler), spatialization, raw samples (cinematics, WAV music streaming), integer mixer into the `SoundDevice` ring buffer (`SNDDMA_*` contract), WAV loading/resampling with the chunk budget and LRU paging, ADPCM/wavelet/mu-law codecs, play/music/s_list/s_info/s_stop; On macOS arm64, matching the C arithmetic order for Doppler distance gives identical PCM on three demos when the C control includes four ioquake3 sound changes. The original 1.32 mixer gives different PCM. [Measurements](crates/q3-renderer/tests/demo/README.md). Contiguous block mixing in S_PaintChannelFrom16 preserves the recorded PCM. The focus and minimize cvars mute device output while the mixer clock continues. [macOS timing](PERFORMANCE.md). |
| `q3-renderer`| renderer/*                           | done: OpenGL 1.x fixed-function (own qgl bindings), shaders, images (tga/jpg/bmp/pcx), BSP world + PVS, patches, md3/md4 models, sky, flares, fonts, marks, shadows; the retail cgame draws q3dm17 in a window. The retail floating-point JPEG IDCT and chroma upsampler match all 1,132 reference images. Fifteen macOS demo captures cover four maps, including the void and fog on q3dm19. [Harness, metrics and flare control](crates/q3-renderer/tests/demo/README.md). The GL strip path draws borrowed index runs without transient strip allocations. The macOS default now selects indexed triangles like the C SDL backend. Fourteen comparisons with C improved and one held steady. See [measurements](PERFORMANCE.md). `r_smoothModels` (our extension) rounds MD3 models at load (Phong tessellation of each surface, hard edges kept; GRAPHICS.md). |
| `q3-renderer-wgpu` | renderer back end (our extension) | M0: `cl_renderer wgpu` (`next` is the default since stage 5, `wgpu` the stage 2 back end, `gl` for OpenGL; latched; from the command line or read ahead from `q3config.cfg` / `autoexec.cfg`) runs the q3-renderer front end without GL through the `Backend` and `TessSink` seams. A wgpu 30 Metal device opens a context-free window (`SurfacePlatformWindow`), uploads every image from the `prepare_upload32` plan, and clears and presents each frame. With `cl_renderer gl`, q3dm1 screenshots are byte-identical to the previous build. M1: the render commands are drawn: 2D, `DrawSurfs` (`RB_RenderDrawSurfList`, depth hack, portal clip plane), the stage iterators, dlights and fog record into a shared frame (one vertex, index and dynamic-offset uniform buffer per submit, cached pipelines and bind groups), drawn offscreen into an Rgba16Float scene with `r_ext_multisample`, then presented through the post chain; screenshots, `levelshot` and cinematics read or draw through it. Settings: `r_bloom`, `r_ssao` (with a depth resolve and colour restore pass under `r_ext_multisample`), `r_tonemap` and `r_supersample` as in GL with `r_fbo 1`, plus `r_taa` (Halton-jittered main view, depth reprojection, YCoCg variance clip), `r_fxaa`, `r_sharpen`, `r_saturation`, `r_contrast`, `r_hdr` / `r_hdrPeak` (Rgba16Float extended Display P3 surface on an EDR display, tonemap shoulder up to its headroom) (GRAPHICS.md). Sky, flares, stencil shadows, per-pixel dlights, normal mapping, specular, sun shadows (three cascades, 2048² each), dlight shadows (`r_dlightShadows`: cube maps for up to four dlights a view), screen-space reflections (`r_ssr`: `tcGen environment` and `metalsteps` surfaces, traced through the view's depth) and volumetric sunlight (`r_volumetric`: a once-per-map world depth map along `q3map_sun`, marched at half resolution) are drawn too, and the camera effects `r_dof`, `r_motionBlur`, `r_vignette`, `r_filmGrain` and `r_chromaticAberration` apply to the main view, and the debug views `r_showtris`, `r_shownormals` and `r_showImages` are drawn (not `r_measureOverdraw`); screenshots match GL within run-to-run noise. |
| `q3-renderer-next` | — (our extension) | Quake's default renderer (after stage 5: the material maps' occlusion darkening the textures as they load, `r_occlusion`, `Backend::material_occlusion`, `q3_renderer::tr_image::apply_occlusion`; self-lit surfaces of `q3map_surfacelight` shaders drawn brighter than white, `r_emissive`, through `WgpuBackend::set_emissive` and stage.wgsl's `EMISSIVE`; reflection probes for `r_ssr`, `r_probes`, placed by `q3_renderer::probes` and captured as world views into a cube map array by `q3_renderer_wgpu::probes`, and metal material maps as reflectors, `r_ssrMetals`, and reflected by the lit shader's static pass from blurred mip levels and lighting the models' ambient and reflections, `r_envReflect`; bounced static light, `r_lightBounce`, baked into the lightmaps, vertex colours and light grid at map load by `q3_renderer::light_bounce`, `Backend::light_bounce`; smooth lightmaps, `r_lightmapCubic`, the pages enlarged 4 times with a cubic B-spline within each surface's block at map load, `Backend::lightmap_scale`, `q3_renderer::lightmap_upsample`; stage 4: GPU particles, `r_particles`, a compute-simulated `ViewStage` fed by `fx_particles` entities, sparks bounce off the depth buffer; projected decals, `r_decals`, procedural boxes from `fx_decal` entities, multiplied into the scene; stage 3 done, steps 1–7: tone mapping, `r_toneMap`/`r_exposure`, installed as the present step through `PresentStageFactory`; PBR specular, `r_pbr`, and PCSS soft shadows, `r_softShadows`, as `ShaderPatch`es through `WgpuBackend::set_shader_patches`; TAA motion vectors, `r_taaMotion`, an opt-in module of q3-renderer-wgpu (D3); volumetric fog, `r_fogScatter`/`r_fogHaze`, a `ViewStage` over the main view; GTAO, `r_gtao`, and glossy reflections, `r_ssrGloss`, `ShaderPatch`es of the SSAO and SSR passes; GI of the dynamic lights, `r_gi`/`r_giStrength`, by ray queries with a depth-buffer fallback): the new renderer, `cl_renderer next` ([DECISIONS.md](DECISIONS.md), D1 wgpu, D2 growth by replacement). A `Backend` and `TessSink` that hand every call to the wgpu back end for now, so its picture matches `wgpu` within run-to-run noise (`tools/parity/compare.sh`); stage 3 moves the frame into it step by step. `gl` and `wgpu` stay for comparison. |
| `q3-platform`| unix/, macosx/, sdl/ (ioq3)          | window + GL context (`GlWindow`: NSOpenGL legacy 2.1 on macOS, glutin compatibility elsewhere), winit input → key/char/mouse events, mouse grab (`IN_Frame`), winit event loop runner; `glwindow` smoke bin. Sound output: `CpalDevice` (`SNDDMA_*`, ioq3 sdl_snd.c ring buffer + callback) and `beep` smoke bin. The Apple Silicon .app supports Retina, Application Support data paths, AppKit quit and native Cyrillic input. The demo_mix example drives real GL and a clocked stereo DMA device for repeatable comparisons. |
| `quake3`     | binary                               | Native baseq3 game, cgame and UI by default. Per-module mod overrides, UDP pure checks and the in-process exception are documented below. Dedicated server, or client + local server (`dedicated 0`: winit owns the main thread, window + input via q3-platform, renderer q3-renderer, sound q3-sound through cpal); `q3probe` test client. Deterministic native CTF flag routing and team demo recording passed 50 consecutive parallel package runs. The macOS dedicated server completed 3,605 active seconds with eight bots and one windowed client reconnect. [macOS measurements](PERFORMANCE.md). |
| `q3-bg`      | game/bg_public.h, bg_misc.c, bg_pmove.c, bg_slidemove.c | done: bg_public.h constants (retail baseq3, no MISSIONPACK), `BG_ITEMLIST` (36 items, C order), item lookup, trajectories, events, `PlayerState`→`EntityState`; `pmove(&mut Pmove, &mut impl PmoveEnv)` with QVM (f32) float semantics; ioq3 fixes; tested on a synthetic floor and q3dm17 via cm |
| `q3-cgame` | cgame/cg_*.c | Native baseq3 client game (`vm_cgame 0`). Snapshot transitions, prediction, player and weapon animation, camera, entity effects, decals, audio, HUD, team overlay, scoreboard and commands run against the retail game QVM. Regression coverage includes FFA with and without dropped loopback packets, a CTF capture, entry on all 30 original DM/tourney/CTF maps and QVM/native timedemo playback of four.dm_68, q3dm6 TDM and q3ctf2 CTF. Function inventory and retail comparison results are tracked in [PORTING.md](crates/q3-cgame/PORTING.md). On four.dm_68 all 3,051 ordered sound events and 1,390,252 stereo sample pairs match retail. SSIM ranges from 0.999857 to 0.999999 across six frames. Rust counterparts are identified for 307 of 322 functions. Behavioral review is ongoing. Weapon media registration and prediction error correction were aligned with the C routines. Restoring lightning wall impacts raised q3dm6 TDM frame 320 SSIM from 0.981690 to 0.999994. The TDM frame 40 change is confined to 128 lagometer pixels. |
| `q3-ui` | ui/ui_public.h, q3_ui/* | Native baseq3 menu set and LAN browser. 431 of 433 retail functions have Rust implementations. Two obsolete functions follow their ioquake3 replacements. 41 UI tests, ten QVM screenshot pairs at two sizes, and an all-native q3dm0 match through podium and return to Choose Level. [Inventory, differences, metrics and reproduction](crates/q3-ui/PORTING.md). |
| `q3-game` | game/g_*.c, game/ai_*.c | Native baseq3 server game (`vm_game 0`). Server tests exercise frags and obituaries with all nine baseq3 weapons on q3dm6, respawn, fraglimit, grenade bounces and fuse, trigger and button driven doors on q3dm7, and riding a bobbing platform on q3dm19. The retail QVM client follows a native timelimit match from q3dm6 intermission into q3dm7. The retail QVM client captures on q3ctf1. Two-slot server tests cover flag recovery and capturelimit, TDM fraglimit, votes, team sessions across map changes, spectator follow and duel admission. Tests cover paired doors on q3dm2, rotation on q3dm11, pendulums on q3dm15 and a train on a two-corner test route. Native bots use retail character and weight files and AAS navigation. Sarge and Xaero play to fraglimit on q3tourney3, and a lone Sarge captures on q3ctf1. A 242-sample Sarge match on q3dm17 equals the retail QVM in every stream when the test-only `test_retailRules` keeps the retail behaviour at four ioq3 fixes; the game, bot AI and pmove compute AngleVectors, AngleMod and vectoangles at QVM float precision. Remaining parity work includes longer and multi-bot comparisons, team orders and chat, single-player awards and podium, and broader comparisons of match rules against the retail QVM. Deterministic retail differential replays cover ten scenarios, two repeats per backend, full entity and player state, snapshots, reliable commands and logs. See [measurements and remaining differences](crates/q3-game/PARITY.md). The q3dm17 frame 417 temporary event slot difference comes from ioquake3 moving the teleport effect before spawn think. |
| `q3-cgame`, `q3-ui` | cgame/, q3_ui/                 | phase 2: native Rust modules |
| `q3-map` | q3map/, code/bspc/, common/ | q3map done: the BSP stage, `-vis` and `-light` produce files byte-identical to the C q3map (clang -O2, arm64) on rq3dm1-3 through the whole bsp → vis → light -extra chain (vis compared with single-threaded C: multi-threaded C vis is nondeterministic on rq3dm2, Rust reproduces the serial result on all cores). On rq3dm3 Rust lights 4x (plain) / 3.8x (-extra) faster than C on 10 cores; 12-core full vis takes 9.6 s (previously 20.3 s) against 9.7 s for C, with identical BSPs. Not ported: terrain.c, lightv.c, soundv.c, GL debug views. [Light/vis parity](crates/q3-map/src/light/PARITY.md). bspc (`-bsp2aas`, one thread) reproduces the complete GPL AAS on rq3dm1–3 and q3dm17. q3dm1, q3dm6 and q3ctf1 match a diagnostic C build that skips repeated ancestor planes. Retail q3ctf1 pak0 clustering is reproduced by enabling face flooding on the original area graph. [AAS lump comparisons and C function inventory](crates/q3-map/src/aas/PARITY.md). Reachability and clustering come from `q3-botlib`. Shared foundation: `bspfile`, `polylib` (plus bspc's l_poly variants), `mathlib`, `scriplib`, `imagelib`, `threads`, `cmdlib`; `vec_t` is float as in the C tools. Original maps live in a separate repository. |
| `q3-testmaps` | — (our extension) | done: the behaviour lock of the renderer replacement (AUDIT.md, stage 1). Our own test maps generated in code (`tm_move`: stairs, a 24 block, a walkable and a steep ramp, water, a crouch tunnel, a slick pad; `tm_arena`: lava, slime, jump pad, teleporter, nodamage pad) and compiled by the q3map BSP stage, with a minimal `default.cfg` and default-player files of our own, so no retail data is needed. Golden files fix movement (Pmove at 8/16/3 msec, strafe jumping), collision (3000 traces, point contents), damage (nine weapons, armor, rocket jump, splash, falling, lava, slime, triggers, telefrag; in `q3-server`) and demo record/playback (in `quake3`). `Q3_BLESS=1` rewrites them, on purpose only. |
| `q3-gltf` | — (our extension) | done (stage 4): glTF 2.0 reader (`.gltf` and `.glb`, node transforms, cofactor normals, mirror flip, `data:` and `..` URIs refused) and `.glb` writer; Quake axes and 32 units a metre. The renderer front end loads `.gltf`/`.glb` models through it like MD3 (`tr_model_gltf.rs`, split at 999 vertices a surface) and places static props (`misc_prop`, `r_staticProps`); images may be PNG; material maps `<stem>_n` / `<stem>_orm` feed the wgpu and next PBR (GRAPHICS.md). |
| `q3-content` | — (our extension) | done (stage 4): the reference room made in code ([ASSETS.md](ASSETS.md)): procedural PBR materials and normal maps, glTF props, the `refroom` map with lights, particle emitters and decals, compiled by q3map (`refroom <dir>`). Screenshots: `tools/parity/roomshots.sh`; FPS: `benchmarks/room.sh` (BENCHMARKS.md). |
| `q3-hires` | — (our extension) | done: `hires-normals`, normal maps from the upscaled textures of the local hires pack (`tools/upscale`): a band-pass of the luminance as height, wrapping for world textures, written as `<stem>_n.tga` into a stored pk3 (its own zip writer); `hires-materials`, ORM maps of the retail textures from their names and colours (metal, rust, stone; occlusion as a cavity map of the luminance; `<stem>_orm.tga`); `hires-check`, each image of a pack against the retail one (colour, alpha, brightness, alpha-test coverage); `hires-match`, the colours of a hires pack brought back to retail's (back-projection of the blurred difference). |
| `ferrovane` | — (our extension) | stage 5, step 1 ([GAME.md](GAME.md)): the original game's binary. The `quake3` crate is now a library (`quake3::run(Setup)`); `ferrovane` runs it with its own name, window title, version, config file (`ferrovane.cfg`), home directory, data directory `ferrovane/` (`q3_common::fs::set_base_game`, ioq3's `com_basegame`), no master servers (`q3_common::product`) and the Ferrovane rule profile (`q3_bg::profile`). |
| `fv-ui` | — (our extension) | stage 5, step 3: Ferrovane's menus, a native ui module: main menu, trial set-up (arena, drones, skill, frag limit; starts the map and adds the bots), settings (quality, mouse, field of view, volumes, full screen), key rebinding, the in-game menu and the connect screen; keyboard and mouse, drawn with the game's dot-matrix font. |
| `fv-content` | — (our extension) | stage 5, step 2: Ferrovane's data made in code (`fvdata <base path>` writes `ferrovane/`): `default.cfg`, our own dot-matrix font as the character sheet, the console. The game starts with no retail data ([ASSETS.md](ASSETS.md)). Step 7: the arena `fv_pour_hall` (`arena`), compiled by our q3map from `fvdata` ([GAME.md](GAME.md)). Step 5b: the bots' files (`bots`) and the arena's AAS by our bspc; HUD numbers and crosshairs (`hud`), marks and small effects (`effects`). Step 4: the weapons modelled in PBR materials (`guns`), sculpted from signed distance fields (`sdf`) with a 2.5× first-person view scale; Step 6: sound and music synthesized (`sound`); our q3map reads q3map2's `_gridscale` / `_gridambientscale`. |

Conventions:
- `Com_Error` → `Result<T, ComError>` propagated with `?`.
- Quake byte strings ↔ `String` via lossless Latin-1 (`q3_shared::latin1`).
- Engine-wide printing via `com_printf!` / `com_dprintf!`.
- Cvars are `Rc<Cvar>` handles with interior mutability (like `cvar_t *`).
- `unsafe` only at real boundaries (GL, OS audio).
- Documents are kept in English (`X.md`, main) and Russian (`X.ru.md`). A change to one is made in both in the same commit. `CLAUDE.md` is not translated: it holds agent instructions.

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

## Pure servers and module selection

The three archived `vm_*` cvars default to zero in this port. Existing saved
values and explicit bytecode selections still apply. The effective QVM provider
is resolved per module through the filesystem search path. A mod can override
a single module and inherit the remaining baseq3 built-ins.

For UDP connections, ioquake3's pure policy takes precedence over client
preferences. The client reloads UI and cgame from the allowed PK3s. The
ordinary filesystem reads generate references for the protocol 68 `cp`
command. The server verifies those references independently of its game backend.
A departure from retail and ioquake3 applies to the in-process loopback
transport. Both endpoints share the executable and filesystem, so the server
accepts the current local client's checksum handshake without verifying pak
provenance. UDP connections to 127.0.0.1 still undergo full verification.
The `pure_loopback_accepts_native_and_qvm_modules` and
`udp_pure_server_selects_retail_modules` tests exercise these paths. On macOS a clean-profile q3dm0 match against
Crash reached the podium and returned to level selection with all three
built-ins, `sv_pure 1` and zero QVM opens. A Rust client completed the
pure handshake with the GPL C server, and the C client entered a Rust
dedicated server using the same protocol.

## Verification

### Behaviour lock

Before the renderer is replaced, the physics and game logic are frozen
by golden tests that need no retail data (`q3-testmaps`, see the table).
Each test prints the state after every frame and compares it with a
file in `tests/golden/`; assertions next to it name what the numbers
mean (run speed 320, jump height, strafe jumping, step height, weapon
damage, armor). A change to movement, collision, damage or demos fails
a test and names the first frame that differs. To accept an intended
change, rerun with `Q3_BLESS=1` and review the diff of the golden files.

```sh
cargo test -p q3-testmaps                      # movement, collision
cargo test -p q3-server damage_test            # damage, hazards, triggers
cargo test -p quake3 --bin quake3 demo_lock    # demo record and playback
```

For baseq3 client parity, the two `retail_four` tests replay the same retail demo through the QVM and Rust modules. They check snapshot progression, listener position and orientation, loop and announcer events, and one-shot events by sample, owner, channel and frame. The audio comparison groups numbered footstep, machinegun and ricochet variants by sound family and excludes random tracer and fragment bounce events. Raw traces retain each sample name. The stereo test runs the real mixer on a clocked memory device and checks that two QVM runs yield identical PCM. Set `Q3_DEMO_TRACE_DIR` to an absolute directory to save both event traces, listener poses and stereo WAV files. The tests use the PK3 installation in the adjacent `Quake-III-Arena/build` tree.

```sh
Q3_DEMO_TRACE_DIR="$PWD/target/cgame-parity" cargo test --offline -p quake3 --bin quake3 retail_four
cargo build --offline -p quake3 --bin quake3
python3 scripts/compare-cgame-demo.py ../Quake-III-Arena/build
```

The `team_demos_on_both_clients` test records q3dm6 TDM and q3ctf2 CTF on the retail game QVM. It checks all nine baseq3 weapons and two-player team overlay updates, then compares snapshots and camera position and orientation during first-person, third-person and orbit playback. Set `Q3_DEMO_TRACE_DIR` to retain the protocol 68 recordings. The graphics script accepts an external recording through `--demo`, capture times through `--frames` (timedemo frames), and cvar overrides such as `--set cg_drawTeamOverlay 2`.

The graphics comparison needs a window and FFmpeg. It saves six full-resolution TGA pairs, a second QVM capture and per-frame SSIM. The control reports pixel differences inside the lagometer separately because initial ping samples depend on launch timing. The native SSIM always covers the entire image. Known differences on this demo include random footstep and machinegun variants, tracer and fragment audio, and the rendering of transient effects.


- Unit tests per module; golden values from the C engine (e.g. pak0.pk3
  checksum 1566731103 matches retail 1.32).
- Original QVMs (`../Quake-III-Arena/build/baseq3`) exercise each engine
  subsystem on real game code before the native ports exist.
- Network compatibility: Rust client ↔ C server and vice versa.

Examples: `cargo run -p q3-common --example fsinfo -- <basepath>`,
`cargo run -p q3-vm --example qagame_smoke -- <basepath>`,
`cargo run -p quake3 --bin quake3 -- +set fs_basepath <dir> +set dedicated 1 +map q3dm17` (dedicated server),
`cargo run -p q3-platform --bin glwindow -- [seconds] [--glutin]` (opens the window, prints the GL strings, echoes input events),
`cargo run -p quake3 --bin q3probe -- <host:port> [seconds]` (test client: connects, enters the game, chats; works against the C and Rust servers).
