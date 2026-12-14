# Linux keyboard functional acceptance

PR21 adds a short deterministic native-window keyboard acceptance gate.
[CI 48848266320](https://github.com/acjohnson/foss-rdp/actions/runs/48848266320)
passed **119 cases on X11 and 119 on native Wayland**, using actual Debian Forky
userspace and Budgie 10.10.4. The evidence artifact is `forky-keyboard-evidence`.
These results have the explicit isolation and hardware limits below.

PR53 adds remote Escape press/release coverage and a separate explicit local
quit chord (left Ctrl+Alt+Shift+Q). Its gate requires **120 cases** for each of
X11/native Wayland × software/GL-RGBA/GL-YUV; the historical PR21 count above
describes the earlier behavior. All six combinations passed in
[CI 49194122823](https://github.com/acjohnson/foss-rdp/actions/runs/49194122823).

## What the gate exercises

`.github/workflows/keyboard-forky.yml` builds the production Rust viewer and
server, then runs them in actual Debian Forky userspace. The image requires
Budgie >=10.10 and records the exact installed package versions.

For each source backend:

1. Start an isolated, unprivileged Budgie session using `startbudgielabwc`, with
   a private session bus, system bus, headless labwc, PipeWire, WirePlumber and
   the screencast portal. Require the real session manager and panel processes;
   a compositor-only session is not silently accepted as Budgie.
2. Open `wev` as the remote Wayland application. Keep a test keyboard alive to
   give the otherwise hardware-free seat a keymap.
3. Start the actual production server with Wayland capture and automatic input
   routing. Automatic routing prefers RemoteDesktop and, only when that portal
   is absent, uses the locally approved wlroots fallback. Explicit
   `--input-backend wayland` is portal-only, so it is deliberately not used here.
4. Open the real Rust viewer on either a separate Xvfb display (X11) or another
   headless labwc display (native Wayland). The source compositor is a minimal
   labwc session; the **server desktop** is the full Budgie session.
5. Drive native source events with XTEST or a small Wayland virtual keyboard.
   These drivers never generate foss-rdp protocol messages or call the server
   injector directly. Assert receiver keycodes, logical symbols where
   applicable, press/release ordering, modifier masks and rapid complete taps.
6. Check Escape press/release forwarding and the separate local quit chord
   (left Ctrl+Alt+Shift+Q).

The matrix is tied to all **106 mapped minifb Key identities**, not an arbitrary
small sample. Escape is checked as an ordinary remote key, including its logical
keysym and paired press/release. The keypad is
checked by physical key identity because its logical symbols depend on NumLock.
Lock-key cases toggle twice to restore their state. Both sides of each modifier
are tested with A, including the effective modifier mask observed remotely.
Combined Ctrl+Shift, both Shift keys, modifier-before-key release and paired
local Ctrl+Alt+M suppression are also checked.

The `wev` observer can acquire multiple `wl_keyboard` resources when seat
capabilities change. The oracle selects one concrete resource and preserves its
stream verbatim. It must not deduplicate events: real duplicate presses/releases
are failures. Local oracle tests explicitly verify this property.

## Deliberate isolation and limits

- The approval dialog is replaced by an always-approve executable **only inside
  the disposable test container**. This tests keyboard transport/injection, not
  a human's consent interaction. Production approval behavior is unchanged.
- Compositor global shortcuts are removed in the isolated configurations so
  they cannot intercept the test keys. Budgie's delayed labwc settings bridge
  is disabled via a test-user autostart override because it would overwrite
  that configuration mid-test. The real session manager and panel still run;
  this is not certification of the bridge or default Budgie shortcuts.
- Device/system services such as logind, power management, RTKit and document
  FUSE mounts are not provided by this unprivileged container. Their startup
  warnings do not imply those services were validated.
- The test keymap is US plus explicit physical F13/F14/F15 positions. Many PC
  defaults assign multimedia symbols to those positions. Other layouts,
  multiple layout groups, IMEs and arbitrary text composition are not covered.
- minifb exposes F13–F15 but its Linux native tables omitted them. The production
  dependency patch and provenance are in `vendor/minifb/FOSS-RDP-PATCHES.md`.
- This gate tests the Rust viewer's actual windows. Flutter has a complete
  shared-key mapping parity test, but this gate does **not** claim native
  Flutter-window end-to-end coverage.
- Containers share the runner's Linux kernel. This is Forky/Budgie userspace
  acceptance, not Debian-kernel, GPU, physical-keyboard or hardware validation.
- No longer soak is required: this is a short functional test, independent of
  the existing ten-minute-per-profile stability jobs.

## Reproduce on a Linux Docker host

Build the normal production binaries first (Rust toolchain and the normal
Linux development dependencies are required):

```sh
cargo build --release -p foss-rdp-client -p foss-rdp-server
python3 -m unittest discover -s scripts/keyboard -p test_harness.py
docker build -f scripts/keyboard/Dockerfile -t foss-rdp-keyboard .
mkdir -p keyboard-results
chmod 777 keyboard-results
for source in x11 wayland; do
  timeout -k 10s 180s docker run --rm --init --shm-size=256m \
    -e KEYBOARD_SOURCE="$source" -v "$PWD:/work" foss-rdp-keyboard
done
```

No privileged container, host display/socket, input device, host session bus or
host network is mounted. The server binds only the container's loopback.

Evidence is written to ignored `keyboard-results/rust-x11/` and
`keyboard-results/rust-wayland/`: package versions, per-key `results.json`,
viewer/server/compositor/receiver logs, and a process listing on infrastructure
failure. CI uploads these as `forky-keyboard-evidence`. A failure names the key,
expected events and actual events, and includes the first failing receiver
transcript in an annotation.

The transport still has **no authentication or encryption**; these tests do not
change the trusted-network-only security restriction.

## Reported real-machine follow-up after PR21

The user reported noticeably improved Rust keyboard/mouse behavior and supplied
separate browser input-check samples:

| Client | Key down/up | Shift down/up | Left | Middle | Right | Held at end |
| --- | --- | --- | --- | --- | --- | --- |
| Rust Linux | 47/47 | 2/2 | 5/5 | 2/2 | 2/2 | No keys; buttons mask 0 |
| Flutter Linux | 57/57 | 3/3 | 2/2 | 1/1 | 1/1 | No keys; buttons mask 0 |

These are encouraging manual samples, not exhaustive acceptance: neither sample
recorded arrow keys in the test box. Flutter still had a substantial client/server
pointer-position mismatch, unlike Rust. Investigation found coordinates were
normalized across the outer viewer rather than the centered image's paint area.
A focused follow-up maps through actual RawImage geometry, with resize,
letterbox, toolbar-offset and high-DPI regression tests. Real-device confirmation
of that correction remains pending.

Both clients also prompted again for sharing/control after a network hiccup.
That is a separate server session-lifetime limitation, not fixed by pointer
geometry changes. See [recovery limitations](client-recovery.md#consent-preserving-resumption-follow-up).
