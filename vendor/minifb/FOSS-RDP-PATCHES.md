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
- macOS explicitly requests a fully visible, opaque Metal backing layer. The
  pinned Darling MetalKit initializes its layer before NSView initializes the
  view alpha, leaving layer opacity at zero while view alpha is one. Independent
  AppKit/QuartzCore/Metal probes isolate this: raw Metal presents, stock MTKView
  is invisible, and setting layer opacity to one presents both red/blue phases.
  The same production minifb initialization is used in ARM64 builds; it is not a
  test-only renderer. The initial layer state can be logged with
  `FOSS_RDP_METAL_DIAGNOSTICS`.
- macOS initializes native frame/input pointers before processing the first
  update, so the first frame and native event callbacks have valid state.
- macOS's fragment shader forces alpha to one: minifb buffers are `0x00RRGGBB`,
  with an unused high byte, not transparent RGBA. Shader setup fails if pipeline
  creation fails. Optional native diagnostics include genuine GPU blit readback
  and command failures. QuartzCore is explicitly linked for layer properties.

Speculative content-wrapper, forced full-window redraw and event-loop wait
changes were removed after the independent probes identified layer opacity;
normal native window sizing, display updates and event timing are preserved.

The production viewer uses this source on all desktop builds, not a test-only
patched binary. The Linux keyboard tables and macOS native window/Metal sources
are the platform-native changes. The workspace excludes the third-party
crate from workspace formatting/lints; cross-platform builds still compile it.
Remove the patch once a released dependency includes these mappings and the
real-window full-keyboard acceptance passes against that release.

### External EGL configure hook (native Rust YUV renderer)

Linux exposes `Window::prepare_external_gl()` to acknowledge the latest pending
Wayland `xdg_surface.configure` before the application's own EGL swap commits
that surface. It delegates to the existing configure acknowledgement logic,
without dispatching input, attaching a buffer or making an EGL context current;
X11 is a no-op. The external GL caller disables minifb's automatic GPU path,
uses `update()` only, and owns/destroys its EGL surface before dropping minifb.
This is separate from minifb's existing packed-RGB `WaylandGl` renderer and does
not change default software/automatic presentation. Remove the hook when an
upstream external-renderer/configure API supplies the same ordering contract.

- Focused Wayland clipboard selection on the real window seat for compositors
  without data-control. The window loop services bounded, nonblocking clipboard
  transfers and defers publishing until keyboard focus supplies a valid serial.
