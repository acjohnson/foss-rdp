# foss-rdp Architecture

This document describes the intended design of foss-rdp. Milestones M0–M1
are implemented (see §9); sections marked *planned* describe work that has
not landed yet.

## 1. Design goals

1. **Performance on LANs.** The pipeline is organized around frame deadlines:
   capture → encode → send → receive → decode → render, with hardware
   acceleration wherever the platform offers it. Network conditions on a LAN
   are good and predictable; we optimize for that first and add congestion
   control later rather than complicating v0.
2. **Wayland, X11, and Xlibre are all first-class.** Wayland is the present
   and future of Linux display servers, X11 is still ubiquitous, and Xlibre
   (the X11 fork) must work without special-casing. The architecture therefore
   has a *backend seam* — a small trait interface — with one implementation
   per display stack. Xlibre is API-compatible with X11 and shares the X11
   backend; it needs verification, not separate code.
3. **One core, many front-ends.** All platform logic lives in Rust. UIs are
   thin: a Flutter app for all five client platforms, plus a CLI. New client
   platforms are added by porting Flutter (or writing a thin UI over the same
   core), not by rewriting the stack.
4. **No external remote-desktop dependencies.** The protocol, capture, codec,
   and input layers are ours. We borrow *ideas* from existing projects, never
   their code or wire formats.
5. **Local-only by default.** The server binds to your network; there is no
   cloud component, no account, no rendezvous server. NAT traversal and relay
   infrastructure are out of scope for the foreseeable future.

## 2. System overview

```
        SERVER (Windows / Linux)                CLIENT (Win / Linux / macOS /
        ┌───────────────────────────┐            Android / iOS)
        │  capture backend          │            ┌───────────────────────────┐
        │  (wayland | x11 | dxgi)   │            │  render backend           │
        │        ↓                 │            │        ↑                 │
        │  encoder                 │   video    │  decoder                 │
        │  (H.264 hw / sw)         │ ─────────► │  (H.264 hw / sw)         │
        │        ↓                 │  frames    │        ↑                 │
        │  protocol framing        │            │  protocol framing        │
        │        ↓                 │            │        ↑                 │
        │  transport (TCP → QUIC,  │ ═════════► │  transport               │
        │  TLS 1.3, pairing auth)  │ ◄═════════ │                          │
        │        ↑                 │  input,    │        ↓                 │
        │  input injector          │  control   │  input capture           │
        │  (portal | xtest | send) │            │  (pointer, keyboard,     │
        └───────────────────────────┘            │   wheel, touch)          │
                                                 └───────────────────────────┘
        side channels (planned): audio (Opus), clipboard, file transfer,
        printing — each is an independent stream on the same connection
```

The server captures the desktop, encodes it, and pushes frames over the
transport. The client decodes and renders them, and sends input events back.
Control messages (handshake, stream start/stop, ping) share the connection.

## 3. Display backends (server side)

All backends implement two traits from `crates/core`:

- `Capture` — produces `Frame`s (BGRA/RGBA, stride, timestamp)
- `InputInjector` — consumes `InputEvent`s (pointer, keys, wheel)

### 3.1 Wayland — *planned, primary Linux target*

- **Capture:** the cross-compositor path is **PipeWire +
  xdg-desktop-portal** (`org.freedesktop.portal.ScreenCast`). It works on
  GNOME, KDE, and wlroots-based compositors without per-compositor code, and
  it handles the user-consent prompt natively.
- **Input injection:** the portal's `RemoteDesktop` interface
  (`org.freedesktop.portal.RemoteDesktop`) provides pointer/keyboard
  injection with the same consent model.
- **Low-latency optimization (later):** direct wlroots protocols
  (`wlr-screencopy`, `wlr-virtual-pointer`) bypass PipeWire for supported
  compositors. Same trait, different backend — selected at runtime.
- **Headless/virtual displays (later):** for servers without a physical
  session, a headless compositor (e.g. via `wlroots` headless backend)
  provides the display the capture backend reads from.

### 3.2 X11 and Xlibre — **implemented (M1)**

- **Capture:** MIT-SHM shared-memory segments — the server writes frames
  straight into a process-shared segment (`ShmGetImage`), so nothing crosses
  the socket; a plain `GetImage` path is kept as an automatic fallback for
  servers without SHM. Measured: ~1 ms per 1280×720 frame. *Damage events
  (skip frames when nothing changed) remain planned for M4.*
- **Input:** XTEST fake input events (works with all window managers, does
  not require XTEST extension fallbacks in the common case). Keysyms are
  resolved against the server's own keyboard layout; wheel input is
  synthesized as buttons 4/5 (X11 convention).
- **Xlibre:** treated as X11. It is a fork of the X server and remains
  API/protocol compatible; the same backend code path serves both. A CI job
  will verify against Xlibre when packaging allows. No `#ifdef`-style
  divergence is planned.

### 3.3 Windows — *planned*

- **Capture:** DXGI Desktop Duplication API (GPU-to-GPU, no readback
  stalls), with cursor composited from the duplication's pointer shape
  updates.
- **Input:** `SendInput` for pointer/keyboard; `BlockInput` never used.

### 3.4 macOS — *planned (server is a stretch goal)*

- **Capture:** ScreenCaptureKit (macOS 12.3+) with a fallback path to the
  legacy CGDisplayStream.
- **Input:** CGEventTap injection (requires Accessibility permission).

## 4. Media pipeline

- **Pixel format:** capture backends produce BGRA8 (the native format of
  DXGI and most Linux paths); conversion happens only when required.
