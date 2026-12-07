#!/bin/bash
# Build the arm64 Finder application using Apple's packaging tools.
set -euo pipefail

cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
target=aarch64-apple-darwin
cargo build --locked --release --target "$target" -p quake3 --bin quake3
build_dir=${CARGO_TARGET_DIR:-target}
app="$build_dir/Quake3-Rust.app"
work=$(mktemp -d "$build_dir/.quake3-bundle.XXXXXXXX")
cleanup() {
    if [[ -d "$work/previous.app" && ! -e "$app" ]]; then
        mv "$work/previous.app" "$app" || return 1
    fi
    rm -rf "$work"
}
trap cleanup EXIT
contents="$work/Quake3-Rust.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$work/Icon.iconset"
install -m 755 "$build_dir/$target/release/quake3" "$contents/MacOS/quake3"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ $scale == 2 ]]; then suffix="@2x"; fi
        pixels=$((size * scale))
        /usr/bin/sips -z "$pixels" "$pixels" packaging/macos/icon.png --out "$work/Icon.iconset/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
/usr/bin/iconutil -c icns "$work/Icon.iconset" -o "$contents/Resources/Icon.icns"
cp packaging/macos/Info.plist "$contents/Info.plist"
/usr/bin/plutil -lint "$contents/Info.plist"
/usr/bin/codesign --force --sign - "$work/Quake3-Rust.app"
/usr/bin/codesign --verify --strict "$work/Quake3-Rust.app"
# Replace only a bundle produced by this script.
if [[ -e "$app" ]]; then
    [[ $(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Contents/Info.plist") == org.quake3rust.Quake3 ]] || exit 1
    mv "$app" "$work/previous.app"
fi
mv "$work/Quake3-Rust.app" "$app"
echo "$app"
