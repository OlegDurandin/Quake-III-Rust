**English** · [Русский](README.ru.md)

# macOS engine replay comparison

Run from the Rust workspace with a logged-in macOS graphics session, ffmpeg on PATH, the adjacent original CMake build and retail pak0–pak8 in its baseq3 directory. The two team recordings in fixtures are protocol 68. The name four.dm_68 selects the retail recording in the paks. An additional q3dm19 recording turns the view and walks off a platform on a map with a fog volume.

```sh
/usr/bin/python3 -m venv /tmp/q3-demo-venv
/tmp/q3-demo-venv/bin/python -m pip install Pillow numpy
PY=/tmp/q3-demo-venv/bin/python
BASE=../Quake-III-Arena/build
FIX=crates/q3-renderer/tests/demo/fixtures
OUT=target/engine-parity
cargo build --release -p quake3 --bin quake3
cargo build --release -p q3-platform --example demo_mix

"$PY" crates/q3-renderer/tests/demo/compare.py --base "$BASE" \
  --c "$BASE/Quake3.app/Contents/MacOS/quake3" --rust target/release/quake3 \
  --out "$OUT/final" four.dm_68 "$FIX/q3dm6.dm_68" "$FIX/q3ctf2.dm_68" "$FIX/q3dm19.dm_68"

"$PY" crates/q3-sound/tests/demo/compare.py --base "$BASE" \
  --rust target/release/examples/demo_mix --out "$OUT/audio-final" \
  four.dm_68 "$FIX/q3dm6.dm_68" "$FIX/q3ctf2.dm_68"
"$PY" crates/q3-sound/tests/demo/compare.py --base "$BASE" \
  --rust target/release/examples/demo_mix --ioq3-control --out "$OUT/audio-final-control" \
  four.dm_68 "$FIX/q3dm6.dm_68" "$FIX/q3ctf2.dm_68"
```

## Picture

Both binaries start with fresh home paths, vm_cgame 2, timedemo 1 and fixedtime 50. The demo extension matters because both clients can select an earlier protocol for an unqualified name. The original C Com_Frame drains the console command buffer twice per client frame. The Rust executable drains it once. The capture script spaces the wait commands accordingly, checks the parsed snapshot number at each marker, and rejects mismatched snapshots and drawable sizes. A negative con_notifytime prevents the packet trace appearing in screenshots. On this Apple M2 Pro, r_mode 3 produces a 1280×960 drawable. Each PNG contains the C capture, Rust capture and the absolute maximum RGB-channel difference per pixel scaled by four. The TSV records ffmpeg SSIM All and the number of differing RGB pixels. All twelve original-engine TGA captures repeated byte-for-byte between the baseline and final runs.

| Demo | Frame | Snapshot | SSIM before | SSIM after | Different pixels after |
|---|---:|---:|---:|---:|---:|
| four | 40 | 19961 | 0.995391 | 0.999803 | 2877 |
| four | 160 | 20081 | 0.996175 | 0.999920 | 1848 |
| four | 320 | 20241 | 0.996393 | 0.999830 | 3588 |
| four | 640 | 20561 | 0.994575 | 0.999886 | 2479 |
| four | 960 | 20881 | 0.995173 | 0.999956 | 1485 |
| four | 1200 | 21121 | 0.994276 | 0.999860 | 5907 |
| q3dm6 | 40 | 54 | 0.994422 | 0.999964 | 307 |
| q3dm6 | 160 | 174 | 0.995437 | 0.999959 | 240 |
| q3dm6 | 320 | 334 | 0.993939 | 0.999988 | 181 |
| q3ctf2 | 40 | 54 | 0.992320 | 0.999806 | 2816 |
| q3ctf2 | 160 | 174 | 0.995237 | 0.999684 | 3687 |
| q3ctf2 | 320 | 334 | 0.992376 | 0.999765 | 4419 |
| q3dm19 | 40 | 83 | — | 0.999766 | 3267 |
| q3dm19 | 160 | 203 | — | 0.999981 | 133 |
| q3dm19 | 320 | 363 | — | 0.999052 | 733 |

The larger differences on floors and ceilings traced to JPEG decoding. The 1.32 build uses IJG jpeg-6 with JDCT_FLOAT, fancy chroma upsampling and integer YCbCr conversion. tr_image_jpg/retail.rs implements this path. A separate full-pak check compared all 1,132 decoded RGBA buffers with the linked original C JPEG objects; every byte matched. Ten JPEGs in pak6 use full-resolution chroma and restart markers, including the lightning texture. Two regression fixtures pin the ceiling and lightning scanline hashes from C. Other JPEG encodings use the general decoder.

For a separate flare comparison, add `--set r_flares 1 --set r_drawSun 1` to the picture command and choose a different output directory. On q3dm6 frame 160, the C image remains identical to its default capture while 27,743 Rust pixels change. The original RB_SurfaceFlare body is compiled out. Rust retains the ioquake3 implementation. The resulting SSIM is 0.997820. Default captures still have localized differences on geometry and effect edges. These samples do not individually establish exact agreement for every shader stage, animated model pose, decal, sky or fog calculation.

## Sound

The Rust example runs CL_Frame with the real renderer and mixer and saves the stereo DMA output. The Python harness relinks a temporary C executable from the existing CMake objects. It replaces the SDL device clock and mixer wall clock with a deterministic 50 ms tick and reads the original SDL audio callback. Both devices alternate 1,102 and 1,103 stereo pairs per frame at 22,050 Hz. Neither output is resampled or shifted. WAVs contain signed 16-bit stereo PCM. The TSV reports exact stereo pair matches, RMSE over both channels in integer sample units, and the zero-based first differing pair.

| Demo | Pairs | Exact vs 1.32 before and after | 1.32 RMSE before → after | First difference vs 1.32 | ioq3 control differing pairs before → after |
|---|---:|---:|---:|---:|---:|
| four | 1,390,252 | 2,409 | 2329.745722 → 2329.744328 | 2,204 | 38 → 0 |
| q3dm6 | 394,695 | 2,296 | 1121.788391 → 1121.788391 | 2,204 | 0 → 0 |
| q3ctf2 | 394,695 | 2,281 | 502.761323 → 502.761323 | 2,204 | 0 → 0 |

Original C reference PCM repeated exactly on all three recordings. The ioquake3 control applies four existing sound changes to C: raw-stream gain follows master volume, background music uses its current volume directly, duplicate-sound suppression inspects consecutive channels, and looping Doppler scale is capped at 50. With these changes the C and Rust WAV payloads agree throughout all three demos (RMSE zero). The final Rust change matches the arm64 evaluation of DistanceSquared in S_AddLoopingSound: one intermediate rounding can change the source sample chosen during mixing. This replay measures the digital signal that reaches the DMA callback, before the system audio device.
