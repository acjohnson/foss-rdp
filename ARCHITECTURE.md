# foss-rdp Architecture

This document describes the intended design of foss-rdp. Milestones M0–M2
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

### 3.1 Wayland — **implemented (M2, primary Linux target)**

- **Capture:** ashpd drives the cross-compositor
  `org.freedesktop.portal.ScreenCast` session and obtains its PipeWire remote;
  pipewire-rs consumes the selected monitor stream. The portal owns the
  consent flow, and `WAYLAND_DISPLAY` selects this backend by default.
- **Input injection:** ashpd's `RemoteDesktop` portal is preferred. When its
  interface is definitely absent, automatic selection can use wlroots virtual
  keyboard and pointer protocols for a matching single-monitor capture, after
  explicit local approval for each connection. Portal denial or failure never
  triggers fallback. Missing approval or support leaves the stream view-only.
- **Consent persistence:** both portal sessions are opened with persist mode 2
  (`ExplicitlyRevoked`) and the restore token the portal issues is stored under
  `$XDG_STATE_HOME/foss-rdp/` (`portal-screencast.token`,
  `portal-remote-desktop.token`, mode 0600) and replayed on the next
  connection, so a host is approved once and later connections do not need
  someone in front of it. A token the portal rejects is discarded and the
  session is retried once without it, so a revoked grant cannot wedge every
  future connection. Tokens are per portal interface, since the RemoteDesktop
  grant covers the session's capture and devices together.
- **Verification:** an ignored headless portal/PipeWire integration test
  checks a captured BGRA frame. A separate ignored test exercises pointer
  injection on RemoteDesktop-capable portals. Headless Sway tests also observe
  direct virtual-input events in a Wayland window with a test-only consent
  substitute; they do not replace interactive compositor-specific testing.
- **Known follow-ups:** wlroots input is experimental and initially supports one
  output and one keyboard layout. PipeWire delivers CPU frames in this slice;
  DMA-BUF and cursor metadata optimizations remain future work. Persistence
  needs a live, unlocked user session to start with — a portal grant cannot be
  replayed from a greeter or before login; unattended boot needs a system-level
  capture path (KMS/DRM + libinput from a service), which remains future work.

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

### 3.3 Windows — **implemented (M2)**

- **Capture:** DXGI Desktop Duplication API captures the selected output and
  copies frames into a CPU-readable staging texture as BGRA8. Output index is
  selected by the caller. Cursor-shape compositing and a fully GPU-resident
  encoder path remain follow-ups.
- **Input:** `SendInput` handles normalized absolute pointer motion, mouse
  buttons, wheel, and common X11 keysyms. `BlockInput` is never used.
- The implementation and its windows-rs dependency are target-gated so Linux
  and macOS builds do not pull in Windows APIs.

### 3.4 macOS — *planned (server is a stretch goal)*

- **Capture:** ScreenCaptureKit (macOS 12.3+) with a fallback path to the
  legacy CGDisplayStream.
- **Input:** CGEventTap injection (requires Accessibility permission).

## 4. Media pipeline

- **Pixel format:** capture backends produce BGRA8 (the native format of
  DXGI and most Linux paths); conversion happens only when required.
- **Codec:** H.264 High profile for v0 — universally hardware-decodable,
  including on phones. Software encoding is **OpenH264** (BSD-2-Clause) —
  the default. An experimental x264 backend uses a separately built process;
  standard binaries do not link or bundle libx264. Hardware encoders in priority order:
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
- **Authentication (implemented, pre-shared token):** when the server is
  started with `--auth-token-file PATH` (or `--auth-token-generate`) it
  advertises `auth_required` and accepts nothing before a matching `Auth`
  message. The token is compared in constant time, is capped at 512 bytes, and
  never appears in logs or `Debug` output. Clients pass the same file with
  `--auth-token-file`, `FOSS_RDP_AUTH_TOKEN_FILE`, or — for the Flutter
  clients — `frdp_set_auth_token` before connecting. This is the gate that
  lets a headless or remote host be reached without someone clicking
  "Allow" on it; it is a shared secret, so it protects the wire, not the
  endpoint's identity.
- **Authentication (planned):** replace the shared secret with pairing: first
  connection requires a code shown on the server session; the pair exchanges
  long-term keys stored on both sides (similar in spirit to SSH's
  known_hosts). After pairing, connections authenticate with the stored keys,
  and TLS 1.3 carries the token exchange. No accounts, no cloud.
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
- **Rendering (current):** the FFI bridge returns decoded RGBA buffers to
  Flutter. A zero-copy native-texture pipeline remains a future optimization;
  it is not the current implementation.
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
└── .github/workflows/    # CI: fmt, clippy, test (3 OSes), analyze,
                          # Android/iOS build runners, edge releases on main
```

Dependency rule: `protocol` depends on nothing internal; `core` depends only
on `protocol`; `transport` depends only on `protocol`; `server`/`client`/`ffi`
compose them. Platform crates (ashpd, pipewire-rs, windows-rs, …) are introduced only
inside `core`'s backend modules and behind OS target gates.

## 9. Roadmap

| Milestone | Scope                                                             |
| --------- | ----------------------------------------------------------------- |
| **M0** ✅ | Repository, workspace, protocol, transport, handshake, CI          |
| **M1** ✅ | X11 capture+input, software H.264, CLI client renders frames — 30 fps at 1280×720 verified end to end (MIT-SHM, release build) |
| **M2** ✅ | Wayland portal/PipeWire capture+input, Windows DXGI capture + SendInput |
| **M3**    | Flutter client on all five platforms: connection UI, streaming viewer, pointer/keyboard input |
| **M4** 🚧 | Stability pass on LAN: latency tuning, damage-based capture, audio — [plan and baseline](M4.md) |
| **M5**    | Clipboard sync, multi-monitor                                      |
| **M6**    | Mobile hardening: touch gestures, background modes, mature Android/iOS clients |
| **M7**    | File transfer, printing                                            |

M1–M2 deliver the primary focus: **stable, high-performance streaming and
input over the LAN**. Wayland uses compositor-mediated consent; Windows and
X11 use their native desktop APIs. Everything after builds on that foundation.

## 10. Non-goals (for now)

- Internet-scale NAT traversal, relays, or hosted infrastructure
- Being a virtualization/VDI solution (this is remote *access*, not remote
  *machines* — a headless Wayland session is supported for testing from M2)
- Supporting X11-only or Wayland-only Linux: both are required, always
