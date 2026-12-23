#!/usr/bin/env bash
# Build against the Mutter API installed for the target GNOME Shell.
set -euo pipefail
root=$(cd -- "$(dirname -- "$0")" && pwd)
output=${1:?usage: build-rich-source.sh EXTENSION_DIRECTORY [MUTTER_API]}
api=${2:-$(pkg-config --list-all | awk '$1 ~ /^libmutter-[0-9]+$/ {sub(/^libmutter-/, "", $1); print $1}' | sort -n | tail -1)}
[[ "$api" =~ ^[0-9]+$ ]] || { echo 'No libmutter development ABI found' >&2; exit 1; }
mkdir -p "$output/native/$api"
output=$(cd -- "$output/native/$api" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
# pkg-config supplies compiler/linker flags as separate shell words.
cc -Wall -Wextra -Werror -shared -fPIC -o libfoss-clipboard.so \
    $(pkg-config --cflags "libmutter-$api" gio-2.0) "$root/rich-source.c" \
    $(pkg-config --libs "libmutter-$api" gio-2.0)
libdir=$(pkg-config --variable=libdir "libmutter-$api")
LD_LIBRARY_PATH="$work:$libdir/mutter-$api${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
    g-ir-scanner --quiet --namespace=FossClipboard --nsversion=1.0 \
    --identifier-prefix=FossClipboard --symbol-prefix=foss_clipboard \
    --include="Meta-$api" --pkg="libmutter-$api" --pkg=gio-2.0 \
    --add-include-path="$libdir/mutter-$api" --library-path="$work" \
    --library=foss-clipboard --output=FossClipboard-1.0.gir "$root/rich-source.h"
g-ir-compiler --includedir="$libdir/mutter-$api" FossClipboard-1.0.gir -o FossClipboard-1.0.typelib
install -m 755 libfoss-clipboard.so "$output/"
install -m 644 FossClipboard-1.0.typelib "$output/"
