#!/usr/bin/env bash
# Build pinned upstream sources without installing a portal or touching user services.
set -euo pipefail
if [[ $# -ne 1 ]]; then
    echo "Usage: $0 BUILD_DIRECTORY" >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd)
mkdir -p -- "$1"
out=$(cd -- "$1" && pwd)
work=$(mktemp -d "$out/build.XXXXXX")
fetch() {
    local url=$1 digest=$2 archive=$3
    curl --fail --silent --show-error --location --retry 2 "$url" -o "$archive"
    printf '%s  %s\n' "$digest" "$archive" | sha256sum --check --status
    tar -xzf "$archive" -C "$work"
}
fetch https://codeload.github.com/emersion/xdg-desktop-portal-wlr/tar.gz/refs/tags/v0.8.5 \
    4a789d4f814c33a689a3f30c21946c8a6b74beb8538602caec20e48cad10ad50 "$work/portal.tar.gz"
# Ubuntu 24.04's protocol package predates ext-image-copy-capture.
fetch https://codeload.github.com/wayland-mirror/wayland-protocols/tar.gz/refs/tags/1.44 \
    a8670a81a92a7108deff767a7b725afaa819b6c5a8b857cba41eac6acba783eb "$work/protocols.tar.gz"
# Only protocol XML is needed; generate a private pkg-config entry so Meson
# finds the pinned XML without installing anything or rebuilding libwayland.
mkdir "$work/pkgconfig"
cat > "$work/pkgconfig/wayland-protocols.pc" <<PC
pkgdatadir=$work/wayland-protocols-1.44
Name: Wayland Protocols
Description: Pinned Wayland protocol XML for the isolated portal build
Version: 1.44
PC
src="$work/xdg-desktop-portal-wlr-0.8.5"
(cd "$src" && git apply --unidiff-zero "$here/xdpw-0.8.5-shrink-seal.patch")
PKG_CONFIG_PATH="$work/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" \
    meson setup "$work/build" "$src" -Dman-pages=disabled -Dsystemd=disabled -Dsd-bus-provider=libsystemd
meson compile -C "$work/build"
install -m 0755 "$work/build/xdg-desktop-portal-wlr" "$out/xdg-desktop-portal-wlr"
printf 'Patched portal: %s\n' "$out/xdg-desktop-portal-wlr"
