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

## Wiring the Rust core (M3)

1. Build the FFI library for your target:

   ```sh
   cargo build -p foss-rdp-ffi --release
   # linux:   target/release/libfoss_rdp_ffi.so
   # macOS:   target/release/libfoss_rdp_ffi.dylib
   # windows: target/release/foss_rdp_ffi.dll
   ```

2. Copy the library next to the app entry point (or add its directory to the
   app bundle / `pubspec.yaml` `assets` + loader path per platform).

3. The Dart side loads it with `DynamicLibrary.open(...)` — see the
   `TODO(M3)` in `lib/main.dart` for the exact signatures (`frdp_version`,
   `frdp_ping`, …).

## Layout

| Path                 | Purpose                                    |
| -------------------- | ------------------------------------------ |
| `lib/main.dart`      | App entry, connection UI                   |
| `pubspec.yaml`       | Dependencies (`ffi` for the Rust bridge)   |
| `analysis_options.yaml` | Lint configuration (used by CI)         |
