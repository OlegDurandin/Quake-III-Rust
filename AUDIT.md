**English** · [Русский](AUDIT.ru.md)

# Audit before the renderer replacement (stage 0)

Date: 2026-12-18. Branch `modern-renderer`, from `main` at `c529b52`.
Machine: Apple M5 Pro (20-core GPU, Metal 4), 24 GB RAM, macOS 26.3,
built-in XDR display at 3456×2234 and an external 1920×1080 monitor.

No code was changed in this stage. Every statement marked "ran" was run
on this machine. Statements marked "not verified" still need checking.

## 1. Build, tests, launch

| Check | Result |
|---|---|
| `cargo build --workspace --release` | ran: OK, 21.7 s (warm `target/`), no errors |
| `cargo test --workspace` | ran: 655 passed, 0 failed, 3 ignored, 50 s |
| `cargo clippy --workspace --all-targets` | ran: 0 errors, 241 warnings (style lints, plus `dead_code` in `q3-game` bot AI) |
| Retail data (`../Quake-III-Arena/build/baseq3`) | **missing on this machine**. The C source tree `../Quake-III-Arena` and ioquake3 `../ioq3` are also missing. |
| `quake3 +set dedicated 1` without data | ran: exits with `Com_Init failed: Couldn't load default.cfg` (expected) |
| Map tools on an original map | ran: a generated box room (`.map` → `q3map` bsp/vis/light → `bspc` aas) compiles without retail data |
| Client (`cl_renderer wgpu`) on that map, no retail data | ran: **panic** `renderer used before R_Init` (see 4.1) |
| Retail data (added 2026-12-18) | `../Quake-III-Arena/build/baseq3`: pak0–8 and built QVMs. The C source tree and `../ioq3` are still absent |
| `cargo test --workspace` with data | ran: 655 passed, 0 failed, 3 ignored. Data-gated tests now do work (e.g. `tests/retail.rs` 0.00 → 0.33 s, cgame 0.04 → 3.15 s). The long demo parity tests are not part of the default run |
| Game, wgpu, `timedemo` of `demo four`, 2560×1440 on the built-in display | ran, see 1.1 |

Tests that need retail data skip silently (the CLAUDE.md rule) and
count as passed, so the number is the same with and without data.

### 1.1 Baseline FPS at the target resolution

`r_mode -1`, `r_customwidth 1280`, `r_customheight 720` (points) on the
2× Retina built-in display: the log shows `scene 2560x1440`. Windowed,
`r_swapInterval 0`, `com_maxfps 0`, `timedemo 1`, `demo four` (1260
frames), a fresh profile, renderer wgpu.

| `r_quality` | Runs, fps | Median |
|---|---|---:|
| 0 (retail picture) | 822, 875, 887 | 875 |
| 2 (default) | 215, 118, 149, 120 | ~135 |
| 3 | 123, 161, 152 | 152 |

The spread between runs is large (118–215 at level 2) and level 3 is
not slower than level 2. The cause is not known yet (window placement,
GPU clocks, other load). Stage 2 adds a benchmark script with warm-up,
more runs and a fixed window. Every run is above the 60 FPS target.

## 2. License

- The workspace is `GPL-2.0-or-later`. `COPYING.txt` holds GPLv2. It
  derives from id Software's GPL-2.0 Quake III source release and adopts
  fixes from ioquake3 (GPL-2.0). Everything we add must stay GPL-compatible.
- Dependencies: 117 crates for the macOS target, all under permissive
  licences (MIT, Apache-2.0, Zlib, BSD-2/3, ISC, Unicode-3.0, 0BSD,
  Unlicense). All are compatible with GPLv2.
- **Retail data** (`pak0–8.pk3`, maps, textures, models, sounds, music)
  is proprietary. It is not in the repository. It must not end up in any
  build or release, including screenshots of its art used as assets.
- Repository files that come from retail play:
  `crates/q3-renderer/tests/demo/fixtures/*.dm_68` (three demo
  recordings on retail maps). They contain no art, but they are useless
  without the retail data. Keep them test-only and leave them out of the
  release of the new game.
- **Trademarks**: "Quake" and "Quake III Arena" belong to id
  Software/ZeniMax. They appear in the binary name `quake3`, the start
  banner `Q3 1.32 (Rust)`, the bundle `org.quake3rust.Quake3` /
  `Quake3-Rust` (`packaging/macos/Info.plist`), the crate prefix `q3-`,
  the `baseq3` directory and the docs. For stage 5 the product needs its
  own name, bundle, icon, data directory and window title. Internal crate
  names can stay; they are not shipped to players.
- New assets (stage 4–5): only our own work or CC0, every file listed in
  `ASSETS.md` with source and licence. Shared assets under CC-BY must be
  credited; CC-BY-SA and CC-BY-NC are avoided.

## 3. Architecture

16 crates, about 205k lines of Rust. Ported function by function from the
C original; doc comments name the C function.

