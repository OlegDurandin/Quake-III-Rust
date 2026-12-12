English | [Русский](README.ru.md)

# Renderer parity

These scripts compare screenshots from the two renderers (`cl_renderer gl`
and `cl_renderer wgpu`) taken from the same viewpoints.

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
