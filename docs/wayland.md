# Wayland screen sharing and remote control

Screen capture uses the ScreenCast portal and PipeWire. Pick a monitor locally;
selecting it may start sharing immediately. The picker can ignore the requested
display index. Remote input has a separate authorization flow.

## Wayland control troubleshooting

Screen sharing and remote control use separate portal interfaces. A working
video stream does **not** imply that the RemoteDesktop portal is available:
`xdg-desktop-portal-wlr`, for example, provides ScreenCast but not
RemoteDesktop. If the server logs `input backend unavailable` and reports a
missing RemoteDesktop frontend, input is unavailable even though video can
continue. Input initialization begins with the first input event, which is
not replayed after initialization; events received while approval is pending
are also discarded. If initialization fails, input remains disabled for that
stream; after fixing the portal or permissions, stop and restart the stream
or reconnect to retry. The current clients do not show this failure in their
UI, so check the server logs. The screen-sharing picker is not necessarily a
remote-control authorization prompt.

A compatible RemoteDesktop portal frontend must support the running Wayland
compositor and grant pointer and keyboard access. Choosing `x11` for input in
an Xwayland session does not provide control of the whole Wayland desktop.

The portal grants are stored, not re-requested on every connection. Both the
ScreenCast and RemoteDesktop sessions are opened with persist mode
`ExplicitlyRevoked`, and the restore token the portal returns is kept in
`$XDG_STATE_HOME/foss-rdp/` (`portal-screencast.token`,
`portal-remote-desktop.token`, mode 0600). A later connection replays the
token, so one approval on the host covers subsequent connections from the same
client. If the portal rejects a stored token — the grant was revoked, or the
portal version changed — the server deletes that file, retries once without a
token, and asks again; delete the files yourself to force a fresh prompt.

This does not make an unattended host reachable by itself. The portal only
exists inside a logged-in, unlocked user session, so a reboot, a greeter, or a
locked screen still needs someone at the host before a portal-based stream can
start. For access without that, the connection needs the token gate described
in the [README](../README.md) and a system-level capture path, which is not
implemented yet.

With automatic input selection, if the RemoteDesktop interface is **definitely
absent**, the server can use the experimental wlroots virtual-input protocols.
It requires a single seat, a single output matching the captured monitor, a
usable single-layout XKB keymap, and a separate local control approval for each
streaming connection. The local approval dialog uses `zenity`; if it cannot be
shown or is denied, the stream remains view-only. Screen-sharing approval is
not control approval. If the output, seat or keymap changes, input is disabled
until the stream is restarted. Initial keyboard support covers the base and
Shift levels of the compositor keymap; other layout features may not work yet.

The portal remains preferred. A portal denial, timeout, or other transient
failure **never** triggers the wlroots fallback. Explicit
`--input-backend wayland` uses only the portal; leave input on `auto` to allow
this fallback. Neither an advertised protocol nor an approval authenticates or
encrypts the remote connection: use a trusted network or secure tunnel.

The Linux server archive includes a read-only diagnostic. Run it as your
normal desktop user from a terminal **inside the graphical Wayland session**:

```sh
python3 ./diagnose-wayland.py | tee wayland-diagnostic.txt
```

When running from a source checkout, use `python3 scripts/diagnose-wayland.py`
instead. Python 3 is required; the optional `wayland-info` utility (normally
in the `wayland-utils` package) provides protocol details. The report contains
only session-type and availability summaries, not screen contents, monitor
names, addresses, or full environment values. It is not uploaded anywhere;
review `wayland-diagnostic.txt` before sharing it. A successful probe does not
exercise input or grant control, and a missing or failed tool is reported as
unknown rather than as an unsupported compositor.

The Linux server archive also includes `wayland-input-test.html`, a local test
page. On the server, open it in a browser (for example,
`xdg-open ./wayland-input-test.html`), then connect remotely and interact with
its test box. It shows movement, button, wheel and keyboard events; use Reset
between clients and Generate report to copy results. It sends nothing over the
network, but displays the keys you type: use only test text and review the
report before sharing it. Screen-sharing and control prompts must still be
approved separately. For a source checkout, the file is in `scripts/`.

Automated [Forky/Budgie keyboard acceptance](keyboard-testing.md) drives the
real Rust viewer on X11 and native Wayland through the production server into a
remote Wayland application: 120 cases per source backend/renderer, covering every mapped
key plus modifier/release/rapid-tap checks. The validation record spells out its
isolated shortcut/keymap configuration and hardware limits.

See [capture geometry and H.264 scaling](ci/wayland-initial-pixel-geometry.md)
for how logical monitor coordinates differ from captured and encoded pixels.
