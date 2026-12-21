# Clipboard parity plan

Clipboard sharing is not enabled by this protocol foundation. The feature
will sync plain UTF-8 text in both directions only after explicit per-session
opt-in and capability negotiation. Older peers must never receive unknown
clipboard messages. The transport is unauthenticated and unencrypted; keep
clipboard disabled on networks or with peers you do not trust.

Use one shared session policy for the Rust viewer and Flutter FFI. Keep the
latest update bounded, suppress echo from remotely applied text, and clear
pending updates and consent on detach or reconnect. Never send clipboard
contents through logs, diagnostics, or error messages. The first opt-in should
establish a baseline rather than transmit the existing clipboard automatically.

## Platform acceptance

- Windows and macOS: test native viewer and server clipboard ownership, with
  platform clipboard access on the required thread.
- Linux X11: test CLIPBOARD ownership and transfer in both directions, not
  PRIMARY selection. Verify content remains available while the server owns it.
- Linux Wayland: ScreenCast permission alone does not grant clipboard access.
  Validate a compositor-supported clipboard mechanism with explicit permission
  before advertising support; do not silently use XWayland as a parity claim.
- Flutter Linux, Windows, macOS, Android, and iOS: test foreground opt-in and
  actual OS clipboard access. Respect mobile paste permissions and foreground
  restrictions. Do not claim unattended sync if a platform prevents it.

Test opt-out, old peers, Unicode and limits, double opt-in, repeated identical
updates, simultaneous copies, no echo, and reconnect without retained consent.
