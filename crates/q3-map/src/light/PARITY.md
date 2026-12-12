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

Full vis also compares the **entire BSP** against a fresh serial C reference, twice at each of 1, 2, 4, 8 and 12 threads on all three maps. Every run starts with the same pre-vis BSP and PRT.

| Map | Serial C BSP SHA-256 prefix after full vis |
|---|---|
| rq3dm1 | `dfff64b5d674ce49` |
| rq3dm2 | `eb67bf4d366e8ee0` |
| rq3dm3 | `736e8aad489a7e79` |

These prefixes identify the measured fixtures. The regression test compares all bytes to its local C output.

```sh
cargo test --release -p q3-map --lib vis::tests::generated_map_pvs_matches_c -- --nocapture
```

### Full-vis profile

On the 12-core M2 Pro, the original CPU sample put winding clipping and heap allocation on the hot path. The table shows two instrumented release runs on rq3dm3. Worker time is summed across portal jobs. A timer around an unresolved `OnceLock::wait` measures elapsed time until it returns. The non-wait column is the difference and includes time spent descheduled. Flow wall time excludes flood, passage creation and BSP I/O.

| Rust implementation | Flow wall, s | Aggregate worker time, s | Waiting, s | Outside waits, s |
|---|---:|---:|---:|---:|
| Before | 17.68 | 210.52 | 24.78 | 185.74 |
| After | 9.81 | 116.85 | 14.38 | 102.48 |

The full flow reuses each recursion level's bit vector and two separator lists. The intersection and the test for an unseen bit share a single pass over 64-bit words. Chopped polygons use C's 12-point scratch capacity and retain the input on overflow. Four-point windings use fixed-size distance and side arrays with the same classification, edge order and floating-point operations as the general path. The sorted dependency rule and the lifetime of a partially populated separator list are unchanged.

Wall seconds for `q3map -vis -threads N -saveprt map.bsp`, including BSP I/O. Each cell is one release run with the original BSP restored. The series ran sequentially on identical inputs. The multi-threaded C times on rq3dm2 describe speed only. Serial C supplied the reference BSP.

| Map | Implementation | 1 thread | 2 | 4 | 8 | 12 |
|---|---|---:|---:|---:|---:|---:|
| rq3dm1 | C | 0.875 | 0.479 | 0.232 | 0.124 | 0.112 |
| rq3dm1 | Rust before | 0.964 | 0.627 | 0.312 | 0.224 | 0.208 |
| rq3dm1 | Rust after | 0.659 | 0.418 | 0.206 | 0.131 | 0.117 |
| rq3dm2 | C | 1.155 | 0.569 | 0.293 | 0.159 | 0.135 |
| rq3dm2 | Rust before | 1.222 | 0.785 | 0.448 | 0.320 | 0.282 |
| rq3dm2 | Rust after | 0.837 | 0.470 | 0.276 | 0.179 | 0.160 |
| rq3dm3 | C | 83.442 | 41.595 | 20.995 | 10.957 | 9.772 |
| rq3dm3 | Rust before | 117.202 | 73.785 | 34.285 | 21.834 | 17.916 |
| rq3dm3 | Rust after | 71.090 | 37.116 | 19.456 | 11.199 | 9.170 |

On rq3dm3 at 12 threads the process used 180.08 CPU seconds before optimization and 92.03 after (user plus system time). The separate end-to-end `tools/map/bench.sh` run measured 9.7 s for C and 9.6 s for Rust for the same stage.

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

The `-dirty` option (ambient occlusion, `light/dirt.rs`) and the `-bounce` option (bounced light, `light/bounce.rs`) are our own extensions and have no C counterpart. They are off by default and the comparisons above run without them.

Experimental volume lighting from lightv.c and soundv.c is excluded. The dormant coloured-filter experiment after the unconditional return in CreateFilters is also excluded. C sets the patch-shadow flag in TraceLtm after vertex lighting, and leaves it uninitialized in TraceGrid. Rust initializes it to false in both cases and enables global or shader-requested patch shadows for lightmap tracing at the same point as C. A curved patch under a targeted spotlight reproduced the C lightmap, vertex colours and grid exactly in plain, extra and patch-shadow modes on this build. It skips malformed autosprite geometry that lacks the four points required to position a light. Console progress and internal trace counters differ from C. The comparisons establish parity for the listed inputs and modes.

## Stage wall times before the full-vis optimization

Apple Silicon, macOS 26.6.2. One process invocation per cell, ten workers, release Rust and the patched C reference, identical BSP/PRT inputs. Each pair ran consecutively. Values are wall seconds, C / Rust.

| Map | Fast visibility | Full visibility | Plain lighting | Extra lighting |
|---|---:|---:|---:|---:|
| rq3dm1 | 0.021 / 0.019 | 0.139 / 0.223 | 0.116 / 0.071 | 0.344 / 0.190 |
| rq3dm2 | 0.013 / 0.010 | 0.176 / 0.377 | 0.324 / 0.229 | 1.156 / 0.795 |
| rq3dm3 | 0.054 / 0.054 | 11.353 / 20.330 | 92.798 / 22.513 | 263.208 / 139.539 |

The timed rq3dm2 full-visibility pair differed by 10 bits. All other timed pairs agreed in every checked lump. Full-vis timing includes waiting for earlier-ranked portals to preserve the serial reference result. These are individual runs, with no estimate of timing variance.
