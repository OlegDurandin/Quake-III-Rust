#!/bin/bash
# Times the C and the Rust map compilers on the same maps, stage by stage,
# and checks that they write identical files.
#
#   bash tools/map/bench.sh map.map...
#
# Needs the C tools (bash tools/map/build-c-tools.sh) and a prepared work
# directory (bash tools/map/compile-map.sh, which also builds the Rust tools).
# Each tool set compiles in its own copy of the work directory under
# target/map-bench, with default threads (all cores). Prints a Markdown
# table: wall time and peak memory per stage, and whether the outputs match.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
work=${Q3_WORK:-$root/target/maps/quake3/baseq3}
c_tools=${Q3_C_TOOLS:-$root/target/map-tools/bin}
rust_tools=${Q3_TOOLS:-$root/target/release}
light_args=${LIGHT_ARGS:--extra}
bench=$root/target/map-bench
for t in "$c_tools" "$rust_tools"; do
    [[ -x $t/q3map && -x $t/bspc ]] || { echo "no q3map/bspc in $t" >&2; exit 1; }
done

# run <log> <cmd...>: prints "seconds peak_MiB"
run() {
    local log=$1; shift
    local t0 t1
    t0=$(/usr/bin/python3 -I -c 'import time; print(time.time())')
    /usr/bin/time -l "$@" >"$log" 2>"$log.time"
    t1=$(/usr/bin/python3 -I -c 'import time; print(time.time())')
    local rss
    rss=$(awk '/maximum resident set size/ {print $1}' "$log.time")
    /usr/bin/python3 -I -c "import sys; print(f'{float(sys.argv[2]) - float(sys.argv[1]):.1f} {int(sys.argv[3]) / 1048576:.0f}')" "$t0" "$t1" "$rss"
}

echo "| Map | Stage | C time, s | Rust time, s | Speed-up | C peak, MiB | Rust peak, MiB | Output |"
echo "|-----|-------|----------:|-------------:|---------:|------------:|---------------:|--------|"
for map in "$@"; do
    m=$(basename "$map" .map)
    for side in c rust; do
        d=$bench/$side/quake3/baseq3
        mkdir -p "$d/maps"
        for sub in scripts textures models env; do
            [[ -e $work/$sub && ! -e $d/$sub ]] && ln -s "$work/$sub" "$d/$sub"
        done
        rm -f "$d/maps/$m".*
        cp "$map" "$d/maps/$m.map"
    done
    for stage in bsp vis light aas; do
        case $stage in
            bsp) args=("$m.map"); files=("$m.bsp" "$m.prt") ;;
            vis) args=(-vis "$m.bsp"); files=("$m.bsp") ;;
            # shellcheck disable=SC2206
            light) args=(-light $light_args "$m.bsp"); files=("$m.bsp") ;;
            aas) args=(-bsp2aas "$m.bsp"); files=("$m.aas") ;;
        esac
        tool=q3map; [[ $stage == aas ]] && tool=bspc
        read -r ct cm < <(cd "$bench/c/quake3/baseq3/maps" && run "$m.$stage.log" "$c_tools/$tool" "${args[@]}")
        read -r rt rm < <(cd "$bench/rust/quake3/baseq3/maps" && run "$m.$stage.log" "$rust_tools/$tool" "${args[@]}")
        same=identical
        for f in "${files[@]}"; do
            cmp -s "$bench/c/quake3/baseq3/maps/$f" "$bench/rust/quake3/baseq3/maps/$f" || same=differs
        done
        label=$stage; [[ $stage == light ]] && label="light $light_args"
        speed=$(/usr/bin/python3 -I -c "import sys; print(f'{float(sys.argv[1]) / max(float(sys.argv[2]), 0.05):.2f}x')" "$ct" "$rt")
        echo "| $m | $label | $ct | $rt | $speed | $cm | $rm | $same |"
    done
done
