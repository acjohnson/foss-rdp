# Linux native pixel-buffer texture

On Linux, choose the existing native texture at runtime with
`FOSS_RDP_FLUTTER_VIDEO=texture`. Select `rgba` to force the portable baseline.
Both work with the same release bundle; no Flutter build is needed. The texture is now the Linux default. A build can opt out via
`--dart-define=FOSS_RDP_NATIVE_TEXTURE=false`. The portable RGBA/UI-image
renderer remains the default on other platforms.
Unsupported platforms keep the portable path; registration failure on Linux
records a reason and falls back. Runtime frame errors are surfaced rather than
silently mixing renderers.

For a matched desktop test, run these sequentially from the Linux Flutter
bundle directory, connect to the same server, and play the same segment with
audio enabled for the same duration:

```sh
FOSS_RDP_FLUTTER_VIDEO=rgba FOSS_RDP_FLUTTER_TIMING_LOG=1 ./foss_rdp_client
FOSS_RDP_FLUTTER_VIDEO=texture FOSS_RDP_FLUTTER_TIMING_LOG=1 ./foss_rdp_client
```

At the end of each run, open **Client timing** to snapshot the counters and
print a `FRDP_FLUTTER_VIEWER_TIMING` line to the terminal. If the texture row
reports `rgba_fallback`, the comparison did not exercise the texture. Compare
native decode cadence and the renderer-specific fresh submission/acquisition
counters, with `viewer_elapsed_ms` as context. Framework frame timings and
raster acquisitions are not scanout. A separate Rust GL-YUV frame-aware run
at the same settings gives a reference, not an equivalent presentation endpoint.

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
latency or certified 120 fps. Those gaps remain outside the scope of the Linux default.

Reproduce after the standard release timing probe is built:

```sh
python3 scripts/test-client-timing.py --target-fps 120 --skip-build --texture
python3 scripts/texture-report.py
FOSS_RDP_TEST_FRONTENDS=flutter FOSS_RDP_PROBE_TEXTURE=1 python3 scripts/test-client-reconnect.py
```

All evidence stays under `client-timing-results` in the existing CI artifact.
The opt-in probe uses the production ViewerPage/plugin, not substituted pixels.

## Reusable-storage investigation (PR 46 follow-up)

A second Linux backend was implemented and exercised in CI using `FlTextureGL`:
one `glTexImage2D` allocation per size, `glTexSubImage2D` for new frames, and
cached texture reuse on repeat raster requests. It kept CPU RGBA ownership in
the native frame slot, bypassing Dart image construction just like the existing
pixel-buffer path. It was not zero-copy or hardware decoding.

**The backend was removed, not shipped.** The experiment used a separate
realized GDK context for deletion, rather than stealing Flutter's raster context
on the GTK thread. Actual engine execution failed the GL resource cleanup gate:
`live_gl_names: 1, cleanup_failures: 1`. A shared window context alone was not
sufficient to demonstrate safe cleanup on this engine/backend. The public
`FlTextureGL` API has no renderer-context destruction callback. Removing the
implementation avoids accepting a known resource leak or deleting names from
an unverified GL namespace. Do not resurrect this design without a proven
context-sharing/destruction mechanism and lifecycle gates.

CI run **49074146902** did verify correct composited changing pixels, zero Dart
copies/UI-image callbacks, **one storage allocation and 236 subimage uploads**.
At 16.179 seconds it reported 237 native frame acquisitions (~14.65 Hz), 461
decoded frames (~28.49 Hz), and 61 cached raster calls. These are software-runner
client-stage endpoints, not physical presentation. The session failed teardown;
it is **negative experimental evidence**, not an accepted performance result or
an apples-to-apples speed comparison. Run **49073153423** independently failed
the same cleanup gate. Neither run establishes a throughput or CPU improvement.

The pixel-buffer backend is separate from that GL experiment. Further work
should establish a renderer-owned GL cleanup hook (or supported engine texture
lifecycle API) before another GL-storage experiment; allocation avoidance alone
has not demonstrated progress toward 120 fps. Encoding also remains over the
8.33 ms budget in the measured 720p software fixture. Changing the default or
claiming 120 fps from these results would be unjustified.

The native texture snapshot also distinguishes raster callbacks that reuse the
current frame (`raster_repeats`) from callbacks before any frame is available
(`raster_empty`). `pending` is zero or one. At each native snapshot, submissions
are accounted for by fresh raster acquisitions, superseded frames, and pending
frames. `submit_to_raster_mean_us` and `submit_to_raster_max_us` cover acquired
frames only, from native submission to the raster callback; they exclude time
spent decoding, polling, and presenting. Neither counter measures scanout.
