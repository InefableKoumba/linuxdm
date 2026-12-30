#!/usr/bin/env bash
# Regenerate every LinuxDM icon from brand/icon.svg. Needs ImageMagick (`convert`).
#
# The same shapes are drawn inline in app/src/components/BrandMark.tsx and in the extension's
# popup.html, options.html and content.ts: update those too if the mark changes.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/brand/icon.svg"
TAURI="$ROOT/app/src-tauri/icons"
EXT="$ROOT/extension/icons"
WEB="$ROOT/website/img"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TAURI" "$EXT" "$WEB"

convert -background none -density 3072 "$SRC" "$TMP/master.png"

# render <size> <out>: from 128px up, leave a 1/16 margin so the icon sits level with others in
# docks and app grids. Smaller sizes use every pixel.
render() {
  local size="$1" inner="$1"
  if [ "$size" -ge 128 ]; then inner=$((size * 7 / 8)); fi
  convert "$TMP/master.png" -filter Box -resize "${inner}x${inner}" \
    -background none -gravity center -extent "${size}x${size}" -strip -depth 8 "PNG32:$2"
}

render 32 "$TAURI/32x32.png"
render 128 "$TAURI/128x128.png"
render 256 "$TAURI/128x128@2x.png"
render 512 "$TAURI/icon.png"
for s in 16 24 32 48 64 256; do render "$s" "$TMP/ico-$s.png"; done
convert "$TMP"/ico-{16,24,32,48,64,256}.png "$TAURI/icon.ico"

# Linux tray: the mark, plus a dot while downloads are running.
render 64 "$TAURI/tray.png"
convert "$TAURI/tray.png" -fill '#11161e' -draw 'circle 50,50 50,36' \
  -fill '#6ba6ff' -draw 'circle 50,50 50,40' -strip -depth 8 "PNG32:$TAURI/tray-active.png"

for s in 16 48 128; do render "$s" "$EXT/icon-$s.png"; done

cp "$SRC" "$WEB/icon.svg"
convert "$TMP/master.png" -filter Box -resize 180x180 -background '#c8281e' -flatten -strip "$WEB/apple-touch-icon.png"
echo "Icons regenerated."
