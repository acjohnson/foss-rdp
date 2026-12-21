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

## Desktop integration in this draft

On a trusted network, the server operator can set `FOSS_RDP_SERVER_CLIPBOARD=1`
when starting the server to permit clipboard sharing on client opt-in. This is
an explicit process-wide permission, not user authentication. Leave it unset
on untrusted networks. Each viewer starts with sharing off; use Left Ctrl +
Left Alt + B in the Rust viewer, or the clipboard button in Flutter. Reconnects
require a new opt-in.

The X11 backend uses an in-process X11 selection owner and does not require
`xclip`. macOS uses the AppKit pasteboard API directly. Wayland uses
`ext-data-control-v1` when allowed by the compositor, or the wlroots
`wlr-data-control-unstable-v1` protocol where available. No `wl-copy` or
`wl-paste` programs are needed. Compositors that expose neither usable
protocol leave native clipboard sharing disabled; ScreenCast permission does
not grant this access. Windows uses Win32 `CF_UNICODETEXT` directly, without PowerShell or WinForms.

### Wayland CI coverage

The isolated Sway and labwc runs exercise native clipboard ownership and text
transfer between independent data-control clients. They also run the production
server connection handler with an independent clipboard owner on the same
compositor and the shared viewer connected over TCP. Xvfb supplies video for
that test so portal authorization cannot masquerade as clipboard authorization.
These tests cover both directions, the initial baseline, echo suppression and
opt-out. They do not establish coverage of compositors that lack data-control
or require additional authorization.

### GNOME Wayland

GNOME Shell does not normally expose either clipboard data-control protocol.
Install the bundled, opt-in Foss RDP Clipboard Shell extension on any GNOME
machine that needs native clipboard access. From the extracted Linux archive:

```sh
extensions="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions"
mkdir -p "$extensions"
cp -R gnome-clipboard/foss-rdp-clipboard@foss-rdp "$extensions/"
```

Log out and back in if Shell has not discovered the extension, then enable it
in Extensions or run `gnome-extensions enable foss-rdp-clipboard@foss-rdp`.
From a source checkout, copy from `tools/gnome-clipboard/` instead. The bridge
only exposes bounded plain text through a same-user socket in the private
session runtime directory. It is never installed or enabled automatically.
The normal server and viewer opt-ins still apply. Disable the extension to
remove the bridge. Without it, the clipboard stays unavailable and video and
input continue to work as before.
