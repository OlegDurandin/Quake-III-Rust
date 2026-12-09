#!/bin/bash
# Compiles Quake III .map files with the Rust q3map and bspc (crate q3-map):
# BSP, vis, light, then the bot navigation file (.aas).
#
#   bash tools/map/compile-map.sh [-s extra.shader]... [-o outdir] [file.map]...
#
#   -s FILE   a shader script of your own; copied into the work game
#             directory and added to its shaderlist.txt (repeatable)
#   -o DIR    where the .bsp and .aas go (default target/maps/out/baseq3/maps)
#
# Environment:
#   Q3_BASEQ3    retail baseq3 with pak*.pk3 (default ../Quake-III-Arena/build/baseq3)
#   Q3_TOOLS     directory with q3map and bspc (default: cargo build --release)
#   Q3_WORK      work game directory; its path must contain quake3/baseq3,
#                which q3map uses to find the game directory
#                (default target/maps/quake3/baseq3)
#   LIGHT_ARGS   options for the light stage (default -extra)
#
# q3map reads shaders and textures from the work directory: on first use the
# shader scripts and textures are extracted there from the retail paks, and
# JPEG textures get TGA copies (q3map loads only TGA outside Windows). Maps
# may already live in $Q3_WORK/maps (generated there, with their own
# textures or models next to them); others are copied in. With no .map
# arguments the script only prepares the work directory.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
paks=${Q3_BASEQ3:-$root/../Quake-III-Arena/build/baseq3}
work=${Q3_WORK:-$root/target/maps/quake3/baseq3}
out=$root/target/maps/out/baseq3/maps
light_args=${LIGHT_ARGS:--extra}
shaders=()
while getopts "s:o:" opt; do
    case $opt in
        s) shaders+=("$(cd "$(dirname "$OPTARG")" && pwd)/$(basename "$OPTARG")") ;;
        o) out=$OPTARG ;;
        *) sed -n '2,12p' "$0" >&2; exit 2 ;;
    esac
done
shift $((OPTIND - 1))
[[ $work == */quake3/baseq3 ]] || { echo "Q3_WORK must end in quake3/baseq3: $work" >&2; exit 2; }

if [[ -n ${Q3_TOOLS:-} ]]; then
    tools=$Q3_TOOLS
else
    cargo build --release -q -p q3-map --bins --manifest-path "$root/Cargo.toml"
    tools=$root/target/release
fi

mkdir -p "$work/maps" "$out"
if [[ ! -f $work/scripts/shaderlist.txt ]]; then
    ls "$paks"/pak*.pk3 >/dev/null || { echo "no pak*.pk3 in $paks (set Q3_BASEQ3)" >&2; exit 1; }
    (cd "$work" && for p in "$paks"/pak*.pk3; do unzip -qo "$p" 'scripts/*' 'textures/*' 'env/*' || true; done)
    ls "$work"/scripts/*.shader | sed 's#.*/##; s#\.shader$##' >"$work/scripts/shaderlist.txt"
fi
if [[ ! -f $work/.tga-done ]]; then
    find "$work/textures" -name '*.jpg' | while read -r j; do
        t=${j%.jpg}.tga
        [[ -f $t ]] || /usr/bin/sips -s format tga "$j" --out "$t" >/dev/null 2>&1 || true
    done
    touch "$work/.tga-done"
fi
for s in ${shaders[@]+"${shaders[@]}"}; do
    cp "$s" "$work/scripts/"
    name=$(basename "$s" .shader)
    grep -qx "$name" "$work/scripts/shaderlist.txt" || echo "$name" >>"$work/scripts/shaderlist.txt"
done

for map in "$@"; do
    m=$(basename "$map" .map)
    [[ $map -ef $work/maps/$m.map ]] || cp "$map" "$work/maps/$m.map"
    cd "$work/maps"
    echo "== $m"
    "$tools/q3map" "$m.map" >"$m.bsp.log"
    if grep -qi leak "$m.bsp.log"; then echo "$m leaks, see $work/maps/$m.bsp.log and $m.lin" >&2; exit 1; fi
    "$tools/q3map" -vis "$m.bsp" >"$m.vis.log"
    # shellcheck disable=SC2086
    "$tools/q3map" -light $light_args "$m.bsp" >"$m.light.log"
    "$tools/bspc" -bsp2aas "$m.bsp" >"$m.aas.log"
    cp "$m.bsp" "$m.aas" "$out/"
    echo "$out/$m.bsp"
done
