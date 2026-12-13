**English** · [Русский](PERFORMANCE.ru.md)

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

At 1280×960 the three final Rust maxima were 58.73, 70.94 and 22.00 ms. The two largest occurred between the third and fourth active ticks. The follow-up below tracks the early-frame stall to initial AppKit event delivery.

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
- The supplied macOS C SDL backend installs no-op compiled-array hooks to select a single glDrawElements call when the extension is missing. Under identical default cvars Rust actually issues glArrayElement strips. Forcing r_primitives 2 at 1280×960 gave 352.6 FPS in the timed Rust build and 411.3 in C. It changed 14 of the 15 Rust screenshots relative to their accepted baselines (up to 975 pixels per frame). This measurement used the strip default at the time. The follow-up below compares both paths against C on the same snapshots.
- The QVM interpreter had 776 of 3,354 main-thread self samples in the initial Rust client profile. VM_CallInterpreted had 582 of 2,244 in C. On the Rust QVM server the interpreter accounted for 2,164 of 3,158 self samples (68.5%). Rust retains operand-stack, program-stack and address checks; several C diagnostics are conditional on DEBUG_VM. Reading shared entities also copies values out of the VM on the Rust side. The measurements attribute time to the interpreter as a whole. Individual checks were not timed separately.
- Additional scoped timings locate the slower q3ctf1 collision load in CMod_LoadPatches (6.228 ms Rust, 1.620 ms C). Reading the BSP took 7.935 vs 7.959 ms and its checksum took 3.773 vs 3.220 ms. On q3dm17 patch construction took 1.135 vs 0.444 ms. No collision algorithm was changed.

## Output verification

All 15 captures in four, q3dm6, q3ctf2 and q3dm19 are byte-identical to their pre-optimization Rust images. The comparison with C therefore has the same per-frame SSIM, including 0.999684–0.999988 on the twelve original samples. An independent comparison of 1,132 retail JPEGs found exact RGBA agreement with the C decoder. On the three audio recordings, all before/after Rust WAVs are byte-identical. The ioquake3-adjusted C control matches all 2,179,642 stereo pairs. The original C 1.32 comparison reproduces the previous differences exactly. The retail_game_parity differential test matched its recorded difference digests on all nine scenarios. The ten-package release test set passed all 386 tests.

Run the graphics and audio checks using [the replay harness](crates/q3-renderer/tests/demo/README.md). Local run artifacts include the [per-trial timings](target/mac-perf/measurements.csv), [unmodified binary FPS](target/mac-perf/stock-fps.txt), [C and Rust profiling builds](target/mac-perf/build-probes.py), [scenario runner](target/mac-perf/run.py), [CTF route trace](target/mac-perf/seed1.log), and [pixel comparison](target/mac-perf/gl-pixels.txt).

## Apple Silicon renderer and macOS follow-up

### Timedemo after changing the default draw path

Five fresh launches per engine and drawable alternated the supplied C build,
the previous Rust default (strips), and the new Rust default (indexed
triangles). All 30 runs used four.dm_68, 1,260 active ticks, fixedtime 50,
retail cgame, a clean profile, and swap interval zero. FPS is the median
of five per-run averages. The last two columns distinguish a typical run's
worst interval from the single slowest frame observed across all five runs.

| Drawable | Engine | Mean FPS | Mean frame, ms | Median worst, ms | Slowest observed, ms |
|---|---|---:|---:|---:|---:|
| 1280×960 | C | 416.4 | 2.401 | 15.15 | 29.14 |
| 1280×960 | Rust before | 283.6 | 3.526 | 22.27 | 50.50 |
| 1280×960 | Rust after | 342.6 | 2.919 | 20.39 | 22.07 |
| 1920×1080 | C | 365.3 | 2.737 | 13.64 | 14.57 |
| 1920×1080 | Rust before | 271.6 | 3.682 | 22.67 | 25.29 |
| 1920×1080 | Rust after | 308.8 | 3.238 | 20.98 | 31.31 |

The Rust average improved 20.8% at 1280×960 and 13.7% at 1920×1080.
At 1280×960 the longest interval between ticks 3 and 4 was 50.50 ms
before and 6.05 ms after the window startup change. At 1920×1080 the
single slowest Rust interval was longer in the new build, on frame 22.
The median per-run worst interval improved in both resolutions.
[Per-run FPS and worst frame numbers](target/mac-followup/fps-quiet/trials.csv).

### Drawing and image parity

The default `r_primitives 0` dispatch in both engines depends on the compiled
vertex array entry points. The macOS C SDL backend installs no-op lock/unlock
functions when CVA is unavailable. The Rust backend now mirrors that choice,
so `R_DrawElements` submits the original index array in one `glDrawElements`
call. The explicit strip and discrete modes remain available.

Changing only the submission path in C reproduced the Rust pixel changes.
On q3dm6, the affected 304, 239 and 91 pixel positions and signed RGB deltas
matched exactly between engines. Sampling the named snapshot matters here.
The harness rejects any run in which client input interrupted playback.

Controls in the C renderer separated submission, topology and batching
on the same three q3dm6 frames. Splitting indexed GL_TRIANGLES calls at
exactly the strip boundaries changed zero pixels. Issuing each triangle
as a separate three-index GL_TRIANGLE_STRIP also changed zero. Keeping the
connected strips and switching them to glDrawElements changed 302, 236
and 91 pixels against the indexed triangle list. Keeping GL_TRIANGLES
and switching to glBegin/glArrayElement changed only 2, 3 and 0 pixels.
Together these two effects reproduce all 304, 239 and 91 differences.
The large component comes from rasterizing connected strips in this GL
driver. Triangle order, winding and shader state are preserved. Rotating
the three list indices of odd triangles did not reproduce the strip
result. [Controlled primitive comparisons](target/mac-followup/submission-controls.txt).

A second control recompiled individual C renderer files with
`-ffp-contract=off`. On four frame 40, changing only tr_main.c reproduced
all 2,149 residual pixel differences of the indexed Rust build. The arm64
object rounds the second product of a matrix row first, then accumulates with
FMADD. Rust now follows that order in myGlMultMatrix and R_RotateForViewer on
Apple Silicon. Per-draw pixel readback also identified differences in decal
clipping, MD3 tag and mesh interpolation, normal normalization, and texture
stage arithmetic. These renderer functions now use the same rounding as their
native C counterparts. The game and VM retain separate multiplies and adds.

The adjusted C column includes clamp-to-edge sampling, the ioquake3 height
LOD table copy, the bounds-safe backward-edge LOD lookup, and the ioquake3
double-precision shader clock and time-dependent texture operations. It
keeps the original C collision code and compiler flags.

| Demo | Frame | Snapshot | Original C SSIM before | Original C SSIM after | Pixels differing from C | Pixels differing from adjusted C |
|---|---:|---:|---:|---:|---:|---:|
| four | 40 | 19961 | 0.999803 | 1.000000 | 0 | 0 |
| four | 160 | 20081 | 0.999920 | 1.000000 | 2 | 0 |
| four | 320 | 20241 | 0.999830 | 0.999997 | 405 | 0 |
| four | 640 | 20561 | 0.999886 | 0.999996 | 577 | 0 |
| four | 960 | 20881 | 0.999956 | 1.000000 | 11 | 0 |
| four | 1200 | 21121 | 0.999860 | 0.999916 | 4665 | 0 |
| q3dm6 | 40 | 54 | 0.999964 | 1.000000 | 1 | 0 |
| q3dm6 | 160 | 174 | 0.999959 | 1.000000 | 1 | 0 |
| q3dm6 | 320 | 334 | 0.999988 | 0.999999 | 87 | 0 |
| q3ctf2 | 40 | 54 | 0.999806 | 0.999866 | 2201 | 0 |
| q3ctf2 | 160 | 174 | 0.999684 | 0.999767 | 2845 | 1 |
| q3ctf2 | 320 | 334 | 0.999765 | 0.999829 | 3855 | 0 |
| q3dm19 | 40 | 83 | 0.999766 | 0.999846 | 1691 | 0 |
| q3dm19 | 160 | 203 | 0.999981 | 1.000000 | 2 | 0 |
| q3dm19 | 320 | 363 | 0.999052 | 0.999052 | 733 | 0 |

