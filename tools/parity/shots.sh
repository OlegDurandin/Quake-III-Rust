#!/bin/bash
# shots.sh <outdir> <renderer> <map> [extra cvars] -- screenshots of <map> from
# the viewpoints in views/<map>.txt (one "x y z yaw" per line), drawn by
# cl_renderer <renderer> (gl or wgpu). Needs the retail data in
# ../Quake-III-Arena/build/baseq3 and a release build of quake3.
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$1; renderer=$2; map=$3; extra=$4
views="$root/tools/parity/views/$map.txt"
[[ -f $views ]] || { echo "no $views"; exit 1; }
home="$root/target/parity/home-$renderer"; mkdir -p "$home/baseq3"
cfg="$home/baseq3/parity.cfg"
{
  echo "set cg_drawGun 0"; echo "set cg_draw2D 0"; echo "set com_maxfps 60"; echo "set cg_bobup 0"; echo "set cg_bobpitch 0"; echo "set cg_bobroll 0"
  echo "devmap $map"; echo "wait 300"; echo "set fixedtime 16"; echo "god"; echo "noclip"; echo "notarget"
  # the player may spawn after the first setviewpos and undo it: settle on
  # the first point before the first shot
  first=$(grep -v '^#' "$views" | grep -m1 .)
  echo "setviewpos $first"; echo "wait 120"
  while read -r x y z yaw; do
    [[ -z $x || $x == \#* ]] && continue
    echo "setviewpos $x $y $z $yaw"; echo "wait 60"; echo "screenshot"; echo "wait 10"
  done < "$views"
  echo "wait 30"; echo "quit"
} > "$cfg"
stamp="$home/stamp"; touch "$stamp"
"$root/target/release/quake3" +set fs_basepath "$root/../Quake-III-Arena/build" +set fs_homepath "$home" \
  +set r_fullscreen 0 +set r_mode 3 +set vm_game 0 +set vm_cgame 0 +set vm_ui 0 +set sv_pure 0 \
  +set cl_renderer "$renderer" +set r_quality 0 $extra +exec parity.cfg > "$home/run.log" 2>&1 || true
mkdir -p "$out"; rm -f "$out"/*.tga; i=0
for f in $(find "$home" -path '*screenshots*' -newer "$stamp" -name '*.tga' | sort); do
  i=$((i+1)); cp "$f" "$out/$(printf %02d $i).tga"
done
echo "$i shots in $out"
