<p align="center">
  <img src="assets/icons/foss-rdp-client-128.png" width="96" alt="foss-rdp client icon">
</p>

<h1 align="center">foss-rdp</h1>
<p align="center"><strong>Open-source remote desktop for your LAN, built with Rust and Flutter.</strong></p>
<p align="center">
  <a href="https://github.com/acjohnson/foss-rdp/releases/tag/edge">Download edge builds</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#platform-support">Platform support</a> ·
  <a href="M4.md">Performance and stability</a>
</p>

Share a desktop over wired Ethernet or Wi‑Fi with H.264 video, keyboard and
pointer control, and best-effort system audio on supported setups. Choose the
native Rust viewer or the Flutter app for your device.

> **Trusted networks only.** Connections are not encrypted. Set an access token
> (below) if the host must be reachable without anyone at its keyboard — a
> token is a shared secret, not transport security, so do not expose the server
> to the internet. Local permission prompts authorize capture or control on the
> host; they do not verify the remote peer.

<p align="center">
  <img src="assets/screenshots/connect-desktop.png" width="780" alt="foss-rdp Linux Flutter connection screen with server address, port and Connect button">
</p>
<p align="center"><em>Linux Flutter release client captured under Xvfb. <a href="assets/screenshots/README.md">Screenshot provenance</a>.</em></p>

## Quick start

1. Download the Rust server archive for the computer you want to share and a
   Rust or Flutter client for the viewing device from [edge builds][edge].
2. Start `foss-rdp-server` on the host. By default it listens on all interfaces
   on TCP port **4891**. Allow that port only on the trusted network you intend
   to use. Add `--no-input` for a view-only session.
3. Enter the host's LAN address in the Flutter app, or run
   `foss-rdp-client 192.168.1.10:4891` with your host's address. On Wayland,
   select a screen locally; selecting it can start sharing immediately. Remote
   control is authorized separately.

**Verify your build:** `foss-rdp-server --version` and `foss-rdp-client --version`
report the package version and the first 12 characters of the source commit.
The Flutter connection screen shows the equivalent app build ID. Match the
commit against the [edge release][edge] before reporting smoke-test results.

## Platform support

| Platform | Sharing a desktop | Viewing a desktop |
| --- | --- | --- |
| Linux | X11/Xlibre native capture and input; Wayland ScreenCast/PipeWire with separately authorized input | Rust and Flutter |
| Windows | DXGI Desktop Duplication and SendInput | Rust and Flutter |
| macOS | ARM64 Rust server; CoreGraphics capture with local Screen Recording permission. Native input and ScreenCaptureKit have additional validation limits. | ARM64 Rust and Flutter bundles |
| Android | — | Flutter APK, ARM64 and x86-64 |
| iOS | — | Unsigned ARM64 Flutter IPA for iOS 17+; requires signing and provisioning |

Apple artifacts are cross-built on Linux. Compatibility-runtime testing and
static package audits are not the same as hands-on ARM64 Mac or iOS device
validation. See [Apple build evidence and iOS signing](docs/apple-builds.md)
and [macOS server permissions](docs/macos-server.md).

## Common settings

```sh
# View-only server bound to a selected LAN address
foss-rdp-server --host 192.168.1.10 --port 4891 --no-input

# Interactive Rust viewer, with a local refresh limit
foss-rdp-client 192.168.1.10:4891 --max-fps 60

# Headless diagnostic: decode 60 frames and exit
foss-rdp-client 192.168.1.10:4891 --frames 60
```

### Reaching a host that nobody is sitting in front of

On Wayland the portal asks the person at the host to approve each share. The
server stores the grant the portal issues, so an approval survives later
connections — but the first one still needs someone there, and a portal grant
cannot be replayed before the user session is logged in.

Reaching a host with nobody in front of it takes two things: a stored portal
grant, so later connections do not prompt again (above), and a gate that does
not rest on consent being the only check. The server's access token is that
gate:

```sh
# On the host: point the server at a token file (mode 0600), or let it mint one
# at $XDG_STATE_HOME/foss-rdp/auth-token and log the path.
foss-rdp-server --auth-token-generate
foss-rdp-server --auth-token-file ~/.local/state/foss-rdp/auth-token

# On the viewer: the same file, or the token itself in the environment.
foss-rdp-client 192.168.1.10:4891 --auth-token-file ~/host-token
FOSS_RDP_AUTH_TOKEN_FILE=~/host-token foss-rdp-client 192.168.1.10:4891
```

The Flutter clients take the token in the **Access token** field on the
connection screen. The server refuses every command until the token matches,
and rejects the connection after ten seconds without one. Keep the token off
shared storage, and rotate it by replacing the file and restarting the server.

