<p align="center">
  <img src="assets/icons/foss-rdp-client-128.png" width="96" alt="foss-rdp client icon">
</p>

<h1 align="center">foss-rdp</h1>
<p align="center"><strong>Your desktop. Across the room. Across your devices.</strong></p>
<p align="center">Open-source remote desktop, built LAN-first with Rust + Flutter.</p>
<p align="center">
  <a href="https://github.com/acjohnson/foss-rdp/releases/tag/edge">Download edge builds</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="M4.md">M4 progress</a> ·
  <a href="ARCHITECTURE.md">Architecture</a>
</p>

<p align="center">
  <img src="assets/screenshots/connect-desktop.png" width="920" alt="Real foss-rdp Linux Flutter client: dark connection screen with server address, port and Connect button">
</p>
<p align="center"><em>Actual Linux release client, captured under Xvfb. No mockup or simulated remote session.</em></p>

foss-rdp is an open-source remote desktop system built for speed and stability
on LANs (Wi-Fi and wired Ethernet). A single server runs on **Windows** or
**Linux**; lightweight clients connect from **Windows, Linux, macOS, Android,
and iOS** — with a design that keeps the door open for more platforms later.

**Status: M4 underway — LAN stability and performance.** Flutter streaming
clients are built for Linux, Windows, macOS, Android, and iOS. Right-click,
scrolling, arrows, and Shift are user-verified in both Linux clients on
Budgie 10.10 / Wayland / labwc. Other platform builds do not imply equivalent
hands-on verification. The [M4 plan](M4.md) tracks repeatable baselines,
automated stability gates and soaks, server/client stage timing and damage-driven
capture/encode suppression, and default-on Linux audio (best-effort; A/V synchronization pending). Client-local timing
snapshots are available from the viewer toolbar; they are not input-to-photon
measurements.

Wayland capture uses portals/PipeWire. Input prefers the RemoteDesktop portal;
when that interface is definitely absent, eligible wlroots compositors can use
virtual input after explicit local per-connection approval. Denial never triggers
a permission bypass. X11/Xlibre and Windows use native capture/input backends.

**Security:** connections are currently unauthenticated and unencrypted. Use only
on trusted networks. The screen picker may begin sharing immediately after a
selection; it is separate from remote-control approval.

## Quick start

