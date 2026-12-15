# Local builds and tests with Docker

From the repository root on Linux, run `make help`. You need GNU Make and a
working local Docker daemon. The two replay targets also use host Python 3 to
launch their existing Docker runner. Rust, native libraries, Flutter, and
cross toolchains are installed inside the task images. The first run of an
image downloads dependencies; Docker caches subsequent builds.

| Target | What it runs |
| --- | --- |
| `make check` / `make test` | Rust formatting and lint / Rust workspace and Python tests |
| `make build` | Release Linux server, native GL viewer and Rust FFI |
| `make test-linux` | Runs the viewer, Wayland, audio and encoder groups below in sequence |
| `make test-viewer` | CI X11 stream, Rust viewer, decode-window, frame-aware, and live recording/replay probes |
| `make test-wayland` | Headless sway capture and labwc input using private sessions |
| `make test-audio` | PulseAudio and PipeWire virtual-sink probes |
| `make test-encoder` | Live byte-budget, tuning, parallelism and skip probes, sequentially |
| `make replay-smoke` | Existing synthetic two-encoder offline Docker replay |
| `make replay-live SERVER=192.168.0.119:4891` | Interactive record, diagnose, and watch; see [replay guide](local-video-replay.md) |
| `make test-flutter` / `make build-flutter-linux` | Flutter analysis and tests / Linux release bundle and native-library smoke check |
| `make build-windows` | Rust executables and FFI via x86-64 MinGW, **not** the CI MSVC archive or native Windows testing |
| `make build-macos ACCEPT_APPLE_SDK=1` | Existing Apple ARM64 and x86-64 Rust cross-build plus ARM64 archive packaging |
| `make build-ios-rust ACCEPT_APPLE_SDK=1` | ARM64 iOS Rust static archive and object audit, **not** a linked app or IPA |
| `make build-android ACCEPT_ANDROID_SDK=1` | ARM64/x86-64 Rust FFI packaged in a Flutter APK; no device/emulator testing |

SDK targets download their build dependencies. Review the applicable SDK
terms before opting in. The Apple targets call the same build-only SDK
scripts as CI, and do not redistribute the SDK. `RUST_VERSION`, `FLUTTER_REF`
(branch/tag), and `ANDROID_NDK_VERSION` override SDK or toolchain defaults.
The Flutter default tracks its `stable` branch; pin a tag to reproduce a
specific release.

Linux native outputs are under `.local-ci/target-rust-ci/release/` and cross
outputs under the corresponding `.local-ci/target-*` or `.local-ci/apple/`
directory. Reports go into their usual project output directories; Flutter
builds write their generated platform files and bundles under `flutter/`.
Containers run as your UID/GID, without a Docker socket, elevated Linux
capabilities, or a mount of your home directory. They can download packages
and build dependencies over the network. Remove `.local-ci/` to clear these
local caches and outputs; it is git-ignored.

**Not a replacement for every hosted CI check.** These targets reuse the
project's probes, not the GitHub Actions scheduler, runner images, cache and
artifact contracts, or release credentials. Standard Linux Docker does not
run a native Windows or macOS runner. MSVC/Windows Flutter, Darling runtime
acceptance, full Apple Flutter/AOT packaging, privileged netem, and signing
and publishing remain separate from these targets. Timing thresholds measured
on your workstation are not directly comparable to isolated hosted runners.