On four frame 1200, clamp-to-edge accounts for 4,664 differing pixels
around the plasma sprite. In q3ctf2 the two C LOD fixes account for 1,949
of the 2,201 differing pixels on frame 40. The shader clock explains the
remaining discrepancy on frame 320 when the other renderer corrections are
applied. Relative to the supplied C binary, 14 SSIM scores improved and one
held steady. One frame matches exactly.

The adjusted renderer matches 14 frames byte for byte. The remaining pixel
is the red channel at (631, 485) on q3ctf2 frame 160, snapshot 174. A shotgun
trace through a curved surface returns a fraction of 0.006607567426 in C and
0.006607566494 in Rust. This shifts the impact 0.000244140625 units along X.
Readback after every draw first locates the visible change in
`gfx/damage/bullet_mrk`. Disabling FP contraction only in `CM_TracePointThroughPatchCollide`
in the C reference reproduces the Rust pixel.
The production collision routine keeps its previous arithmetic. With both
renderer and collision arithmetic aligned, all 15 RGB images match byte for
byte. [C control log](target/mac-followup/parity-collision-control.txt).

The [capture directory](target/mac-followup/pictures-final) contains both
TGA inputs and the heat map for each comparison against the supplied C binary.
The independent JPEG comparison matched all 1,132 decoded RGBA buffers.
The mixer matched all 2,179,642 stereo pairs against the ioquake3 sound control.

### Map collision geometry

Times are medians of three release runs, measured around CMod_LoadPatches
including CM_PatchCollideFromGrid, in milliseconds.

| Map | C | Rust before | Rust after |
|---|---:|---:|---:|
| q3ctf1 | 1.685 | 6.245 | 2.031 |
| q3dm17 | 0.451 | 1.107 | 0.541 |

The Rust generator used to clear full 129×129 point and plane-index grids
for each patch. It now allocates active point columns, extends them when
subdivision requires it, and stores plane indices only for existing cells.
ChopWindingInPlace uses bounded stack scratch space. A direct before/after
comparison serialized the bounds, plane float bits, sign bits, facet indices
and border flags of all 6,806 patches in 36 retail BSPs. All 11,364,992 bytes
matched. The nine `retail_game_parity` scenario digests also passed.

### Window startup

Event-loop probes put the 57.93 ms gap between active frames 3 and 4 outside
the engine. The third frame returned at 9.58 ms relative to the first tick.
AppKit delivered focus at 28.69 ms, redraw at 37.41 ms and visibility at
63.53 ms; the fourth frame began at 65.56 ms. The GUI now lets AppKit dispatch
the initial window event before executing command-line demo or map startup.
The dedicated server executes its startup commands immediately. In ten
1280×960 launches the largest frame 3-to-4 interval went from 57.93 ms to
11.57 ms. These measurements do not impose an upper bound on later frames.

### Platform validation

Both supported retail pak layouts booted with the package working directory
set to `/` and an isolated user profile. LaunchServices also opened the
signed bundle and produced a 1280×960 capture. With a 2× display, `r_mode 3`
reported 1280×960. Toggling fullscreen and restarting video reported
3024×1898. Switching back to windowed 512×360 points produced a 1024×720
TGA. AppKit miniaturization, restoration, and switching focus delivered the
expected window notifications. Only actual miniaturization set com_minimized
and muted the mixer with s_muteWhenMinimized enabled. The mouse became inactive on focus loss and
active again on focus return. The application menu's Quit action, its
Cmd+Q equivalent, and the window close button each ran CL_Shutdown, closed
audio and ran RE_Shutdown. A synthetic physical backquote with Russian
layout text opened the console and `echo Привет` round-tripped. A native
Player Settings run rendered Ёжик and saved it in the name cvar.

An AppKit test sent wheel, pixel-scroll and mouse-button events directly
to the packaged window. Horizontal-only line scrolling originally fired
MWHEELUP because Rust's signum returns 1 for positive zero. The SDL code
tests for strictly positive or negative Y. After the fix the horizontal
gesture produced no command, one line down produced MWHEELDOWN, and two
eight-point Retina trackpad events together produced one MWHEELUP. Mouse
clicks reached their binding with in_mouse on and stopped with it off.
These events used the native window/input stack with software-generated
input. Focus switching used AppKit hide/unhide without a physical Cmd+Tab
gesture.

Allocation stack logging traced a leaked CFString to CPAL 0.15's
CoreAudio device name lookup inside SNDDMA_Init. The macOS backend now
logs the system default and the CoreAudio driver without requesting the
name property. A separate probe opened and closed the real output device
12 times per build. Apple leaks reported six unreachable CFStrings
(384 bytes with stack logging enabled) before the change and zero leaks
after it. [Audio allocation comparison](target/mac-followup/audio-reopen).

With protocol 68 the native Multiplayer menu received 906 server entries
from master.ioquake3.org, of which 82 returned a positive ping during the
sample. directory.ioquake3.org returned 906/106 and master.quake3arena.com
984/142. The first two configured defaults follow the adjacent ioquake3
source. A controlled master and game endpoint recorded `getservers 68 empty
full` followed by `getinfo xxx` and displayed one server with a measured
ping. The public counts depend on server availability and query duration.

### Dedicated server endurance on macOS

The packaged release ran q3dm17 on a dedicated UDP server with eight
skill-4 bots, sv_pure 1, and both match limits disabled. A separate
windowed client joined through 127.0.0.1 with com_maxfps 20. The harness
sampled RSS and requested server status once per minute. For this run the
client disabled mouse capture and used a test-only AppKit event observer.

At 18:22:39 the first window received a Quit Apple event and exited with
code 0. Dock logged sending event 30145 and the client logged receiving
the same event. The records do not identify what triggered Dock to send it.
The harness reconnected a new client by UDP and kept the original server
running. The two window processes have separate memory histories.
[Quit event records](target/mac-followup/endurance-verified/quit-origin.log).

The final sample was at 3,605.12 seconds of active monotonic time. The
machine slept during the run, so wall time was longer. All 61 server
status reports listed all eight named bots. A network player appeared in
59 reports, with gaps at startup and reconnection. There were 2,259 kills.
Neither window log nor the server log reported a panic, fatal error or
connection timeout. The harness terminated both processes after the last
status report.

| Process | Minute 5 footprint | Minute 30 | Minute 58 | Apple leaks |
|---|---:|---:|---:|---|
| Dedicated server | 15.0 MiB | 15.2 MiB | 15.3 MiB | 0 bytes at 5 and 58 |
| First window | 143.1 MiB | — | — | 14,432 bytes at 5 |
| Reconnected window | — | 142.7 MiB | 145.1 MiB | 14,272 bytes in 287 objects at both 30 and 58 |

Window samples include AppKit/AppIntents service allocations and an event
observer in the test harness. The second window's reported unreachable
bytes stayed constant across the two measurements. This run covers one
hour on a single server and two client sessions. [Server and client logs,
RSS, vmmap and leaks](target/mac-followup/endurance-verified).

## Follow-up on the eight M2 Pro targets

Release builds used the workspace profile on AC. The comparison uses the same retail cgame.qvm, window drawable, OpenGL geometry mode, assets and paired workloads as the preceding series. The old raw run is `target/bench/runs/mac-m2-pro`. The new run is `target/bench/runs/speed-m2pro`. Background CPU use by separate simulations was visible on this shared machine. Changes in absolute times across the two series include the effect of this load.

| Workload | Rust before | Rust after | C after | Rust / C after | Target |
|---|---:|---:|---:|---:|---:|
| SV_BuildClientSnapshot, ns | 6,391.3 | 1,419.8 | 1,197.8 | 1.19× | ≤ 1.5× |
| tga, ns | 44,706.5 | 5,492.4 | 6,702.3 | 0.82× | ≤ 1.5× |
| delta_entity_64, ns | 74,694.9 | 23,990.0 | 32,997.8 | 0.73× | ≤ 1.3× |
| jpg, ns | 1,912,660.1 | 1,005,112.6 | 746,554.7 | 1.35× | ≤ 1.5× |
| S_PaintChannels_512, ns | 888.2 | 206.5 | 527.0 | 0.39× | ≤ 1.2× |
| adaptive_Huffman_256, ns | 23,465.7 | 21,036.5 | 15,483.6 | 1.36× | ≤ 1.2× |
| four 1280×960, FPS | 426.5 | 459.2 | 510.1 | -10.0% | ≥ −5% |
| Worst frame, ms | 15.5 | 16.0 | 8.5 | +88.5% | ≤ 11 ms |

### Changes measured

