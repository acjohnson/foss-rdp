# foss-rdp Flutter client

The cross-platform client UI for foss-rdp. One codebase targets **Windows,
Linux, macOS, Android, and iOS**; all performance-critical work (decode,
render, transport) happens in the Rust core (`crates/`), reached through
`dart:ffi` (`crates/ffi`).

## First run

This directory contains the hand-written app skeleton (Dart only). Generate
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

Library names are `libfoss_rdp_ffi.so` (Linux/Android),
`libfoss_rdp_ffi.dylib` (macOS), and `foss_rdp_ffi.dll` (Windows). On Android,
place the target library under `android/app/src/main/jniLibs/<abi>/`. Desktop
libraries must be available beside the application or on the platform library
search path. iOS requires linking the Rust static library into the Runner; the
Dart loader resolves those symbols from the process image.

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
