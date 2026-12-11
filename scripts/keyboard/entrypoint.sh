#!/bin/sh
# A system bus (not systemd or a privileged container) is needed by Budgie's
# built-in session manager. The desktop and all test processes run unprivileged.
set -eu
mkdir -p /run/dbus
dbus-daemon --system --fork
exec runuser -u tester -- dbus-run-session -- python3 scripts/keyboard/test.py
