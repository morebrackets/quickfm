#!/usr/bin/env bash
set -euo pipefail

# Installs QuickFM for the current user (binary, desktop entry, icon, man page,
# default folder handler, FileManager1 D-Bus service, and XDG FileChooser portal).
# Run with `sudo ./scripts/install.sh --portal-system` to also register
# `/usr/share/xdg-desktop-portal/portals/quickfm.portal` system-wide.

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [[ "${1:-}" == "--portal-system" ]]; then
    install -Dm644 "$REPO_ROOT/packaging/quickfm.portal" \
        /usr/share/xdg-desktop-portal/portals/quickfm.portal
    echo "Installed /usr/share/xdg-desktop-portal/portals/quickfm.portal"
    exit 0
fi

BIN_SRC="$REPO_ROOT/target/release/quickfm"
if [[ ! -x "$BIN_SRC" ]]; then
    echo "Building QuickFM release binary..."
    (cd "$REPO_ROOT" && cargo build --release -p quickfm)
fi

BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
META_DIR="$HOME/.local/share/metainfo"
MAN_DIR="$HOME/.local/share/man/man1"
DBUS_DIR="$HOME/.local/share/dbus-1/services"
PORTAL_CFG_DIR="$HOME/.config/xdg-desktop-portal"
ENV_DIR="$HOME/.config/environment.d"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR" "$META_DIR" "$MAN_DIR" "$DBUS_DIR" "$PORTAL_CFG_DIR" "$ENV_DIR"

# 1. Binary, icon, desktop entry, metainfo, man page
install -Dm755 "$BIN_SRC" "$BIN_DIR/quickfm"
install -Dm644 "$REPO_ROOT/packaging/org.morebrackets.QuickFM.svg" \
    "$ICON_DIR/org.morebrackets.QuickFM.svg"
install -Dm644 "$REPO_ROOT/packaging/org.morebrackets.QuickFM.metainfo.xml" \
    "$META_DIR/org.morebrackets.QuickFM.metainfo.xml"
install -Dm644 "$REPO_ROOT/packaging/quickfm.1" \
    "$MAN_DIR/quickfm.1"

sed "s|^Exec=quickfm|Exec=$BIN_DIR/quickfm|g" \
    "$REPO_ROOT/packaging/org.morebrackets.QuickFM.desktop" \
    > "$APP_DIR/org.morebrackets.QuickFM.desktop"

# 2. Default file manager for opening folders (`inode/directory`)
xdg-mime default org.morebrackets.QuickFM.desktop inode/directory
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "$HOME/.local/share/icons/hicolor" || true
fi

# 3. Session D-Bus activation for org.freedesktop.FileManager1 ("Show in Folder")
cat > "$DBUS_DIR/org.freedesktop.FileManager1.service" <<EOF
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=$BIN_DIR/quickfm --daemon-mode
EOF

# 4. Session D-Bus activation for XDG FileChooser portal backend (Open / Save dialogs)
cat > "$DBUS_DIR/org.freedesktop.impl.portal.desktop.quickfm.service" <<EOF
[D-BUS Service]
Name=org.freedesktop.impl.portal.desktop.quickfm
Exec=$BIN_DIR/quickfm --portal
EOF

# 5. Portal preference config (prioritize QuickFM for FileChooser, keep GNOME/GTK for everything else)
PORTALS_CONF="[preferred]
default=gnome;gtk;
org.freedesktop.impl.portal.FileChooser=quickfm;gnome;gtk;
org.freedesktop.impl.portal.Secret=gnome-keyring;
"
printf "%s" "$PORTALS_CONF" > "$PORTAL_CFG_DIR/portals.conf"
printf "%s" "$PORTALS_CONF" > "$PORTAL_CFG_DIR/ubuntu-portals.conf"
printf "%s" "$PORTALS_CONF" > "$PORTAL_CFG_DIR/gnome-portals.conf"

# 6. Hint GTK/Qt desktop apps to route Open/Save dialogs through xdg-desktop-portal
cat > "$ENV_DIR/60-quickfm-portal.conf" <<'EOF'
GTK_USE_PORTAL=1
QT_QPA_PLATFORMTHEME=xdgdesktopportal
EOF
if command -v systemctl >/dev/null 2>&1; then
    systemctl --user set-environment GTK_USE_PORTAL=1 QT_QPA_PLATFORMTHEME=xdgdesktopportal || true
fi

echo "Installed QuickFM to $BIN_DIR/quickfm"
echo "Default inode/directory handler: $(xdg-mime query default inode/directory)"
echo "D-Bus services written to $DBUS_DIR"
echo "Portal preferences written to $PORTAL_CFG_DIR"

if [[ ! -f /usr/share/xdg-desktop-portal/portals/quickfm.portal ]]; then
    echo ""
    echo "Final 1-line step to activate QuickFM as the system-wide Open/Save File Chooser:"
    echo "  sudo \"$REPO_ROOT/scripts/install.sh\" --portal-system && systemctl --user restart xdg-desktop-portal"
fi
echo ""
echo "Note: Log out and back in once (or launch .deb Chrome/Brave with GTK_USE_PORTAL=1)"
echo "so GTK/Qt and non-sandboxed Chromium apps pick up QuickFM for Open/Save dialogs."
