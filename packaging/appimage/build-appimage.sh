#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
APPDIR="$ROOT_DIR/target/LinuxDM.AppDir"

echo "Preparing LinuxDM AppImage AppDir..."
(cd "$ROOT_DIR/app" && npm ci && npm run build)
(cd "$ROOT_DIR" && cargo build --release --workspace)

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/128x128/apps"

install -m 0755 "$ROOT_DIR/target/release/linuxdm-app" "$APPDIR/usr/bin/linuxdm-app"
install -m 0755 "$ROOT_DIR/target/release/linuxdm" "$APPDIR/usr/bin/linuxdm"
install -m 0755 "$ROOT_DIR/target/release/linuxdm-host" "$APPDIR/usr/bin/linuxdm-host"
install -m 0644 "$ROOT_DIR/packaging/linuxdm.desktop" "$APPDIR/linuxdm.desktop"
install -m 0644 "$ROOT_DIR/app/src-tauri/icons/128x128.png" "$APPDIR/linuxdm.png"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "$0")")"
# First-run convenience: install per-user native messaging host manifests if not present
"$HERE/usr/bin/linuxdm" install-host --host-bin "$HERE/usr/bin/linuxdm-host" >/dev/null 2>&1 || true
exec "$HERE/usr/bin/linuxdm-app" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if command -v appimagetool >/dev/null 2>&1; then
  appimagetool "$APPDIR" "$ROOT_DIR/target/LinuxDM-x86_64.AppImage"
else
  echo "AppDir staged at $APPDIR (install appimagetool to produce the final .AppImage binary)."
fi
