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
- Every attempt repeats Hello for the original address, client name and
  display. Supporting peers attempt bounded ResumeStream first; unavailable
  leases or older peers use a fresh StartStream/StartResumableStream. Every
  attempt gets a fresh socket, framing state, decoder and media queue. Changed stream dimensions are accepted and the view buffer/image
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
  Server-side authorization is either resumed under the original bounded
  consent lease or requested anew. XTEST tracks physical keys/buttons and
  releases them on reset and Drop. An isolated Xvfb test verifies the actual
  server key/button state after reset, reinjection and Drop.
- Closing the viewer cancels connection setup, retries, reads and in-flight
  writes by dropping the whole transport; partial framed writes are never
  resumed. Left Ctrl+Alt+Shift+Q also cancels the Rust viewer; Escape is a remote key. OS DNS/native codec calls remain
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
window must exit promptly when left Ctrl+Alt+Shift+Q is pressed during a second outage; the
Flutter probe disposes its production ViewerPage. Synthetic logs and the
Flutter diagnostics are retained in `client-reconnect-evidence`, excluded from
release assets. Existing loaded-video, stereo virtual-sink, resource and
platform build gates remain enabled. These controlled tests are not a claim
that every real LAN failure or physical platform has been reproduced.

## Consent-preserving resumption (PR24)

The shared client engine now negotiates bounded resumption with supporting
servers. A valid in-grace reconnect retains the capture and approved input
objects rather than recreating the screen picker or control approval. Both Rust
and Flutter use this path; old peers without the optional Hello capability keep
the fresh-session behavior. Both server and viewer must include this feature to
avoid fresh authorization on a valid reconnect.

### Ownership and lifetime

- The server issues an OS-random 256-bit bearer capability, private to the viewer
  and process. It is not the public stream ID, client name, or peer IP. Tokens
  are kept in memory, omitted from diagnostics, and redacted in message Debug.
- Only an opted-in stream whose StreamStarted was confirmed by the client can
  park. Disconnecting during a capture prompt does not create a resumable lease.
  At most eight detached sessions are held
  for 30 seconds each; a one-second reaper destroys expired resources. A claim
  checks the exact deadline, so reaper scheduling cannot extend authorization.
- Claiming atomically consumes the old capability and rotates to the newly
  connected transport's capability. Unknown, replayed, expired, revoked, or
  wrong-display capabilities cannot recover retained consent. A rejected resume
  falls back to a fresh stream and normal local authorization.
- A half-open old TCP connection is explicitly asked to detach. Only after its
  input worker has released held keys/buttons and discarded its queue can the
  new transport claim the resources. Unsupported or failed non-destructive
  release refuses retention. No offline input or old encoded frames are replayed;
  the new decoder receives a forced independent keyframe.
- Capture is observed without encoding while detached. Capture geometry changes,
  capture errors and portal closure invalidate retention. The wlroots input
  worker continues watching output/seat/keymap changes during the grace period.
  A closed control portal also fails closed. Audio stops and renegotiates; mute
  preference and the existing generation-based input gate remain shared.
- Explicit StopStream/Bye and revocation destroy the session. Viewer shutdown
  makes a bounded best-effort revocation over a fresh connection, including
  shutdown while retrying. If the server is unreachable, local capabilities are
  discarded and server-side grace expiry bounds remaining resources. Server
  restart loses all leases and requires fresh authorization.

### Platform and security boundaries

XTEST, wlroots virtual input and the RemoteDesktop portal have non-destructive
release implementations. Other input backends fail closed until they implement
that seam; they do not silently retain possibly held input. View-only sessions
can retain their capture without an input worker. Pending/denied approval is not
retained. No compositor or OS permission prompt is bypassed.

Transport is still **unauthenticated and unencrypted, trusted-network-only**.
A bearer capability sent over it is not secure against interception. Resumption
is not authenticated pairing or protection against a hostile network; encrypted
transport and pairing remain separate work.

### Automated acceptance

Tests cover bounded/expiring/single-use leases, same-display binding, invalid
claims, repeated half-open TCP handoff with the same capture session, forced-IDR
fresh decoder startup, explicit-stop invalidation, one input initialization over
three reset/resume cycles, offline suppression, and shared-client negotiation,
rotation and fresh-authorization fallback. The existing isolated Wayland capture
fixture also runs server resumption acceptance. Real Rust/Flutter window probes
now cut a TCP forwarding connection while the server remains alive, check new
rendered pixels, count capture/control initializations, and check intentional
close cleanup. This supplements, not replaces, the existing server-restart test.

[CI 48891481360](https://github.com/acjohnson/foss-rdp/actions/runs/48891481360)
validated the implementation at 6c607ca, including both real viewer windows,
server restart, independent decoded pixels after resumption, and immediate
intentional-close cleanup. The isolated Sway/portal fixture keeps the same
capture session across three TCP handoffs, counts exactly one initial wlroots
control approval across those handoffs, then requires a second approval after
explicit stop and fresh stream creation. Only its private test PATH substitutes
the approval dialog; the production consent flow is unchanged. Native Forky
keyboard acceptance also passed 119 X11 plus 119 Wayland cases.

Physical Linux retesting remains necessary; headless fixtures do not certify
every portal/compositor UI. In particular, actual GNOME/KDE RemoteDesktop portal
dialogs and physical network devices are not certified by the wlroots fixture.
