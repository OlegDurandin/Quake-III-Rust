**English** · [Русский](COMPARISON.ru.md)

# C and Rust: what the move delivered

A short summary. Methodology, confidence intervals and raw data are in
[BENCHMARKS.md](BENCHMARKS.md). The register of fixed bugs is in
[SAFETY.md](SAFETY.md). Behaviour parity is in
[crates/q3-game/PARITY.md](crates/q3-game/PARITY.md) and
[PERFORMANCE.md](PERFORMANCE.md).

The series ran on Apple M2 Pro, ten runs of each configuration on mains power. Times are in milliseconds unless units are given separately. Background load on the Mac changed between series. A paired comparison with C uses measurements from the same series.

## Shipped client after the GammaPass change

This series compares two builds of the shipped Rust client with the same C client running the retail QVM. The original and the new Rust builds alternated within each repeat. On `four` at Retina, FPS changed from **494.3 to 708.8** (+43.4%), and the median worst frame from 17.31 to 15.02 ms. Mean FPS rose in 9 of 9 combinations. The cells show FPS / 1% low FPS / worst frame in ms, medians of ten runs.

| Demo and size | Rust before | Rust after | C | Rust FPS change |
|---|---:|---:|---:|---:|
| four · 1280x960 | 668.7 / 165.9 / 14.53 | 790.3 / 185.8 / 14.37 | 506.2 / 163.1 / 7.14 | +18.2% |
| four · 1920x1080 | 622.9 / 156.0 / 14.42 | 744.0 / 183.9 / 14.32 | 474.1 / 158.1 / 7.40 | +19.4% |
| four · 3024x1964 | 494.3 / 112.0 / 17.31 | 708.8 / 145.0 / 15.02 | 363.7 / 100.3 / 18.27 | +43.4% |
| q3dm6 · 1280x960 | 716.6 / 94.3 / 16.47 | 741.2 / 101.4 / 14.43 | 649.0 / 126.3 / 15.30 | +3.4% |
| q3dm6 · 1920x1080 | 670.0 / 95.1 / 16.33 | 746.0 / 108.2 / 14.35 | 600.2 / 124.1 / 15.16 | +11.3% |
| q3dm6 · 3024x1964 | 478.8 / 77.9 / 16.09 | 654.3 / 100.4 / 15.97 | 474.1 / 90.6 / 16.65 | +36.6% |
| q3ctf2 · 1280x960 | 580.0 / 100.4 / 14.68 | 732.4 / 107.9 / 14.20 | 492.4 / 136.2 / 11.27 | +26.3% |
| q3ctf2 · 1920x1080 | 524.6 / 96.2 / 15.33 | 690.5 / 107.5 / 15.03 | 459.4 / 127.7 / 11.46 | +31.6% |
| q3ctf2 · 3024x1964 | 409.2 / 78.0 / 17.04 | 652.9 / 99.4 / 15.62 | 349.1 / 91.4 / 15.19 | +59.6% |