| Layer | Crates | Size (lines) |
|---|---|---:|
| Base | `q3-shared` (math, parser, shared structs), `q3-common` (cvar, cmd, pk3 FS, msg/huffman, netchan, **collision `cm`**) | 2.9k + 8.9k |
| Game logic | `q3-bg` (**pmove**, shared with the client), `q3-game` (server game), `q3-botlib` (AAS, AI) | 3.8k + 26.9k + 24.6k |
| Server | `q3-server` | 9.9k |
| Client | `q3-client` (connection, snapshots, input, console, **`Renderer` trait**), `q3-cgame` (prediction, effects, HUD), `q3-ui` (menus) | 13.8k + 12.9k + 19.8k |
| Rendering | `q3-renderer` (front end + OpenGL 1.x back end), `q3-renderer-wgpu` (wgpu back end) | 25.4k + 12.5k |
| Platform, sound | `q3-platform` (winit, GL context, cpal), `q3-sound` | 4.6k + 3.6k |
| VM, tools, binary | `q3-vm` (QVM interpreter), `q3-map` (q3map, bspc), `quake3` | 1.4k + 20.6k + 2.3k |

Game and rendering already meet at a narrow point:

```
q3-cgame / q3-ui ──(trait q3_client::refapi::Renderer, = refexport_t)──► TrRenderer
                                                                         │ front end (CPU): BSP, PVS, culling,
                                                                         │ Q3 shader scripts, sorting, tessellation
                                                                         ├─ GL back end (qgl, unsafe)
                                                                         └─ trait Backend + trait TessSink ─► q3-renderer-wgpu
```

- `Renderer` (≈35 methods: register model/shader/skin, load_world,
  add_ref_entity, add_light, render_scene, 2D, mark_fragments, lerp_tag,
  in_pvs...) is the game↔renderer contract. The game never touches the GPU.
- `Backend` (init, upload_image, execute, present, shutdown) and
  `TessSink` (flush of a tessellated batch) are the seams inside the
  renderer. `cl_renderer gl|wgpu` picks the back end at start (latched).
- Physics (`q3-bg::pmove`) and collision (`q3-common::cm`) do not depend
  on the renderer. The server simulates at `sv_fps` 20 Hz; the client
  predicts with the same `pmove`.

## 4. The renderer today

The **wgpu back end** (default, Metal) already has more than stage 3
asks for in places. All of it sits on top of the original Q3 pipeline:

- the Q3 shader stages are a forward pass with blending, `rgbGen`,
  `tcMod`, alpha test, sky, fog and portals (`stage.wgsl`, pipelines
  per stage variant);
- light is the **baked lightmap and light grid**. On top: per-pixel
  dlights, generated normal maps, deluxe maps, a specular term
  (`lit.wgsl`), sun shadows with three cascades, cube shadows for up to
  four dlights, an HDR Rgba16Float scene, tonemapping, bloom, SSAO, TAA,
  FXAA, CAS sharpening, SSR (only `tcGen environment` surfaces),
  volumetric sunlight, DOF and motion blur, HDR/EDR output, `r_quality 0–3`;
- the CPU front end tessellates every batch every frame and uploads it
  to one dynamic buffer: world, models, MD3 lerp, deforms.

What the renderer does **not** have, which the task needs:

| Missing | Why it matters |
|---|---|
| Materials (albedo/normal/roughness/metal/AO); PBR | Q3 shaders only describe blended texture layers; there is no physical material model |
| Light as data | Light is baked into lightmaps by `q3map -light`. Map `light` entities are not available at run time. There is no clustered/tiled light list and no shadows from the world for dlights beyond four |
| glTF, PBR textures | Only MD3/MD4, BSP, TGA/JPG/BMP/PCX |
| Motion vectors | TAA reprojects only by depth and camera; moving models smear (documented) |
| GPU particles, decals | Effects are CPU polys from cgame (`add_poly_to_scene`), marks via `mark_fragments` |
| Volumetric fog in froxels | Only the Q3 fog volumes and the sun shafts |
| Ray tracing / GI | None. Static GI is the lightmap |
| Static geometry on the GPU | World is re-tessellated and re-uploaded each frame; CPU-bound at high FPS (see BENCHMARKS.md) |

### 4.1 Defects found

1. **Panic without data** (ran): with a model that fails to load, cgame
   draws the axis placeholder. `rb_surface_axis` calls `gl_bind` →
   `TrRenderer::gl().expect(...)`, which panics under the wgpu back end
   (`crates/q3-renderer/src/lib.rs:1560`, via
   `WgpuBackend::rb_render_draw_surf_list`). The front end still has GL
   calls on paths the wgpu back end reaches. Retail data hides it
   because every model loads.
2. `r_measureOverdraw` is not drawn by wgpu (documented).
3. 241 clippy warnings; dead bot AI code in `q3-game` (warnings, not
   errors). The rule "clippy after every step" needs a baseline: we will
   require no new warnings, not zero.
4. `unsafe` outside the GPU layer: `q3-shared` (`unsafe impl Pod`,
   `mem::zeroed`, `read_unaligned` in `state.rs`, `tr_types.rs`,
   `game.rs`), `q3-botlib`, `q3-cgame`, `q3-client` (a few sites each),
   `q3-platform` (GL, Cocoa, cpal; that is a GPU/OS layer). We do not
   touch them under the "logic frozen" rule. New code follows the rule:
   `unsafe` only in the GPU layer with a `// SAFETY:` comment.

