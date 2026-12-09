#!/usr/bin/env bash
# Emit the tail of a failing step's log as a GitHub Actions ::error:: annotation.
#
# CI job logs are not retrievable through the GitHub API (the download URL
# returns EOF from this environment), so the annotation is the only channel
# for build diagnostics. Prefer a window around the most relevant error line;
# fall back to the last 6000 bytes of the log.
set -u

log="$1"
if [ ! -f "$log" ]; then
  echo "::error::ci-failure-tail: log file not found: $log"
  exit 0
fi

{
  echo "::error title=Build failed::log context for the failing command"
  # Highest-signal error patterns first (linker/clang/rustc diagnostics),
  # then any line mentioning 'error' at all.
  err_line="$(grep -n -E 'ld: error|clang: error|undefined symbol|^error(\[[A-Z0-9]+\])?:' "$log" | tail -n 1 | cut -d: -f1)"
  if [ -z "$err_line" ]; then
    err_line="$(grep -n -i 'error' "$log" | tail -n 1 | cut -d: -f1)"
  fi
  if [ -n "$err_line" ]; then
    start=$(( err_line > 60 ? err_line - 60 : 1 ))
    end=$(( err_line + 30 ))
    echo "---- context around line $err_line ----"
    sed -n "${start},${end}p" "$log"
  else
    tail -c 6000 "$log"
  fi
} | sed -e 's/%/%25/g' -e 's/\r/%0D/g' -e 's/$/%0A/'

exit 0
