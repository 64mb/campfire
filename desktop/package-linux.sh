#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
binary=target/release/campfire-desktop
out="$PWD/dist"
version=$(awk -F '"' '/^version = /{print $2; exit}' Cargo.toml)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
test "$(uname -m)" = x86_64
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
install -Dm755 "$binary" "$stage/usr/bin/campfire-desktop"
install -Dm644 campfire.desktop "$stage/usr/share/applications/campfire-desktop.desktop"
install -Dm644 ../web/src/favicon.svg "$stage/usr/share/icons/hicolor/scalable/apps/campfire-desktop.svg"
install -Dm644 ../MIT-LICENSE "$stage/usr/share/doc/campfire-desktop/copyright"
mkdir -p "$stage/DEBIAN"
printf 'Package: campfire-desktop\nVersion: %s\nArchitecture: amd64\nMaintainer: Campfire contributors\nDepends: libc6 (>= 2.39), libgcc-s1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libasound2t64, libdbus-1-3\nRecommends: gnome-keyring\nDescription: Native desktop client for Campfire\n' "$version" > "$stage/DEBIAN/control"
dpkg-deb --root-owner-group --build "$stage" "$out/campfire-desktop_${version}_amd64.deb"

docker run --rm -i -v "$PWD:/input:ro" -v "$PWD/..:/repo:ro" -v "$out:/out" \
  -e VERSION="$version" -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" archlinux:base bash -s <<'ARCH'
set -euo pipefail
pacman -Syu --noconfirm --needed base-devel
useradd -m builder
install -d -o builder /package
cd /package
cp /input/{PKGBUILD,campfire.desktop} /input/target/release/campfire-desktop /repo/web/src/favicon.svg /repo/MIT-LICENSE .
chown -R builder:builder /package
runuser -u builder -- env VERSION="$VERSION" PKGEXT=.pkg.tar.zst makepkg --nodeps --noconfirm
package="campfire-desktop-$VERSION-1-x86_64.pkg.tar.zst"
pacman -Qip "$package"
install -o "$HOST_UID" -g "$HOST_GID" -m644 "$package" "/out/$package"
ARCH