- **Server snapshots.** Before the change, copying the entire shared entity for visibility accounted for 53 of the 86 main-thread samples inside snapshot construction. Visibility now reads the link, number, flags and client fields after validating the extent of the shared prefix. Only selected entities copy their state into the snapshot ring, with one remainder calculation for the initial slot. Portal recursion still uses the portal's full data. The list of selected entity numbers uses a fixed local array, as in C.
- **TGA.** After validating the uncompressed payload, the loader visits rows in reverse order. It reserves the final output, writes typed pixels directly and flattens the allocation. On 32-bit BGRA the conversion combines a halfword rotation with two masks. On the same retail input the isolated thread-CPU probe took 5.80–5.82 µs with this expression and 27.3–42.9 µs when assembling four separate byte lanes. RLE packets keep their cross-row handling.
- **Delta and Huffman.** Entity fields are read directly in wire order. The fixed, trained protocol tree generates encoding and decoding tables once. Its decoder includes the NYT leaf and the original zero-fill behavior at end of input. The adaptive compressor retains the mutable tree and the same weight ordering. It emits prefixes on return from parent recursion and sizes its temporary byte buffer to a bound on the encoded size. Two isolated trials with compact 16-bit node links and with a fixed arena gave overlapping or slower CPU times. Neither layout was adopted. The remaining cost is dominated by maintaining the changing tree, especially increment and rank swaps.
- **JPEG.** The measured texture uses the retail floating-point IJG port. The entropy reader caches bits, the canonical Huffman decoder looks ahead eight bits, and the chroma upsampler reuses weighted neighboring samples across a row. The fallback library and floating-point IDCT are unchanged.
- **Audio.** The mixer reads the required cvars, copies consecutive raw sample pairs across at most one ring wrap and clamps consecutive stereo pairs directly into the device buffer. The benchmark covers the raw channel. The three demo recordings also exercise positional sounds.
- **Client.** Texture binding now borrows the active stage bundle, including its animation table. It no longer clones texture modifications at each bind. The interpreter predecodes a local or constant address followed by a word load. The load remains available at its original instruction number for direct jumps. VM memory, operand stack and program counter checks remain active. No new unsafe block or release profile change was introduced.

### Time Profiler

The client columns include startup and playback of `four`. Percentages are main-thread self samples. The server columns include only stacks containing `build_client_snapshot` in the q3dm17 microbenchmark. Sampling windows differ in length, so counts across columns cannot be interpreted as speedups. The raw traces are under `target/speed/`.

**Client**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `<q3_vm::Vm>::interpret` | 25.6% (831) | `<q3_vm::Vm>::interpret` | 23.2% (715) |
| 2 | `iokit_user_client_trap` | 7.0% (227) | `iokit_user_client_trap` | 7.4% (228) |
| 3 | `mach_msg2_trap` | 2.9% (93) | `mach_msg2_trap` | 3.4% (106) |
| 4 | `miniz_oxide::inflate::core::decompress_fast` | 2.0% (66) | `q3_sound::mix::paint_channel` | 2.2% (68) |
| 5 | `q3_sound::mix::paint_channel` | 1.9% (63) | `miniz_oxide::inflate::core::decompress_fast` | 2.1% (66) |
| 6 | `__CFRunLoopDoTimer` | 1.7% (55) | `__CFRunLoopDoTimer` | 1.9% (58) |
| 7 | `q3_renderer::tr_image_jpg::retail::decode_block` | 1.6% (51) | `objc_msgSend` | 1.6% (48) |
| 8 | `objc_msgSend` | 1.3% (43) | `__semwait_signal` | 1.5% (46) |
| 9 | `q3_renderer::tr_image_jpg::retail::decode::{closure#1}` | 1.3% (42) | `<q3_common::huffman::Huff>::increment` | 1.1% (34) |
| 10 | `<deduplicated_symbol>` | 1.1% (36) | `__recvfrom` | 1.1% (34) |

**Snapshot**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `_platform_memmove` | 61.6% (53) | `<q3_server::Ctx>::add_entities_visible_from_point` | 46.5% (243) |
| 2 | `<q3_server::Ctx>::add_entities_visible_from_point` | 11.6% (10) | `<q3_server::Ctx>::build_client_snapshot` | 39.0% (204) |
| 3 | `<q3_server::Ctx>::gentity` | 8.1% (7) | `<q3_common::cm::ClipMap>::areas_connected` | 4.0% (21) |
| 4 | `<q3_vm::Vm>::slice` | 5.8% (5) | `<q3_common::cm::ClipMap>::point_leafnum` | 2.9% (15) |
| 5 | `<q3_server::Ctx>::build_client_snapshot` | 3.5% (3) | `<q3_server::Ctx>::add_ent_to_snapshot` | 1.5% (8) |
| 6 | `<q3_common::cm::ClipMap>::areas_connected` | 3.5% (3) | `slice::Windows::try_fold (duplicate check)` | 1.3% (7) |
| 7 | `DYLD-STUB$$memcpy` | 2.3% (2) | `_platform_memmove` | 1.0% (5) |
| 8 | `slice::Windows::try_fold (duplicate check)` | 1.2% (1) | `_malloc_zone_malloc` | 0.8% (4) |
| 9 | `__rustc::__rdl_alloc` | 1.2% (1) | `_free` | 0.6% (3) |
| 10 | `__rustc::__rdl_realloc` | 1.2% (1) | `<q3_common::cm::ClipMap>::leaf_cluster` | 0.6% (3) |

Export a trace with `xcrun xctrace export --input file.trace --xpath '/trace-toc/run/data/table[@schema="time-profile"]' --output file.xml`. Run `/usr/bin/python3 benchmarks/profile_summary.py file.xml` and add `--scope build_client_snapshot` for the server table.

On active frame 40 of four, temporary counters at the renderer's GL dispatch functions and in the gamma pass recorded 773 calls in C and 778 in Rust. Both issued 51 glDrawElements and 63 glBindTexture calls. The saved per-draw trace also agrees on shader order, vertex and index counts, with 40 distinct shaders and 10,371 submitted indices. The counters include compiled-array extension dispatches, which can resolve to no-ops on macOS. Counting the core and ARB variants together, Rust issued one additional active-texture selection, one glGetIntegerv, one glEnable, one glDisable and one glCullFace. The gamma pass explicitly queries and restores the active unit and disables the clip plane. These counts locate state differences but do not measure their individual cost. [Dispatch counts](target/speed/gltrace/counts.tsv), [C draw trace](target/mac-followup/draws/four-40-C.txt), [Rust draw trace](target/mac-followup/draws/four-40-Rust.txt).

### Frames above 12 ms

A separate instrumented client replayed four ten times at 1280×960 with the same QVM and `r_swapInterval 0`. Wall-clock marks split successive active ticks into snapshot processing, scene construction, backend work, drawable size lookup, gamma, buffer presentation, mixer and event-loop time. In 43 of the 48 intervals above 12 ms the longest stage was `NSOpenGLContext.flushBuffer`. In five it was the window/event-loop interval. The longest stage occupied a median 93% of the interval. The slowest frame in each of the ten replays was dominated by presentation. For example, frame 36 in replay 4 took 20.63 ms, with 19.57 ms in flushBuffer. In that run the shader pass for gamma and the mixer had already completed. These timings locate the wait at presentation. They do not distinguish driver queue backpressure from the compositor or display scheduling. This instrumented run was under shared-machine load and is diagnostic only. [Frame log](target/speed/detail-4.log).

### Accuracy checks

The recorded q3dm6 gamestate test decodes and rewrites the complete packet, including its delta entity baselines, and compares every byte with the demo. The adaptive compression digest of the packet was recorded before changing message encoding. All 15 new Rust TGA captures match the preceding Rust captures byte for byte at the same snapshots. Against the adjusted C renderer the only discrepant pixel remains q3ctf2 frame 160. The JPEG corpus matched all 1,132 C RGBA buffers, the mixer matched all 2,179,642 stereo pairs and patch geometry matched the complete serialized output on all 36 maps. The workspace passed 478 tests, including the nine-scenario retail game parity test. Clippy all-targets produced no additional warning categories or occurrences by source file compared with the previous full log.

[Pictures](target/speed/pictures.log), [audio](target/speed/audio/audio.tsv), [JPEG](target/speed/jpeg.log), [patches](target/speed/cm.log), [workspace](target/speed/workspace-final.log), [Clippy](target/speed/clippy-final.log).

### Release LTO control

