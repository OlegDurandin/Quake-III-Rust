# macOS release performance and bot-route reproducibility

Apple M2 Pro, macOS 26.6.2, OpenGL 2.1 Metal 90.5, rustc 1.100.0. Rust used the workspace release profile with debug info. The C reference used the adjacent arm64 CMake build with -O3, NO_VM_COMPILED and the project's SDL2 macOS changes. Both engines interpreted the retail cgame.qvm.

## Reproducing the bot-route failure

Ten default-parallel `cargo test --release -p quake3` runs before the fix produced one failure in native_bot_runs_q3ctf1_flag_route. SV_InitGameVM passed elapsed milliseconds to G_InitGame, which seeds the game RNG. The server unit-test seed override was compiled out when quake3 linked q3-server as a dependency. Startup scheduling therefore selected different spawns and bot decisions.

In 25 single-test processes with controlled seeds 0 through 24, seeds 3, 4, 7, 8, 11, 12, 13, 15 and 23 failed to capture in 6,000 frames. Seeds 7, 15 and 23 reproduced the failed parallel run's final position exactly. With seed 1 the blue flag first appeared in Sarge's playerState at frame 629 at (699.978, 1205.544, 192.125). PERS_CAPTURES increased at frame 1029 at (697.015, −2492.587, 192.125). The run simulates 51.45 seconds in 0.09 seconds using 50 ms server steps and stops at capture. In an isolated build with no adjacent retail pak0, the test returned in 0.00 seconds without initializing the game or printing a skip message.

The quake3 dev-dependency now enables the server's replay-tests feature. Match fixtures set test_gameInitSeed to 1 before spawning the map. A preliminary fix scoped only to the route test exposed the same variable spawn problem in the TDM recording's lightning-impact assertion on run six. Both fixtures now use the same seed mechanism. The frame limit and gameplay assertions are unchanged. This test exercises one reproducible route; the failing seed sweep also documents the current limits of the native bot's navigation.

```sh
for i in {1..50}; do cargo test --release -p quake3 || break; done
```

All 50 complete runs with default threading passed (700 quake3 binary tests).

## Measurement method

The uninstrumented Rust binary and supplied C binary were sampled with Instruments Time Profiler. Elapsed timings were collected in separate release builds with scoped timers. The measurement-only C build relinks the original CMake objects, recompiling the probed translation units with their original flags. Rust uses a copy of the workspace. Neither ships timing probes. Raw logs, the measurement sources, per-run CSV and Instruments traces from this machine are under `target/mac-perf/`.

Each trial launches a fresh process with a clean fs_homepath. Retail paks are shared and the OS file cache is warm. The timedemo uses four.dm_68, vm_cgame 2, vm_ui 2, com_maxfps 0, timedemo 1, fixedtime 50, r_picmip 1, r_gamma 1, r_swapInterval 0 and stereo sound at 22,050 Hz. Timestamps at each timeDemoFrames increment measure 1,259 intervals across 1,260 ticks, excluding map loading. FPS is the reciprocal of mean frame time. Worst FPS is the reciprocal of the longest interval. The mixer time covers S_Update calls between the first and last tick, including updates driven by the real audio device.

Dedicated server trials use q3dm17, sv_fps 20, eight skill-4 bots, fixed 50 ms steps and G_InitGame seed 1. Status confirms all eight connected before measurement. Times cover the next 200 individual game and bot exports, including their engine calls. The C reference runs retail qagame.qvm. The native Rust AI and retail AI can take different routes; these timings describe the workload each actually ran.

For map loading, each process starts a local server with the retail game and cgame QVMs. CM_LoadMap measures the first server load. A subsequent client collision load reuses the map. RE_LoadWorldMap is the renderer call. The resource column sums cgame registration traps for models, skins, shaders, fonts and sounds during CG_Init. CG_Init is inclusive and its time overlaps renderer and resource registration.

## Release binaries without probes

Median of three average FPS readings reported by the engines themselves, using the supplied Quake3.app and Rust builds without timers.

| Drawable | C | Rust before | Rust after |
|---|---:|---:|---:|
| 1280×960 | 405.0 | 272.1 | 293.4 |
| 1920×1080 | 355.3 | 259.8 | 277.5 |

## Scoped measurements

Times are milliseconds. Each cell gives the median of three per-run means except for the explicitly labelled worst intervals, which are the slowest individual frames across all three runs. All trials include the first active frames.

| Timedemo | Metric | C 1.32 | Rust before | Rust after |
|---|---|---:|---:|---:|
| 1280×960 | mean FPS | 405.147 | 258.128 | 287.740 |
| 1280×960 | mean ms | 2.468 | 3.874 | 3.475 |
| 1280×960 | worst FPS | 62.498 | 40.574 | 14.097 |
| 1280×960 | worst ms | 16.000 | 24.646 | 70.937 |
| 1280×960 | S_Update ms | 0.040 | 0.070 | 0.023 |
| 1920×1080 | mean FPS | 392.277 | 257.105 | 273.286 |
| 1920×1080 | mean ms | 2.549 | 3.889 | 3.659 |
| 1920×1080 | worst FPS | 55.237 | 30.449 | 47.839 |
| 1920×1080 | worst ms | 18.104 | 32.842 | 20.903 |
| 1920×1080 | S_Update ms | 0.042 | 0.072 | 0.026 |

