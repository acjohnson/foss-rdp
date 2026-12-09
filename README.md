# foss-rdp

**High-performance, cross-platform remote desktop for local networks.**

foss-rdp is an open-source remote desktop system built for speed and stability
on LANs (Wi-Fi and wired Ethernet). A single server runs on **Windows** or
**Linux**; lightweight clients connect from **Windows, Linux, macOS, Android,
and iOS** — with a design that keeps the door open for more platforms later.

**Status: Milestones 1–2.** The X11/Xlibre streaming pipeline is verified
end to end at **30 fps, 1280×720** (release build). Linux now selects Wayland
when `WAYLAND_DISPLAY` is set, using xdg-desktop-portal ScreenCast/RemoteDesktop
and PipeWire; Windows has DXGI Desktop Duplication capture and `SendInput`.
The Wayland integration test requires a running portal session and is ignored
by default. Flutter UIs remain the next milestone.

## Goals

- **LAN-first performance** — hardware-accelerated capture and H.264 encoding,
  a pipeline designed around frame deadlines rather than around convenience.
- **Display servers as first-class citizens** — Wayland, X11, and Xlibre are
  all supported targets from day one of development, not afterthoughts.
- **Stable and predictable** — small surface area, a versioned protocol, and
  no dependence on external remote-desktop stacks.
- **Truly cross-platform** — one Rust core shared by the server, the desktop
  clients, and the mobile clients; a Flutter UI layer for all five client
  platforms.
- **Grows incrementally** — streaming and input first; audio, clipboard, file
  transfer, and printing follow once the core is stable.

## Platform support

| Component | Platforms | Display stack            | Status            |
| --------- | --------- | ------------------------ | ----------------- |
| Server    | Windows   | DXGI Desktop Duplication + SendInput | **implemented (M2)** |
| Server    | Linux     | X11, Xlibre              | **working (M1)**  |
| Server    | Linux     | Wayland (portals + PipeWire) | **implemented (M2)** |
| Client    | Windows, Linux, macOS | —             | CLI working (M1), Flutter planned (M3) |
| Client    | Android, iOS          | —             | planned (M3)      |

## Building

### Rust workspace

```sh
cargo build --workspace
cargo test --workspace
```

The X11 integration tests (capture, MIT-SHM, XTEST) are `#[ignore]`d by
default and need a display — run them headlessly with:

```sh
xvfb-run -a cargo test --workspace -- --include-ignored
```

The ignored Wayland integration test is also discovered by that command, but
skips unless `FOSS_RDP_RUN_WAYLAND_TESTS=1` and `WAYLAND_DISPLAY` are set. Run
it only in a headless wlroots session with `xdg-desktop-portal-wlr`, PipeWire,
and ScreenCast/RemoteDesktop permission-store grants pre-seeded:

```sh
FOSS_RDP_RUN_WAYLAND_TESTS=1 cargo test -p foss-rdp-core \
  portal_pipewire_capture_and_remote_input_work -- --ignored --nocapture
```

The portal owns its permission store and backend policy; the test intentionally
does not manipulate permissions or auto-accept user consent.

For real-world frame rates build with optimizations (the M1 numbers —
30 fps at 1280×720 — are from `--release`):

```sh
cargo build --workspace --release
```

### Server

```sh
cargo run -p foss-rdp-server
# listens on 0.0.0.0:4891 — override with FOSS_RDP_ADDR=host:port
```

### CLI client (smoke test)

```sh
cargo run -p foss-rdp-client -- 127.0.0.1:4891
```

### Flutter client

The Flutter app lives in `flutter/`. To generate the per-platform shells:

```sh
cd flutter
flutter create --platforms=windows,linux,macos,android,ios .
flutter run
```

See [`flutter/README.md`](flutter/README.md) for details.

## Repository layout

| Path                | Purpose                                              |
| ------------------- | ---------------------------------------------------- |
| `crates/protocol`   | Wire protocol: messages, framing, versioning         |
| `crates/core`       | Platform abstractions: capture, input, codec, render |
| `crates/transport`  | Framed asynchronous networking                       |
| `crates/server`     | Server daemon binary                                 |
| `crates/client`     | Client core library + CLI binary                     |
| `crates/ffi`        | C ABI surface consumed by the Flutter clients        |
| `flutter/`          | Flutter client app (all five client platforms)       |
| `ARCHITECTURE.md`   | Design document — read this before contributing      |

## Roadmap

- **M1 (done)** — X11/Xlibre slice: SHM capture → H.264 → transport →
  decode/viewer → XTEST input, verified at interactive frame rates
- **M2 (done)** — Wayland (xdg-desktop-portal ScreenCast/RemoteDesktop over
  PipeWire) and Windows DXGI capture/SendInput
- **M3** — Flutter client UIs on all five platforms
- **v1** — audio, clipboard sync, multi-monitor, pairing/authentication
- **v2** — file transfer, printing, mature Android/iOS clients
- **later** — QUIC transport, AV1, additional client platforms

## License

[MIT](LICENSE)
