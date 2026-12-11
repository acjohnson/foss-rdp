#!/usr/bin/env bash
# Called only within the disposable headless sway/portal acceptance session.
# Keep a real US keymap on the headless seat; the production server still uses
# its ordinary consent subprocess (a private fixture zenity counts calls).
set -euo pipefail
if [[ "${WLR_BACKENDS:-}" != headless || "${WLR_LIBINPUT_NO_DEVICES:-}" != 1 ]]; then
    echo 'Refusing approval fixture outside an explicitly headless session' >&2
    exit 2
fi
work=$(mktemp -d "$XDG_RUNTIME_DIR/resumption.XXXXXX")
seat_pid=
cleanup() {
    if [[ -n "$seat_pid" ]]; then kill "$seat_pid" 2>/dev/null || true; wait "$seat_pid" 2>/dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT
wayland-scanner client-header crates/core/protocols/virtual-keyboard-unstable-v1.xml "$work/virtual-keyboard-client.h"
wayland-scanner private-code crates/core/protocols/virtual-keyboard-unstable-v1.xml "$work/virtual-keyboard-code.c"
wayland-scanner client-header crates/core/protocols/wlr-virtual-pointer-unstable-v1.xml "$work/virtual-pointer-client.h"
wayland-scanner private-code crates/core/protocols/wlr-virtual-pointer-unstable-v1.xml "$work/virtual-pointer-code.c"
cc -Wall -Wextra -Werror -I"$work" scripts/keyboard/driver.c "$work/virtual-keyboard-code.c" "$work/virtual-pointer-code.c" -o "$work/seat" $(pkg-config --cflags --libs wayland-client xkbcommon)
mkfifo "$work/seat-input"
exec 9<>"$work/seat-input"
"$work/seat" <"$work/seat-input" >"$work/seat.log" 2>&1 &
seat_pid=$!
for _ in $(seq 1 100); do
    if grep -q '^READY$' "$work/seat.log"; then break; fi
    if ! kill -0 "$seat_pid" 2>/dev/null; then cat "$work/seat.log"; exit 1; fi
    sleep .05
done
grep -q '^READY$' "$work/seat.log"
mkdir -p "$work/bin"
cat >"$work/bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
printf 'approval\n' >>"$FOSS_RDP_RESUME_PROMPT_COUNT"
exit 0
ZENITY
chmod +x "$work/bin/zenity"
export FOSS_RDP_RESUME_PROMPT_COUNT="$work/prompts"
PATH="$work/bin:$PATH" FOSS_RDP_RESUME_INPUT_TEST=1 \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
    cargo test -j3 -p foss-rdp-server server_resumption_with_desktop -- --ignored --nocapture
# One initial approval covers three handoffs. Explicit stop invalidates that
# consent, and the final fresh stream must invoke approval a second time.
test "$(wc -l < "$work/prompts")" -eq 2
echo '::notice::Wayland resumption: one initial control approval, zero extra approvals across three TCP handoffs, fresh approval after explicit stop'
