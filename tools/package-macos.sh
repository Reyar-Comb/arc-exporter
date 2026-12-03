#!/bin/sh
# Produce one movable CLI. dyld can use either Homebrew's FFmpeg 8 or compatible
# libraries under DYLD_LIBRARY_PATH. No signing identity is needed for local use.
set -eu

case "${1:-}" in
    ""|--archive) ;;
    *) echo "Usage: $0 [--archive]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
cargo build --release --locked

mkdir -p dist
staged=$(mktemp dist/.arc-exporter.XXXXXXXX)
trap 'rm -f "$staged"' EXIT
cp target/release/arc-exporter "$staged"
chmod 755 "$staged"

otool -L "$staged" | awk '$1 ~ /\/lib(avcodec|avfilter|avformat|avutil|swresample|swscale)\.[0-9]+\.dylib$/ {print $1}' |
    while IFS= read -r library; do
        install_name_tool -change "$library" "@rpath/${library##*/}" "$staged"
    done

case "$(uname -m)" in
    arm64) prefix=/opt/homebrew ;;
    *) prefix=/usr/local ;;
esac
install_name_tool -add_rpath "$prefix/opt/ffmpeg@8/lib" \
    -add_rpath "$prefix/opt/ffmpeg/lib" -add_rpath '@executable_path/../lib' "$staged"

codesign --force --sign - "$staged"
codesign --verify "$staged"
mv -f "$staged" dist/arc-exporter

[ "${1:-}" = --archive ] || exit 0

archive="arc-exporter-macos-$(uname -m).tar.gz"
cp tools/arc-exporter-import dist/
COPYFILE_DISABLE=1 tar -czf "dist/$archive" -C dist arc-exporter arc-exporter-import
(cd dist && shasum -a 256 "$archive" > "$archive.sha256")
