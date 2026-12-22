#!/usr/bin/env bash
# Build the native GNOME module for each packaged Mutter ABI on the release
# architecture. End users copy the bundled extension; no compiler is needed.
set -euo pipefail
output=${1:?usage: package-gnome-rich-source.sh EXTENSION_DIRECTORY}
output=$(cd "$output" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
for target in 'ubuntu:24.04:14' 'debian:trixie-slim:16' 'debian:forky-slim:19'; do
    image=${target%:*}
    api=${target##*:}
    echo "Build Mutter ABI $api in $image for $(uname -m)"
    docker run --rm --init -e DEBIAN_FRONTEND=noninteractive -e ABI="$api" \
        -e OWNER="$(id -u):$(id -g)" \
        -v "$root/tools/gnome-clipboard:/source:ro" -v "$output:/extension" \
        "$image" bash -euc '
            apt-get update -qq
            apt-get install -y -qq --no-install-recommends gcc libc6-dev pkg-config \
                gobject-introspection "libmutter-$ABI-dev" >/tmp/packages.log 2>&1 || {
                    tail -40 /tmp/packages.log >&2
                    exit 1
                }
            bash /source/build-rich-source.sh /extension "$ABI"
            chown -R "$OWNER" /extension/native
        '
    test -s "$output/native/$api/libfoss-clipboard.so"
    test -s "$output/native/$api/FossClipboard-1.0.typelib"
done
