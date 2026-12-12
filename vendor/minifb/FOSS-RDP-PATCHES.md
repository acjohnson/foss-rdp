# Locally patched minifb

Source: https://github.com/emoon/rust_minifb at
`d20c379b1c5e0132d4e3664150f6eaf31318a9fc` (package version 0.29.0).
Only Cargo.toml, build.rs, README, licenses and src are vendored. The absent
WASM example manifest entry is removed. Original MIT/Apache licenses remain.

Local changes:

- X11 and Wayland recognize F13/F14/F15, already present in minifb's public Key
  enum but missing from these backends' native symbol translation tables.
- X11 recognizes NumLock-off keypad navigation symbols as keypad keys, matching
  the Wayland backend (upstream also fixes this in newer minifb).

- macOS declares the shared Metal device in `OSXWindowFrameView.h` and defines
  it only in `OSXWindowFrameView.m`, removing duplicate tentative definitions
  that fail current Clang/LLD native executable linking with `-fno-common`.
- macOS explicitly enables the MTKView backing layer after initialization, sets
  its BGRA8 drawable format and initial drawable size rather than depending on
  runtime initialization defaults. Vertex scaling reads current view bounds each
  draw, avoiding zero cached dimensions when the initial size notification
  precedes delegate attachment. Shader setup now fails if pipeline creation fails.

The production viewer uses this source on all desktop builds, not a test-only
patched binary. The Linux keyboard tables and macOS shared Metal declaration
are the platform-native changes. The workspace excludes the third-party
crate from workspace formatting/lints; cross-platform builds still compile it.
Remove the patch once a released dependency includes these mappings and the
real-window full-keyboard acceptance passes against that release.
