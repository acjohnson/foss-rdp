#!/usr/bin/env bash
# Requires a logged-in macOS GUI session. Replaces that session's clipboard.
set -euo pipefail
if [[ $(uname -s) != Darwin || ${1:-} != --disposable-clipboard ]]; then
    echo 'Run on a logged-in macOS test account: bash scripts/apple/macos-clipboard-runtime.sh --disposable-clipboard' >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
source="$root/scripts/apple/test-appkit-clipboard.m"
bridge="$root/crates/core/src/platform/macos/clipboard.m"
xcrun clang -fobjc-arc -Wall -Wextra -Werror -framework AppKit "$source" -o "$work/peer"
xcrun clang -fobjc-arc -Wall -Wextra -Werror -framework AppKit -DTEST_PRODUCTION_BRIDGE \
    "$source" "$bridge" -o "$work/bridge"
for format in html png; do
    "$work/peer" copy "$format"
    "$work/bridge" paste "$format"
    "$work/bridge" copy "$format"
    "$work/peer" paste "$format"
    printf 'AppKit clipboard %s passed in both directions\n' "$format"
done