- **Codec:** H.264 High profile for v0 — universally hardware-decodable,
  including on phones. Software encoding is **OpenH264** (BSD-2-Clause) —
  chosen and locked in for M1; GPL components (x264) are deliberately
  excluded from the project. Hardware encoders in priority order:
  NVENC → AMF → QSV → VideoToolbox → VA-API, layered on top of the software
  path in M4+. AV1 is a later optimization once hardware decode is
  ubiquitous on client devices. Measured (M1, software, 1280×720): ~17 ms
  per frame — enough headroom for 30 fps on modest hardware.
- **Latency strategy (planned):** low-latency encoder settings (no B-frames,
  short GOP, periodic keyframes), decode-ahead bounded to a single frame,
  and capture pacing driven by display refresh rather than a fixed timer.
- **Damage-based capture (planned):** backends report dirty regions; the
  encoder skips full-frame work when only a small region changed (critical
  for static desktops — this is what keeps idle bandwidth near zero).

## 5. Transport & security

- **v0:** length-prefixed frames over TCP. Simple, debuggable, works
  everywhere.
- **Planned:** QUIC/UDP for lower latency and built-in congestion control;
  TLS 1.3 on both transports (rustls — no OpenSSL dependency).
- **Authentication (planned):** first connection requires a pairing code
  shown on the server session; the pair exchanges long-term keys stored on
  both sides (similar in spirit to SSH's known_hosts). After pairing,
  connections authenticate with the stored keys. No accounts, no cloud.
- **Authorization model:** the OS user session running the server decides
  what is visible; portal consent dialogs (Wayland) remain the user's
  final say on what a client can capture or control.

## 6. Protocol (`crates/protocol`)

- **Versioned:** `PROTOCOL_VERSION` exchanged in `Hello`; mismatched
  versions are rejected with a clear error.
- **Framing:** 4-byte big-endian length prefix + payload, with a 16 MiB
  frame cap (DoS guard). *Current payload encoding is JSON for
  debuggability; a compact binary encoding (postcard/protobuf-style) is
  planned before v1.0 — the framing layer makes this a localized change.*
- **Message catalog:**
  - control: `Hello`, `Auth`, `StartStream`, `StopStream`, `Ping`/`Pong`,
    `Error`, `Bye`
  - media: `VideoFrame` (pts, keyframe flag, payload)
  - input: `InputEvent` (pointer move/button, key, wheel) — coordinates are
    normalized 0..=1 so clients with different resolutions map cleanly
  - *planned:* audio frames, clipboard offers, file transfer chunks
- **Extensibility:** unknown message types are rejected per version, not
  silently ignored; new features bump minor behavior via capability
  negotiation in `Hello` (planned).

## 7. Client architecture

```
flutter/ (Dart UI — all 5 platforms)
   │  dart:ffi
   ▼
crates/ffi  (C ABI: connect, ping, session control, frame callbacks)
   │
   ▼
crates/client  (session logic, protocol driver)
   │
   ▼
crates/core  (decode + render backends, input capture)
```

- The Flutter app owns widgets, settings, pairing UI, and platform
  channels; every performance-critical byte goes through the Rust core.
- **Rendering:** decoded frames reach Flutter through a native texture
  (Flutter's texture registry / `Texture` widget) so pixels never bounce
  through a Dart copy. The render backend in `crates/core` produces that
  texture on each platform (wgpu or platform-native: Direct3D, Metal,
  OpenGL ES).
- **Mobile:** the same crates compile for Android (NDK) and iOS (Xcode);
  `crates/ffi` exposes the C ABI that Kotlin/Swift glue calls through
  `dart:ffi`.

## 8. Repository layout

```
foss-rdp/
├── Cargo.toml            # workspace
├── ARCHITECTURE.md       # this file
├── crates/
│   ├── protocol/         # messages + framing (no I/O, no platform code)
│   ├── core/             # Capture/VideoEncoder/InputInjector/FrameRenderer
│   │   └── platform/     # linux (wayland+x11), windows, macos backends
│   ├── transport/        # framed async TCP (QUIC+TLS planned)
│   ├── server/           # server binary
│   ├── client/           # client core library + CLI binary
│   └── ffi/              # C ABI for Flutter
├── flutter/              # Flutter client app
└── .github/workflows/    # CI: fmt, clippy, build, test (3 OSes) + analyze
```

Dependency rule: `protocol` depends on nothing internal; `core` depends only
on `protocol`; `transport` depends only on `protocol`; `server`/`client`/`ffi`
compose them. Platform crates (wayland-client, pipewire, windows-rs, …) will
be introduced *only* inside `core`'s backend modules, behind `cfg` targets.

## 9. Roadmap

| Milestone | Scope                                                             |
| --------- | ----------------------------------------------------------------- |
| **M0** ✅ | Repository, workspace, protocol, transport, handshake, CI          |
| **M1** ✅ | X11 capture+input, software H.264, CLI client renders frames — 30 fps at 1280×720 verified end to end (MIT-SHM, release build) |
| **M2**    | Wayland capture+input via portals, Windows DXGI backend            |
| **M3**    | Flutter client (desktop): pairing UI, hardware decode, input       |
| **M4**    | Stability pass on LAN: latency tuning, damage-based capture, audio |
| **M5**    | Clipboard sync, multi-monitor                                      |
| **M6**    | Android/iOS clients                                               |
| **M7**    | File transfer, printing                                            |

M1–M2 deliver the primary focus: **stable, high-performance streaming and
input over the LAN**. Everything after builds on that foundation.

## 10. Non-goals (for now)

- Internet-scale NAT traversal, relays, or hosted infrastructure
- Being a virtualization/VDI solution (this is remote *access*, not remote
  *machines* — headless session support is the one exception, planned for M2+)
- Supporting X11-only or Wayland-only Linux: both are required, always
