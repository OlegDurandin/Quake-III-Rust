#!/bin/bash
# renderers.sh [renderers] [qualities] [runs] [extra] -- FPS of the renderers at the
# target resolution of AUDIT.md: 2560x1440 (a 1280x720-point window on a
# 2x Retina display), `timedemo 1` of the retail `demo four`, vsync and the
# frame cap off, a fresh profile per run.
#
#   renderers   default "gl wgpu next"
#   qualities   r_quality levels, default "0 2 3"
#   runs        measured runs per cell, default 5
#   extra       cvars for every run, e.g. "+set r_softShadows 0"
#
# Each cell gets one warm-up run that is not counted (shader compilation,
# file cache, GPU clocks), then <runs> measured ones. Prints a Markdown
# table (median, min, max) and writes the raw numbers to
# target/bench/renderers-<date>.csv. Needs AC power, the retail data in
# ../Quake-III-Arena/build and a release build. Run nothing else meanwhile,
# and don't type: each run's window takes the focus, and a key press stops
# the demo (the run then times out and counts as failed).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
renderers=${1:-gl wgpu next}; qualities=${2:-0 2 3}; runs=${3:-5}; extra=${4:-}
base="$root/../Quake-III-Arena/build"
[[ -f $base/baseq3/pak0.pk3 ]] || { echo "no retail data in $base" >&2; exit 1; }
# Q3_BENCH_ALLOW_BATTERY=1 only to try the script: on battery macOS lowers
# the clocks, and the numbers are not results.
if ! pmset -g batt | grep -q 'AC Power'; then
  [[ ${Q3_BENCH_ALLOW_BATTERY:-} == 1 ]] || { echo 'Connect AC power' >&2; exit 1; }
  echo "WARNING: on battery, the numbers below are not results" >&2
fi
bin="$root/target/release/quake3"
out="$root/target/bench"; mkdir -p "$out"
csv="$out/renderers-$(date +%Y%m%d-%H%M%S).csv"
echo "renderer,r_quality,run,fps" > "$csv"

one() { # renderer quality -> fps
  local home; home=$(mktemp -d "$out/home.XXXXXX")
  perl -e 'alarm 300; exec @ARGV' "$bin" --no-focus +set fs_basepath "$base" +set fs_homepath "$home" \
    +set com_introplayed 1 +set r_fullscreen 0 +set r_mode -1 +set r_customwidth 1280 +set r_customheight 720 \
    +set r_swapInterval 0 +set com_maxfps 0 +set in_mouse 0 +set s_volume 0 \
    +set cl_renderer "$1" +set r_quality "$2" $extra +set timedemo 1 +set nextdemo quit +demo four > "$home/log" 2>&1 || true
  local fps; fps=$(grep -oE '[0-9.]+ fps' "$home/log" | tail -1 | cut -d' ' -f1)
  rm -rf "$home"
  echo "${fps:-NaN}"
}

echo "| renderer | r_quality | median fps | min | max | runs |"
echo "|---|---|---:|---:|---:|---:|"
for r in $renderers; do
  for q in $qualities; do
    one "$r" "$q" > /dev/null
    vals=()
    for i in $(seq 1 "$runs"); do
      f=$(one "$r" "$q"); vals+=("$f"); echo "$r,$q,$i,$f" >> "$csv"
    done
    printf '%s\n' "${vals[@]}" | /usr/bin/python3 -I -c '
import statistics, sys
v = [float(x) for x in sys.stdin.read().split() if x != "NaN"]
r, q, n = sys.argv[1:]
if v:
    print(f"| {r} | {q} | {statistics.median(v):.0f} | {min(v):.0f} | {max(v):.0f} | {len(v)}/{n} |")
else:
    print(f"| {r} | {q} | failed | | | 0/{n} |")
' "$r" "$q" "$runs"
  done
done
echo "raw: $csv"
