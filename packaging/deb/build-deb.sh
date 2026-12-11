#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="${1:-1.0.0}"
ARCH="$(dpkg --print-architecture)"
STAGE_DIR="$ROOT_DIR/target/deb-stage/linuxdm_${VERSION}_${ARCH}"

echo "Building LinuxDM .deb package v${VERSION} (${ARCH})..."
if command -v bun >/dev/null 2>&1; then
  (cd "$ROOT_DIR/app" && bun install && bun run build)
else
  (cd "$ROOT_DIR/app" && npm ci && npm run build)
fi
(cd "$ROOT_DIR" && cargo build --release --workspace)

rm -rf "$STAGE_DIR"
mkdir -p \
  "$STAGE_DIR/DEBIAN" \
  "$STAGE_DIR/usr/bin" \
  "$STAGE_DIR/usr/share/applications" \
  "$STAGE_DIR/usr/share/icons/hicolor/128x128/apps" \
  "$STAGE_DIR/etc/opt/chrome/native-messaging-hosts" \
  "$STAGE_DIR/etc/chromium/native-messaging-hosts" \
  "$STAGE_DIR/etc/opt/edge/native-messaging-hosts" \
  "$STAGE_DIR/usr/lib/mozilla/native-messaging-hosts"

install -m 0755 "$ROOT_DIR/target/release/linuxdm-app" "$STAGE_DIR/usr/bin/linuxdm-app"
install -m 0755 "$ROOT_DIR/target/release/linuxdm" "$STAGE_DIR/usr/bin/linuxdm"
install -m 0755 "$ROOT_DIR/target/release/linuxdm-host" "$STAGE_DIR/usr/bin/linuxdm-host"
install -m 0644 "$ROOT_DIR/packaging/linuxdm.desktop" "$STAGE_DIR/usr/share/applications/linuxdm.desktop"
install -m 0644 "$ROOT_DIR/app/src-tauri/icons/128x128.png" "$STAGE_DIR/usr/share/icons/hicolor/128x128/apps/linuxdm.png"

# Install system-wide native messaging manifests (Section 5.5 & Appendix B)
install -m 0644 "$ROOT_DIR/packaging/native-messaging/com.linuxdm.host.chromium.json" \
  "$STAGE_DIR/etc/opt/chrome/native-messaging-hosts/com.linuxdm.host.json"
install -m 0644 "$ROOT_DIR/packaging/native-messaging/com.linuxdm.host.chromium.json" \
  "$STAGE_DIR/etc/chromium/native-messaging-hosts/com.linuxdm.host.json"
install -m 0644 "$ROOT_DIR/packaging/native-messaging/com.linuxdm.host.chromium.json" \
  "$STAGE_DIR/etc/opt/edge/native-messaging-hosts/com.linuxdm.host.json"
install -m 0644 "$ROOT_DIR/packaging/native-messaging/com.linuxdm.host.firefox.json" \
  "$STAGE_DIR/usr/lib/mozilla/native-messaging-hosts/com.linuxdm.host.json"

# Work out the exact shared-library packages the binaries need (apt installs them).
SHLIB_DIR="$(mktemp -d)"
trap 'rm -rf "$SHLIB_DIR"' EXIT
mkdir -p "$SHLIB_DIR/debian"
printf 'Source: linuxdm\n\nPackage: linuxdm\nArchitecture: any\n' > "$SHLIB_DIR/debian/control"
SHLIB_DEPENDS="$(cd "$SHLIB_DIR" && dpkg-shlibdeps -O \
  "$STAGE_DIR/usr/bin/linuxdm-app" "$STAGE_DIR/usr/bin/linuxdm" "$STAGE_DIR/usr/bin/linuxdm-host" 2>/dev/null \
  | sed -n 's/^shlibs:Depends=//p')"
if [ -z "$SHLIB_DEPENDS" ]; then
  echo "dpkg-shlibdeps failed; falling back to the minimal dependency list" >&2
  SHLIB_DEPENDS="libwebkit2gtk-4.1-0, libgtk-3-0, libdbus-1-3"
fi

cat > "$STAGE_DIR/DEBIAN/control" <<EOF
Package: linuxdm
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${ARCH}
Depends: ${SHLIB_DEPENDS}
Recommends: ffmpeg
Suggests: yt-dlp
Maintainer: LinuxDM Contributors <maintainers@linuxdm.org>
Description: Multi-connection download manager for Linux with browser integration
 LinuxDM accelerates HTTP/HTTPS downloads with dynamic segmentation, reliable
 resuming, queueing, scheduling, speed limits, and seamless browser capture.
EOF

OUT_DEB="$ROOT_DIR/target/linuxdm_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$STAGE_DIR" "$OUT_DEB"
echo "Created: $OUT_DEB"
