#!/bin/bash
# compare.sh <map> [renderers] [extra cvars] -- before/after screenshots of
# <map> from the camera points of views/<map>.txt, at 2560x1440 (the
# target of AUDIT.md: a 1280x720-point window on a 2x Retina display).
#
#   renderers   default "gl wgpu next"
#   extra       cvars for every run, e.g. "+set r_quality 2"
#
# Each renderer is shot once, and the first one a second time to measure
# the run-to-run noise (rotating items, animated textures and the sky move
# with the clock): a difference between renderers within that noise is
# no difference. Prints each pair's differences and writes
# target/parity/<map>/sheet.png, one row per camera point and one column
# per renderer, for review.
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
map=$1; renderers=${2:-gl wgpu next}; extra=$3
[[ -n $map ]] || { sed -n '2,16p' "$0"; exit 2; }
out="$root/target/parity/$map"
size="+set r_mode -1 +set r_customwidth 1280 +set r_customheight 720"
rm -rf "$out"; mkdir -p "$out"
cols=()
for r in $renderers; do
  bash "$root/tools/parity/shots.sh" "$out/$r" "$r" "$map" "$size $extra"
  cols+=("$out/$r")
done
first=${renderers%% *}
bash "$root/tools/parity/shots.sh" "$out/$first-again" "$first" "$map" "$size $extra"
echo "== noise: $first vs $first-again"
/usr/bin/python3 -I "$root/tools/parity/tgadiff.py" "$out/$first" "$out/$first-again" | tail -1
for r in $renderers; do
  [[ $r == "$first" ]] && continue
  echo "== $first vs $r"
  /usr/bin/python3 -I "$root/tools/parity/tgadiff.py" "$out/$first" "$out/$r" "$out/heat-$r"
done
/usr/bin/python3 -I "$root/tools/parity/sheet.py" "$out/sheet.png" 4 "${cols[@]}"