Ten alternating paired runs used the final, instrumented sources for four at 1280×960 with retail cgame.qvm. The second release binary changed only `CARGO_PROFILE_RELEASE_LTO=fat`. Both retained the existing codegen-units and panic strategy.

| Release profile | FPS, median [min–max] | Worst ms, median [min–max] |
|---|---:|---:|
| workspace | 459.24 [445.47–467.14] | 16.11 [13.40–25.17] |
| fat | 467.56 [449.14–475.43] | 15.76 [13.69–23.25] |

Fat LTO changed median throughput by +1.81% in this control. The workspace defaults remain in effect. [Per-run JSON and logs](target/speed/lto).

<details>
<summary>Hot functions inside the five remaining microbenchmark workloads</summary>

**TGA**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `q3_renderer::tr_image_tga::load_tga` | 92.4% (110) | `q3_renderer::tr_image_tga::load_tga` | 99.2% (833) |
| 2 | `madvise` | 7.6% (9) | `mach_absolute_time` | 0.6% (5) |
| 3 | `—` | — | `_xzm_segment_group_find_and_allocate_chunk` | 0.2% (2) |

**JPEG**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `q3_renderer::tr_image_jpg::retail::decode::{closure#1}` | 46.9% (68) | `q3_renderer::tr_image_jpg::retail::rgb` | 24.0% (195) |
| 2 | `q3_renderer::tr_image_jpg::retail::decode_block` | 24.8% (36) | `<q3_renderer::tr_image_jpg::retail::Huffman>::symbol` | 23.1% (188) |
| 3 | `q3_renderer::tr_image_jpg::retail::decode` | 13.1% (19) | `q3_renderer::tr_image_jpg::retail::jpeg_idct_float` | 17.1% (139) |
| 4 | `q3_renderer::tr_image_jpg::retail::jpeg_idct_float` | 11.0% (16) | `q3_renderer::tr_image_jpg::retail::chroma_row` | 15.5% (126) |
| 5 | `q3_renderer::tr_image_jpg::retail::rgb` | 3.4% (5) | `q3_renderer::tr_image_jpg::retail::decode_block` | 14.1% (115) |
| 6 | `_xzm_reclaim_mark_used` | 0.7% (1) | `q3_renderer::tr_image_jpg::retail::decode` | 5.5% (45) |
| 7 | `—` | — | `madvise` | 0.5% (4) |
| 8 | `—` | — | `__bzero` | 0.1% (1) |

**Delta entities**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `<q3_common::msg::Msg>::write_bits` | 30.2% (26) | `<q3_common::msg::Msg>::read_bits` | 29.4% (211) |
| 2 | `<q3_common::msg::Msg>::read_bits` | 20.9% (18) | `<q3_common::msg::Msg>::read_delta_entity` | 29.4% (211) |
| 3 | `<q3_common::huffman::Huff>::send` | 18.6% (16) | `<q3_common::msg::Msg>::write_delta_entity` | 26.5% (190) |
| 4 | `<q3_common::msg::Msg>::read_delta_entity` | 11.6% (10) | `<q3_common::msg::Msg>::write_bits` | 9.1% (65) |
| 5 | `<q3_common::msg::Msg>::write_delta_entity` | 8.1% (7) | `_platform_memmove` | 3.5% (25) |
| 6 | `_platform_memset` | 2.3% (2) | `<q3_common::msg::Msg>::write_float_field` | 1.1% (8) |
| 7 | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#48} as core::ops::function::FnOnce<(&q3_shared::s…` | 2.3% (2) | `DYLD-STUB$$memcpy` | 0.6% (4) |
| 8 | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#50} as core::ops::function::FnOnce<(&q3_shared::s…` | 1.2% (1) | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#101} as core::ops::function::FnOnce<(&mut q3_shar…` | 0.3% (2) |
| 9 | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#12} as core::ops::function::FnOnce<(&q3_shared::s…` | 1.2% (1) | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#49} as core::ops::function::FnOnce<(&mut q3_share…` | 0.3% (2) |
| 10 | `<q3_common::msg::ENTITY_STATE_FIELDS::{closure#6} as core::ops::function::FnOnce<(&q3_shared::st…` | 1.2% (1) | `—` | — |

**Stereo mixer**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `q3_sound::mix::transfer_paint_buffer` | 68.2% (45) | `q3_sound::mix::transfer_paint_buffer` | 50.0% (354) |
| 2 | `<q3_sound::dma::Sound>::paint_channels` | 31.8% (21) | `_platform_memmove` | 26.4% (187) |
| 3 | `—` | — | `<q3_sound::dma::Sound>::paint_channels` | 22.2% (157) |
| 4 | `—` | — | `DYLD-STUB$$memcpy` | 0.7% (5) |
| 5 | `—` | — | `<q3_sound::device::NullDevice as q3_sound::device::SoundDevice>::paint` | 0.6% (4) |
| 6 | `—` | — | `<q3_sound::dma::Sound>::paint_channels::{closure#0}` | 0.1% (1) |

**Adaptive Huffman**

| Rank | Before | Self | After | Self |
|---:|---|---:|---|---:|
| 1 | `<q3_common::huffman::Huff>::increment` | 53.1% (77) | `<q3_common::huffman::Huff>::increment` | 66.3% (554) |
| 2 | `<q3_common::huffman::Huff>::send` | 17.2% (25) | `<q3_common::huffman::Huff>::send` | 14.1% (118) |
| 3 | `q3_common::huffman::decompress` | 11.0% (16) | `q3_common::huffman::decompress` | 7.4% (62) |
| 4 | `<q3_common::huffman::Huff>::add_ref` | 6.2% (9) | `<q3_common::huffman::Huff>::add_ref` | 5.5% (46) |
| 5 | `_platform_memset` | 4.1% (6) | `<q3_common::huffman::Huff>::swaplist` | 2.0% (17) |
| 6 | `<q3_common::huffman::Huff>::swaplist` | 1.4% (2) | `<q3_common::huffman::Huff>::transmit` | 1.9% (16) |
| 7 | `mach_absolute_time` | 1.4% (2) | `mach_absolute_time` | 0.8% (7) |
| 8 | `madvise` | 1.4% (2) | `_platform_memset` | 0.7% (6) |
| 9 | `mach_vm_reclaim_try_cancel` | 0.7% (1) | `q3_common::huffman::compress` | 0.2% (2) |
| 10 | `mach_vm_reclaim_try_enter` | 0.7% (1) | `_xzm_xzone_malloc_small_freelist` | 0.2% (2) |

</details>

## macOS presentation and the frame-time tail (M2 Pro)

The C executable used for these measurements builds `code/sdl/sdl_glimp.c`. Its SDL2 compatibility library uses SDL3 Cocoa. The older `code/macosx/macosx_glimp.m` is a source reference only. The table combines source inspection with a query of each live NSOpenGL context on swap 20 of `four`. Sizes in points and pixels are reported separately.

| Setting | C executable | Rust executable | Interpretation or change |
|---|---|---|---|
| Double buffer / accelerated / no recovery / backing store | 1 / 1 / 0 / 0 | 1 / 1 / 0 / 0 | Effective pixel format. NSWindow backing-store policy is a separate setting. |
| Color / alpha / depth / stencil bits | 32 / 8 / 32 / 8 | 32 / 8 / 32 / 8 | Both request 24 depth bits. |
| Multisample / sample buffers / samples | 0 / 0 / 0 | 0 / 0 / 0 | Same sample coverage. |
| Allow offline renderers | 1 | 0 | Tested independently. |
| GL profile / multithreaded engine | Legacy (4096) / off | Legacy (4096) / off | Queried with NSOpenGLPixelFormat and CGLIsEnabled. |
| Surface opacity / order | 1 / 0 | 1 / 0 | Effective context values. |
| Swap interval, default | 0 | 0 | Both uncapped. |
| Swap interval, requested 1 | SDL produces ~120 FPS, NSOpenGL reports 0 | Originally reported 0 and ran uncapped | The renderer calls a trait object. PlatformWindow implemented an inherent setter but inherited the empty trait method. The trait now forwards to the existing platform setter. |
| High-resolution surface / wantsLayer | yes / no | yes / yes | Both views actually have an _NSOpenGLViewBackingLayer. |
| Window content / backing / GL viewport | 640×480 pt / 1280×960 / 1280×960 | same | No discrepancy between drawable and viewport. |
| Windowed style / occlusion | 0x7 / 0x2002 | 0x7 / 0x2002 | Both visible in this sample. Occlusion can change when focus moves. |
| Desktop fullscreen | style 0x400f, 1512×949 pt / 3024×1898 px | style 0x4009, same dimensions | Both acquire the native fullscreen style bit. These dimensions differ from the 3024×1964 windowed Retina benchmark. |
| Presentation order | GLW_ApplyGamma, SDL_GL_SwapWindow, Cocoa flushBuffer | GammaPass::apply, NSOpenGLContext.flushBuffer | One presentation per ordinary active frame. |
| GPU synchronisation | r_finish controls the renderer finish, readback for screenshots/overdraw | same on the timed path | With r_finish 0 the 3D view marks finish handled. Neither trace on the control frame contains a glFinish or glReadPixels. RE_BeginFrame checks glGetError when r_ignoreGLErrors is 0. |

