#!/bin/sh
# Build a .deb for this machine's architecture. Needs only cargo and dpkg-deb.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
name=rustapp
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(dpkg --print-architecture)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
install -Dm755 "target/release/$name" "$root/usr/bin/$name"
# The old command keeps working.
ln -s "$name" "$root/usr/bin/whatsapp-desktop"
install -Dm644 "packaging/$name.desktop" "$root/usr/share/applications/$name.desktop"
install -Dm644 "packaging/$name.svg" "$root/usr/share/icons/hicolor/scalable/apps/rustwhatsappclaw.svg"
install -Dm644 assets/Geist-OFL.txt "$root/usr/share/doc/$name/Geist-OFL.txt"
install -Dm644 vendor/opusic-sys/LICENSE "$root/usr/share/doc/$name/opusic-sys-LICENSE.txt"
install -Dm644 README.md "$root/usr/share/doc/$name/README.md"
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Architecture: $arch
Maintainer: Local build <root@localhost>
Section: net
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6, libgcc-s1, libstdc++6, libopus0, pulseaudio-utils, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6, xdg-utils, xdg-desktop-portal, fonts-noto-core, fonts-noto-color-emoji
Conflicts: whatsapp-desktop
Replaces: whatsapp-desktop
Provides: whatsapp-desktop
Recommends: mesa-vulkan-drivers
Description: Unofficial native WhatsApp client
 Links to your phone as an additional device, without an embedded browser.
 Not affiliated with WhatsApp or Meta.
CONTROL
chmod 755 "$root"
mkdir -p dist
dpkg-deb --root-owner-group --build "$root" "dist/${name}_${version}_${arch}.deb"
