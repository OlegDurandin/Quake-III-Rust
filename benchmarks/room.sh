#!/bin/bash
# room.sh [renderers] [qualities] [runs] [extra] -- FPS in the reference room
# (stage 4) at the target resolution of AUDIT.md (2560x1440 on a 2x Retina
# display), as benchmarks/renderers.sh does for `demo four`: `timedemo 1`
# of a demo that stands 4 seconds at each camera point of
# tools/parity/views/refroom.txt, vsync and the frame cap off, a fresh
# profile per run.
#
#   renderers   default "wgpu next"
#   qualities   r_quality levels, default "0 2 3"
#   runs        measured runs per cell, default 5
#   extra       cvars for every run
#
# Builds the room (target/refroom) and records the demo
# (target/refroom/quake3/baseq3/demos/roombench.dm_68) when missing; delete
# them to make them again. One warm-up run per cell is not counted. Needs
# AC power, the retail data in ../Quake-III-Arena/build (the game's own
# files) and a release build of quake3 and refroom.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
renderers=${1:-wgpu next}; qualities=${2:-0 2 3}; runs=${3:-5}; extra=${4:-}
base="$root/../Quake-III-Arena/build"
[[ -f $base/baseq3/pak0.pk3 ]] || { echo "no retail data in $base" >&2; exit 1; }
if ! pmset -g batt | grep -q 'AC Power'; then
  [[ ${Q3_BENCH_ALLOW_BATTERY:-} == 1 ]] || { echo 'Connect AC power' >&2; exit 1; }
  echo "WARNING: on battery, the numbers below are not results" >&2
fi
bin="$root/target/release/quake3"
room="$root/target/refroom/quake3"
[[ -f $room/baseq3/maps/refroom.bsp ]] || "$root/target/release/refroom" "$root/target/refroom" > /dev/null
out="$root/target/bench"; mkdir -p "$out"

common=(+set fs_basepath "$base" +set com_introplayed 1 +set r_fullscreen 0 +set r_mode -1
  +set r_customwidth 1280 +set r_customheight 720 +set r_swapInterval 0 +set in_mouse 0 +set s_volume 0
  +set vm_game 0 +set vm_cgame 0 +set vm_ui 0 +set sv_pure 0)

demo="$room/baseq3/demos/roombench.dm_68"
if [[ ! -f $demo ]]; then
  home=$(mktemp -d "$out/home.XXXXXX"); mkdir -p "$home/baseq3"
  cp -R "$room/baseq3/." "$home/baseq3/"
  {
    echo "set cg_draw2D 0"; echo "set cg_drawGun 0"; echo "set com_maxfps 125"
    echo "devmap refroom"; echo "wait 300"; echo "god"; echo "noclip"; echo "notarget"
    first=$(grep -v '^#' "$root/tools/parity/views/refroom.txt" | grep -m1 .)
    echo "setviewpos $first"; echo "wait 100"; echo "record roombench"
    while read -r x y z yaw; do
      [[ -z $x || $x == \#* ]] && continue
      echo "setviewpos $x $y $z $yaw"; echo "wait 500"
    done < "$root/tools/parity/views/refroom.txt"
    echo "stop"; echo "wait 20"; echo "quit"
  } > "$home/baseq3/rec.cfg"
  perl -e 'alarm 300; exec @ARGV' "$bin" --no-focus "${common[@]}" +set fs_homepath "$home" +set cl_renderer wgpu +set r_quality 0 +exec rec.cfg > "$home/log" 2>&1 || true
  mkdir -p "$(dirname "$demo")"
  cp "$home/baseq3/demos/roombench.dm_68" "$demo" || { echo "recording failed, see $home/log" >&2; exit 1; }
  rm -rf "$home"
fi

one() { # renderer quality -> fps
  local home; home=$(mktemp -d "$out/home.XXXXXX"); mkdir -p "$home/baseq3"
  cp -R "$room/baseq3/." "$home/baseq3/"
  # The demo plays twice and the faster play counts: the first one also
  # warms the pipeline caches.
  printf '%s\n' 'set timedemo 1' 'set second "set nextdemo quit; demo roombench"' \
    'set nextdemo "vstr second"' 'demo roombench' > "$home/baseq3/td.cfg"
  perl -e 'alarm 300; exec @ARGV' "$bin" --no-focus "${common[@]}" +set fs_homepath "$home" +set com_maxfps 0 \
    +set cl_renderer "$1" +set r_quality "$2" $extra +exec td.cfg > "$home/log" 2>&1 || true
  local fps; fps=$(grep -oE '[0-9.]+ fps' "$home/log" | cut -d' ' -f1 | sort -g | tail -1)
  rm -rf "$home"
  echo "${fps:-NaN}"
}

# macOS now and then holds a fresh window to the display's 120 Hz for the
# whole life of the process (ProMotion), whatever the swap interval: such
# runs read 115..125 fps. When another run of the same cell is clearly
# faster (over 150 fps), they are held runs, not the renderer's cost, and
# are left out and counted in the "held" column.
echo "| renderer | r_quality | median fps | min | max | runs | held |"
echo "|---|---|---:|---:|---:|---:|---:|"
for r in $renderers; do
  for q in $qualities; do
    one "$r" "$q" > /dev/null
    vals=()
    for i in $(seq 1 "$runs"); do vals+=("$(one "$r" "$q")"); done
    printf '%s\n' "${vals[@]}" | /usr/bin/python3 -I -c '
import statistics, sys
v = [float(x) for x in sys.stdin.read().split() if x != "NaN"]
r, q, n = sys.argv[1:]
held = [x for x in v if 115 <= x <= 125] if v and max(v) > 150 else []
v = [x for x in v if x not in held]
if v:
    print(f"| {r} | {q} | {statistics.median(v):.0f} | {min(v):.0f} | {max(v):.0f} | {len(v)}/{n} | {len(held)} |")
else:
    print(f"| {r} | {q} | failed | | | 0/{n} | |")
' "$r" "$q" "$runs"
  done
done
