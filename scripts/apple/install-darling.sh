#!/usr/bin/env bash
# Experimental runtime only. Run on a disposable Ubuntu 24.04 x86_64 runner.
set -euo pipefail
work="${1:?usage: install-darling.sh WORK_DIRECTORY}"
mode="${2:-cli}"
case "$mode" in
  cli) roots=(darling-cli) ;;
  gui) roots=(darling-cli darling-gui darling-gui-stubs) ;;
  *) echo 'mode must be cli or gui' >&2; exit 2 ;;
esac
mkdir -p "$work"
work="$(cd "$work" && pwd)"
build="${3:-release}"
case "$build" in
  release)
    gh release download v0.1.20260608 --repo darlinghq/darling \
      --pattern debs_20260608.zip --dir "$work" --clobber
    archive="$work/debs_20260608.zip"
    digest=27469ef3932da2e91dd7fb34b70e3628a3e54b7af9fb5480051f44af35eca1fd
    ;;
  nightly)
    # Coherent upstream build, pinned to commit 3604bedb0c0263a9bff3bb1caccf4c0dda487f05.
    # Research input only: Actions artifacts expire; never silently fall back.
    archive="$work/darling-debs-16444247757.zip"
    gh api repos/darlinghq/darling/actions/artifacts/16444247757/zip > "$archive"
    digest=714fa28653bbbea921b7e8e5e52b31d29576db0857e052400c624300e1060f21
    ;;
  *) echo 'build must be release or nightly' >&2; exit 2 ;;
esac
printf '%s  %s\n' "$digest" "$archive" | sha256sum --check
mkdir -p "$work/debs"
unzip -q -o "$archive" -d "$work/debs"
# Install the requested CLI/GUI closure, never conflicting devenv metapackages.
# GUI includes upstream stub components: loader success is not API correctness.
python3 "$(dirname "$0")/select-darling-packages.py" "$work/debs" "${roots[@]}" > "$work/packages.txt"
mapfile -t packages < "$work/packages.txt"
test "${#packages[@]}" -gt 0
sudo apt-get update
tools=(clang-18 lld-18 file)
if [ "${DARLING_INSTALL_TOOLS:-1}" = 0 ]; then tools=(file); fi
sudo apt-get install -y "${tools[@]}" "${packages[@]}"
# Query dpkg rather than starting a guest process during package installation.
dpkg-query -W darling-core darling-cli
