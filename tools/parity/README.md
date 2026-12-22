English | [Русский](README.ru.md)

# Renderer parity

These scripts compare screenshots from the renderers (`cl_renderer gl`,
`wgpu` and `next`) taken from the same viewpoints.

```
tools/parity/shots.sh /tmp/p/gl   gl   q3dm17
tools/parity/shots.sh /tmp/p/wgpu wgpu q3dm17
/usr/bin/python3 -I tools/parity/tgadiff.py /tmp/p/gl /tmp/p/wgpu /tmp/p/heat
```

- **`shots.sh <out> <renderer> <map> [cvars]`** starts the release build
  with the retail data from `../Quake-III-Arena/build`. It takes one
  screenshot from each viewpoint in `views/<map>.txt` (`x y z yaw` per
  line; the files hold the maps' deathmatch spawn points) and copies the
  shots to `<out>`.
- **`tgadiff.py <a> <b> [heatmaps]`** prints, for each shot, the mean
  and largest channel difference and the share of pixels off by more
  than 8. With a third argument it also writes heatmaps.

Two runs of the same renderer already differ where something moves with
time: rotating items, animated textures, the sky. On q3dm17 the mean
difference between two GL runs is up to about 1.1. A wgpu shot matches
when it stays within that noise.

## Before and after: all renderers at the target resolution

```
bash tools/parity/compare.sh q3dm17                       # gl, wgpu, next at r_quality 0
bash tools/parity/compare.sh q3dm17 "wgpu next" "+set r_quality 2"
```

- **`compare.sh <map> [renderers] [cvars]`** shoots each renderer (default
  `gl wgpu next`) from the camera points of `views/<map>.txt` at
  2560x1440 (a 1280x720-point window on a 2x Retina display, the target
  of [AUDIT.md](../../AUDIT.md)), and the first renderer a second time to
  measure the run-to-run noise. It prints each renderer's differences
  from the first and writes `target/parity/<map>/sheet.png`: one row per
  camera point, one column per renderer, for review. A difference within
  the measured noise is no difference.
- **`sheet.py <out.png> <scale> <dir>...`** builds that contact sheet from
  same-named TGAs, shrunk by `<scale>`, with the standard library only.

The shots of the retail maps stay in `target/` (not committed): they show
retail art.
