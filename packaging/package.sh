#!/usr/bin/env bash
# Build release binaries and package them as a .deb and (if available) an
# AppImage. Run from anywhere; artifacts land in packaging/dist.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/packaging/dist"
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
mkdir -p "$DIST"

echo "==> building Rust workspace ($VERSION)"
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p hyprmcsr -p hyprmcsr-daemon

GUI_BIN=""
if command -v npm >/dev/null 2>&1 && [ -d "$ROOT/apps/gui" ]; then
  echo "==> building GUI (Tauri)"
  (
    cd "$ROOT/apps/gui"
    npm install --no-audit --no-fund
    # Use the Tauri CLI so the release binary embeds the built frontend.
    # A plain `cargo build --release` keeps the dev URL (localhost:1420).
    npx tauri build --no-bundle
  )
  GUI_BIN="$ROOT/apps/gui/src-tauri/target/release/hyprmcsr-gui"
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/hyprmcsr_${VERSION}_${ARCH}"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/applications" \
  "$PKG/usr/share/icons/hicolor/128x128/apps" "$PKG/usr/share/doc/hyprmcsr"

install -m 0755 "$ROOT/target/release/hyprmcsr" "$PKG/usr/bin/hyprmcsr"
install -m 0755 "$ROOT/target/release/hyprmcsr-daemon" "$PKG/usr/bin/hyprmcsr-daemon"
if [ -n "$GUI_BIN" ] && [ -f "$GUI_BIN" ]; then
  install -m 0755 "$GUI_BIN" "$PKG/usr/bin/hyprmcsr-gui"
fi
install -m 0644 "$ROOT/packaging/hyprmcsr.desktop" "$PKG/usr/share/applications/hyprmcsr.desktop"
install -m 0644 "$ROOT/apps/gui/src-tauri/icons/icon.png" \
  "$PKG/usr/share/icons/hicolor/128x128/apps/hyprmcsr.png"
install -m 0644 "$ROOT/README.md" "$PKG/usr/share/doc/hyprmcsr/README.md"
install -m 0644 "$ROOT/docs/CONFIG.md" "$PKG/usr/share/doc/hyprmcsr/CONFIG.md"
install -m 0644 "$ROOT/docs/MIGRATION.md" "$PKG/usr/share/doc/hyprmcsr/MIGRATION.md"

cat > "$PKG/DEBIAN/control" <<EOF
Package: hyprmcsr
Version: $VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Maintainer: hyprmcsr contributors
Depends: hyprland, libwebkit2gtk-4.1-0, libgtk-3-0
Recommends: prismlauncher, pipewire-pulse | pulseaudio-utils, java-runtime
Description: Minecraft speedrunning automation for Hyprland
 Profiles, window modes, Hyprland binds, Hermes state observation,
 SeedQueue wall handling, PrismLauncher integration and session automation
 for Minecraft 1.16.1 speedrunning. Includes a CLI and a Tauri desktop GUI.
EOF

if command -v dpkg-deb >/dev/null 2>&1; then
  dpkg-deb --build --root-owner-group "$PKG" "$DIST/hyprmcsr_${VERSION}_${ARCH}.deb"
  echo "==> wrote $DIST/hyprmcsr_${VERSION}_${ARCH}.deb"
else
  tar -czf "$DIST/hyprmcsr-${VERSION}-${ARCH}.tar.gz" -C "$STAGE" "hyprmcsr_${VERSION}_${ARCH}"
  echo "==> dpkg-deb unavailable; wrote $DIST/hyprmcsr-${VERSION}-${ARCH}.tar.gz"
fi

if command -v appimagetool >/dev/null 2>&1 && [ -n "$GUI_BIN" ]; then
  APPDIR="$STAGE/AppDir"
  mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/128x128/apps"
  install -m 0755 "$GUI_BIN" "$APPDIR/usr/bin/hyprmcsr-gui"
  install -m 0755 "$ROOT/target/release/hyprmcsr" "$APPDIR/usr/bin/hyprmcsr"
  install -m 0755 "$ROOT/target/release/hyprmcsr-daemon" "$APPDIR/usr/bin/hyprmcsr-daemon"
  install -m 0644 "$ROOT/packaging/hyprmcsr.desktop" "$APPDIR/hyprmcsr.desktop"
  cp "$APPDIR/hyprmcsr.desktop" "$APPDIR/usr/share/applications/"
  install -m 0644 "$ROOT/apps/gui/src-tauri/icons/icon.png" "$APPDIR/hyprmcsr.png"
  cp "$APPDIR/hyprmcsr.png" "$APPDIR/usr/share/icons/hicolor/128x128/apps/hyprmcsr.png"
  cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:$PATH"
exec "$HERE/usr/bin/hyprmcsr-gui" "$@"
EOF
  chmod +x "$APPDIR/AppRun"
  ARCH=x86_64 appimagetool "$APPDIR" "$DIST/hyprmcsr-${VERSION}-x86_64.AppImage"
  echo "==> wrote $DIST/hyprmcsr-${VERSION}-x86_64.AppImage"
else
  echo "==> appimagetool or GUI binary unavailable; skipped AppImage"
fi

echo "==> artifacts in $DIST"
ls -la "$DIST"