Neither measure reaches a host that has not logged in yet: the portal only
exists inside a running user session. See the
[Wayland guide](docs/wayland.md) for what that means for unattended boot.

Both binaries list their flags and supported backends with `--help`. On Linux,
if video works but control does not, check the server log and follow the
[Wayland troubleshooting guide](docs/wayland.md). On macOS, capture and input
require local Screen Recording and Accessibility permissions, respectively.

- **Video.** The server defaults to 30 fps and CPU-based OpenH264. Oversized
  captures are downscaled before encoding: for example, 3840×2400 becomes
  3456×2160 without changing logical input coordinates. Use
  `--max-video-size 1920x1200` to request a smaller coded frame. Higher `--fps` settings
  are targets, not guaranteed delivered frame rates. See [M4 measurements](M4.md)
  and [Linux native GL viewer rendering](docs/rust-native-gl.md).
- **Clipboard.** Plain-text sync is enabled by default where both ends support
  it. Only clipboard changes made after sync starts are sent. Use the Flutter
  clipboard button or **Left Ctrl + Left Alt + B** in the Rust viewer to turn
  it off, or start the server with `FOSS_RDP_SERVER_CLIPBOARD=0` to disable it
  for all viewers. GNOME Wayland needs the bundled Shell extension; see the
  [clipboard guide](docs/clipboard.md).
- **Audio.** Linux system-output audio is on by default in supported Rust and
  Flutter sessions via PulseAudio or PipeWire-Pulse. Mute in the viewer or use
  server `--no-audio`. It is best-effort, not a lip-sync guarantee. See
  [Linux audio support and limits](docs/linux-audio.md).
- **Recovery.** Interactive viewers retry unexpected connection drops and keep
  the last frame visible while reconnecting. Held input is not replayed. Close
  the viewer to stop retries. With input enabled, Escape goes to the remote app.
  See [reconnect and consent behavior](docs/client-recovery.md).

## Releases

The rolling [edge prerelease][edge] is updated after a successful publish from
`main`. It contains nine built assets, separate from GitHub's source archives:

| Download | Assets |
| --- | --- |
| Rust server + viewer | `foss-rdp-<version>-linux-x86_64.tar.gz`, `foss-rdp-<version>-linux-aarch64.tar.gz`, `foss-rdp-<version>-windows-x86_64.zip`, `foss-rdp-<version>-macos-arm64.tar.gz` |
| Flutter desktop viewer | `foss-rdp-flutter-linux-x86_64.tar.gz`, `foss-rdp-flutter-windows-x86_64.zip`, `foss-rdp-flutter-macos-arm64.zip` |
| Flutter mobile viewer | `foss-rdp-flutter-android.apk`, `foss-rdp-flutter-ios-unsigned.ipa` |

Extract desktop archives before running their binaries. The unsigned iOS IPA
is not directly installable or App Store-ready. Edge is a development build,
not a hardened production release.

### Linux launchers

For the Flutter desktop bundle, run this **as your normal user** from the
extracted bundle's permanent location:

```sh
python3 install-linux-launcher.py ./foss_rdp_client
```

For a terminal launcher from the Rust server archive, run
`python3 install-linux-launcher.py ./foss-rdp-server --role server`. Re-run the
installer if you move the installation, and re-pin any cached old shortcut.
See [artwork and platform icon limits](assets/icons/README.md).

## Building and contributing

For Dockerized local builds and tests, start with `make help`. See the
[local CI guide](docs/local-ci.md) for replay, native tests, Flutter builds,
and cross-compilation targets.

```sh
cargo build --workspace --release
cargo test --workspace
```

Linux builds need PipeWire, SPA and libxkbcommon development libraries (for
example, `libpipewire-0.3-dev`, `libspa-0.2-dev` and `libxkbcommon-dev` on
Debian/Ubuntu). Run X11 integration tests with
`xvfb-run -a cargo test --workspace -- --include-ignored`; use
[`scripts/test-wayland-headless.sh`](scripts/test-wayland-headless.sh) for the
isolated Wayland capture and input fixture. See the [Flutter build guide](flutter/README.md)
for Flutter platform shells and the native Rust library.

- [Architecture and workspace layout](ARCHITECTURE.md) — the shared Rust core,
  protocol, transport, server, viewer and Flutter FFI.
- [M4 plan and results](M4.md) — LAN stability, performance measurements,
  frame pacing and audio limitations. Viewer timing is not input-to-photon latency.
- [CI dependency artifacts](docs/ci/qualification-dependency-artifact.md) — offline
  qualification setup, package caching and stability checks.

## License

[MIT](LICENSE)

[edge]: https://github.com/acjohnson/foss-rdp/releases/tag/edge
