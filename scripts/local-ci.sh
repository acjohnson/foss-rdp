#!/usr/bin/env bash
# Host-side Docker launcher used by the Makefile. All compiler/test commands
# run in Docker; the bind mount keeps artifacts owned by the caller.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
image=${1:?local CI image stage required}
shift
if ! command -v docker >/dev/null; then
    echo 'Docker is required; no host Rust or Flutter installation is needed.' >&2
    exit 2
fi
case "$image" in rust-ci|windows-cross|apple-cross|flutter-ci|android-ci) ;; *) exit 2 ;; esac
if [[ "$root" == *:* ]]; then echo 'Repository paths with colons are not supported by Docker bind mounts.' >&2; exit 2; fi
cache="$root/.local-ci"
mkdir -p "$cache/home" "$cache/cargo" "$cache/target-$image" "$root/target"
tag="foss-rdp-local-ci:$image"
docker build --target "$image" --build-arg "RUST_VERSION=${RUST_VERSION:-1.100.1}" \
    --build-arg "FLUTTER_REF=${FLUTTER_REF:-stable}" --build-arg "ACCEPT_ANDROID_SDK=${ACCEPT_ANDROID_SDK:-0}" \
    --build-arg "ANDROID_NDK_VERSION=${ANDROID_NDK_VERSION:-27.0.12077973}" -t "$tag" \
    -f "$root/tools/local-ci/Dockerfile" "$root"
exec docker run --rm --pull=never --user "$(id -u):$(id -g)" --cap-drop=ALL \
    --security-opt=no-new-privileges --shm-size=256m \
    -e HOME=/local-home -e CARGO_HOME=/local-cargo -e RUSTUP_TOOLCHAIN="${RUST_VERSION:-1.100.1}" \
    -e LIBGL_ALWAYS_SOFTWARE=1 -e FOSS_RDP_TEST_FRONTENDS=rust \
    -v "$root:/workspace" -v "$cache/home:/local-home" -v "$cache/cargo:/local-cargo" \
    -v "$cache/target-$image:/workspace/target" -w /workspace "$tag" "$@"
