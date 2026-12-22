**English** · [Русский](BENCHMARKS.ru.md)

# Quake III Arena on Apple Silicon · C and Rust

The shipped Rust baseq3 client after the GammaPass change gave **790.3 FPS** on `four` in a 1280×960 window. The shipped C client gave **506.2 FPS**. The median worst frame was 14.37 and 7.14 ms respectively. [Comparison with the previous build across nine scenarios](COMPARISON.md#shipped-client-after-the-gammapass-change).

With the same retail cgame.qvm, the median FPS on `four` in a 1280×960 window was **487.7 for C and 451.9 for Rust**. The whole client is measured, including the interpreter and the driver. In the 32-bot scene the fixed qagame game-data pool limits the comparison. The matrix has 720 engine runs, of which 630 passed the measurement window. All recorded failures fall in the 32-bot set.

The time of the two server exports, Rust / C, with eight bots is **1.57–1.91×** for native modules and **1.27–1.30×** for two interpreters running the same QVM. For native cgame the range over the three demos is 1.00–1.04×. For the run up to the first map frame it is 0.92–0.94×. A value below one means Rust spent less time on that work. Among the micro workloads, Rust's best relative result is `S_PaintChannels_512` (0.39×) and its worst is `adaptive_Huffman_256` (1.36×).

## Comparing GammaPass builds

On Apple M2 Pro with the default overbright, replacing the copy with blending into the drawable raised `four` at 1280×960 from **668.7 to 790.3 FPS** (C 506.2) and at 3024×1964 from **494.3 to 708.8 FPS** (C 363.7). The series has 360 runs. In each of ten repeats, for three demos and three window sizes, the shipped C client, both builds of the shipped Rust client and the new Rust build with QVM were run. The test stand checks graphics settings, resolutions and the number of active frames. [Table for all nine scenarios](COMPARISON.md#shipped-client-after-the-gammapass-change).

To reproduce, set `Q3_SHIPPED_BASELINE` to the path of the saved executable of the old build with the instrumentation from `benchmarks/build.py`, then run `bash benchmarks/run.sh shipped`. The logs and JSON of the original build are in `before/`; the SHA-256 of the executable is recorded there too. `shipped_report.py` produces both tables. [Results of this series](target/bench/runs/gamma-final-m2pro/shipped.md).

The original and the final builds were run on mains power. In the process snapshot at the start, the VS Code C/C++ indexer used about 90% of one core, and in the middle of the series about 85%. This limits the comparison of absolute FPS between sessions. [Process snapshot](target/bench/runs/gamma-final-m2pro/processes-at-start.txt).

## Reproduction

From the project root, run `bash benchmarks/run.sh` on a Mac with an active 2× Retina display, connected to power and with no background builds. You need Cargo, Apple clang, the CMake objects of the neighbouring release build, system Python 3 and Rscript for the plots. The first Criterion build needs the Cargo dependencies from the cache or access to the registry. `Q3_C_BUILD` points to the CMake build directory with baseq3/pak*.pk3. The code tree is expected next to that directory. The base Rust commit of the series shown here is `6e4a75c`. The modified working files at build time are listed in provenance.txt. The test stand uses temporary profiles and does not copy PK3 files into the artifacts. Raw logs, JSON of the individual runs and CSV aggregates are in the [directory of this series](target/bench/runs/presentation-m2pro). To resume on the same sources and hardware, set `Q3_BENCH_RUN` to the absolute path of this series. By default a new directory is created.

Apple M2 Pro, Mac14,9, macOS 26.6.2, arm64. rustc 1.100.0 (0ef1bc386 2026-11-09). Apple clang version 21.0.0 (clang-2100.3.34.2). C build 2838dba, release with -O3 optimization, Rust workspace release. The script checks AC power before the run. Workloads run sequentially, and the C and Rust launch order is reversed in every second repeat. Temperature and frequency control is left to macOS. The file cache stays warm.

The numbers in the cells are the median and [minimum–maximum] over independent processes. `n` is completed and attempted runs. The script stores errors separately and excludes them from the statistics. Peak RSS is taken from `/usr/bin/time -l` as the maximum resident set size, with bytes converted to MiB.

Before the run, mains power and process load were checked. Two consecutive snapshots and the pmset data are recorded in preflight.txt. The series was run separately from profiling and from the parity checks. The analysis of frame presentation and the glFinish experiment are in [PERFORMANCE.md](PERFORMANCE.md).
In the tenth repeat the q3ctf1 server block was repeated separately because of a one-second compilation of a diagnostic tool. The primary logs are kept in target/present/initial-q3ctf1-server. The client measurements did not overlap with this compilation.

## Shipped baseq3 client

The command `bash benchmarks/run.sh shipped` runs a separate series on Apple Silicon. For each demo and resolution it compares shipped C, shipped Rust and Rust with `vm_cgame 2` and `vm_ui 2` forced. For the two shipped clients the test stand leaves `vm_*` without overrides. Every start gets an empty fs_homepath. The test stand checks the load log of both modules, the resolution, the geometry submission method and the full frame count. The modes alternate inside each of the ten repeats. Time is measured between the active timedemo frames, including the renderer and output to the window. Graphics settings and the fixed time step are set by the test stand. The term "shipped" refers to the choice of game modules. No local server is started for a demo.

In the run directory, `shipped.csv` holds the medians, minimum and maximum of FPS, 1% low, 0.1% low, worst frame and peak RSS. `shipped.md` holds the summary table. [Results of the shipped clients](COMPARISON.md#shipped-baseq3-client).

## Client with retail cgame.qvm

Three demos, 50 ms of game time per frame, `timedemo 1`, `r_picmip 1`, `r_gamma 1`, `r_swapInterval 0`, stereo 22.05 kHz, UI and cgame in mode 2. Resolutions are drawable pixels, checked in the logs of **both** processes. The last part of a scenario name is the value of `r_primitives`. On this build and display, 0 (auto-select) and 2 (forced) both give a single glDrawElements. Native Retina is 3024×1964. All cases were measured in a window. With synchronization off, SDL in C reports 60 Hz and the Rust window backend reports 120 Hz. C uses SDL audio with a ring of 32,768 samples, Rust uses CoreAudio with a ring of 16,384.

In both copies the monotonic time stamp is tied to the timeDemoFrames increment. FPS is the reciprocal of the mean interval. For 1% and 0.1% low, the reciprocal of the mean over the slowest intervals is taken, with their count rounded up. On a short demo, 0.1% may correspond to a single frame. Both engines matched in the number of active-frame stamps: 1,260 on four and 357 each on q3dm6 and q3ctf2. RSS peaks include loading. Differences in individual outliers are sensitive to the scheduler, the driver and window activity.

| Demo · pixels · mode | Engine | n | FPS | 1% low | 0.1% low | Worst, ms | RSS, MiB |
|---|---|---|---|---|---|---|---|
| four-1280x960-0 | C | 10/10 | 487.7 [473.8–503.9] | 155.5 [128.2–203.4] | 125.4 [67.7–180.7] | 8.828 [5.834–18.831] | 170.3 [169.2–171.5] |
| four-1280x960-0 | Rust | 10/10 | 451.9 [440.7–466.4] | 108.4 [71.3–122.3] | 53.2 [19.7–75.1] | 22.041 [15.120–84.981] | 193.2 [192.3–194.8] |
| four-1280x960-2 | C | 10/10 | 494.7 [483.8–506.8] | 167.0 [130.1–196.9] | 122.0 [90.4–159.7] | 8.500 [6.317–12.343] | 170.4 [169.4–171.5] |
| four-1280x960-2 | Rust | 10/10 | 457.2 [451.5–464.1] | 117.6 [95.9–125.3] | 61.1 [35.5–74.7] | 17.341 [15.096–40.879] | 193.2 [192.3–195.8] |
| four-1920x1080-0 | C | 10/10 | 459.1 [446.8–478.3] | 154.0 [100.4–198.6] | 119.5 [51.6–169.0] | 9.235 [6.408–26.083] | 170.3 [169.8–171.2] |
| four-1920x1080-0 | Rust | 10/10 | 426.8 [421.2–439.6] | 110.3 [94.9–127.3] | 56.1 [36.5–74.7] | 20.191 [14.639–39.311] | 193.5 [192.0–195.7] |
| four-1920x1080-2 | C | 10/10 | 467.7 [434.7–481.7] | 143.9 [131.2–171.9] | 114.3 [77.3–152.4] | 9.198 [6.627–13.792] | 170.3 [166.3–170.6] |
| four-1920x1080-2 | Rust | 10/10 | 429.4 [422.2–436.6] | 114.0 [90.1–142.9] | 52.1 [33.9–89.5] | 22.150 [15.135–42.524] | 193.4 [192.5–194.9] |
| four-3024x1964-0 | C | 10/10 | 280.4 [245.7–291.3] | 131.8 [79.1–141.7] | 94.3 [28.6–123.3] | 11.951 [8.180–48.129] | 169.4 [155.1–170.7] |
| four-3024x1964-0 | Rust | 10/10 | 318.3 [311.9–349.4] | 86.3 [75.6–94.9] | 52.1 [39.0–62.0] | 22.139 [16.543–31.167] | 192.3 [192.0–193.7] |
| four-3024x1964-2 | C | 10/10 | 290.2 [245.7–306.7] | 140.6 [130.1–154.5] | 118.0 [98.1–132.2] | 8.750 [7.614–12.369] | 169.4 [156.1–171.6] |
| four-3024x1964-2 | Rust | 10/10 | 324.6 [309.9–334.6] | 84.8 [78.1–92.9] | 49.3 [40.1–61.2] | 22.730 [17.083–33.135] | 192.7 [188.9–193.7] |
| q3ctf2-1280x960-0 | C | 10/10 | 488.3 [460.1–502.1] | 123.4 [107.0–163.1] | 85.3 [80.1–93.8] | 11.738 [10.656–12.483] | 173.7 [173.4–174.6] |
| q3ctf2-1280x960-0 | Rust | 10/10 | 447.4 [438.8–453.9] | 92.4 [80.0–98.5] | 63.4 [54.7–67.3] | 15.775 [14.854–18.288] | 222.0 [221.5–223.9] |
| q3ctf2-1280x960-2 | C | 10/10 | 483.7 [398.7–513.4] | 123.7 [105.7–163.5] | 88.8 [79.3–91.2] | 11.256 [10.965–12.605] | 173.6 [173.5–174.6] |
| q3ctf2-1280x960-2 | Rust | 10/10 | 443.4 [430.1–453.7] | 92.1 [87.8–95.8] | 61.3 [58.3–64.9] | 16.313 [15.400–17.167] | 222.7 [221.8–226.0] |
| q3ctf2-1920x1080-0 | C | 10/10 | 451.3 [423.8–470.8] | 135.8 [108.3–159.3] | 86.8 [76.0–88.7] | 11.519 [11.268–13.154] | 173.7 [173.5–174.0] |
| q3ctf2-1920x1080-0 | Rust | 10/10 | 417.5 [410.4–426.4] | 87.5 [63.9–96.1] | 62.9 [42.6–66.2] | 15.889 [15.098–23.486] | 222.1 [220.9–222.6] |
| q3ctf2-1920x1080-2 | C | 10/10 | 449.6 [409.0–472.9] | 139.8 [121.3–155.0] | 87.9 [71.9–92.5] | 11.376 [10.810–13.902] | 173.7 [173.5–173.8] |
| q3ctf2-1920x1080-2 | Rust | 10/10 | 419.7 [404.1–429.5] | 88.1 [75.2–97.4] | 60.0 [57.3–64.6] | 16.678 [15.485–17.438] | 222.0 [221.3–223.7] |
| q3ctf2-3024x1964-0 | C | 10/10 | 271.1 [233.6–296.7] | 107.7 [87.9–119.0] | 81.4 [60.1–86.5] | 12.282 [11.560–16.650] | 173.4 [155.5–174.7] |
| q3ctf2-3024x1964-0 | Rust | 10/10 | 317.7 [310.0–333.0] | 69.5 [55.3–82.0] | 53.4 [36.7–62.8] | 18.737 [15.911–27.221] | 221.1 [220.6–222.3] |
| q3ctf2-3024x1964-2 | C | 10/10 | 251.9 [236.6–297.5] | 109.4 [98.3–122.8] | 78.9 [67.0–85.7] | 12.667 [11.662–14.928] | 173.8 [161.1–174.8] |
| q3ctf2-3024x1964-2 | Rust | 10/10 | 321.8 [314.5–331.0] | 64.7 [46.8–77.6] | 52.9 [24.8–62.3] | 19.013 [16.052–40.392] | 221.7 [220.1–223.2] |
| q3dm6-1280x960-0 | C | 10/10 | 614.1 [584.5–637.2] | 129.5 [113.8–139.1] | 60.7 [56.8–68.6] | 16.466 [14.578–17.605] | 162.1 [161.9–162.7] |
| q3dm6-1280x960-0 | Rust | 10/10 | 594.0 [575.5–609.9] | 94.2 [83.0–97.5] | 62.1 [55.9–64.7] | 16.098 [15.468–17.885] | 182.2 [180.9–186.0] |
| q3dm6-1280x960-2 | C | 10/10 | 609.9 [572.2–637.1] | 127.5 [106.8–140.8] | 60.6 [58.8–70.2] | 16.492 [14.251–17.011] | 162.2 [162.0–162.9] |
| q3dm6-1280x960-2 | Rust | 10/10 | 591.1 [576.1–606.6] | 94.3 [84.2–104.2] | 63.5 [51.2–66.0] | 15.763 [15.144–19.543] | 181.8 [180.7–183.2] |
| q3dm6-1920x1080-0 | C | 10/10 | 567.1 [534.4–607.2] | 124.3 [109.7–142.2] | 61.5 [60.2–66.8] | 16.256 [14.980–16.615] | 162.3 [161.9–162.7] |
| q3dm6-1920x1080-0 | Rust | 10/10 | 545.2 [520.9–564.3] | 87.1 [73.1–94.8] | 59.1 [44.7–62.2] | 16.930 [16.070–22.360] | 181.6 [180.7–184.0] |
| q3dm6-1920x1080-2 | C | 10/10 | 566.4 [539.1–623.0] | 124.1 [104.5–144.6] | 61.2 [50.0–66.8] | 16.350 [14.961–19.989] | 162.2 [161.9–162.4] |
| q3dm6-1920x1080-2 | Rust | 10/10 | 543.3 [506.3–563.8] | 88.6 [79.5–94.4] | 60.9 [53.9–66.8] | 16.434 [14.960–18.543] | 181.9 [179.7–182.9] |
| q3dm6-3024x1964-0 | C | 10/10 | 333.6 [303.6–351.2] | 112.2 [108.1–123.5] | 62.8 [60.8–66.2] | 15.924 [15.110–16.460] | 162.4 [150.1–162.9] |
| q3dm6-3024x1964-0 | Rust | 10/10 | 449.2 [437.6–472.1] | 66.6 [60.6–90.7] | 56.0 [44.3–61.8] | 17.857 [16.173–22.594] | 180.6 [179.8–183.4] |
| q3dm6-3024x1964-2 | C | 10/10 | 337.1 [293.6–343.0] | 108.5 [93.8–119.5] | 64.0 [61.8–67.0] | 15.636 [14.922–16.181] | 162.2 [142.0–162.7] |
| q3dm6-3024x1964-2 | Rust | 10/10 | 446.6 [414.2–460.4] | 72.4 [31.9–82.8] | 58.4 [13.4–62.8] | 17.145 [15.914–74.904] | 181.7 [180.6–184.8] |

![Mean FPS with the range over runs](benchmarks/render.png)

## Server, game module and interpreter

The first 200 calls of each export after `status`, with a server step and input game time of 50 ms, G_InitGame seed 1. Eight characters of one sequence are repeated up to the given number of bots. With 32 bots they join in groups of four, with four frames between groups. In CTF the team alternates. Two statuses let the bot count be checked at the start and at the end of the window. In the first repeat of the four q3dm17 variants with eight bots, only the first status is saved. For all these runs, the eight slots before the window and 200 measurements of each export were checked. "Sum" is obtained by adding the means of the two exports in each run. Each export includes the engine services and BotLib that it calls.

Mode 0 uses the built-in Rust module or the original native C module. The list of C files is taken from q3asm, and the QVM library of language functions is replaced with the standard native libc. For the Apple Silicon ABI, the build stand moves the pointers of native calls into intptr_t slots and calls vmMain with fixed arguments. This adapter is meant for the measured baseq3 modules. The original .app is not modified. Mode 2 on both sides interprets the retail qagame.qvm. C is built with NO_VM_COMPILED, so there is no JIT in the measurements. One entry scenario and the same seed do not guarantee the same bot trajectory across native libc, QVM and native Rust.

| Map · bots · VM | Engine | n | G_RunFrame, ms | BotAIStartFrame, ms | Sum, ms | RSS, MiB |
|---|---|---|---|---|---|---|
| q3ctf1-32-0 | C | 0/10 | — | — | — | — |
| q3ctf1-32-0 | Rust | 10/10 | 0.171 [0.168–0.174] | 3.442 [3.407–3.553] | 3.612 [3.576–3.725] | 45.6 [44.5–47.2] |
| q3ctf1-32-2 | C | 0/10 | — | — | — | — |
| q3ctf1-32-2 | Rust | 0/10 | — | — | — | — |
| q3ctf1-8-0 | C | 10/10 | 0.030 [0.028–0.031] | 0.164 [0.158–0.171] | 0.194 [0.186–0.203] | 24.6 [24.6–24.6] |
| q3ctf1-8-0 | Rust | 10/10 | 0.038 [0.038–0.044] | 0.274 [0.270–0.300] | 0.313 [0.307–0.343] | 34.1 [33.6–36.7] |
| q3ctf1-8-2 | C | 10/10 | 0.260 [0.256–0.298] | 1.038 [1.030–1.159] | 1.298 [1.287–1.457] | 27.1 [27.0–27.1] |
| q3ctf1-8-2 | Rust | 10/10 | 0.316 [0.312–0.339] | 1.372 [1.355–1.432] | 1.689 [1.667–1.763] | 33.7 [33.3–36.8] |
| q3dm17-32-0 | C | 0/10 | — | — | — | — |
| q3dm17-32-0 | Rust | 10/10 | 0.251 [0.242–0.261] | 0.682 [0.671–0.696] | 0.933 [0.913–0.955] | 41.6 [39.5–42.3] |
| q3dm17-32-2 | C | 0/10 | — | — | — | — |
| q3dm17-32-2 | Rust | 0/10 | — | — | — | — |
| q3dm17-8-0 | C | 10/10 | 0.036 [0.034–0.037] | 0.107 [0.099–0.112] | 0.143 [0.133–0.147] | 22.4 [22.4–22.4] |
| q3dm17-8-0 | Rust | 10/10 | 0.052 [0.047–0.078] | 0.172 [0.159–0.283] | 0.224 [0.206–0.361] | 30.2 [28.8–31.3] |
| q3dm17-8-2 | C | 10/10 | 0.281 [0.278–0.288] | 0.470 [0.468–0.484] | 0.752 [0.746–0.771] | 25.9 [25.0–25.9] |
| q3dm17-8-2 | Rust | 10/10 | 0.339 [0.329–0.344] | 0.616 [0.591–0.623] | 0.957 [0.921–0.966] | 29.9 [28.7–31.9] |
| q3dm6-32-0 | C | 0/10 | — | — | — | — |
| q3dm6-32-0 | Rust | 10/10 | 0.252 [0.245–0.254] | 1.131 [1.108–1.145] | 1.383 [1.353–1.399] | 48.7 [48.2–49.5] |
| q3dm6-32-2 | C | 0/10 | — | — | — | — |
| q3dm6-32-2 | Rust | 0/10 | — | — | — | — |
| q3dm6-8-0 | C | 10/10 | 0.033 [0.031–0.044] | 0.147 [0.141–0.180] | 0.180 [0.172–0.224] | 26.4 [26.4–26.4] |
| q3dm6-8-0 | Rust | 10/10 | 0.052 [0.047–0.054] | 0.293 [0.274–0.296] | 0.344 [0.321–0.350] | 38.0 [37.4–38.7] |
| q3dm6-8-2 | C | 10/10 | 0.283 [0.280–0.343] | 0.510 [0.506–0.640] | 0.791 [0.787–0.984] | 28.0 [28.0–28.0] |
| q3dm6-8-2 | Rust | 10/10 | 0.353 [0.349–0.362] | 0.673 [0.666–0.695] | 1.025 [1.016–1.058] | 40.4 [39.4–41.4] |

The repeatability check on q3dm17 is the score of the eight slots in the second status. The command sequence and the seed reproduce the result within each configuration. Between engines the game trajectory already differs, including with the same QVM. So the table measures the cost of the bot scenario, including the handling of differing game events.

| VM | Engine | Final statuses | Distinct score vectors | Score in the first available status at the end of the window |
|---|---|---|---|---|
| 0 | C | 10 | 1 | 0, 1, 0, 2, 2, 0, 0, 2 |
| 0 | Rust | 10 | 1 | 0, 1, 0, 1, 0, 0, 1, 1 |
| 2 | C | 10 | 1 | 2, 0, 1, 1, 1, 0, 1, 0 |
| 2 | Rust | 10 | 1 | 1, 1, 1, 1, 0, 0, 1, 1 |

The original G_Alloc allocates from a fixed 256 KiB. BotAISetupClient reserves the full state of each bot. When the pool runs out, the game stops the map, and the process sometimes exits even with code 0. So the test stand checks the statuses inside the game. All attempts with 32 bots on native C and on the retail QVM ended before the full measurement window. Native Rust keeps bot states in its own structures. Its successful 32-bot run shows the difference in memory management. In the 30 attempts of native C, the last request was 9,152 bytes. In the 60 attempts with QVM for the two engines, the last one was a request for 9,088 bytes. Memory peaks in an aborted match are excluded from the table.

Native C also exposed the EasyClientName bug in a longer preliminary batch. On q3dm17, after several hundred frames, macOS stopped C in the strcpy overlap check. The stack leads through BotChat_Death. This batch is excluded from the main series. [Analysis](SAFETY.md).

## Native cgame

CG_DRAW_ACTIVE_FRAME was measured through C and Rust on the same demo with vm_cgame 0. This is the time of the cgame call with its calls into the engine, including scene assembly. Swap and waiting for other window events are outside the call. Exports are counted for the active frames of the demo. The unit is ms per call.

| Demo | Engine | n | CG_DRAW_ACTIVE_FRAME, ms |
|---|---|---|---|
| four | C | 10/10 | 0.119 [0.116–0.122] |
| four | Rust | 10/10 | 0.120 [0.117–0.123] |
| q3ctf2 | C | 10/10 | 0.155 [0.145–0.167] |
| q3ctf2 | Rust | 10/10 | 0.161 [0.157–0.173] |
| q3dm6 | C | 10/10 | 0.094 [0.090–0.102] |
| q3dm6 | Rust | 10/10 | 0.094 [0.091–0.099] |

## Map loading

Each process starts with a fresh profile. The engine uses the retail QVM. The first time includes process start and building the first scene in the CA_ACTIVE state. The observer records receiving the stamp through the output channel. Waiting for the physical display scan-out is not part of this figure. Next come the first CM_LoadMap, the first RE_LoadWorldMap, the CG_INIT call, and the sum of the calls that register models, skins, shaders, fonts and sounds before CG_INIT returns. The nested intervals overlap.

| Map | Engine | n | Start → frame, ms | CM_LoadMap, ms | RE_LoadWorldMap, ms | CG_INIT, ms | Registration, ms |
|---|---|---|---|---|---|---|---|
| q3ctf1 | C | 10/10 | 728.321 [717.056–744.046] | 12.723 [12.463–13.810] | 138.626 [137.418–152.759] | 284.002 [278.058–292.609] | 80.468 [79.492–85.590] |
| q3ctf1 | Rust | 10/10 | 668.868 [660.615–704.905] | 13.049 [12.722–13.347] | 107.793 [106.467–109.165] | 222.684 [215.985–232.787] | 59.976 [59.359–62.009] |
| q3dm17 | C | 10/10 | 635.973 [622.988–666.039] | 8.737 [8.631–8.857] | 53.243 [52.502–62.088] | 196.266 [195.046–216.199] | 80.317 [79.051–90.778] |
| q3dm17 | Rust | 10/10 | 591.016 [574.646–627.570] | 8.256 [8.177–8.524] | 42.821 [42.045–43.729] | 157.469 [153.215–162.978] | 58.456 [57.996–58.856] |
| q3dm6 | C | 10/10 | 707.067 [692.161–728.568] | 14.985 [14.653–15.095] | 106.463 [105.418–109.029] | 254.933 [252.457–263.080] | 81.322 [79.015–82.375] |
| q3dm6 | Rust | 10/10 | 667.545 [653.772–690.301] | 15.118 [14.793–15.866] | 90.602 [89.534–95.164] | 209.171 [203.890–219.846] | 59.396 [58.548–62.050] |

## Criterion and the original C functions

Each paired measurement calls the implementation on the same prepared workload. In each of ten independent Criterion sessions, ten samples are taken. The table shows the median and the spread of the session medians. Time is in nanoseconds per **whole block**. The names contain the block size. For independent study, sample.json and estimates.json are available in the micro-01…micro-10 directories.

| Workload | C, ns | Rust, ns | Rust / C by time |
|---|---|---|---|
| CM_BoxTrace_64 | 50295.2 [50062.2–50979.6] | 46099.3 [45961.2–46240.4] | 0.92× |
| CM_PointContents_64 | 2993.5 [2983.1–3002.8] | 3543.8 [3497.4–3555.4] | 1.18× |
| Pmove_noclip_32 | 1201.4 [1197.7–1208.6] | 1007.1 [1004.4–1015.4] | 0.84× |
| SV_BuildClientSnapshot | 1208.3 [1196.9–1212.7] | 1428.6 [1411.6–1439.6] | 1.18× |
| S_PaintChannels_512 | 531.1 [527.0–536.1] | 208.5 [205.7–209.3] | 0.39× |
| adaptive_Huffman_256 | 15687.4 [15570.1–15728.0] | 21278.8 [21158.7–21681.3] | 1.36× |
| delta_entity_64 | 33243.1 [33038.0–33492.2] | 24097.6 [24019.9–24201.8] | 0.72× |
| jpg | 753084.4 [749879.1–762161.7] | 1013826.2 [1010052.4–1024630.1] | 1.35× |
| tga | 6737.0 [6713.0–6775.0] | 5497.4 [5449.1–5597.2] | 0.82× |

![Relative time of the paired microbenchmarks](benchmarks/micro.png)

* CM: 64 coordinates on q3dm17, with map parts and source data loaded before the timer. The check compares the sum of hit fractions rounded to 0.0001, or the content masks.
* Delta: writing and reading 64 entity states with changed number, frame and coordinate. Huffman: a full cycle of adaptive compression and restoration of 256 bytes. The costs of the public API of both implementations are counted. C uses the caller's buffer and the addresses of tree nodes. Rust places nodes and intermediate bytes in a Vec and links nodes by indices. The separate cost of the allocator was not measured here.
* JPEG and TGA: identical retail files, already in memory. C gets the bytes through the file system callback. Decoding and RGBA allocation are included on both sides. The names of the chosen textures are in micro-build.log. For the chosen JPEG, Rust runs a port of the IJG decoder with a floating-point IDCT. The jpeg-decoder library serves other encodings.
* Pmove: 32 commands of 16 ms in noclip mode. This isolates movement calculation without collisions. S_PaintChannels: 512 stereo pairs from a raw channel with no active spatial sources. SV_BuildClientSnapshot: a stationary client in a loaded q3dm17 with the retail qagame.qvm. Before the measurement, the consistency of the results is checked, including the number of snapshot entities.

The source of the divergence in the large scenarios cannot be derived from total time alone. In rendering, the GL primitives are aligned, but the window backend, the cgame interpreter and command handling differ. The earlier profile of the Rust server attributed 2,164 of 3,158 self samples to the interpreter. In the server pair with QVM the bytecode is the same, while the VM, the syscall handlers and BotLib differ. Rust also pays for VM bounds checks and for copying entities across the VM boundary. Each microworkload localizes the difference better, but it does not automatically separate the language from the choice of algorithm, memory layout or compiler options. [Profiles and the previous series](PERFORMANCE.md).
An uncompressed BGRA TGA of 256×256 is converted to RGBA row by row. When building a snapshot, Rust reads the visibility fields from QVM memory, stores the numbers in a local array and copies the state of visible entities into a ring buffer. [TGA](crates/q3-renderer/src/tr_image_tga.rs), [snapshot](crates/q3-server/src/snapshot.rs).

## Comparison with the previous series

The cells show FPS / 1% low FPS / worst frame in ms. Each figure is the median of ten separate runs with the retail cgame.qvm and interval 0. The worst frame is the median of per-run maxima.

| Demo and size | Rust, before | Rust, after | C, current series | FPS difference from C |
|---|---:|---:|---:|---:|
| four-1280x960 | 459.2 / 136.3 / 15.97 | 451.9 / 108.4 / 22.04 | 487.7 / 155.5 / 8.83 | -7.3% |
| four-3024x1964 | 322.3 / 111.3 / 18.92 | 318.3 / 86.3 / 22.14 | 280.4 / 131.8 / 11.95 | +13.5% |
| q3ctf2-1280x960 | 446.7 / 98.1 / 16.59 | 447.4 / 92.4 / 15.77 | 488.3 / 123.4 / 11.74 | -8.4% |
| q3ctf2-3024x1964 | 307.7 / 81.6 / 19.70 | 317.7 / 69.5 / 18.74 | 271.1 / 107.7 / 12.28 | +17.2% |
| q3dm6-1280x960 | 586.1 / 89.2 / 16.77 | 594.0 / 94.2 / 16.10 | 614.1 / 129.5 / 16.47 | -3.3% |
| q3dm6-3024x1964 | 368.9 / 78.0 / 19.68 | 449.2 / 66.6 / 17.86 | 333.6 / 112.2 / 15.92 | +34.6% |

On `four` in a 1280×960 window, the FPS difference from C was -7.3% and the worst Rust frame was 22.04 ms. The target limits are −5% and 11 ms. [Settings check and C and Rust profiles](PERFORMANCE.md#macos-presentation-and-the-frame-time-tail-m2-pro).

Diagnostics of rare long frames include ten repeats each of four at two resolutions with an external event loop, direct CGL swap, identity gamma and a fixed 60 Hz. [Results and frame time histograms](PERFORMANCE.md#frame-pacing-on-the-built-in-promotion-display).

## Renderers at the target resolution (renderer replacement)

The target of the renderer replacement ([AUDIT.md](AUDIT.md)) is 60 FPS at
2560×1440 on an Apple M5. `benchmarks/renderers.sh` measures it for the
three renderers (`gl`, `wgpu`, `next`) and the `r_quality` levels:
`timedemo 1` of `demo four` in a 1280×720-point window on the 2× Retina
built-in display, vsync and the frame cap off, a fresh profile per run,
one warm-up run per cell that is not counted, then five measured runs;
the table gives the median, minimum and maximum, and the raw numbers go
to `target/bench/renderers-<date>.csv`.

```sh
bash benchmarks/renderers.sh                    # gl wgpu next × r_quality 0 2 3, 5 runs
bash benchmarks/renderers.sh "wgpu next" "2" 9  # one cell, more runs
bash benchmarks/renderers.sh next 2 3 "+set r_softShadows 0"  # with extra cvars
```

The script refuses to run on battery (macOS lowers the clocks);
`Q3_BENCH_ALLOW_BATTERY=1` lets it run to try it, and those numbers are
not results. The runs start with `--no-focus`: the window does not take
the keyboard focus, so you can type in another window meanwhile (in
Quake III a key press stops a demo; the game would then wait in the menu
until the run times out). The stage 0 baseline in AUDIT.md 1.1 was taken without the
warm-up run and spread from 118 to 215 FPS at `r_quality 2`; the results
of this script are added here at each step of stage 3.

### After stage 3 (2026-12-19, AC power, 3 runs)

| renderer | r_quality | median fps | min | max |
|---|---|---:|---:|---:|
| wgpu | 0 | 813 | 802 | 842 |
| wgpu | 1 | 778 | 759 | 784 |
| wgpu | 2 | 261 | 260 | 264 |
| wgpu | 3 | 169 | 167 | 170 |
| next | 0 | 839 | 826 | 845 |
| next | 1 | 799 | 788 | 804 |
| next | 2 | 201 | 199 | 201 |
| next | 3 | 139 | 138 | 139 |

At levels 0 and 1 the steps of `next` cost nothing (TAA is off, and
the passes that need it are skipped). At level 2 they cost 23% against
`wgpu`, about 1.1 ms a frame. That is the sum of the per-step costs
measured with each step's cvar off and on: PCSS shadows ~3%, motion
vectors ~3%, the fog's in-scattering ~2%, GTAO ~3.5%, and the dynamic
lights' GI ~12% (`demo four` is full of rockets and plasma; the GI runs
only near dynamic lights). Level 3 adds glossy reflections (~2%).
The worst cell, `next` at `r_quality 3`, is 2.3 times the 60 FPS target.

## Reference room (stage 4)

`benchmarks/room.sh` measures the reference room of stage 4
([ASSETS.md](ASSETS.md); built by `refroom` into `target/refroom`) in the
same way: `timedemo 1` of a demo that stands 4 seconds at each of the five
camera points of `tools/parity/views/refroom.txt`, played twice a run (the
faster play counts), 2560×1440, vsync and the frame cap off. macOS now and
then holds a fresh window to the display's 120 Hz for the whole run; when
another run of the same cell is clearly faster, runs at 115–125 FPS are
left out and counted as "held".

```sh
bash benchmarks/room.sh                  # wgpu next × r_quality 0 2 3, 5 runs
bash benchmarks/room.sh next 2 5 "+set r_particles 0 +set r_decals 0"
```

### After stage 4 (2026-12-19, AC power, 5 runs)

| renderer | r_quality | median fps | min | max | held |
|---|---|---:|---:|---:|---:|
| wgpu | 0 | 855 | 803 | 886 | 0 |
| wgpu | 2 | 443 | 442 | 444 | 0 |
| wgpu | 3 | 274 | 274 | 275 | 0 |
| next | 0 | 818 | 804 | 828 | 0 |
| next | 2 | 393 | 393 | 394 | 0 |
| next | 3 | 252 | 243 | 252 | 0 |

The room's content (material maps, glTF props, GPU particles, decals)
costs `next` 11% against `wgpu` at `r_quality 2` and 8% at 3; the worst
cell is 4.2 times the 60 FPS target. The same five camera points, at
`r_quality 2` unless noted — top: `wgpu` at `r_quality 0`; middle: `next`
with `r_particles 0 r_decals 0 r_staticProps 0`; bottom: `next` with
everything on:

![Reference room, five camera points](benchmarks/room.png)


## Quake graphics steps after stage 5 (2026-12-22, AC power, 5 runs)

The steps that improve Quake III on `next` (GRAPHICS.md), measured like the
renderer table: `timedemo 1` of `demo four`, 2560×1440, `r_quality 3`, vsync
and the frame cap off, with the local high-resolution packs, every run with
`--no-focus`. A step behind a cvar is measured off against on in one build;
a step without one, the build before its commit against the current one,
with the runs alternated.

| step | off / before | on / after | median fps off | median fps on |
|---|---|---|---:|---:|
| self-lit surfaces (`r_emissive`) | `0` | `2` | 133.7 | 133.5 |
| material maps' occlusion (`r_occlusion`) | `0` | `1` | 133.9 | 133.5 |
| reflection probes on brush models | `9faaa1b` | current | 133.5 | 133.5 |

All three cost less than run-to-run noise (0.3% at most). On screenshots
with TAA off, the self-lit surfaces change 4–10% of the pixels (the lamps
and their glow), the occlusion 13–34% (joints and cracks of the brickwork),
and the doors' reflections 2% of a door seen head-on. The last commit also
makes the world's reflections steady: the build before it, in one of two
launch sequences, put the probes' reflection on only part of a floor; the
current build puts it on all of it.

The teleport step (the shader pipelines of a map are listed in
`pipelines.cache` and created at load the next time) was measured on four
teleporter demos of q3dm7, `timedemo 1`, 1280×720 points, each run with an
empty profile. Once the system's Metal shader cache holds the shaders,
neither build stalls: the worst frame is the first (24–32 ms), and no frame
in the demo exceeds twice the median. The first run after a build, with a
cold Metal cache, stalled 7 times in the build before the step (the worst
563, 294, 233 and 173 ms) and twice in the current one (615 ms at frame
47). Fewer stalls come from the brightness of `r_emissive` going to the
shader as a uniform; the list itself helps only from the second launch
with the same profile, which a run with the Metal cache cleared would
measure (not done: the cache is shared with other programs).

The stall at frame 47 was the portal of the teleporter: the static pass
with the reflection probes and a clip plane (377 ms) and the model
specular likewise (142 ms). Since then the renderer builds one pipeline of
each shader variant when it starts (76; 1.6 s on the first run of a new
build, 22 ms after). The first run of the next build, with an empty
profile, played the same demo with its worst frame the first (23 ms);
none of the pipelines built during the demo took over 2 ms.
