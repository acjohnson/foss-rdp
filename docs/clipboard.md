# Clipboard sharing

Clipboard sync is enabled by default when the server and viewer both support
it. Existing clipboard contents are not sent when a connection starts; only
changes made after sync starts are shared automatically. On iOS, use **Send
clipboard to remote** to explicitly read and send an existing selection. Each connection starts with an
empty transfer queue and a fresh clipboard baseline. A viewer's off setting
survives automatic reconnects within that viewer window.

Use **Left Ctrl + Left Alt + B** in the Rust viewer or the clipboard button
in Flutter to turn sync off. Set `FOSS_RDP_SERVER_CLIPBOARD=0` before starting
the server to disable it for all viewers. The server uses the shared desktop
clipboard, not a separate clipboard per remote viewer. The transport is
unauthenticated and unencrypted: **use only on trusted networks and with
trusted peers**.

Where both sides support the format, sync carries formatted HTML with a
plain-text fallback, or a still PNG image. Plain text and HTML are each capped
at 64 KiB on the wire. HTML keeps a conservative subset of attribute-free
formatting; links, styling attributes, and embedded resources are not imported
as live markup. PNG is limited to 4 MiB encoded, 4096 pixels per side, and
8,388,608 total pixels. Files, animations, and other image MIME types are not
transferred. Older peers continue to share plain text.

The X11 backend uses an in-process X11 selection owner and does not require
`xclip`. macOS uses the AppKit pasteboard API directly. Wayland uses
`ext-data-control-v1` when allowed by the compositor, or the wlroots
`wlr-data-control-unstable-v1` protocol where available. No `wl-copy` or
`wl-paste` programs are needed. Compositors that expose neither usable
protocol need another supported backend; ScreenCast permission alone does not
grant clipboard access. Windows uses the
Win32 clipboard directly and publishes PNG alongside a DIBV5 bitmap for
compatible applications. Flutter desktop uses these same native backends when
available. Android reads only while the viewer has focus; iOS reads only on
explicit send. Mobile system paste prompts and access policy still apply.

## Wayland CI coverage

The isolated Sway and labwc runs exercise native clipboard ownership and text
transfer between independent data-control clients. They also run the production
server connection handler with an independent clipboard owner on the same
compositor and the shared viewer connected over TCP. Xvfb supplies video for
that test so portal authorization cannot masquerade as clipboard authorization.
These tests cover both directions, the initial baseline, echo suppression and
opt-out. They do not establish coverage of compositors that lack data-control
or require additional authorization.

## GNOME Wayland

The GNOME Wayland server can request clipboard access on its normal Remote
Desktop portal session when remote control starts. The local desktop user must
grant clipboard access in that dialog; ScreenCast consent alone is not enough.
The server only reads or writes the clipboard while the live viewer has enabled
clipboard synchronization. With `--no-input`, or if the portal denies clipboard
access, this backend is unavailable. It does not install a Shell extension.

The Flutter Linux viewer can use the clipboard of its focused GTK window on
GNOME Wayland. It does not request Remote Desktop permissions. A pending remote
update is applied when the viewer can use the clipboard again; the viewer does
not try to take focus from another application. The Rust CLI viewer uses the focused selection on its own Wayland seat when
no native data-control backend is available. Neither viewer installs a Shell
extension.

Clean GNOME CI exercises the production server and the packaged Flutter and
Rust CLI viewers over TCP with independent GTK apps. It verifies HTML with
plain-text fallback, PNG pixels and alpha, and incoming PNG publication without
refocusing either viewer. The legacy Shell bridge remains a development
fixture and is not shipped in Linux release archives.

## Windows native runtime coverage

Windows CI runs the production server with each release viewer (Rust CLI and
Flutter) over loopback TCP. The viewer runs on a separate Windows window
station, so it cannot read the server's clipboard directly. An independent
Win32 peer in each station verifies bidirectional HTML with Unicode plain-text
fallback, exact PNG pixels and alpha, and the native DIBV5 bitmap fallback.
The stations run on the same host; this does not require two networked PCs.

The Flutter desktop viewer accepts `--connect HOST:PORT` for launchers that
need to open an explicit endpoint without keyboard automation.
