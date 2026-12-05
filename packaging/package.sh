#!/usr/bin/env bash
# Build release binaries and package them as a .deb and (if available) an
# AppImage. Run from anywhere; artifacts land in packaging/dist.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/packaging/dist"
VERSION="${HYPRMCSR_VERSION:-}"
if [ -z "$VERSION" ]; then
  VERSION="$(git -C "$ROOT" describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null | sed 's/^v//' || true)"
fi
if [ -z "$VERSION" ]; then
  VERSION="$(awk -F'"' '/^\[workspace\.package\]/ { s = 1; next } /^\[/ { s = 0 } s && /^version[[:space:]]*=/ { print $2; exit }' "$ROOT/Cargo.toml")"
fi
[ -n "$VERSION" ] || { echo "error: cannot determine version (no git tag, no Cargo version)" >&2; exit 1; }
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
mkdir -p "$DIST"

echo "==> building Rust workspace ($VERSION)"
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p hyprmcsr -p hyprmcsr-gui -p hyprmcsr-viewer

GUI_BIN="$ROOT/target/release/hyprmcsr-gui"
VIEWER_BIN="$ROOT/target/release/hyprmcsr-viewer"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/hyprmcsr_${VERSION}_${ARCH}"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/applications" \
  "$PKG/usr/share/icons/hicolor/128x128/apps" "$PKG/usr/share/doc/hyprmcsr"

install -m 0755 "$ROOT/target/release/hyprmcsr" "$PKG/usr/bin/hyprmcsr"
if [ -n "$GUI_BIN" ] && [ -f "$GUI_BIN" ]; then
  install -m 0755 "$GUI_BIN" "$PKG/usr/bin/hyprmcsr-gui"
fi
if [ -f "$VIEWER_BIN" ]; then
  install -m 0755 "$VIEWER_BIN" "$PKG/usr/bin/hyprmcsr-viewer"
fi
install -m 0644 "$ROOT/packaging/hyprmcsr.desktop" "$PKG/usr/share/applications/hyprmcsr.desktop"
install -m 0644 "$ROOT/crates/gui/icon.png" \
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
Depends: hyprland, libvulkan1, libxkbcommon0, libwayland-client0, libwayland-egl1, libegl1, libx11-6, libxcb1
Recommends: prismlauncher, pipewire-pulse | pulseaudio-utils, java-runtime
Description: Minecraft speedrunning automation for Hyprland
 Profiles, window modes, Hyprland binds, Hermes state observation,
 SeedQueue wall handling, PrismLauncher integration and session automation
 for Minecraft 1.16.1 speedrunning. Includes a CLI, a native Iced desktop GUI
 and hyprmcsr-viewer, a monitor-capture eye viewer for boat-eye modes.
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
  if [ -f "$VIEWER_BIN" ]; then
    install -m 0755 "$VIEWER_BIN" "$APPDIR/usr/bin/hyprmcsr-viewer"
  fi
  install -m 0644 "$ROOT/packaging/hyprmcsr.desktop" "$APPDIR/hyprmcsr.desktop"
  cp "$APPDIR/hyprmcsr.desktop" "$APPDIR/usr/share/applications/"
  install -m 0644 "$ROOT/crates/gui/icon.png" "$APPDIR/hyprmcsr.png"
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

(
  cd "$DIST"
  find . -maxdepth 1 -type f \
    \( -name '*.deb' -o -name '*.AppImage' -o -name '*.tar.gz' \) \
    -printf '%f\0' | sort -z | xargs -0 -r sha256sum > SHA256SUMS
)
echo "==> wrote $DIST/SHA256SUMS"

echo "==> artifacts in $DIST"
ls -la "$DIST"
