#!/bin/bash
# Builds the C q3map and bspc from the GPL Quake III source for macOS arm64.
# They are the reference for the q3-map parity tests (which look for
# target/map-tools/bin/{q3map,bspc}); maps are built with the Rust tools.
#
#   bash tools/map/build-c-tools.sh
#
# The sources are copied from $Q3_SRC (default ../Quake-III-Arena) into
# target/map-tools/src and patched there; the original tree is left as is.
# Binaries: target/map-tools/bin/{q3map,bspc}.
#
# Fixes for a 64-bit build (the 1999 code assumes 32-bit pointers):
# - q3map/light_trace.c InitTrace: align the node array through intptr_t,
#   not int (the truncated pointer crashed -light).
# - bspc/l_bsp_hl.c FastChecksum: GCC lvalue cast replaced by a local.
# - q3map/tjunction.c: MAX_ORIGINAL_EDGES and MAX_EDGE_LINES 0x10000 -> 0x40000
#   (compiler-side arrays; large outdoor maps have more edges).
# - code/bspc/q3files.h: Q3_MAX_MAP_PLANES and Q3_MAX_MAP_BRUSHSIDES
#   0x10000 -> 0x20000, q3map's own limits (past them bspc overran
#   q3_dbrushsidetextured and died with a bus error).
# - common/threads.c: tools/map/threads-posix.c adds a pthreads version of
#   the Win32 worker pool; the stock build is single-threaded off Windows.
# compat.h supplies the missing POSIX names (getwd, strlwr, CLK_TCK,
# malloc.h).
set -euo pipefail

cd "$(dirname "$0")/../.."
root=$PWD
src=${Q3_SRC:-$root/../Quake-III-Arena}
base=$root/target/map-tools
rm -rf "$base/src" "$base/obj"
mkdir -p "$base/src" "$base/obj/q3map" "$base/obj/bspc" "$base/bin" "$base/shim"
cp -R "$src/q3map" "$src/common" "$src/libs" "$src/code" "$base/src/"
echo '#include <stdlib.h>' >"$base/shim/malloc.h"
compat="-include $root/tools/map/compat.h -I$base/shim"

perl -pi -e 's/\(\(\(int\)tnodes \+ 31\)&~31\)/(((intptr_t)tnodes + 31) & ~(intptr_t)31)/' "$base/src/q3map/light_trace.c"
grep -q intptr_t "$base/src/q3map/light_trace.c"
perl -0pi -e 's/\tint\tchecksum = 0;\n\n\twhile\( bytes-- \)  \n\t\tchecksum = \(checksum << 4\) \^ \*\(\(char \*\)buffer\)\+\+;/\tint\tchecksum = 0;\n\tchar\t*p = (char *)buffer;\n\n\twhile( bytes-- )\n\t\tchecksum = (checksum << 4) ^ *p++;/' "$base/src/code/bspc/l_bsp_hl.c"
grep -q 'char	\*p = (char \*)buffer' "$base/src/code/bspc/l_bsp_hl.c"
perl -pi -e 's/^(#define\s+MAX_(ORIGINAL_EDGES|EDGE_LINES)\s+)0x10000/${1}0x40000/' "$base/src/q3map/tjunction.c"
[ "$(grep -c 0x40000 "$base/src/q3map/tjunction.c")" = 2 ]
perl -pi -e 's/^(#define\s+Q3_MAX_MAP_(PLANES|BRUSHSIDES)\s+)0x10000/${1}0x20000/' "$base/src/code/bspc/q3files.h"
[ "$(grep -cE 'Q3_MAX_MAP_(PLANES|BRUSHSIDES)\s+0x20000' "$base/src/code/bspc/q3files.h")" = 2 ]
perl -0pi -e 'BEGIN { local $/; open F, "<", shift @ARGV or die; $p = <F> } s/\n#ifndef USED\n/\n$p#ifndef USED\n/' \
    "$root/tools/map/threads-posix.c" "$base/src/common/threads.c"
grep -q pthread_create "$base/src/common/threads.c"

# q3map: the files of q3map/makefile plus the ones it links in later
cd "$base/src/q3map"
for f in fog brush tjunction vis visflow light lightmaps patch mesh nodraw glfile leakfile map portals \
         prtfile bsp surface shaders tree writebsp facebsp misc_model light_trace brush_primit terrain \
         lightv soundv; do
    clang -c -O2 -w $compat -I../common -I../libs -o "$base/obj/q3map/$f.o" "$f.c"
done
for f in bspfile cmdlib mathlib polylib aselib imagelib scriplib threads mutex; do
    clang -c -O2 -w $compat -I../common -I../libs -o "$base/obj/q3map/c_$f.o" "../common/$f.c"
done
clang -o "$base/bin/q3map" "$base"/obj/q3map/*.o -lm -lpthread 2>&1 | grep -v 'reducing alignment' || true

# bspc: the object list of code/bspc/makefile
cd "$base/src/code/bspc"
for f in $(grep -oE '^\s*[a-z_./0-9]+\.o' makefile | tr -d ' \t' | sed 's/\.o$/.c/' | grep -v '^\.c' | sort -u); do
    clang -c -O2 -w -std=gnu89 -Wno-implicit-function-declaration -Wno-int-conversion \
        -Dstricmp=strcasecmp -DLINUX -DBSPC $compat -o "$base/obj/bspc/$(echo "$f" | tr '/.' '__').o" "$f"
done
clang -o "$base/bin/bspc" "$base"/obj/bspc/*.o -lm -lpthread 2>&1 | grep -v 'reducing alignment' || true
ls -la "$base/bin"
