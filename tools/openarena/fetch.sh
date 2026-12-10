#!/usr/bin/env bash
# Download OpenArena 0.8.8 and unpack its game data (baseoa) for the Rust
# engine. The assets are not stored in this repository: they are large
# (~430 MB) and carry their own licences (see baseoa's COPYING/CREDITS).
#
#   tools/openarena/fetch.sh [destdir]      default: ../OpenArena
#
# Afterwards run the engine with
#   cargo run --release -p quake3 --bin quake3 -- \
#     +set fs_basepath <destdir> +set fs_basegame baseoa
set -euo pipefail

VERSION=0.8.8
URL="http://download.tuxfamily.org/openarena/rel/088/openarena-$VERSION.zip"
SHA256=5a8faf7f5b51f351b0a1618c06b6b98a5f1a6758f1d39818de2c87df2a0bac4a

here="$(cd "$(dirname "$0")" && pwd)"
dest="${1:-$here/../../../OpenArena}"
mkdir -p "$dest"
dest="$(cd "$dest" && pwd)"
zip="$dest/openarena-$VERSION.zip"

# The mirrors are slow per connection (~50 KB/s), so the file is fetched
# in PARTS byte ranges at once, spread over the mirrors.
MIRRORS=(
  "$URL"
  "https://pilotfiber.dl.sourceforge.net/project/oarena/openarena-$VERSION.zip"
  "https://deac-fra.dl.sourceforge.net/project/oarena/openarena-$VERSION.zip"
  "https://netix.dl.sourceforge.net/project/oarena/openarena-$VERSION.zip"
)
SIZE=425189255
PARTS="${PARTS:-32}"

if [ ! -f "$zip" ]; then
  echo "downloading openarena-$VERSION.zip ($SIZE bytes) in $PARTS parts"
  parts="$dest/.parts"
  mkdir -p "$parts"
  chunk=$(( (SIZE + PARTS - 1) / PARTS ))
  pids=()
  for ((i = 0; i < PARTS; i++)); do
    from=$(( i * chunk )); to=$(( from + chunk - 1 ))
    (( to >= SIZE )) && to=$(( SIZE - 1 ))
    out="$parts/$(printf %03d $i)"
    want=$(( to - from + 1 ))
    if [ -f "$out" ] && [ "$(stat -f %z "$out")" -eq "$want" ]; then continue; fi
    url="${MIRRORS[$(( i % ${#MIRRORS[@]} ))]}"
    curl -fsSL --retry 10 --retry-all-errors -A "q3-fetch/0.1" -r "$from-$to" -o "$out" "$url" &
    pids+=($!)
  done
  for p in "${pids[@]}"; do wait "$p"; done
  cat "$parts"/* > "$zip.part"
  mv "$zip.part" "$zip"
  rm -rf "$parts"
fi

echo "checking sha256"
echo "$SHA256  $zip" | shasum -a 256 -c -

# Only the game data and its licence files; the bundled C binaries are
# not needed.
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
unzip -q "$zip" "openarena-$VERSION/baseoa/*" "openarena-$VERSION/*.txt" \
  "openarena-$VERSION/COPYING*" "openarena-$VERSION/CREDITS*" -d "$tmp" 2>/dev/null || true
rm -rf "$dest/baseoa"
mv "$tmp/openarena-$VERSION/baseoa" "$dest/baseoa"
find "$tmp/openarena-$VERSION" -maxdepth 1 -type f -exec mv {} "$dest/" \;

echo "OpenArena $VERSION data in $dest/baseoa:"
ls -l "$dest/baseoa"