In ioq3, SDL owns the swap interval and GLimp_EndFrame presents the back buffer. Rust runs the game once from winit's about_to_wait with ControlFlow::Poll. WindowEvent delivery handles input. RedrawRequested does not run a second engine frame. SDL's Sys_SendKeyEvents drains SDL_PollEvent. Cocoa's nextEventMatchingMask deadline alone does not measure a stall, since an event may already be available.

### Fence immediately before presentation

A diagnostic hook placed glFinish **after** the gamma draw and immediately before the original flushBuffer. Ten launches per engine and condition, 1,260 ticks per launch. The following medians include hook overhead. Some early launches overlapped background work and variant compilation. Use these numbers to locate the wait and use the uninstrumented full series for engine comparisons.

| four, 1280×960 | FPS | 1% low FPS | Worst ms | Frames above 12 ms with a single measured swap | Median glFinish / flushBuffer in those frames (ms) |
|---|---:|---:|---:|---:|---:|
| C, ordinary swap | 500.3 | 154.8 | 9.49 | 8 | — / 13.98 |
| C, finish first | 396.3 | 143.9 | 8.74 | 8 | 4.92 / 2.48 |
| Rust, ordinary swap | 444.7 | 135.4 | 17.58 | 15 | — / 14.68 |
| Rust, finish first | 365.1 | 131.8 | 15.79 | 11 | 0.80 / 13.89 |

On Rust, the median slow-frame swap still took 13.89 ms after the GPU completed all earlier GL commands. This localizes that delay to presentation, including driver queue admission, drawable availability and compositor scheduling. The experiment cannot allocate the residual among those three. An unconditional finish also reduced throughput in both engines. Raw logs are in `target/present/{window,finish}-{C,Rust}-*.log`.

### Isolated pixel-format and view trials

Ten uncapped launches per binary, rotating launch order, fresh home directory, same display and demo. “Higher FPS” counts paired repetitions versus the original binary. These test binaries were built in disposable source copies.

| Variant | FPS | 1% low FPS | Worst ms | Higher FPS / 10 |
|---|---:|---:|---:|---:|
| Original | 458.2 | 139.6 | 15.60 | — |
| wantsLayer = false | 458.6 | 144.4 | 15.12 | 4 |
| AllowOfflineRenderers | 461.1 | 138.8 | 15.88 | 6 |
| Both changes | 461.1 | 140.9 | 15.75 | 7 |
| Fat LTO + one codegen unit | 461.3 | 141.8 | 15.53 | 7 |

The layer change raised 1% low in eight pairs, while the worst frame improved in six and FPS improved in four. The offline-renderer flag produced a 0.6% median FPS increase alongside a worse median maximum. Neither isolated window change resolved the stall. Shipping pixel-format and view settings retain their original values. Clean release builds for the comparison took 45.45 s (workspace profile) and 50.75 s (fat LTO + one codegen unit), one build each during diagnostic activity.

A source-level difference outside these runs is front-buffer debugging. C skips the final swap for r_drawBuffer GL_FRONT. Rust calls window.swap_buffers at the end of RB_SwapBuffers. All reported comparisons use GL_BACK.

### Paired Time Profiler captures

Each engine ran the same 1,260-tick four timedemo with retail cgame.qvm, windowed 1280×960 and vsync off. The table ranks differences in sampled main-thread **self** CPU time. The interval starts at the first sample in world/view rendering and ends at the last (2.463 s C, 2.707 s Rust). Each column divides captured CPU time by 1,260. A zero is zero observed leaf samples. Inlining can move samples to a caller. The unresolved program-counter row pools unsymbolicated leaves. Waiting off CPU is outside this table. Raw traces and exported XML are in `target/present/{C,Rust}.{trace,xml}`.

| Main-thread leaf | C µs/frame | Rust µs/frame | Rust − C |
|---|---:|---:|---:|
| `VM interpreter` | 384.9 | 491.3 | +106.3 |
| `S_PaintChannels` | 22.2 | 0.0 | -22.2 |
| `<q3_renderer::TrRenderer>::rb_surface` | 0.0 | 12.7 | +12.7 |
| `iokit_user_client_trap` | 101.6 | 113.5 | +11.9 |
| `RB_StageIteratorGeneric` | 17.5 | 6.3 | -11.1 |
| `CM_TracePointThroughPatchCollide` | 9.5 | 0.0 | -9.5 |
| `_xzm_free` | 0.0 | 9.5 | +9.5 |
| `RB_SurfaceMesh` | 9.5 | 0.0 | -9.5 |
| `q3_renderer::tr_surface::lerp_mesh_vertexes` | 0.0 | 8.7 | +8.7 |
| `__CFRunLoopDoTimer` | 0.0 | 7.9 | +7.9 |
| `ProjectDlightTexture` | 4.8 | 11.9 | +7.1 |
| `Unresolved program counter` | 32.5 | 39.7 | +7.1 |
| `q3_sound::mix::paint_channel` | 0.0 | 6.3 | +6.3 |
| `_platform_memset` | 1.6 | 7.9 | +6.3 |
| `<q3_renderer::TrRenderer>::compute_colors` | 0.0 | 6.3 | +6.3 |
| `qsortFast` | 15.1 | 8.7 | -6.3 |
| `<q3_renderer::TrRenderer>::compute_tex_coords` | 0.0 | 5.6 | +5.6 |
| `CL_CgameSystemCalls` | 5.6 | 0.0 | -5.6 |
| `BoxOnPlaneSide` | 5.6 | 0.0 | -5.6 |
| `CM_TraceThroughBrush` | 5.6 | 0.0 | -5.6 |

The largest matched difference was the retail bytecode interpreter, about 106 µs per frame. This sample measures the interpreter as a whole. It does not isolate a particular opcode or bounds check.

### Window, fullscreen and swap interval

| Mode on four | C FPS / worst ms | Rust FPS / worst ms |
|---|---:|---:|
| Window, interval 0 | 500.27 / 9.49 | 444.72 / 17.58 |
| Window, interval 1 | 119.97 / 13.02 | 119.83 / 21.57 |
| Desktop fullscreen, interval 0 | 276.47 / 19.70 | 261.07 / 36.73 |
| Desktop fullscreen, interval 1 | 114.30 / 232.20 | 119.87 / 18.36 |

Instrumented runs. Windowed interval 0 and corrected Rust windowed interval 1 are ten-run medians. Each other entry is one diagnostic launch, including the 232 ms C maximum. The fullscreen drawable is larger. Before the trait forwarding fix, requesting interval 1 in the Rust window yielded interval 0 at the driver and 299.76 FPS in the single diagnostic launch. Afterward the driver reports 1. SDL achieves comparable average refresh pacing with an effective driver interval of 0. Reporting the interval and achieved rate separately avoids equating the different pacing mechanisms.

Workspace checks passed 479 tests, including the new renderer-to-platform interval regression. Clippy had the same 160 warning locations and messages as the previous workspace/all-targets run. All nine retail_game_parity scenarios retained their expected outcomes. All 15 Rust screenshots matched their previous TGA files byte for byte. Against the adjusted C reference, q3ctf2 frame 160 retained one differing pixel and the other 14 frames matched. All 1,132 JPEG images, 2,179,642 stereo pairs and patch-collision results on all 36 maps matched their controls.

Other renderer leaves in the same captures (C / Rust µs per demo frame) included R_AddWorldSurfaces 4.8 / 5.6, R_RecursiveWorldNode 15.9 / 10.3, qsortFast 15.1 / 8.7 and RB_EndSurface 1.6 / 0.8. No sample landed directly in R_SortDrawSurfs in either engine. Symbol-level self time excludes its sorting callees.

