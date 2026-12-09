**English** · [Русский](PARITY.ru.md)

# q3map visibility and lighting parity

The reference is the project's 64-bit build of q3map 1.0s. Each test compiles a fresh BSP and PRT from the generated .map with C, then gives each implementation its own copy. Lighting starts from identical C-visible BSPs. The tests use the shaders, light images and models from the same game directory. Neither Rust stage invokes the C binary.

From the workspace root, run

```sh
cargo test --release -p q3-map --lib generated_map_ -- --nocapture --test-threads=1
```

For the additional curved-patch/spotlight fixture, run `cargo test --release -p q3-map --lib curved_patch_under_spotlight`.

The test prints elapsed time per stage and error per lightmap. The defaults are `target/map-tools/bin/q3map` and `target/maps/quake3/baseq3`. Override them with `Q3MAP_C_BIN` and `Q3MAP_GAMEDIR`. A missing binary or fixture skips the corresponding comparisons. Temporary game directories keep the C tool's destructive PRT/file operations away from the inputs.

## Visibility

| Map | Clusters | Bytes including header | Full, differing bits vs serial C | Fast, differing bits vs C |
|---|---:|---:|---:|---:|
| rq3dm1 | 186 | 4,472 | 0 | 0 |
| rq3dm2 | 268 | 10,728 | 0 | 0 |
| rq3dm3 | 815 | 84,768 | 0 | 0 |

Rust uses all cores by default. On rq3dm2 two all-core C full-vis runs differed from each other by **3 bits** and from single-threaded C by **10 and 11 bits**. The C flow uses a completed portal's visibility when available and its looser flood vector otherwise. This affects the traversal through the partially populated separator cache in `ClipToSeperators`. Rust resolves this choice by sorted portal rank, including Darwin qsort's handling of ties. Earlier-ranked dependencies are awaited. This reproduces the serial C result independently of worker completion order and can cost wall time. Both all-core C runs agreed with serial C on the other maps.

The test compares the whole visibility lump, loads each BSP into a separate q3-common ClipMap, and compares 8,192 deterministic random cluster-pair queries per map and mode. rq3dm1 also exercises leaf merging, portal-only flow, passage-only flow and unsorted traversal.

## Lighting

Results below apply **individually to every indicated 128 × 128 atlas**, in both plain and extra modes. Mean and maximum are absolute RGB-channel differences on a 0–255 scale. A texel is within tolerance if all three channel differences are at most two. Vertex comparisons include alpha. Grid comparisons include ambient and directed RGB and both direction bytes.

| Map | Atlas indices | Mean | Max | Texels within 2 | Vertex colours compared per mode | Grid records compared per mode | Differing vertex/grid bytes |
|---|---|---:|---:|---:|---:|---:|---:|
| rq3dm1 | 0–4 | 0 | 0 | 100% | 2,092 | 3,750 | 0 / 0 |
| rq3dm2 | 0–5 | 0 | 0 | 100% | 1,340 | 3,300 | 0 / 0 |
| rq3dm3 | 0–114 | 0 | 0 | 100% | 280,576 | 218,700 | 0 / 0 |

Across the six outputs this covers 252 atlases and 4,128,768 RGB texels. rq3dm3 exposed an important rounding boundary. The C field `light_t.photons` is an integer. Surface energy is truncated when it is stored, then truncated again when computing the secondary backsplash light. Keeping the intermediate energy as a float changed lightmaps, vertex colours and the light grid by one level.

## Implementation and limits

| Original file | Rust implementation |
|---|---|
| vis.c | `vis/mod.rs` reads portal files, builds the initial flood and assembles the PVS. `vis/merge.rs` merges convex leaves and adjacent portal polygons. |
| visflow.c | `vis/flow.rs` constructs passages, clips windings and runs the three recursive flows. Shared worker scheduling uses the crate's threads module. |
| light.c | `light/mod.rs` handles options, world data and lump writes. `light/lights.rs` builds surface, backsplash, point and spot lights and evaluates sunlight and polygon form factors. `light/samples.rs` traces grid, vertex, planar and curved lightmaps, including occluded-sample repair and extra/wide filtering. |
| light_trace.c | `light/trace.rs` builds facet boundaries, texture matrices and per-leaf trace lists. It traverses the BSP, culls by surface bounding sphere and samples alpha-shadow images. `light/validate.rs` checks BSP references before tracing. |
| lightmaps.c, shaders.c | Atlas allocation belongs to the BSP stage. Lighting consumes the allocated rectangles and reuses the existing BSP shader parser, including light-image averages, sun and subdivision directives. It retains image pixels separately for alpha tests. |

Experimental volume lighting from lightv.c and soundv.c is excluded. The dormant coloured-filter experiment after the unconditional return in CreateFilters is also excluded. C sets the patch-shadow flag in TraceLtm after vertex lighting, and leaves it uninitialized in TraceGrid. Rust initializes it to false in both cases and enables global or shader-requested patch shadows for lightmap tracing at the same point as C. A curved patch under a targeted spotlight reproduced the C lightmap, vertex colours and grid exactly in plain, extra and patch-shadow modes on this build. It skips malformed autosprite geometry that lacks the four points required to position a light. Console progress and internal trace counters differ from C. The comparisons establish parity for the listed inputs and modes.

## Stage wall times

Apple Silicon, macOS 26.6.2. One process invocation per cell, ten workers, release Rust and the patched C reference, identical BSP/PRT inputs. Each pair ran consecutively. Values are wall seconds, C / Rust.

| Map | Fast visibility | Full visibility | Plain lighting | Extra lighting |
|---|---:|---:|---:|---:|
| rq3dm1 | 0.021 / 0.019 | 0.139 / 0.223 | 0.116 / 0.071 | 0.344 / 0.190 |
| rq3dm2 | 0.013 / 0.010 | 0.176 / 0.377 | 0.324 / 0.229 | 1.156 / 0.795 |
| rq3dm3 | 0.054 / 0.054 | 11.353 / 20.330 | 92.798 / 22.513 | 263.208 / 139.539 |

The timed rq3dm2 full-visibility pair differed by 10 bits. All other timed pairs agreed in every checked lump. Full-vis timing includes waiting for earlier-ranked portals to preserve the serial reference result. These are individual runs, with no estimate of timing variance.
