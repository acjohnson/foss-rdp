# Experimental Linux native pixel-buffer texture

Build with `--dart-define=FOSS_RDP_NATIVE_TEXTURE=true` to opt in on Linux. The
portable RGBA/UI-image renderer remains the default on every platform. Unsupported
platforms keep that path; registration failure on Linux records a reason and
falls back. Runtime frame/texture errors are surfaced rather than silently
mixing renderers or claiming native progress.

## What changes

The shared Rust session still owns capture transport, ordered H264 decoding,
audio-master release scheduling and the one-frame decoded mailbox. Dart polls
an independently owned `FrdpFrame` but does **not** copy its bytes or construct
`ui.Image`. A local Linux Flutter plugin accepts ownership of that allocation
and signals a `FlPixelBufferTexture`. Only pointer/texture IDs cross the method
channel, never RGBA payloads. The channel has at most one present request in
flight per viewer. Native pending frames are latest-wins; the raster callback
retains its current allocation until the next callback replaces it.

This avoids the full Dart RGBA copy and per-frame image construction. It is
**not zero-copy**: Flutter still uploads the CPU pixel buffer to a GPU texture.
Native raster-acquisition counts are not scanout/presentation acknowledgements.
No native Rust viewer path or wire/FFI ABI changes are needed.

## Ownership and cleanup

- No session pointer is shared with the plugin. A polled frame is independent
  of session lifetime; its Rust free function remains valid after disconnect.
- Present failure before acceptance leaves frame ownership in Dart; success
  transfers it exactly once. Native current/pending allocations are bounded to
  two frames, in addition to the existing shared mailbox and one in-flight poll.
- Producer submission never frees the raster thread's current pixel buffer.
  Only the next raster callback replaces it, per Flutter's pixel-buffer lifetime
  contract. GObject finalization frees both slots after texture unregistration.
- Viewer disposal cancels polling and unregisters the texture. An in-flight
  present is ordered before dispose on the platform channel. Pending creation
  after widget disposal immediately unregisters instead of publishing a texture.
- The native Rust library mapping is deliberately retained for process lifetime,
  so late raster-owned frame finalizers cannot call an unloaded free function.
- Pointer mapping uses the actual displayed native frame dimensions and the
  fitted texture surface, not window coordinates. Both paths retain shared input,
  consent, mute/audio and reconnect behavior.

## Acceptance

Tests compile the exact C++ frame-slot header with address/undefined-behavior
sanitizers and check pending supersession, current-buffer retention, invalid
layout ownership, repeated raster reads and final current/pending destruction.
Dart channel tests verify address-only calls and missing-plugin fallback errors.

The actual release-viewer probe runs an opt-in 15-second 120-target tiled session
alongside the portable matrix. It captures the **composited texture widget** for
center-color and tile-diversity checks, requires native raster progress and zero
Dart copy/UI-image observations, then requires zero registered textures after
viewer disposal. A separate real-server restart probe checks new pixels after
reconnect through the opt-in renderer. Original portable/audio/input gates stay.

`texture-comparison.json` reports portable image-callback and native raster-
acquisition rates separately, with decoded rate and process CPU for context.
Endpoints differ and sessions have separate source windows. No fixed speedup is
assumed or noisy-runner timing threshold relaxed. This is Linux prototype
qualification, not Windows/mobile/macOS texture parity, hardware presentation
latency or certified 120 fps. Those gaps remain explicit before any default switch.

Reproduce after the standard release timing probe is built:

```sh
python3 scripts/test-client-timing.py --target-fps 120 --skip-build --texture
python3 scripts/texture-report.py
FOSS_RDP_TEST_FRONTENDS=flutter FOSS_RDP_PROBE_TEXTURE=1 python3 scripts/test-client-reconnect.py
```

All evidence stays under `client-timing-results` in the existing CI artifact.
The opt-in probe uses the production ViewerPage/plugin, not substituted pixels.