## 5. Gaps of the port (not rendering)

From PLAN.md and the crate notes: bot decision states, chat and orders,
single-player awards and podium in `q3-game` are incomplete; 15 of 322
cgame functions have no Rust counterpart yet; `q3map` lacks terrain,
`lightv` and `soundv`. None of these blocks the renderer work. Stage 5
(our own game) will touch bots and menus.

## 6. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Retail data missing on this machine | Stage 1 tests and before/after shots impossible | User supplies the paks; add our own test maps built with `q3map` so CI and the new game do not need them |
| Game feel changes through the renderer | FOV, view bob, weapon position, hit feedback, readability of enemies | Logic frozen after stage 1; the cgame is not touched; A/B shots from fixed camera points and demo frames; `r_quality 0` stays the retail picture |
| Q3 shaders do not map to PBR | Retail maps look wrong under PBR | PBR only for materials that declare it (glTF and our maps); Q3 shaders keep the current path, as a fallback |
| Lightmaps vs dynamic light | Dynamic lights and baked light count twice or clash | Our maps compiled with lighting split into direct (runtime) and indirect (baked/probe); retail maps keep lightmaps |
| Ray tracing on Apple via wgpu | wgpu's ray query is experimental; Metal support is not verified | Make RT GI optional; fallback: probes / SSGI. Check wgpu ray-query on Metal before planning it |
| CPU front end is the bottleneck at 1440p with many effects | 60 FPS target at risk with level-3 effects (~150 fps at 1600×1200 on M2 Pro) | Static world in GPU buffers, GPU culling. Measure every step |
| Scope of stage 5 | A whole game: level, enemies, weapons, sound, menu | Reuse the frozen gameplay code; content and names are new |
| Trademarks in the build | Legal | Rename, own data directory, check by script before release |

## 7. Proposed plan

Notice: the task partly exists already. Stage 2 (the trait between game
and renderer, the old renderer kept for comparison, wgpu chosen) is
largely in place, and the wgpu back end already has HDR, tonemapping,
TAA, SSAO, SSR, shadows and volumetric light, built on the Q3 pipeline.
The plan therefore builds on it rather than starting over.

**Stage 1. Behaviour locked by tests** (no change to logic):
- our own test maps generated in code and compiled by our `q3map`
  (box, stairs, slope, ramp jump, water, lava, jump pad, teleporter),
  committed as small `.bsp`/`.aas` fixtures; no retail data needed;
- golden tests of `pmove`: walk, run, air control, jump, crouch,
  step-up, slide on slopes, water, friction, at 125/60/333 FPS;
- collision: traces and boxes against these maps (on top of the existing
  3000 golden traces from C, which need retail data);
- damage: weapon damage, splash falloff, armour, knockback, falling
  damage, telefrag, via the native server game in a headless match;
- demo: record a demo on our map and play it back with checks of
  snapshots and player state. Hashes of the state per frame, so any
  change in logic fails a test. With retail data, also the existing
  four.dm_68 / q3dm6 / q3ctf2 tests.

**Stage 2. The seam**:
- fix the panic of 4.1 (remove GL calls from front-end paths);
- `DECISIONS.md`: wgpu (already in use, Metal native on the M5 target,
  WGSL, safe API; ash would need MoltenVK on macOS, with weaker Metal
  ray tracing access and much more `unsafe`);
- a new back end crate (working name `q3-renderer-next`) behind
  `cl_renderer next`. GL and the current wgpu stay for comparison;
- a camera tool: fixed named camera points per map (`setviewpos` +
  `screenshot`), shots from all three renderers, 1440p benchmark script
  (`timedemo` and a fly-through), results in BENCHMARKS.md.

**Stage 3. New renderer, one step at a time, each with FPS at 1440p:**
HDR and tonemapping (ACES/AgX, exposure) → PBR (Cook-Torrance, material
layer; Q3 shaders on the old path) → dynamic light and shadows
(clustered forward, shadow atlas) → TAA with motion vectors → froxel
volumetric fog → SSAO (GTAO) and reflections (SSR + probes) → optional
RT GI with a probe fallback.

**Stage 4.** glTF 2.0 loader (`gltf` crate, MIT/Apache) with PBR
textures, GPU particles (compute), deferred decals, one reference room
with our own or CC0 assets (e.g. Poly Haven, ambientCG, Kenney), all in
`ASSETS.md`.

**Stage 5.** An original game on the frozen engine: own name, level,
enemies (bots with our models), weapons (our models and sounds on the
existing weapon logic), menus, with no Quake assets or trademarks in the
build.

Reviews by the user: after stage 2, after stage 3, after the reference room.

## 8. Decisions

1. The new renderer is a separate back end next to the current wgpu one
   (user, 2026-12-18).
2. The 60 FPS target is 2560×1440 on the built-in display (user,
   2026-12-18).
3. Open: stage 1 fixtures on our own generated maps, plus the
   retail-based tests when the data is present (recommended).
