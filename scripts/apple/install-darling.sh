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
gh release download v0.1.20260608 --repo darlinghq/darling \
  --pattern debs_20260608.zip --dir "$work" --clobber
printf '%s  %s\n' 27469ef3932da2e91dd7fb34b70e3628a3e54b7af9fb5480051f44af35eca1fd \
  "$work/debs_20260608.zip" | sha256sum --check
mkdir -p "$work/debs"
unzip -q -o "$work/debs_20260608.zip" -d "$work/debs"
# Install the requested CLI/GUI closure, never conflicting devenv metapackages.
# GUI includes upstream stub components: loader success is not API correctness.
python3 "$(dirname "$0")/select-darling-packages.py" "$work/debs" "${roots[@]}" > "$work/packages.txt"
mapfile -t packages < "$work/packages.txt"
test "${#packages[@]}" -gt 0
sudo apt-get update
sudo apt-get install -y clang-18 lld-18 file "${packages[@]}"
# Query dpkg rather than starting a guest process during package installation.
dpkg-query -W darling-core darling-cli
