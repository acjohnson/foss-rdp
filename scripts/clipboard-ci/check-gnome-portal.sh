#!/usr/bin/env bash
# Run as the desktop user inside a clean GNOME Wayland session. This is a
# prerequisite check, not a substitute for clipboard round-trip testing.
set -euo pipefail

if [[ ${XDG_SESSION_TYPE:-} != wayland || -z ${WAYLAND_DISPLAY:-} ||
      :${XDG_CURRENT_DESKTOP:-}: != *:GNOME:* ]]; then
  echo 'Expected a GNOME Wayland desktop session' >&2
  exit 1
fi
extensions=$(gnome-extensions list)
if grep -Fxq 'foss-rdp-clipboard@foss-rdp' <<<"$extensions"; then
  echo 'Remove the foss-rdp Shell extension from the test image' >&2
  exit 1
fi

property() {
  gdbus call --session --timeout 10 \
    --dest org.freedesktop.portal.Desktop \
    --object-path /org/freedesktop/portal/desktop \
    --method org.freedesktop.DBus.Properties.Get "$1" "$2"
}

for interface in RemoteDesktop Clipboard; do
  version=$(property "org.freedesktop.portal.$interface" version)
  if [[ ! $version =~ uint32\ ([1-9][0-9]*) ]]; then
    echo "Portal $interface has no usable version: $version" >&2
    exit 1
  fi
  printf 'Portal %s version %s\n' "$interface" "${BASH_REMATCH[1]}"
done
