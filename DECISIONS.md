**English** · [Русский](DECISIONS.ru.md)

# Decisions

Decisions taken while replacing the renderer (see [AUDIT.md](AUDIT.md)).
Each entry gives the choice, the reasons and what was rejected.

## D1. wgpu, not Vulkan through ash

2026-12-18, stage 2.

**Choice:** the new renderer uses wgpu 30 (Metal on macOS), as the
current `q3-renderer-wgpu` back end does.

**Reasons:**

- **The target is an Apple M5.** wgpu drives Metal natively. Vulkan on
  macOS exists only through MoltenVK, a translation layer to Metal: one
  more layer to debug, behind Metal in features (MoltenVK exposes no
  Metal ray tracing as `VK_KHR_ray_query`), and an extra library to ship.
- **Safety.** The project's rule is `unsafe` only in the GPU layer. wgpu's
  API is safe Rust; with ash nearly every call is `unsafe`, and
  synchronisation, memory allocation and lifetimes are ours to get
  right.
- **It is already in place and measured.** wgpu 30 runs the default back
  end: device, surface with EDR output, texture uploads, the Q3 shader
  stages, post-processing. The new renderer starts from working code
  (≈875 fps at 2560×1440, AUDIT.md 1.1) instead of from a blank swapchain.
- **Portability.** The same code runs on Vulkan (Linux, Windows) and
  DirectX 12, so the game is not tied to the Mac.
- **WGSL** shaders are checked at pipeline creation; the existing shaders
  are WGSL.

**What it costs:**

- Ray tracing in wgpu (`EXPERIMENTAL_RAY_QUERY`) is experimental, and
  whether it works on the Metal back end must be checked on this machine
  before RT GI is planned. RT GI is optional (stage 3, last step) and has
  a probe fallback, so this does not block the plan.
- No bindless resources and no mesh shaders in portable wgpu; draws stay
  batched by material. At Q3 scene sizes this has not been the limit
  (the CPU front end is, see BENCHMARKS.md).
- Some features lag Vulkan by a release; when one is needed, wgpu's
  native-only features or a WGSL workaround come first.

**Rejected:** ash (reasons above); a second, separate GPU API next to
wgpu (two device layers to maintain).

## D2. A new back end next to the old ones, grown by replacement

2026-12-18, stage 2.

**Choice:** the new renderer is the crate `q3-renderer-next`, selected by
`cl_renderer next`. `gl` (OpenGL 1.x) and `wgpu` (the current back end)
stay and are not changed in what they draw, for comparison. The game
talks to all three through the same traits:

```
game (cgame, ui) ── trait q3_client::refapi::Renderer ──► TrRenderer (front end, CPU)
                                                            ├── gl:   OpenGL
                                                            ├── wgpu: trait Backend + TessSink → q3-renderer-wgpu
                                                            └── next: trait Backend + TessSink → q3-renderer-next
```

`q3-renderer-next` starts as a back end that hands every call to the
current wgpu back end, so its picture is the same, and takes the frame
over one step at a time (stage 3: tonemapping, PBR, lights and shadows,
TAA, fog, SSAO and reflections, GI). Where a step needs to change what
the wgpu back end does, the wgpu back end gets a narrow extension point
whose default does nothing; its screenshots must stay within the
run-to-run noise of the same renderer, which `tools/parity/compare.sh`
measures in the same session. (Shots are not byte-identical between two
runs of one renderer: rotating items, animated textures and the sky move
with the clock. On q3dm17 two wgpu runs differ by up to 2.3 mean, and
only on those items.)

**Reasons:**

- The front end (BSP, PVS, culling, the Q3 shader scripts, models,
  tessellation) and the 2D, console, menus, HUD, sky and flares are about
  40,000 lines that already work in both back ends. A renderer written
  from scratch would draw nothing of the game until all of it was
  rewritten.
- Each stage 3 step can be measured against the step before it, from the
  same camera points, in the same build.
- The retail maps and our own content can coexist: Q3 shaders keep the
  path they have, PBR materials (glTF, stage 4) take the new one.

**Rejected:**

- A rewrite from an empty back end: months before the game is playable
  in it, and no baseline to compare with.
- A copy of `q3-renderer-wgpu` evolved separately: 12,500 duplicated
  lines that drift apart, with every fix needed twice.
- Changing `q3-renderer-wgpu` in place: the old picture would be lost
  for comparison, which the task requires keeping.

## D3. Steps inside the frame: opt-in modules of the wgpu back end

Most stage 3 steps replace a function or a pass the wgpu back end
already has a seam for: the present step (`PresentStageFactory`), the
BRDF and the shadow filters (`ShaderPatch`). They live in
`q3-renderer-next` as code of its own.

Some steps need data only the wgpu back end has while it records and
executes the frame: the batches of each entity, the order of the passes,
its vertex and index buffers. TAA's motion vectors are the first. To
move them into `q3-renderer-next` the frame's recording and execution
would have to move with them, which is the whole renderer.

**Decision:** such a step is written as a module of `q3-renderer-wgpu`
that is off unless a back end turns it on (`motion.rs`,
`WgpuBackend::set_motion_vectors`). `cl_renderer wgpu` never turns it
on, so its picture is unchanged; `next` does, by its own cvar. When the
frame moves into `next`, these modules move with it.

What this costs: the line between "old" and "new" code runs through
`q3-renderer-wgpu` instead of between the crates, and its doc comments
must say which back end uses a module.