### Window regression checks

The live window used Retina scale 2. A scripted vid_restart to fullscreen and back produced screenshots at 1280×960 → 3024×1898 → 1280×960, with the shader gamma pass initialized each time. AppKit minimization muted audio and made the mouse inactive. On restore the game reacquired input. Wheel and click events reached game bindings with grabbing enabled. Disabling in_mouse suppressed the scripted click until re-enabled. Cmd+Q, the Quit menu item and the window close button each reached CL_Shutdown and RE_Shutdown. These checks use delivered AppKit events, not physical input devices.

### Fat LTO across the six display/demo combinations

Both binaries were built from the same corrected source. Ten repetitions alternated their order within each pair. The cells show median FPS / 1% low FPS / worst frame ms. Raw trials are in `target/present/matrix/{interval,lto}`.

| Demo and size | Release | Fat LTO, CGU 1 | Δ FPS |
|---|---:|---:|---:|
| four-1280x960 | 458.7 / 128.0 / 15.39 | 463.7 / 127.0 / 15.67 | +1.08% |
| four-3024x1964 | 327.4 / 90.7 / 18.08 | 327.2 / 98.8 / 17.12 | -0.05% |
| q3ctf2-1280x960 | 446.0 / 93.7 / 16.24 | 452.7 / 95.8 / 15.77 | +1.52% |
| q3ctf2-3024x1964 | 317.1 / 63.8 / 19.02 | 320.6 / 68.8 / 18.18 | +1.09% |
| q3dm6-1280x960 | 593.8 / 94.0 / 15.60 | 596.5 / 96.5 / 15.99 | +0.45% |
| q3dm6-3024x1964 | 450.7 / 78.6 / 17.04 | 458.8 / 74.9 / 18.50 | +1.79% |


The FPS change ranged from −0.05% to +1.79%. At four 1280×960 the 1% low decreased and the worst frame increased. The worst frame also increased at both q3dm6 resolutions. The release profile retains its original settings.

### AppKit event dispatch

In one 1,259-interval windowed capture SDL called nextEventMatchingMask 7,435 times (5.91/frame), with no dequeued events. Median / p99 / maximum time per frame in that method was 19.5 / 39.3 / 57.8 µs. Rust recorded 11 returned calls and 11 dequeued events. The base and concrete content-view drawRect hooks both recorded zero calls during the active intervals on each engine. setNeedsDisplay(true) was observed four times on Rust, zero on C. Neither recorded displayIfNeeded there.

Winit's AppKit queue calls used future deadlines in the default run-loop mode. Measuring elapsed time around such a call overcounts input processing: a second probe recorded one call entering on swap 42 and returning on swap 1,295, with 1,253 swaps executed inside that call. Winit's poll-mode run-loop observer continues advancing frames during the call. These results rule out a compulsory blocking input wait or a repeated drawRect for each frame in this capture; an occasional AppKit scheduling delay remains possible.

A separate diagnostic read the back buffer immediately after the gamma pass at swap 121 on four. Mean RGB intensity on the 0–255 scale was 49.31 with gamma 1 and overbright 0, 54.61 with gamma 1 and overbright 1, and 94.34 with gamma 1.4 and overbright 1. These diagnostic readbacks were excluded from the timing series.

### Final uninstrumented engine series

Cells show FPS / 1% low FPS / worst frame in ms. Each figure is the median of ten separate runs with retail cgame.qvm and interval 0. Worst frame is the median of per-run maxima.

| Demo and size | Rust, before | Rust, after | C, current series | FPS difference vs C |
|---|---:|---:|---:|---:|
| four-1280x960 | 459.2 / 136.3 / 15.97 | 451.9 / 108.4 / 22.04 | 487.7 / 155.5 / 8.83 | -7.3% |
| four-3024x1964 | 322.3 / 111.3 / 18.92 | 318.3 / 86.3 / 22.14 | 280.4 / 131.8 / 11.95 | +13.5% |
| q3ctf2-1280x960 | 446.7 / 98.1 / 16.59 | 447.4 / 92.4 / 15.77 | 488.3 / 123.4 / 11.74 | -8.4% |
| q3ctf2-3024x1964 | 307.7 / 81.6 / 19.70 | 317.7 / 69.5 / 18.74 | 271.1 / 107.7 / 12.28 | +17.2% |
| q3dm6-1280x960 | 586.1 / 89.2 / 16.77 | 594.0 / 94.2 / 16.10 | 614.1 / 129.5 / 16.47 | -3.3% |
| q3dm6-3024x1964 | 368.9 / 78.0 / 19.68 | 449.2 / 66.6 / 17.86 | 333.6 / 112.2 / 15.92 | +34.6% |

On `four` in a 1280×960 window the FPS difference from C was -7.3% and the Rust worst frame was 22.04 ms. The target bounds are −5% and 11 ms.

A follow-up at swap 120 confirmed that both Retina windows had a 1512×982-point view, 3024×1964 backing and viewport, and visible occlusion state 0x2002. The throughput ordering on Retina reversed relative to the historical series. The measurements confirm the dimensions and submission mode, but do not establish why the C baseline changed between dates. With interval zero the only shipping code change forwards the same zero already applied at context creation. The cross-date FPS differences cannot be attributed to that fix.

## Shipped client modules on Apple Silicon

