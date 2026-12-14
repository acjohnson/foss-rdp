#!/usr/bin/env bash
# Bound hosted-runner package setup independently of benchmark job timeouts.
# Never retry a stalled dpkg operation or turn failed installation into success.
set -euo pipefail
if [[ "$#" -eq 0 ]]; then
    echo 'Usage: install-ci-packages.sh PACKAGE...' >&2
    exit 2
fi
log="$(mktemp /tmp/foss-rdp-ci-apt.XXXXXX.log)"
options=(-o Acquire::Retries=0 -o Acquire::http::Timeout=15
         -o Acquire::https::Timeout=15 -o DPkg::Lock::Timeout=30)
run_apt() {
    local limit="$1"
    shift
    local code=0
    echo "CI package setup: apt-get $* (hard limit ${limit}s)" | tee -a "$log"
    timeout --signal=TERM --kill-after=10s "${limit}s" \
        sudo env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a \
        apt-get "${options[@]}" "$@" 2>&1 | tee -a "$log" || code=$?
    if [[ "$code" -ne 0 ]]; then
        echo "::error::CI package setup failed (exit $code); apt-get $*; log: $log"
        bash "$(dirname "$0")/ci-failure-tail.sh" "$log"
        exit "$code"
    fi
}
# At most 60+10s update and 240+10s install, plus small shell overhead.
run_apt 60 update
run_apt 240 install --no-install-recommends -y "$@"
