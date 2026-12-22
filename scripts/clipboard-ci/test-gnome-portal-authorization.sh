#!/usr/bin/env bash
# Run inside the GNOME session under test, not through Xvfb. The desktop
# harness must handle the regular Remote Desktop consent dialog.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
probe=${1:?usage: test-gnome-portal-authorization.sh /path/to/foss_rdp_core}
test -x "$probe"
bash "$here/check-gnome-portal.sh"

filter=platform::wayland::tests::remote_desktop_portal_grants_clipboard
listing=$("$probe" --list --exact "$filter")
if ! grep -Fxq "$filter: test" <<<"$listing"; then
    echo "Authorization probe missing from fixture: $probe" >&2
    exit 1
fi
timeout --kill-after=5s 90s "$probe" --exact "$filter" --ignored --nocapture
