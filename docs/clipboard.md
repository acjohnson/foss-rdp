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
protocol leave native clipboard sharing disabled unless the GNOME bridge is
available; ScreenCast permission does not grant this access. Windows uses the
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
exposes bounded plain text and PNG through a same-user socket in the private
session runtime directory. It is never installed or enabled automatically.
Once enabled, supported connections sync by default. Disable the extension to
remove the bridge. Without it, the clipboard stays unavailable and video and
input continue to work as before.

For HTML on GNOME, build the extension's optional native selection source
against the Mutter development package that matches your installed GNOME Shell.
The build also needs a C compiler, `pkg-config`, `g-ir-scanner` and
`g-ir-compiler`. From the extracted Linux archive, after copying the extension:

```sh
bash gnome-clipboard/build-rich-source.sh \
  "$extensions/foss-rdp-clipboard@foss-rdp"
```

Restart your GNOME session after installing the module. If multiple Mutter
SDK versions are installed, pass the matching numeric `libmutter` API as the
second argument. Rebuild after a Mutter API upgrade. Without the module, the
bridge still supports plain text and PNG; formatted text is pasted as plain
text. CI builds and tests the module inside a real GNOME Shell session.