At 1280×960 the three final Rust maxima were 58.73, 70.94 and 22.00 ms. The two largest occurred between the third and fourth active ticks. The average improved; the early-frame stall remains unresolved.

| Server on q3dm17 | C QVM | Rust before | Rust after |
|---|---:|---:|---:|
| G_RunFrame, vm_game 0 | — | 0.084 | 0.050 |
| BotAIStartFrame, vm_game 0 | — | 0.285 | 0.175 |
| G_RunFrame, vm_game 2 | 0.275 | 0.386 | 0.395 |
| BotAIStartFrame, vm_game 2 | 0.470 | 0.724 | 0.762 |

The native server produced the same sequence of 17 kills in every Rust trial. Client and sound changes do not execute in dedicated mode; variation in the server columns is benchmark variability.

| Map | Load phase | C | Rust before | Rust after |
|---|---|---:|---:|---:|
| q3dm17 | CM_LoadMap ms | 9.659 | 9.290 | 8.969 |
| q3dm17 | RE_LoadWorldMap ms | 66.068 | 63.660 | 66.977 |
| q3dm17 | resource traps ms | 88.036 | 70.151 | 70.705 |
| q3dm17 | CG_Init ms | 227.123 | 221.981 | 210.181 |
| q3ctf1 | CM_LoadMap ms | 13.341 | 17.639 | 17.578 |
| q3ctf1 | RE_LoadWorldMap ms | 157.518 | 149.490 | 155.542 |
| q3ctf1 | resource traps ms | 87.869 | 75.530 | 72.907 |
| q3ctf1 | CG_Init ms | 302.644 | 294.712 | 282.936 |

## Hotspots and controls

- R_DrawElements had 222 allocator-leaf samples beneath it before the change and 78 afterwards in whole-demo Time Profiler recordings (3,354 and 2,916 main-thread samples). R_DrawStripElements allocated a nested vector of strip indices for each draw. It now walks borrowed runs of input triangles and emits the same GL elements in the same order. Strip grouping, winding, discrete array elements and the public strip collection helper retain their behavior.
- The scalar 16-bit mixer accounted for work under the inlined paint_channel dispatch (95 self samples before, 16 afterwards). S_PaintChannelFrom16 now applies gains to contiguous source and destination slices inside each sound chunk. This removes the chunk-boundary branch per stereo pair and allows the compiler to vectorize the integer loop. Doppler interpolation and accumulation order are unchanged.
- The supplied macOS C SDL backend installs no-op compiled-array hooks to select a single glDrawElements call when the extension is missing. Under identical default cvars Rust actually issues glArrayElement strips. Forcing r_primitives 2 at 1280×960 gave 352.6 FPS in the timed Rust build and 411.3 in C. It changed 14 of the 15 Rust screenshots relative to their accepted baselines (up to 975 pixels per frame). The shipping path keeps its previous image.
- The QVM interpreter had 776 of 3,354 main-thread self samples in the initial Rust client profile. VM_CallInterpreted had 582 of 2,244 in C. On the Rust QVM server the interpreter accounted for 2,164 of 3,158 self samples (68.5%). Rust retains operand-stack, program-stack and address checks; several C diagnostics are conditional on DEBUG_VM. Reading shared entities also copies values out of the VM on the Rust side. The measurements attribute time to the interpreter as a whole. Individual checks were not timed separately.
- Additional scoped timings locate the slower q3ctf1 collision load in CMod_LoadPatches (6.228 ms Rust, 1.620 ms C). Reading the BSP took 7.935 vs 7.959 ms and its checksum took 3.773 vs 3.220 ms. On q3dm17 patch construction took 1.135 vs 0.444 ms. No collision algorithm was changed.

## Output verification

All 15 captures in four, q3dm6, q3ctf2 and q3dm19 are byte-identical to their pre-optimization Rust images. The comparison with C therefore has the same per-frame SSIM, including 0.999684–0.999988 on the twelve original samples. An independent comparison of 1,132 retail JPEGs found exact RGBA agreement with the C decoder. On the three audio recordings, all before/after Rust WAVs are byte-identical. The ioquake3-adjusted C control matches all 2,179,642 stereo pairs. The original C 1.32 comparison reproduces the previous differences exactly. The retail_game_parity differential test matched its recorded difference digests on all nine scenarios. The ten-package release test set passed all 386 tests.

Run the graphics and audio checks using [the replay harness](crates/q3-renderer/tests/demo/README.md). Local run artifacts include the [per-trial timings](target/mac-perf/measurements.csv), [unmodified binary FPS](target/mac-perf/stock-fps.txt), [C and Rust profiling builds](target/mac-perf/build-probes.py), [scenario runner](target/mac-perf/run.py), [CTF route trace](target/mac-perf/seed1.log), and [pixel comparison](target/mac-perf/gl-pixels.txt).