[Methodology and source logs](BENCHMARKS.md#comparing-gammapass-builds).

## Shipped baseq3 client

On Apple M2 Pro the shipped Rust client showed a higher mean FPS in **9 of 9** scenarios. On `four` in a 1280×960 window the shipped clients gave **658.0 FPS for Rust and 483.0 for C**. The same Rust client with the retail QVM gave 452.4 FPS. Across the whole set, replacing the QVM with the built-in modules inside Rust changed FPS by +15.6%…+59.8%. The median worst frame of Rust was lower than that of C in 1 of 9 scenarios.

The cells show FPS / 1% low FPS / worst frame in ms. All three numbers are medians of ten runs.

| Demo and size | C QVM | Rust QVM | Rust shipped | FPS vs C | FPS vs Rust QVM |
|---|---:|---:|---:|---:|---:|
| four · 1280x960 | 483.0 / 180.3 / 7.63 | 452.4 / 128.1 / 16.33 | 658.0 / 169.4 / 15.93 | +36.2% | +45.5% |
| four · 1920x1080 | 453.3 / 166.8 / 8.95 | 420.1 / 122.1 / 15.73 | 636.7 / 161.0 / 15.46 | +40.5% | +51.5% |
| four · 3024x1964 | 304.1 / 140.2 / 9.01 | 314.6 / 105.0 / 17.10 | 502.9 / 144.6 / 16.17 | +65.3% | +59.8% |
| q3dm6 · 1280x960 | 571.6 / 130.8 / 16.85 | 580.3 / 96.1 / 15.97 | 670.6 / 97.1 / 16.37 | +17.3% | +15.6% |
| q3dm6 · 1920x1080 | 516.5 / 130.3 / 16.55 | 536.0 / 89.8 / 16.55 | 659.4 / 92.6 / 16.72 | +27.7% | +23.0% |
| q3dm6 · 3024x1964 | 311.8 / 94.8 / 17.06 | 429.3 / 90.6 / 16.89 | 502.4 / 88.4 / 17.32 | +61.2% | +17.0% |
| q3ctf2 · 1280x960 | 465.9 / 141.9 / 11.78 | 441.4 / 88.5 / 17.63 | 551.6 / 96.7 / 16.93 | +18.4% | +25.0% |
| q3ctf2 · 1920x1080 | 442.0 / 133.6 / 12.61 | 420.7 / 93.0 / 16.56 | 523.5 / 94.0 / 17.04 | +18.4% | +24.4% |
| q3ctf2 · 3024x1964 | 299.8 / 104.3 / 13.66 | 314.5 / 84.3 / 17.55 | 420.2 / 97.7 / 16.24 | +40.2% | +33.6% |

The C QVM and Rust QVM columns measure engines with the same retail bytecode. The last two columns show the relative change in mean FPS. For shipped Rust, cgame and UI change at the same time. About 106 µs per frame from the previous profile is the difference between the two interpreters. This number does not predict the effect of moving to native modules. FPS includes output of the frame to the window.

The server was measured in a separate series. On q3dm17 with eight bots, the sum of G_RunFrame and BotAIStartFrame was 0.752 ms for shipped C (QVM) and 0.224 ms for shipped Rust. That is about a 70% reduction in the time of the two calls. [Source tables and methodology](BENCHMARKS.md).

270 complete runs were accepted. One extra attempt of four at Retina stopped after 479 frames: the operator pressed Exit in the menu by accident, not an engine failure. The repeat gave all 1,260 frames. Mains power, ten complete runs of each configuration. At the start of the series, background activity of the VS Code indexer and macOS system services was observed. Treat the worst frame with particular caution. [Medians and spread](target/bench/runs/shipped-m2pro/shipped.csv) · [Conditions](target/bench/runs/shipped-m2pro/conditions.md).

## Client after the flushBuffer check

On `four` in a 1280×960 window, the FPS difference from C was -7.3% and the worst Rust frame was 22.04 ms. The target limits are −5% and 11 ms. The cells show FPS / 1% low FPS / worst frame in ms. Each figure is the median of ten separate runs with the retail cgame.qvm and interval 0. The worst frame is the median of per-run maxima.

| Demo and size | Rust, before | Rust, after | C, current series | FPS difference from C |
|---|---:|---:|---:|---:|
| four-1280x960 | 459.2 / 136.3 / 15.97 | 451.9 / 108.4 / 22.04 | 487.7 / 155.5 / 8.83 | -7.3% |
| four-3024x1964 | 322.3 / 111.3 / 18.92 | 318.3 / 86.3 / 22.14 | 280.4 / 131.8 / 11.95 | +13.5% |
| q3ctf2-1280x960 | 446.7 / 98.1 / 16.59 | 447.4 / 92.4 / 15.77 | 488.3 / 123.4 / 11.74 | -8.4% |
| q3ctf2-3024x1964 | 307.7 / 81.6 / 19.70 | 317.7 / 69.5 / 18.74 | 271.1 / 107.7 / 12.28 | +17.2% |
| q3dm6-1280x960 | 586.1 / 89.2 / 16.77 | 594.0 / 94.2 / 16.10 | 614.1 / 129.5 / 16.47 | -3.3% |
| q3dm6-3024x1964 | 368.9 / 78.0 / 19.68 | 449.2 / 66.6 / 17.86 | 333.6 / 112.2 / 15.92 | +34.6% |

The "before" series is in `target/bench/runs/speed-m2pro`, the new series is in `target/bench/runs/presentation-m2pro`. The difference between dates includes changes in system load. The effects of individual settings were measured with paired runs in [PERFORMANCE.md](PERFORMANCE.md#macos-presentation-and-the-frame-time-tail-m2-pro).

## Previous optimization series

On `four` in a 1280×960 window, Rust gave 459.2 FPS and C gave 510.1 FPS. Across the nine combinations of demo and resolution, Rust FPS was 82.3% to 92.3% of the C result in the default mode. The comparison covers the interpreter of the retail cgame.qvm, the renderer, the window system and the driver.

| Area | Result |
|---|---|
| Reliability | 219 fixes in 212 C functions were checked. 16 of them are reachable through network input. |
| Scale | With 32 bots, native Rust game completed 30/30 measurement windows. In the original game a fixed memory pool limits the number of bots. |
| Map start | 0.87× to 0.91× of the C time from process start to the first active frame. |
| Client memory | Peak RSS per demo is 1.09× to 1.33× of C. |
| Accuracy | 14/15 frames matched the reference C build bit for bit, and all 2,179,642 stereo pairs matched. |

## Targets of the previous series

The threshold was met in 5 of six microbenchmarks. Adaptive coding spends time on updating weights and swapping nodes for every byte. Frames longer than 12 ms in ten diagnostic repeats were most often delayed inside `NSOpenGLContext.flushBuffer`. The detailed breakdown is in the [profile](PERFORMANCE.md).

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

The other three microbenchmarks of the same series are shown for control.

| Workload | Rust / C by time |
|---|---:|
| CM_BoxTrace_64 | 0.92× |
| CM_PointContents_64 | 1.18× |
| Pmove_noclip_32 | 0.84× |

## Client by demo in the previous series

| Demo · resolution | C, FPS | Rust, FPS | Difference | Worst frame C / Rust, ms |
|---|---:|---:|---:|---:|
| four-1280x960 | 510.1 | 459.2 | -10.0% | 8.5 / 16.0 |
| four-1920x1080 | 475.9 | 432.1 | -9.2% | 8.0 / 16.2 |
| four-3024x1964 | 374.5 | 322.3 | -13.9% | 9.6 / 18.9 |
| q3ctf2-1280x960 | 492.1 | 446.7 | -9.2% | 12.6 / 16.6 |
| q3ctf2-1920x1080 | 454.4 | 409.7 | -9.8% | 12.5 / 19.7 |
| q3ctf2-3024x1964 | 357.7 | 307.7 | -14.0% | 13.2 / 19.7 |
| q3dm6-1280x960 | 647.9 | 586.1 | -9.5% | 15.3 / 16.8 |
| q3dm6-1920x1080 | 595.8 | 550.0 | -7.7% | 15.1 / 17.6 |
| q3dm6-3024x1964 | 448.2 | 368.9 | -17.7% | 16.8 / 19.7 |

## Server with eight bots on q3dm17

| Modules | C, ms | Rust, ms | Rust / C |
|---|---:|---:|---:|
| Both native | 0.143 | 0.228 | 1.59× |
| Both run the retail QVM | 0.753 | 1.052 | 1.40× |
| Shipped launch of each | 0.753 | 0.228 | 0.30× |

The sum of G_RunFrame and BotAIStartFrame was measured, along with the first 200 calls after the bots joined. The player count differs between the engines with the same seed. The full table includes the cases where the original memory pool ran out with 32 bots. [Workloads and configurations](BENCHMARKS.md).

## Reliability

From [SAFETY.md](SAFETY.md):

| Type of bug in C | Fixed |
|---|---:|
| Logic | 91 |
| Out of bounds | 64 |
| Uninitialized data | 18 |
| Lifetime / NULL | 12 |
| Integer arithmetic | 10 |
| Diagnostics | 7 |
| Hangs | 4 |

16 of them are reachable through network input. One C failure was caught right
during the measurements: macOS stopped the native server in `EasyClientName`
because of `strcpy` with overlapping buffers. This is a lower bound: only the
cases confirmed by matching against the C source are counted.

Raw data and plots are reproduced with the command `bash benchmarks/run.sh`. Profiles, accuracy checks and the limits of interpretation are in [PERFORMANCE.md](PERFORMANCE.md).

## Frame presentation on macOS

On `four` in a 1280×960 window, both engines use the same drawable size, a legacy context and the same buffer depths. For Rust, after a diagnostic `glFinish`, slow frames still spent a median of 13.89 ms in `flushBuffer`. Changing `wantsLayer` and adding `AllowOfflineRenderers`, each on its own, did not bring the worst frame down to 11 ms. The passing of `r_swapInterval` from the renderer to the platform context was fixed. [Experiment conditions and the attribute table](PERFORMANCE.md#macos-presentation-and-the-frame-time-tail-m2-pro).

On Retina in the current series, Rust showed a higher mean FPS on three demos. The same backing and viewport of 3024×1964 are confirmed for C and Rust. On all three demos 1% low is higher for C. The reason for the change in absolute C FPS between series has not been established, so the gain in the historical comparison cannot be attributed to the vsync fix.

## Checking two ProMotion periods

On four at 1280×960 with synchronization off, the median worst frame of shipped Rust was 16.70 ms on ProMotion and 16.21 ms at a fixed 60 Hz. For shipped C it was 9.74 and 9.45 ms. The first Rust pause longer than 12 ms fell between intervals 31 and 47 in all ten ProMotion runs. A direct CGL call and disabling the gamma pass kept the pause. An outer loop with non-blocking event handling reduced the rate from 640 to 120 FPS. No changes were made to the engine. [Table of experiments, histograms and the wait stack](PERFORMANCE.md#frame-pacing-on-the-built-in-promotion-display).