1. Download the matching server/CLI archive and Flutter client from
   [edge releases](https://github.com/acjohnson/foss-rdp/releases/tag/edge).
   These are development builds, not a hardened production release.
2. On a **trusted LAN**, start `foss-rdp-server` on the desktop you want to share.
   Allow TCP port **4891** through the local firewall only for that network.
3. Open the Flutter client on another device, enter the server's LAN address,
   and connect. On Wayland, select a screen in the local picker; remote control
   requires separate local approval when applicable.

**What works today:** H.264 screen streaming, remote pointer/keyboard input,
resizable Flutter clients, native Linux/Windows capture paths, and portal-based
Wayland sharing. **What comes next:** measured stability under adverse network
conditions, latency/damage work, and optional audio. No audio, clipboard sync,
or authentication/encryption yet. See [platform support](#platform-support).

<details>
<summary><strong>A closer look at the compact layout</strong></summary>

<img src="assets/screenshots/connect-compact.png" width="300" alt="Real Linux Flutter client in a compact native window">

The same Linux app in a narrower window—not a mobile-device screenshot.
[Capture method and provenance](assets/screenshots/README.md).

</details>

## Design goals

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
| Client    | Windows, Linux | —             | CLI and Flutter implemented; CI builds |
| Client    | macOS | — | Flutter/CLI ARM64 builds on Linux; Darwin x86_64 CLI/window/reconnect/input acceptance under Darling, not ARM64 runtime |
| Client    | Android | — | Flutter implemented; CI builds |
| Client    | iOS | — | Unsigned ARM64 app cross-built on Linux; static app/IPA audits, device runtime untested |

## Building

### Rust workspace

```sh
cargo build --workspace
cargo test --workspace
```

On Linux, building the Wayland support also requires the PipeWire and
libxkbcommon development packages (on Debian: `libpipewire-0.3-dev`,
`libspa-0.2-dev`, and `libxkbcommon-dev`). Running the released Linux binaries
requires the corresponding runtime libraries.

The X11 integration tests (capture, MIT-SHM, XTEST) are `#[ignore]`d by
default and need a display — run them headlessly with:

```sh
xvfb-run -a cargo test --workspace -- --include-ignored
```

The ignored Wayland ScreenCast integration test is also discovered by that
command, but skips unless `FOSS_RDP_RUN_WAYLAND_TESTS=1` and `WAYLAND_DISPLAY`
are set. It can run in a headless wlroots session with `xdg-desktop-portal-wlr`
and PipeWire:

```sh
FOSS_RDP_RUN_WAYLAND_TESTS=1 cargo test -p foss-rdp-core \
  portal_screencast_returns_a_valid_frame -- --ignored --nocapture
```

A separate ignored `remote_desktop_portal_injects_pointer` test is available
for portal backends that implement RemoteDesktop and have pre-authorized
permission. `scripts/test-wayland-headless.sh` also tests the wlroots virtual
keyboard and pointer against an isolated Sway session and a `wev` window. Its
test-only dialog substitute is confined to that isolated test process; real
server connections always require local approval.

For real-world frame rates build with optimizations (the M1 numbers —
30 fps at 1280×720 — are from `--release`):

```sh
cargo build --workspace --release
```

### Server

```sh
# Default: 0.0.0.0:4891, 30 fps, 8 Mbps H.264
foss-rdp-server --help
foss-rdp-server --host 192.168.1.10 --port 5000 --fps 30 --bitrate 4000000
# Or use one address (brackets are required around IPv6 when specifying a port):
foss-rdp-server --listen '[::1]:5000' --name 'Workstation' --no-input
```

When running from source, replace `foss-rdp-server` with
`cargo run -p foss-rdp-server --`. The server has **no authentication or
encryption** and listens on all interfaces by default; use it only on a
trusted network, or bind to loopback and use a secure tunnel.

| Option | Purpose |
| --- | --- |
| `--host`, `--port`, `--listen` / `--addr` / `--address` | Listen host and port; port 0 asks the OS to choose a free port |
| `--fps`, `--bitrate` | Stream frame rate (1–240 fps) and H.264 bitrate in bits/second |
| `--name` | Server name sent in the handshake |
| `--display` | Force a display index instead of accepting the client's choice |
| `--capture-backend`, `--input-backend` | Choose `auto` or a supported platform backend (Linux: `x11` / `wayland`; Windows: `dxgi` capture / `sendinput` input) |
| `--no-input` | View-only server: ignore all remote input |
| `--request-capture-permission` | macOS only: request Screen Recording locally **before listening**; network peers cannot request a prompt |
| `--log` | tracing filter, e.g. `info` or `foss_rdp_server=debug` |

macOS defaults to permission-gated `coregraphics` capture. Native `cgevent`
input requires **locally pre-granted Accessibility** access and never requests a
remote trust dialog. Accessibility trust is not peer authentication: this server
still requires a trusted network or secure tunnel. The explicit `screenkit`
backend adds asynchronous ScreenCaptureKit capture; macOS 13+ system-output audio
is negotiated separately and can be disabled with `--no-audio` (no microphone).
These newer backends are implemented but **not granted-path qualified** on the
pinned Linux compatibility runtime; see [current evidence and limits](docs/apple-builds.md#final-macos-server-pass-lifecycle-input-and-screencapturekit).
For the qualified view-only path, grant Screen Recording locally
in System Settings, or explicitly start with
`foss-rdp-server --request-capture-permission --no-input --no-audio`.
Without permission, capture fails closed rather than prompting a remote peer.
The [Linux-hosted Darwin acceptance gate](docs/apple-builds.md#real-macos-server-streaming-acceptance-linux-x86-host)
requires real desktop capture through the production H.264 server and client
decoder; this is compatibility-runtime evidence, not Apple TCC or ARM64 execution. Wayland's portal chooses the
screen and ignores the display index; it may ask for local consent. X11 uses
the index as a screen number, while Windows uses a DXGI output index. Capture
and input backends can be selected independently. Some portal configurations
show only a crosshair or screen chooser, without an explanatory sharing dialog:
selecting an output may start sharing immediately. The separate local control
approval is not a screen-sharing warning.

Both viewers negotiate a bounded, consent-preserving reconnect lease with
supporting servers. Automated reconnect acceptance covers both clients. A valid
reconnect within
30 seconds retains approved capture/control resources; expiry, revocation,
explicit stop or server restart requires fresh approval. This remains
trusted-network-only, not encrypted pairing. See
[recovery and validation boundaries](docs/client-recovery.md).

#### Wayland control troubleshooting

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

Automated [Forky/Budgie keyboard acceptance](docs/keyboard-testing.md) drives the
real Rust viewer on X11 and native Wayland through the production server into a
remote Wayland application: 120 cases per source backend/renderer, covering every mapped
key plus modifier/release/rapid-tap checks. The validation record spells out its
isolated shortcut/keymap configuration and hardware limits.

Existing `FOSS_RDP_ADDR`, `FOSS_RDP_FPS`, `FOSS_RDP_BITRATE`,
`FOSS_RDP_NAME`, and `RUST_LOG` environment variables remain supported. CLI
arguments override them; `--host` and `--port` each override their respective
address component. An explicit `--listen` / `--addr` / `--address` cannot be combined with
`--host` or `--port`. Invalid settings are reported at startup rather than
silently replaced or clamped.

### CLI client

```sh
foss-rdp-client --help
foss-rdp-client 192.168.1.10:5000 --display 0
foss-rdp-client --host 192.168.1.10 --port 5000 --view-only
foss-rdp-client --addr '[::1]:5000' --smoke --pings 3
foss-rdp-client localhost:5000 --frames 60
```

From source, replace `foss-rdp-client` with `cargo run -p foss-rdp-client --`.
The optional positional address remains supported; a hostname or IP without a
port uses 4891. `--addr` / `--address` provides an alternative to the
positional address, and cannot be combined with `--host`. `--port` can be
used with an address and overrides its port. `FOSS_RDP_SERVER` provides a default address and `FOSS_RDP_CLIENT_NAME` a
default client name; CLI arguments take precedence.

| Option | Purpose |
| --- | --- |
| `--host`, `--port`, `--addr` / `--address` | Server hostname/IP and port (IPv6 with a port must be bracketed) |
| `--display` | Requested remote display index (default 0) |
| `--name` | Client name sent in the handshake |
| `--timeout` | Seconds allowed for connection/handshake, each ping, and stream startup (default 45) |
| `--smoke`, `--pings` | Headless handshake and pings, followed by a best-effort stream request (`--pings` requires `--smoke`) |
| `--frames` | Headless mode: decode a positive number of frames and exit |
| `--view-only`, `--max-fps` | Disable forwarded input or limit interactive viewer refresh (not used in headless modes) |

Both tools support `--help` / `-h` and `--version` / `-V`. Unknown,
conflicting, missing, or invalid arguments return a nonzero exit status.

### Flutter client

The Flutter app lives in `flutter/`. To generate the per-platform shells:

```sh
cd flutter
flutter create --platforms=windows,linux,macos,android,ios .
flutter run
```

See [`flutter/README.md`](flutter/README.md) for details.

## Releases

Every merge into `main` updates the rolling [`edge` prerelease](../../releases/tag/edge)
with artifacts built by CI:

| Asset | Contents |
| ----- | -------- |
| `foss-rdp-<version>-linux-x86_64.tar.gz` / `-windows-x86_64.zip` | server + CLI client binaries, `README.md`, `LICENSE` (native Linux/Windows release builds) |
| `foss-rdp-<version>-macos-arm64.tar.gz` | Native server + CLI executables and validation record; **CoreGraphics capture; CGEvent/ScreenCaptureKit implementation with explicit runtime qualification limits** |
| `foss-rdp-flutter-android.apk` | Android client (arm64-v8a + x86_64) |
| `foss-rdp-flutter-ios-unsigned.ipa` | Complete ARM64 iOS 17+ app, built on Linux; requires your own signing/provisioning before installation |
| `foss-rdp-flutter-linux-x86_64.tar.gz` / `-windows-x86_64.zip` / `-macos-arm64.zip` | Flutter desktop bundles |

The `edge` tag is force-moved to each merge commit, so the release always
points at the newest successful `main` build. **No GitHub jobs use macOS
runners**: all workflows execute on Linux or Windows. Android and Linux/Windows
desktop bundles build on PRs; macOS Flutter is cross-built on Linux with genuine
ARM64 AOT and static audits, not native runtime certification. Desktop shells
are generated with `flutter create` in CI (never committed).

The pipeline is configured for **eight synchronized built assets** (ten displayed
with GitHub's two automatic source archives), including the restored native macOS
ARM64 server/CLI tarball and complete unsigned iOS device IPA. The iOS build links a UIKit/Flutter runner, actual Rust
FFI and production Dart release AOT; static bundle/export/dependency audits and an
IPA extraction/re-audit gate publication. This is not a static library or debug
bundle. The first successful `main` run after this change must finish before the
new IPA appears on `edge`.

**The IPA is unsigned/unprovisioned, not directly installable or App Store-ready.**
Re-sign its nested frameworks and app with your own valid identity, matching
provisioning profile and entitlements using trusted iOS signing/installation
tooling. No signing credentials are supplied or collected by CI. Device
launch/render/input/streaming remain untested. The SDK is a pinned, Apple-licensed,
build-only mirror dependency, not part of the download. The native macOS archive
requires actual Darwin CLI/window/reconnect/input acceptance on Linux as well as
ARM64 package audits; its first successful main publication restores it to edge.
CoreGraphics server capture now has granted-desktop streaming acceptance under
the Linux-hosted compatibility runtime, including live-source-loss handling.
Granted native input/ScreenCaptureKit/audio, live Apple TCC/resize semantics and
ARM64 execution remain unqualified. See [Apple build boundaries and iOS signing](docs/apple-builds.md).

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
- **M3 (implemented; platform verification varies)** — Flutter client UIs on all five platforms
- **M4 (in progress)** — [LAN stability, latency, damage capture, and audio](M4.md)
- **v1** — audio, clipboard sync, multi-monitor, pairing/authentication
- **v2** — file transfer, printing, mature Android/iOS clients
- **later** — QUIC transport, AV1, additional client platforms

## License

[MIT](LICENSE)

## Desktop icons and Linux launchers

![Client icon](assets/icons/foss-rdp-client-128.png)
![Server icon](assets/icons/foss-rdp-server-128.png)

Flutter builds carry custom platform launcher resources. On Linux, extract the
whole bundle to a permanent location and register its launcher **as your normal
user**, not with sudo:

```sh
cd /path/to/extracted/bundle
python3 install-linux-launcher.py ./foss_rdp_client
```

This installs the desktop entry and icons under `$XDG_DATA_HOME` (normally
`~/.local/share`). Launch “foss-rdp Client” from the application menu; re-pin an
old shortcut if it still has a cached generic icon. Moving the bundle requires
re-running the installer. Remove the `io.github.acjohnson.foss_rdp_client.desktop`
entry and matching hicolor icons to unregister it.

For the Rust server archive, `python3 install-linux-launcher.py
./foss-rdp-server --role server` creates a terminal launcher. The running terminal
normally retains its own taskbar icon. The CLI viewer has an embedded X11 window
icon; native Wayland CLI app-ID matching remains follow-up work. These additions
are available only in builds containing the icon changes, not older edge bundles.

See [icon design and platform limits](assets/icons/README.md). The icons above
are artwork, not UI screenshots.

## macOS builds, without a Mac Flutter build runner

The macOS Flutter archive is now **compiled and packaged on Linux**: real ARM64
release AOT, native launcher, Rust FFI, ad-hoc signing, and static bundle/ZIP audits.
This is build evidence, **not** ARM64 runtime, rendering, complete input, or
Gatekeeper/notarization validation. No Mac runners remain; iOS packaging also runs
on Linux. Native ARM64 server/CLI cross-builds now include actual x86_64 Darwin
CLI/shared-session suites, visible window rendering, restart/reconnect and retained
input acceptance under Darling on Linux. Flutter's separate Darling shader
compatibility remains deferred, not hidden behind a successful compile. See the [validation record](docs/apple-builds.md).

### Client load measurements and Linux audio

The real Linux release viewer is exercised under idle, changing-screen, and
CPU-contention workloads. [M4 load evidence](M4.md#controlled-client-load-measurement-pr-18)
reports separate decode, queue, RGBA conversion and Flutter stage costs—not
input-to-photon latency. [Linux audio scope and acceptance](docs/linux-audio.md)
describes default-on Linux system-output audio (PulseAudio / PipeWire-Pulse).
Audio uses the default output monitor and plays automatically in supported Linux
Rust and Flutter viewers. Mute from the client, or use server `--no-audio` to disable it.
It uses native `libpulse.so.0` with PulseAudio or PipeWire-Pulse—no `paplay`,
`parec`, or `pulseaudio-utils` requirement. Shared Rust/Flutter clients apply
bounded audio-clock-based video release scheduling when source timing is available;
this remains best-effort, not a physical lip-sync guarantee or audio-rate servo.

### Unexpected connection drops

Interactive Rust and Flutter viewers share a native reconnect engine. After an
established connection drops they keep the last image visible, show reconnect
status, and retry with a 0.5-second exponential backoff capped at 5 seconds.
A fresh handshake, stream and decoder are created for every recovered session.
Held/offline input is not replayed. Close the viewer (or press left Ctrl+Alt+Shift+Q in the
Rust viewer) to cancel retries. Initial connection errors and explicit remote
stream-stop/Bye messages remain terminal; headless `--smoke` / `--frames` stay
finite, non-retrying diagnostics. Escape is forwarded to the remote application
when connected with input enabled, just like other ordinary keys. See [recovery behavior](docs/client-recovery.md).

### High-refresh targets (experimental)

The server accepts `--fps 120` (range 1–240; default remains 30). The Rust viewer
can additionally limit refresh with `--max-fps`; Flutter follows the advertised
server target up to 240 without its former 60 fps polling cap. These are targets,
not guaranteed delivered/displayed rates. Software capture/encoding, resolution,
network and the client renderer/display can impose much lower limits. See the
[M4 high-refresh investigation](M4.md#high-refresh-targets-6090120-fps-investigation)
for the controlled 60/90/120 measurement matrix and qualification boundaries.

For CPU-limited software encoding, `--encoder-preset fast` opts into lower
OpenH264 complexity; `balanced` remains the default. Fast may trade compression
quality/efficiency for speed and does not guarantee a target frame rate. See the
[M4 preset comparison](M4.md#opt-in-software-encoder-effort-control).

The server's software encoder is OpenH264 (CPU), not OpenGL. Its defaults
remain automatic thread request, single slice, and codec frame skipping enabled;
the single-slice configuration does not activate the qualified parallel profile.
Native GL (`gl-rgba` / `gl-yuv`) is a separate opt-in **client rendering** path,
not a server encoder selection.

Linux edge archives include native GL support (software rendering stays the
default). Check `./foss-rdp-client --help` for the capabilities compiled into
**your** binary, especially with older downloads. To select native GL:

```sh
FOSS_RDP_RUST_RENDERER=gl-yuv ./foss-rdp-client SERVER_IP:4891 --max-fps 90
# Alternative: FOSS_RDP_RUST_RENDERER=gl-rgba
```

`--features native-gl` belongs to `cargo build`, not the downloaded executable.
Native GL needs working EGL/GLES libraries and an X11 or Wayland session;
including support does not guarantee a hardware GPU driver is active. Windows
and macOS archives retain their existing renderer paths.

A no-skip parallel opt-in (`--encoder-threads 2 --encoder-slices 2
--encoder-frame-skip disabled --bitrate 7000000`) passes the controlled
short/long fixture quality and relative-byte gates while retaining encoder
parallelism gains. It is not the default, a hard7Mbit/s network cap, or a120fps
claim; decode and window-consumption rates remain distinct. See the
[byte-budget qualification and reproduction](docs/software-encoder-byte-budget.md).

An **opt-in Linux native texture prototype** can be built with
`--dart-define=FOSS_RDP_NATIVE_TEXTURE=true`. It bypasses Dart pixel copies and
per-frame UI-image creation but still uploads CPU pixels through Flutter. It is
not the default and does not yet demonstrate a significant FPS improvement on
software-rendered CI. Other platforms retain the portable renderer. See
[texture implementation and tests](docs/flutter-native-texture.md).
