#!/usr/bin/env bash
set -euo pipefail

# Builds a clean, reproducible Debian/Ubuntu .deb package for QuickFM using dpkg-deb.
# Usage: ./scripts/build-deb.sh [VERSION]

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:-$(awk -F'"' '/^version =/{print $2; exit}' "$REPO_ROOT/Cargo.toml")}"
VERSION="${VERSION#v}"
ARCH="$(dpkg --print-architecture)"
BIN_SRC="$REPO_ROOT/target/release/quickfm"

if [[ ! -x "$BIN_SRC" ]]; then
    echo "Building QuickFM release binary..."
    (cd "$REPO_ROOT" && cargo build --release -p quickfm)
fi

OUT_DIR="$REPO_ROOT/dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir -p "$OUT_DIR" \
    "$STAGE/DEBIAN" \
    "$STAGE/usr/bin" \
    "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps" \
    "$STAGE/usr/share/metainfo" \
    "$STAGE/usr/share/man/man1" \
    "$STAGE/usr/share/xdg-desktop-portal/portals" \
    "$STAGE/usr/share/dbus-1/services" \
    "$STAGE/usr/share/doc/quickfm"

install -m 755 "$BIN_SRC" "$STAGE/usr/bin/quickfm"
install -m 644 "$REPO_ROOT/packaging/org.morebrackets.QuickFM.desktop" \
    "$STAGE/usr/share/applications/org.morebrackets.QuickFM.desktop"
install -m 644 "$REPO_ROOT/packaging/org.morebrackets.QuickFM.svg" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps/org.morebrackets.QuickFM.svg"
install -m 644 "$REPO_ROOT/packaging/org.morebrackets.QuickFM.metainfo.xml" \
    "$STAGE/usr/share/metainfo/org.morebrackets.QuickFM.metainfo.xml"
gzip -9cn "$REPO_ROOT/packaging/quickfm.1" > "$STAGE/usr/share/man/man1/quickfm.1.gz"
chmod 644 "$STAGE/usr/share/man/man1/quickfm.1.gz"
install -m 644 "$REPO_ROOT/packaging/quickfm.portal" \
    "$STAGE/usr/share/xdg-desktop-portal/portals/quickfm.portal"
install -m 644 "$REPO_ROOT/packaging/org.freedesktop.impl.portal.desktop.quickfm.service" \
    "$STAGE/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.quickfm.service"
install -m 644 "$REPO_ROOT/LICENSE" "$STAGE/usr/share/doc/quickfm/copyright"

install -m 755 "$REPO_ROOT/packaging/deb/postinst" "$STAGE/DEBIAN/postinst"
install -m 755 "$REPO_ROOT/packaging/deb/postrm" "$STAGE/DEBIAN/postrm"

# Compute exact minimum glibc symbol version referenced by the binary
MIN_GLIBC="$(objdump -T "$BIN_SRC" 2>/dev/null \
    | grep -oE 'GLIBC_[0-9]+\.[0-9]+' \
    | sed 's/GLIBC_//' \
    | sort -V \
    | tail -n 1 || true)"
if [[ -n "$MIN_GLIBC" ]]; then
    DEPENDS="libc6 (>= $MIN_GLIBC), libgcc-s1"
else
    DEPENDS="libc6, libgcc-s1"
fi

INSTALLED_SIZE="$(du -sk "$STAGE/usr" | awk '{print $1}')"

cat > "$STAGE/DEBIAN/control" <<EOF
Package: quickfm
Version: $VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Installed-Size: $INSTALLED_SIZE
Depends: $DEPENDS
Recommends: xdg-desktop-portal, udisks2, libvulkan1 | libegl1, libxkbcommon0
Maintainer: MoreBrackets <apt@morebrackets.org>
Homepage: https://github.com/morebrackets/quickfm
Description: Modern, clean-room, blazing-fast Rust desktop file manager
 Built with Iced 0.14 (GPU-accelerated wgpu + tiny-skia fallback, Wayland/X11)
 featuring virtualized 100k-file views, dual-pane mode, Miller columns, Command
 Palette, Quick Look, Bulk Rename Studio, native archive VFS, Disk Usage
 Analyzer, Duplicate Finder, and an XDG FileChooser portal backend.
EOF

DEB_PATH="$OUT_DIR/quickfm_${VERSION}_${ARCH}.deb"
find "$STAGE" -type d -exec chmod 0755 {} +
dpkg-deb --root-owner-group --build "$STAGE" "$DEB_PATH"
(cd "$OUT_DIR" && sha256sum "$(basename "$DEB_PATH")" > "quickfm_${VERSION}_${ARCH}.deb.sha256")
echo "Built $DEB_PATH (Depends: $DEPENDS)"
