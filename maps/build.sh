#!/bin/bash
# Builds the project's original maps (maps/mapgen.py) into BSP + AAS files.
#
#   bash maps/build.sh
#
# Needs q3map and bspc built from the GPL Quake III source (see
# maps/README.md) and the retail paks in $Q3_BASEQ3 (default:
# ../Quake-III-Arena/build/baseq3), whose shader scripts and textures q3map
# reads. Everything is extracted under target/maps; nothing from the paks
# is written into the repository. Output: target/maps/out/baseq3/maps/.
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
tools=${Q3_TOOLS:-$root/target/map-tools/bin}
paks=${Q3_BASEQ3:-$root/../Quake-III-Arena/build/baseq3}
# q3map finds its game directory from a ".../quake3/baseq3/..." path
work=$root/target/maps/quake3/baseq3
out=$root/target/maps/out/baseq3/maps

mkdir -p "$work/maps" "$out"
if [[ ! -f $work/scripts/shaderlist.txt ]]; then
    (cd "$work" && for p in "$paks"/pak*.pk3; do unzip -qo "$p" 'scripts/*' 'textures/*' 'env/*' || true; done)
    ls "$work"/scripts/*.shader | sed 's#.*/##; s#\.shader$##' >"$work/scripts/shaderlist.txt"
fi
# q3map reads only TGA outside Windows (LoadShaderImage); give it TGA copies
# of the JPEG textures for their size and average colour
if [[ ! -f $work/.tga-done ]]; then
    find "$work/textures" -name '*.jpg' | while read -r j; do
        t=${j%.jpg}.tga
        [[ -f $t ]] || /usr/bin/sips -s format tga "$j" --out "$t" >/dev/null 2>&1 || true
    done
    touch "$work/.tga-done"
fi

# our own shaders (tinted retail images) for q3map
cp maps/scripts/rq3maps.shader "$work/scripts/"
grep -qx rq3maps "$work/scripts/shaderlist.txt" || echo rq3maps >>"$work/scripts/shaderlist.txt"

# our own textures (generated, so nothing binary in the repo)
/usr/bin/python3 -I maps/tools/facade.py "$work/textures/rq3"
mkdir -p "$root/target/maps/out/baseq3/textures/rq3"
cp "$work/textures/rq3/facade.tga" "$root/target/maps/out/baseq3/textures/rq3/"
/usr/bin/python3 -I maps/mapgen.py "$work/maps"
cd "$work/maps"
for m in rq3dm1 rq3dm2 rq3dm3; do
    "$tools/q3map" "$m.map" >"$m.bsp.log"
    if grep -qi leak "$m.bsp.log"; then echo "$m leaks, see $work/maps/$m.bsp.log" >&2; exit 1; fi
    "$tools/q3map" -vis "$m.bsp" >"$m.vis.log"
    "$tools/q3map" -light -extra "$m.bsp" >"$m.light.log"
    "$tools/bspc" -bsp2aas "$m.bsp" >"$m.aas.log"
    cp "$m.bsp" "$m.aas" "$out/"
    echo "$out/$m.bsp"
done

# a pak for the game directory: maps, bot navigation and the menu entry
pk3=$root/target/maps/out/baseq3/zz-rq3maps.pk3
rm -f "$pk3"
(cd "$root/target/maps/out/baseq3" && zip -qr "$pk3" maps textures)
(cd "$root/maps" && zip -qr "$pk3" scripts/rq3maps.arena scripts/rq3maps.shader)
echo "$pk3"
