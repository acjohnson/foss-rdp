# foss-rdp Flutter client

The cross-platform client UI for foss-rdp. One codebase targets **Windows,
Linux, macOS, Android, and iOS**; all performance-critical work (decode,
render, transport) happens in the Rust core (`crates/`), reached through
`dart:ffi` (`crates/ffi`).

## First run

This directory contains the hand-written client sources (Dart). Generate
the per-platform shells once with the Flutter SDK:

```sh
cd flutter
flutter create --platforms=windows,linux,macos,android,ios .
flutter pub get
flutter run
```

`flutter create` will not overwrite `lib/main.dart`, `pubspec.yaml`, or
`analysis_options.yaml` — it only adds the platform folders
(`android/`, `ios/`, `linux/`, `macos/`, `windows/`).

## Rust core bridge (M3)

The C ABI and its matching header are in `crates/ffi/`. Build the library for
its target with:

```sh
cargo build -p foss-rdp-ffi --release
```

Release desktop bundles contain the bridge and load it relative to the
executable, independent of the current working directory: `lib/libfoss_rdp_ffi.so`
on Linux, `foss_rdp_ffi.dll` beside the executable on Windows, and
`Contents/Frameworks/libfoss_rdp_ffi.dylib` inside the macOS app. Keep the
bundle directory intact when moving or launching it. Like other native desktop
apps, system libraries (including GTK on Linux) are still required.

For a local desktop build, build the Rust library as above and copy it into
those same locations in the generated Flutter build bundle. On Android, place
the target library under `android/app/src/main/jniLibs/<abi>/` next to the
`libc++_shared.so` C++ runtime it links (OpenH264's C++ sources build against
the NDK's shared C++ runtime, which is not a system library on any supported
Android API); `scripts/package-android-cxx-runtime.sh` stages both from the
NDK and `scripts/audit-android-apk.py` verifies the packaged APK keeps them.
The packaged ABIs are pinned to the pair the Rust bridge targets (`arm64-v8a`,
`x86_64`): `scripts/build-android-apk.py` passes
`--target-platform android-arm64,android-x64`, and the audit fails the build
when the APK ships any other ABI, misses the Flutter runtime for a required
ABI, or leaves an image's non-system dependency outside its own ABI directory.
`flutter/android/app/src/release/AndroidManifest.xml` is a versioned overlay
that requests `android.permission.INTERNET` for release: the generated shell
grants it to debug and profile manifests only, and release connect() calls
from the Rust transport otherwise fail with os error 1 (operation not
permitted). The audit refuses an APK whose merged manifest lacks it.
iOS requires linking the Rust static library into the Runner; the Dart loader
resolves those symbols from the process image.

The session API connects, requests a stream, decodes H.264 frames on a Rust
worker, returns RGBA buffers, and queues normalized pointer/keyboard input.
Connection setup is synchronous at the native boundary, so Flutter should call
it from a background isolate. The C declarations and ownership rules are
specified in `crates/ffi/include/foss_rdp.h`.

## Layout

| Path                 | Purpose                                    |
| -------------------- | ------------------------------------------ |
| `lib/main.dart`      | App entry, connection UI                   |
| `pubspec.yaml`       | Dependencies (`ffi` for the Rust bridge)   |
| `analysis_options.yaml` | Lint configuration (used by CI)         |

## Application icons

After generating platform shells, run `python3 ../scripts/apply-app-icons.py linux`
from this directory (substitute windows, macos, android, or ios). The
Linux/Windows CI and Linux-hosted macOS packaging pipeline apply their icons
before compilation. Complete iOS app packaging is manual-only; no workflows use
macOS runners. Linux uses the stable GTK application ID
`io.github.acjohnson.foss_rdp_client`; the installed desktop filename and icon
name match it. Release Linux bundles include `install-linux-launcher.py` and
icons; see the root README for per-user installation. Artwork alone inside a
binary does not register a Wayland taskbar identity.

M4 is in progress; audio and damage-based capture are pending. The viewer uses
RGBA buffers from Rust, not a zero-copy Flutter native texture implementation.

### Verify the build you are running

The connection screen shows the app version and the first 12 hex digits of the
source commit for release builds. Match this against the edge release's source
commit when testing. CI stamps Android, Linux, Windows, macOS and iOS bundles at
compile time. To stamp a local Flutter build, from this directory pass
`"$(python3 ../scripts/flutter-build-version.py)"` as an argument to `flutter build`
or `flutter run`. Builds without this argument say `development (unversioned)`.
The Rust server and client report their own package version and source commit
with `--version`.
