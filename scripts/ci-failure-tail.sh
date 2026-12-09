#!/usr/bin/env bash
# Emit the tail of a build log as a GitHub Actions error annotation so
# failures are readable from the checks API (companion to
# cargo-diagnostics.py, which does the same for rustc JSON diagnostics).
set -uo pipefail

log="${1:?usage: ci-failure-tail.sh LOGFILE}"
msg="$(tail -c 6000 "$log" 2>/dev/null || true)"
msg="${msg//%/%25}"
msg="${msg//$'\r'/%0D}"
msg="${msg//$'\n'/%0A}"
echo "::error::${msg}"