On the Apple M2 Pro the shipped Rust client showed a higher mean FPS in **9 of 9** scenarios. On `four` in a 1280×960 window the shipped clients gave **658.0 FPS for Rust and 483.0 for C**. The same Rust client with the retail QVM gave 452.4 FPS. Across the whole set, replacing the QVM with the built-in modules inside Rust changed FPS by +15.6%…+59.8%. The median Rust worst frame was lower than C in 1 of 9 scenarios. Module selection was confirmed from their load logs. [Three client variants, all resolutions and methodology](COMPARISON.md#shipped-baseq3-client).

## Frame pacing on the built-in ProMotion display

Apple M2 Pro, four.dm_68, windowed, interval 0. Ten independent processes per cell, interleaved by variant, 1,260 ticks per replay. The table shows median FPS / 1% low FPS / worst frame in ms. The latter is the median of ten individual run maxima. The C executable interpreted retail cgame.qvm; Rust used its shipped native cgame and UI. Physical drawable sizes are shown. Each comparison between Rust variants uses the same measurement binary. The fixed 60 Hz series ran separately and the previous display configuration was restored.

| Variant | 1280×960 | 3024×1964 |
|---|---:|---:|
| C, ordinary | 496.8 / 130.6 / 9.74 | 366.0 / 97.0 / 17.18 |
| Rust, ordinary | 640.3 / 158.5 / 16.70 | 490.2 / 113.3 / 18.10 |
| Rust, zero-timeout pump | 119.9 / 85.5 / 16.68 | 119.6 / 74.3 / 18.34 |
| Rust, CGLFlushDrawable | 649.4 / 158.2 / 15.86 | 491.0 / 110.8 / 18.47 |
| C, identity gamma | 782.4 / 209.1 / 8.15 | 750.1 / 167.5 / 14.00 |
| Rust, identity gamma | 713.6 / 171.3 / 16.13 | 684.8 / 146.6 / 16.06 |
| C, fixed 60 Hz | 496.7 / 114.8 / 9.45 | 353.7 / 82.7 / 22.52 |
| Rust, fixed 60 Hz | 647.1 / 113.2 / 16.21 | 461.5 / 95.3 / 18.36 |

The legacy macosx_glimp.m calls NSOpenGLContext.flushBuffer and sets a display gamma table. The tested C binary uses code/sdl/sdl_glimp.c: GLW_ApplyGamma copies the back buffer to a texture with glCopyTexSubImage2D and draws a fullscreen quad before SDL_GL_SwapWindow. Rust's GammaPass uses the same copy-and-draw technique. An FBO blit or a CPU readback is not part of this pass. The identity-gamma controls use r_gamma 1 and r_overBrightBits 0, so they also change the image.

For the event-loop experiment, a measurement-only copy of winit exposed its existing window target by reference for GLimp_Init and vid_restart. Each engine frame ran in an autorelease pool after pump_app_events(Some(Duration::ZERO)) returned. No active-loop pointer escaped a callback. For the direct-swap experiment the same live NSOpenGLContext supplied its CGLContextObj. The variants are in the disposable measurement tree; the engine retains its original loop, gamma and swap code.

![Frame intervals for both engines and the four controlled changes](benchmarks/frame-cadence.png)

The plotted counts pool 12,590 intervals per engine/variant and resolution. Bin width is 0.5 ms. The dotted lines mark 8.33, 16.67 and 25 ms. The numeric histogram is in [frame-cadence.csv](benchmarks/frame-cadence.csv). Below, a “slow” interval exceeds 12 ms; “near 8.33n” counts intervals within ±0.5 ms of an integer multiple of 8.333 ms. Intervals are numbered 1 to 1,259 between adjacent timedemo ticks.

| Variant | Size | Slow intervals | Near 8.33n | Run maxima in first 60 intervals | Median onset of run maximum, ms from first tick |
|---|---:|---:|---:|---:|---:|
| C, ordinary | 1280 | 2 | 1 | 0/10 | 1651.2 |
| C, ordinary | 3024 | 30 | 5 | 0/10 | 940.1 |
| Rust, ordinary | 1280 | 12 | 6 | 8/10 | 76.0 |
| Rust, ordinary | 3024 | 26 | 8 | 7/10 | 88.4 |
| Rust, zero-timeout pump | 1280 | 17 | 6 | 9/10 | 166.3 |
| Rust, zero-timeout pump | 3024 | 68 | 25 | 4/10 | 570.6 |
| Rust, CGLFlushDrawable | 1280 | 10 | 4 | 10/10 | 76.4 |
| Rust, CGLFlushDrawable | 3024 | 27 | 3 | 6/10 | 109.4 |
| C, identity gamma | 1280 | 0 | 0 | 3/10 | 533.6 |
| C, identity gamma | 3024 | 11 | 1 | 0/10 | 1393.9 |
| Rust, identity gamma | 1280 | 10 | 3 | 10/10 | 72.8 |
| Rust, identity gamma | 3024 | 18 | 2 | 7/10 | 79.1 |
| C, fixed 60 Hz | 1280 | 1 | 0 | 0/10 | 1672.6 |
| C, fixed 60 Hz | 3024 | 46 | 4 | 0/10 | 1388.6 |
| Rust, fixed 60 Hz | 1280 | 11 | 4 | 10/10 | 67.9 |
| Rust, fixed 60 Hz | 3024 | 41 | 6 | 4/10 | 576.1 |

**Loop and swap.** Returning from the nonblocking pump before drawing cost most of the available FPS. On ProMotion its distribution developed a large 8.33 ms peak. A zero pump timeout limits time spent waiting for input; it does not guarantee that the Cocoa iteration runs without presentation scheduling. Direct CGL improved the small-window median maximum by 0.84 ms, and regressed it by 0.37 ms on Retina. It retained a slow interval in every small-window replay. Neither swap variant provides a reproducible fix across resolutions.

**Gamma.** Bypassing the identity gamma pass raised throughput substantially; the Rust small-window median maximum moved from 16.70 to 16.13 ms. On Retina it moved from 18.10 to 16.06 ms. The control image has different overbright, so these numbers measure the cost under that control configuration. Disabling the pass would lose required behavior.

**Game sequence and display period.** At 1280×960 every Rust replay first crossed 12 ms between intervals 31 and 47. The median onset was 71.9 ms after the first timedemo tick. Eight of ten run maxima fell within the first 60 intervals, versus none of ten for C. There were only two inter-stall gaps in all ten Rust runs (256 and 1,076 ms). That is insufficient evidence of periodically recurring stalls. The first stall moves across tick indices while the demo input is fixed. No single snapshot or mandatory sound event explains the distribution. Frame timings alone cannot exclude a contribution from resource work on individual frames.

**ProMotion.** NSScreen reported a supported refresh interval from 8.333 to 41.667 ms (24–120 Hz) in mode 54. At fixed 60 Hz (mode 55) it reported 16.667 ms for both limits; both modes kept the same resolution. On Rust the median maximum in the small window went from 16.70 to 16.21 ms; on Retina from 18.10 to 18.36 ms. The wait did not double when the nominal period doubled. Of the 12 small-window Rust intervals above 12 ms on ProMotion, five were within 0.5 ms of 16.67 ms (or a multiple of it). The panel offered ProMotion, 60, 59.94, 50, 48 and 47.95 Hz at this geometry. There was no independently selectable **fixed** 120 Hz configuration. No physical scanout timestamps were collected, so matching a duration cannot establish the phase of a vertical blank.

**Live context checks.** CGLGetCurrentContext matched the context being flushed. Rust retained its requested CGL swap interval at 1280×960, after switching to 1600×1200, in 3024×1898 desktop fullscreen and after returning to 1280×960 through vid_restart. This held for requests 0 and 1. SDL's C context reported CGL interval 0 for both requests, consistent with its separate pacing mechanism. In the direct-CGL diagnostic the interposed CGLFlushDrawable returned kCGLNoError on the current context. four ran at 652.8 FPS with interval 0 and 119.8 FPS with interval 1.

A separate per-swap diagnostic on ProMotion recorded Rust interval 43 at 1280×960: 13.379 ms between ticks, 12.813 ms inside flushBuffer, and 0.098 ms in the cgame call. On Retina interval 24 took 16.142 ms, including 15.517 ms in flushBuffer and 0.054 ms in cgame. At most 0.57 and 0.63 ms respectively remained for **all** synchronous work outside the swap, including snapshot and audio processing. This bound applies to these intervals; it cannot rule out work queued earlier. The C diagnostic maxima were 9.301 and 8.099 ms, including 8.104 and 6.597 ms in its swaps.

**Regression checks.** The workspace passed 479 tests; all nine retail_game_parity cases passed. Clippy had the same 160 warning messages and source locations as the preceding run. All 15 screenshot files matched their previous Rust outputs. Against the adjusted C reference, 14 were pixel-exact and q3ctf2 interval 160 retained its one-pixel difference. All 1,132 JPEGs, 2,179,642 stereo pairs and patch collisions for 36 maps matched. AppKit tests exercised Cyrillic keyboard input, click/wheel bindings, mouse grab toggling, minimization, restoring focus, Cmd+Q and window closing. The resize/restart test returned to 1280×960 after fullscreen, with shader gamma reinitialized each time. A separate OS-level Cmd+Tab test posted the key chord with Quartz, confirmed the frontmost process changed, then posted it again and confirmed the game regained focus.

**Where the presenting thread was sampled.** Instruments Time Profiler was configured to record waiting threads. A Points of Interest interval wrapped each call to the original flushBuffer. Its frame ID and the monotonic timestamps in the diagnostic log associate each sample with a particular active swap, separate from loading and shutdown. Attaching Instruments to an ordinarily launched Rust process reproduced the early stall at 1280×960: interval 48 took 14.67 ms, with 14.12 ms inside the marked swap. On Retina, interval 697 took 20.29 ms, including 19.23 ms inside the swap. One main-thread sample landed inside each of these two swaps. Both reached the same SkyLight window-order query, with the following stack (caller to leaf; the small-window trace also resolves mach_msg2_internal immediately above the trap):

```text
PlatformWindow::swap_buffers
  -[NSOpenGLContext flushBuffer]
    CGLFlushDrawable
      glSwap_Exec
        gldPresentFramebufferData
          SLSFlushSurfaceWithOptionsAndIndex
            _CGSWindowIsOrderedIn
              mach_msg → mach_msg_overwrite → mach_msg2_trap
```

In another windowed Rust swap the driver took a second sampled path: gldPresentFramebufferData → GLDContextRec::flushContext(bool) → _dispatch_semaphore_wait_slow → semaphore_wait_trap. The C trace also reached this semaphore via Cocoa_GL_SwapWindow. The direct CGL experiment bypassed the Objective-C wrapper while retaining the driver path. A single stack sample identifies the call in progress, not the duration of a particular nested call. Client-side sampling does not identify the owner of the reply or semaphore, the compositor's scheduling decision, or the physical scanout phase. Raw trace bundles, signpost and sample XML, frame logs and disposable source variants are under `target/cadence/`.

## GammaPass on the M2 Pro

The control is the compatibility-profile renderer on the Apple M2 Pro, using native baseq3 modules, `four.dm_68`, 1,260 active ticks and swap interval zero. Each cell gives median FPS / 1% low FPS / median worst frame (ms) across ten fresh processes. The low is the reciprocal of the mean of the slowest 13 intervals in each run. Trials alternate variants on AC power. The identity control also changes texture lighting through the overbright setting.

| Implementation | 1280×960 | 3024×1964 |
|---|---:|---:|
| Original RGB copy, quad | 673.3 / 162.6 / 14.88 | 494.5 / 119.6 / 16.27 |
| Scene FBO (rejected on pixel parity) | 702.5 / 187.2 / 13.97 | 670.7 / 137.8 / 15.78 |
| Drawable blend, original state guard and quad | 700.8 / 184.5 / 14.38 | 673.4 / 137.2 / 17.33 |
| Drawable blend, selective state, quad | 710.7 / 181.5 / 14.46 | 669.7 / 133.6 / 17.11 |
| Drawable blend, compiled triangle | 701.5 / 182.0 / 14.20 | 672.8 / 144.9 / 14.65 |
| Identity ramp, no pass | 709.5 / 192.1 / 14.25 | 675.8 / 139.3 / 15.33 |
| Final drawable blend, separate white shader | 797.6 / 192.1 / 14.37 | 733.5 / 143.9 / 15.94 |
| Final paired identity control | 801.5 / 192.2 / 14.48 | 731.8 / 141.9 / 15.19 |
| Custom gamma 1.3, RGB8 copy | 668.8 / 165.3 / 14.68 | 492.2 / 115.8 / 16.30 |
| Custom gamma 1.3, RGBA8 copy | 668.8 / 161.9 / 15.00 | 492.9 / 118.3 / 17.24 |

**Pixel parity.** The NSOpenGL presentation probe reads the RGBA back buffer immediately before swap. It compares all four channels at frames 40, 160, 320, 640, 960 and 1200. This sees changes downstream of the ordinary screenshot command. The five configurations use gamma/overbright/intensity of 1/0/1, 1/1/1, 1.3/0/1, 1.3/1/1 and 1.3/1/1.5. To compare two saved macOS binaries produced by the instrumentation in `benchmarks/build.py`, run

```sh
/usr/bin/python3 benchmarks/gamma_parity.py --before target/gamma/base \
    --after target/gamma/production --base ../Quake-III-Arena/build \
    --out target/gamma/production-pixels
```

**Scene framebuffer.** Drawing the scene into a texture-backed RGBA8 framebuffer and sampling it during presentation changed the hashes at all six checkpoints for all four nonidentity configurations. At frame 40 with default overbright, 113 of 1,228,800 pixels changed, comprising 58 red, 40 green and 50 blue values. The maximum absolute channel difference was 12. Both D32F/S8 and D24/S8 produced the same differing bytes on that frame. BGRA/REV allocation and an sRGB attachment with texture decode disabled also reproduced the original FBO hash. The specific driver rasterization difference remains unresolved. The identity configuration rendered directly to the drawable and matched at all six checkpoints.

**Drawable blend.** For a ramp whose three channels all satisfy `min(255, 2 * input)` for all 256 entries, a white fragment with separate RGB blend factors `DST_COLOR, ONE` and alpha factors `ONE, ZERO` performs the exact lookup in the existing back buffer. The optimization requires eight bits in each color channel. Front-buffer debug rendering keeps the explicit back-buffer source. For the identity ramp the renderer skips presentation work. The GLSL vertex shader consumes clip-space positions, so no matrix stacks or client-array state need to change. A compiled fullscreen triangle uses one display-list call per presentation. The texture and pixel-transfer attribute groups are saved only when sampling the lookup texture.

The production blend uses a dedicated sampler-free program. A uniform branch inside the LUT shader had preserved pixels but triggered an Apple driver warning for an unbound sampler. In the complete paired shipped series the dedicated program delivered 790.3 / 185.8 / 14.37 at 1280×960 and 708.8 / 145.0 / 15.02 on Retina (FPS / 1% low / worst ms). These ten-trial cells use the final shipped harness.

The alternate color-only blit also preserved all 30 presentation captures. With gamma 1.3, the ten-trial RGB copy and RGBA copy results above overlap. A second paired trial of an RGBA copy and drawable-to-FBO blit produced the following results.

| Custom gamma | 1280×960 | 3024×1964 |
|---|---:|---:|
| RGBA8 copy | 667.9 / 164.7 / 14.40 | 487.8 / 111.4 / 18.82 |
| Color framebuffer blit | 668.8 / 162.1 / 14.98 | 493.6 / 117.3 / 17.04 |

**Readback and compatibility.** Ordinary screenshots are queued before presentation and retain the renderer’s existing software gamma correction. The same applies to the screenshot sequence produced by `cl_avidemo`. Three scripted runs switched gamma 1 → 1.3 → 1 and compared all 24 output files with the old binary, including levelshots, named screenshots and the four captured video frames per run. This engine has no separate `r_aviMotionJpeg` encoder. The presentation probe independently checked the displayed RGBA pixels on all 30 cases.

The workspace passed 479 tests. All nine `retail_game_parity` scenarios ran. All 15 demo screenshots matched the former Rust output byte-for-byte, including the existing single different pixel against adjusted C at q3ctf2 frame 160. The JPEG comparison matched all 1,132 inputs, the mixer matched 2,179,642 stereo pairs and patch collisions matched on 36 maps. Clippy had the same warning messages and files as the previous workspace build.

AppKit checks exercised Cyrillic input, mouse click and wheel bindings, mouse capture and release, Cmd+Q, Cmd+Tab, minimization, focus and sound mute. The restart test returned from fullscreen to the original 1280×960 window with gamma enabled. Both a runtime gamma change and context recreation were exercised. The swap-interval test read interval 1 from the current context and measured 119.8 FPS on the 120 Hz display.

In the final two-arm control the standard pass and identity differed by 0.2% in median Retina FPS (733.5 and 731.8). Separate samples before and after the pass found the same GL state in six frames per path, including texture bindings and units, the shader program, blend factors, polygon mode, viewport, masks, read buffer and client-array enables.

**Retina GPU profile.** Metal System Trace recorded all 1,260 ticks of `four` at each gamma setting. The process submitted 2,628 Metal encoders at default gamma and 5,182 at gamma 1.3, counting startup. The OpenGL driver labeled them all `metal.gl`. Instruments uses its own frame numbering, with multiple submissions per timedemo frame. [Default trace](target/gamma/split-default.trace) · [Custom gamma trace](target/gamma/split-custom.trace).

Two separate diagnostic runs sampled every eighth presentation after warmup, yielding 156 samples per path. Median CPU wall time inside `glCopyTexSubImage2D` on the custom path was 65.3 µs. Submitting the triangle took 12.4 µs for the custom lookup and 2.5 µs for the drawable blend. GPU elapsed queries around the triangle gave 0.380 and 0.349 ms respectively. The driver returned zero for every isolated GPU copy query, so the GPU copy duration remains unmeasured. The additional encoders, full-resolution color copy and lookup draw explain why the nonlinear path retains a resolution-dependent cost. CPU call time, GPU intervals and total frame time overlap. [Diagnostic logs](target/gamma).

## C, Rust GL and wgpu

Apple M2 Pro, `timedemo 1` of `demo four` (q3dm6, 1,260 frames),
windowed, 1600×1200 pixels (C: `r_mode 4`; Rust: `r_mode 4`, an 800×600
point window on Retina), `com_maxfps 0`, `r_swapInterval 0`, each run
from a clean profile. The retail picture throughout: the C engine as
built, Rust with `r_quality 0`. Seven rounds with the engines
alternated. At these rates the frame is limited by the CPU, and the runs
of every engine split between two clusters, the lower one 20–30% slower
(macOS scheduling and the GPU's clock under other load); the table gives
the median of the upper cluster (runs within 10% of the best) and how
many runs it holds.

| Engine | Modules | fps | ms a frame | vs C | Runs |
|---|---|---:|---:|---:|---:|
| C | retail QVM | 477 | 2.10 | — | 5/7 |
| Rust, GL renderer | retail QVM | 697 | 1.43 | +46% | 5/7 |
| Rust, GL renderer | built-in Rust | 709 | 1.41 | +49% | 5/7 |
| Rust, wgpu renderer | retail QVM | 774 | 1.29 | +62% | 4/7 |
| Rust, wgpu renderer | built-in Rust | 793 | 1.26 | +66% | 3/7 |

The wgpu renderer is 12% faster than the Rust GL one on the same
picture; the built-in modules add 2–3% over the QVM. With the default
`r_quality 2` (TAA, SSAO, bloom, sun and dlight shadows, rounder models)
wgpu runs `four` at 220 fps, and level 3 at 150. Per-effect costs are in
[GRAPHICS.md](GRAPHICS.md) ("Current costs").
