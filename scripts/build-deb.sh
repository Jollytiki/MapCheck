#!/usr/bin/env bash
# Builds dist/MapCheck-linux.deb — an installer for Ubuntu, Debian and Mint
# that puts MapCheck in the applications menu.
set -euo pipefail

cd "$(dirname "$0")/.."

./scripts/build-app.sh

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The binary will not start on a system with an older C library than this.
GLIBC=$(objdump -T target/release/mapcheck | grep -o 'GLIBC_[0-9.]*' |
    sed 's/GLIBC_//' | sort -V | tail -1)

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
chmod 755 "$STAGE"

install -Dm755 target/release/mapcheck "$STAGE/usr/bin/mapcheck"
install -Dm644 crates/mapcheck-app/icons/mapcheck.png \
    "$STAGE/usr/share/icons/hicolor/256x256/apps/mapcheck.png"
install -Dm644 LICENSE "$STAGE/usr/share/doc/mapcheck/copyright"

mkdir -p "$STAGE/usr/share/applications" "$STAGE/DEBIAN"
cat > "$STAGE/usr/share/applications/mapcheck.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=MapCheck
Comment=Check whether a land survey closes
Exec=mapcheck
Icon=mapcheck
Terminal=false
Categories=Science;Engineering;Office;
Keywords=survey;deed;plat;boundary;traverse;closure;
StartupWMClass=mapcheck
DESKTOP

cat > "$STAGE/DEBIAN/control" <<CONTROL
Package: mapcheck
Version: $VERSION
Architecture: $(dpkg --print-architecture)
Maintainer: Jollytiki <noreply@github.com>
Section: science
Priority: optional
Depends: libc6 (>= $GLIBC), libgtk-3-0t64 | libgtk-3-0, libwebkit2gtk-4.1-0
Recommends: xdg-desktop-portal-gtk | xdg-desktop-portal-gnome | zenity
Homepage: https://github.com/Jollytiki/MapCheck
Description: Boundary closure and traverse plotting for land surveys
 Type in a deed's courses and MapCheck plots the figure and tells you
 whether it closes.
CONTROL

mkdir -p dist
dpkg-deb --root-owner-group --build "$STAGE" dist/MapCheck-linux.deb
