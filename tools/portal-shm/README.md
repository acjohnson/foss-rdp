# Testing a shrink-sealed xdg-desktop-portal-wlr allocator

The experimental patch targets upstream v0.8.5. It allocates a fresh Linux
MemFd, sizes and shrink-seals it before Wayland import, and falls back to the
original `shm_open` allocation if that fails. It does not seal against writes.
Resizing a capture uses newly allocated buffers, not truncation of a shared FD.

## Build without installing

Use a native Linux shell with Meson, Ninja, a C compiler, pkg-config and the
portal development dependencies. On Debian/Ubuntu those include
`libpipewire-0.3-dev libwayland-dev libwayland-bin libsystemd-dev libinih-dev
libgbm-dev libdrm-dev`. Then, from the foss-rdp checkout:

```bash
tools/portal-shm/build.sh "$HOME/xdpw-foss-test"
```

The builder verifies pinned upstream source and protocol archives and writes
`$HOME/xdpw-foss-test/xdg-desktop-portal-wlr`. It does not run `meson install`,
overwrite distro files, or change systemd services.

## Validate in isolation

With the normal headless Wayland test dependencies installed:

```bash
FOSS_RDP_TEST_PORTAL_WLR="$HOME/xdpw-foss-test/xdg-desktop-portal-wlr" \
  scripts/test-wayland-headless.sh
```

This starts a private D-Bus, Wayland and PipeWire session and asserts successful
native-layout publications via **both** mapped and forced `pread` paths.

To use the test portal with your existing desktop, run as the desktop user
from a terminal inside that session. Stop the usual foss-rdp server first if
it binds the same port. Prefix your usual server command with:

```bash
env -u FOSS_RDP_PIPEWIRE_MEMFD tools/portal-shm/run-server.sh \
  "$HOME/xdpw-foss-test/xdg-desktop-portal-wlr" ./foss-rdp-server [usual arguments]
```

This starts the backend and frontend on a private D-Bus session, reusing your
Wayland socket and PipeWire runtime. It leaves desktop-wide services alone.
If your distro installs the frontend elsewhere, set
`FOSS_RDP_TEST_PORTAL_FRONTEND` to its path. This wrapper is for capture testing;
other portal integrations may not behave like the normal desktop session.
Exit the test server to stop the private session. To revert, run your ordinary
server command again; no package rollback is needed.

Start a stream and confirm `path=mapped` and nonzero `native_mapped_frames`.
Only then compare against the same wrapper prefixed with
`FOSS_RDP_PIPEWIRE_MEMFD=pread`, keeping the workload, geometry, and encoder
settings fixed. Headless validation does not establish throughput on a real
Budgie/labwc session.
