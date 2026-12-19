#!/bin/bash
# roomshots.sh <outdir> <renderer> <r_quality> [extra +set ...] [cfg line] --
# screenshots of the reference room (stage 4) from views/refroom.txt at
# 1280x720, drawn by cl_renderer <renderer>. Builds the room first if
# target/refroom is missing (cargo run -p q3-content --bin refroom). Needs
# the retail data in ../Quake-III-Arena/build/baseq3 for the game's own
# files and a release build of quake3.
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$1; renderer=$2; quality=$3; extra=$4; cfgline=$5
room="$root/target/refroom/quake3"
[[ -f $room/baseq3/maps/refroom.bsp ]] || "$root/target/release/refroom" "$root/target/refroom" > /dev/null
home="$root/target/roomshots/home-$renderer"; rm -rf "$home"; mkdir -p "$home/baseq3"
# the room's files under the home path, as a mod would be
cp -R "$room/baseq3/." "$home/baseq3/"
views="$root/tools/parity/views/refroom.txt"
cfg="$home/baseq3/room.cfg"
{
  echo "set cg_drawGun 0"; echo "set cg_draw2D 0"; echo "set con_notifytime 0"; echo "set com_maxfps 0"; echo "set cg_bobup 0"; echo "set cg_bobpitch 0"; echo "set cg_bobroll 0"
  [[ -n $cfgline ]] && echo "$cfgline"
  echo "devmap refroom"; echo "wait 300"; echo "set fixedtime 16"; echo "god"; echo "noclip"; echo "notarget"
  first=$(grep -v '^#' "$views" | grep -m1 .)
  echo "setviewpos $first"; echo "wait 120"
  while read -r x y z yaw; do
    [[ -z $x || $x == \#* ]] && continue
    echo "setviewpos $x $y $z $yaw"; echo "wait 90"; echo "screenshot"; echo "wait 10"
  done < "$views"
  echo "wait 30"; echo "quit"
} > "$cfg"
"$root/target/release/quake3" +set fs_basepath "$root/../Quake-III-Arena/build" +set fs_homepath "$home" \
  +set r_fullscreen 0 +set r_mode -1 +set r_customwidth 1280 +set r_customheight 720 +set vm_game 0 +set vm_cgame 0 +set vm_ui 0 +set sv_pure 0 \
  +set cl_renderer "$renderer" +set r_quality "$quality" +set r_swapInterval 0 $extra +exec room.cfg > "$home/run.log" 2>&1 || true
mkdir -p "$out"; rm -f "$out"/*.tga; i=0
for f in $(find "$home" -path '*screenshots*' -name '*.tga' | sort); do
  i=$((i+1)); cp "$f" "$out/$(printf %02d $i).tga"
done
echo "$i shots in $out"
