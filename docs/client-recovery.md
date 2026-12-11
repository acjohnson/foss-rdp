# Interactive recovery and frontend parity (PR #20)

The Rust viewer and Flutter clients use the **same Rust live-session engine**.
This is not two independent retry loops: TCP lifecycle, decoder reset, liveness,
input epochs, Linux audio/playout, mute persistence, latest-image queue and
stage metrics are shared. Smoke/frame-count diagnostics deliberately retain
their finite, non-retrying behavior.

## Recovery contract

- After a successful initial connection, EOF, truncated frames, socket errors,
  heartbeat timeout, video stall or decoder failure trigger recovery. The window
  stays open and keeps the last displayed image, explicitly marked reconnecting.
  An ordinary server `connection ... closed` log line alone cannot identify why
  a peer disappeared; this change addresses client recovery, not the root cause
  of every network drop.
- Retry delays are 0.5, 1, 2, 4, then 5 seconds (cap). They reset after 30 seconds
  of connected operation, not a single frame, to avoid rapid flapping. Retry
  count/reason and successful-session generation appear in diagnostics. Failed
  connection attempts also take their configured connect/handshake timeout.
- Every attempt repeats Hello and StartStream for the original address, client
  name and display. It gets a fresh socket, framing state, decoder and media
  queue. Changed stream dimensions are accepted and the view buffer/image
  follows the new decoded frame size. The C stream-info getter returns current
  negotiated metadata; no existing frame/C layout is changed.
- Heartbeats are sent every 2 seconds with at most one pending ping; a missing
  matching Pong for 6 seconds triggers recovery on a subsequent tick. A lack of
  decoded video for 10 seconds also triggers recovery even if Pong continues.
  Current server periodic keyframes refresh static screens approximately once
  a second, so normal XDamage/equality suppression is not treated as a stall.
  These are client-clock watchdogs, not RTT/input-to-photon benchmarks.
- Input is accepted only while connected, tagged with the current successful
  session generation and discarded if obsolete. Held keys/buttons and keydowns
  made while offline must be released before reuse. Blocked modifier bits are
  masked too. No offline input is replayed into a newly authorized session.
  Server-side input authorization still applies anew after reconnect. XTEST
  tracks its own held physical keycodes/buttons and releases them when its
  injector drops, so a lost release does not leave that session's input held.
  An isolated Xvfb test verifies the actual server key/button state after drop.
- Closing the viewer cancels connection setup, retries, reads and in-flight
  writes by dropping the whole transport; partial framed writes are never
  resumed. Escape cancels the Rust viewer. OS DNS/native codec calls remain
  outside a hard interruption guarantee. Initial connect errors still surface
  normally rather than opening an indefinitely retrying window.
- Explicit remote Bye/StreamStopped, protocol/version rejection, stream setup
  rejection or authentication denial are terminal; they do not keep re-opening
  a permission prompt or intentionally stopped stream. Flutter keeps its error
  UI; the Rust viewer logs the terminal error and exits its view loop.

## Audio parity

Linux Rust and Flutter viewers now use the same default-on PCM/Pulse playback
path. Rust **Ctrl+Alt+M** toggles mute, Flutter uses its toolbar. The desired mute
setting survives automatic reconnect; a manually opened new viewer defaults to
on. Audio devices stop during disconnection and reopen only after capability
negotiation. Missing audio is not a video failure. See [audio bounds and
prerequisites](linux-audio.md); this does not add non-Linux audio support or A/V
synchronization. The Rust shortcut's M press is local; Ctrl/Alt retain their
normal remote key behavior.

## Validation

Shared-engine real-TCP tests cover EOF/reconnect, fresh independently encoded
H.264 images at changed dimensions, held/offline input suppression, mute
persistence, an open but silent socket, cancellation of a stalled handshake,
and explicit remote Bye without retry. These use the same engine as both UIs.

CI additionally starts **actual production Rust and Flutter viewer windows** on
an isolated Xvfb display, establishes a session with a production server on
another display, kills/restarts that server on the same port with a changed
screen color and verifies new rendered pixels/session generation. The Rust
window must exit promptly when Escape is pressed during a second outage; the
Flutter probe disposes its production ViewerPage. Synthetic logs and the
Flutter diagnostics are retained in `client-reconnect-evidence`, excluded from
release assets. Existing loaded-video, stereo virtual-sink, resource and
platform build gates remain enabled. These controlled tests are not a claim
that every real LAN failure or physical platform has been reproduced.

## Consent-preserving resumption follow-up

Real-machine feedback after PR21 confirms that both Linux clients can ask for
screen selection/focus interaction and Allow Control again after a network blip.
The current retry engine creates a new server streaming/input session; it does
**not** preserve the old capture portal or control approval. Automatic transport
recovery is therefore not yet seamless consent-preserving session resumption.
The Flutter pointer-geometry correction does not change this behavior.

A follow-up should retain the already approved capture/control resources for a
short, bounded disconnection grace period and allow only the original approved
viewer to resume them. Required properties before enabling that behavior:

- An unpredictable, server-issued resumption secret bound to that approved
  session, server instance and display. Peer IP, client name or the existing
  stream identifier alone must never stand in for authorization.
- One active transport per lease, rotation/replay handling, bounded retained
  workers/resources and expiry. New/unrecognized clients must still prompt.
- Immediate release of held keys/buttons on transport loss, with offline input
  discarded, without destroying the retained consent resources. Existing
  injectors largely release on Drop; resumption needs an explicit release seam.
- Explicit disconnect/stop, local revocation, denial, expiry, server restart or
  unsafe output/seat/keymap changes must invalidate the lease and close retained
  resources. A new connection after those events requires fresh authorization.
- Keep Rust and Flutter on the same negotiated resumption implementation.
  Test a real network interruption while the server remains alive; restarting
  the server is a distinct test and must not silently recover old approval.
- Count capture/control prompts in acceptance: one initial approval, no new
  prompt for a valid in-grace resume, and fresh approval after invalidation.
  Include unknown/replayed tokens, revocation, expiry and repeated-blip cleanup.

This is a design/acceptance boundary, **not implemented resumption**. The current
transport is unauthenticated and unencrypted: a bearer secret sent over it is
not secure against interception. Any initial implementation remains explicitly
trusted-network-only, and must not market resumption tokens as a replacement
for encrypted transport and authenticated pairing. Do not “fix” repeated prompts
by blanket auto-approval or by suppressing OS permission errors.

### Implementation in progress: release before retention

The first prerequisite is an explicit `InputInjector::release_all` seam. Its
fallback fails closed, so a backend without non-destructive release support
cannot be assumed safe to retain. XTEST implements it using original physical
keycodes/buttons, attempts all releases, and keeps failed entries for teardown
or retry. Its isolated Xvfb regression now checks reset without dropping the
injector, idempotence, reinjection, and final Drop cleanup.

This prerequisite does not yet change reconnect behavior. Portal/wlroots reset,
bounded session ownership, negotiated resumption and real-blip prompt-count
acceptance still need implementation and validation before this issue is fixed.
