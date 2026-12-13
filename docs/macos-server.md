# macOS server backends: implementation and qualification

This is the final macOS pass before returning to **M4**. All automated Apple
builds/execution stay on Linux x86 runners. Physical Apple testing remains
explicitly deferred. Implementation, compatibility execution and Apple-runtime
qualification are different things; this document does not claim host parity.

## Choosing a backend

- Default `coregraphics`: synchronous desktop snapshots, already exercised through
  the real Darwin server, H.264 encoder, network and production Linux decoder.
- `--capture-backend screenkit`: asynchronous public ScreenCaptureKit API, loaded
  at runtime. It does not silently fall back to bitmap fixtures or another backend
  when ScreenCaptureKit fails. CoreGraphics remains the qualified default.
- `--input-backend cgevent`: native keyboard, pointer, five buttons, drag and scroll.
  Accessibility must be granted **locally** to the server/terminal in System
  Settings. The server checks `AXIsProcessTrusted`; it never requests trust on
  behalf of a network peer. `--no-input` remains available.
- System-output audio uses ScreenCaptureKit on macOS 13+, is offered by default
  when the runtime API is available, and starts only after negotiation/video.
  `--no-audio` disables it. The Linux-only `--audio-monitor` option is unchanged.
  No microphone capture is configured, requested or exposed.

Screen Recording remains preflight-only unless the user explicitly supplies
`--request-capture-permission` at local startup, before the socket is bound.
A newly granted Apple permission may require restarting the server/terminal.
Accessibility/Screen Recording permission is **not peer authentication**: the
server remains unauthenticated/unencrypted and requires a trusted network or
secure tunnel.

## Lifecycle and input safety

Both capture backends bind to an enumerated display ID and record its logical
bounds. Permission, active-display identity and bounds are rechecked, including
after native pixel copies. Changes fail closed; the old stream is not silently
reconfigured or reassigned to another monitor. The client must establish a fresh
stream after local authorization. Actual pixel geometry changes also terminate
the production encoder stream before mismatched pixels can be encoded.

Capture-confirmed display identity travels to CGEvent input; pointer coordinates
use that output's logical bounds, not an assumed main display or Retina pixel
size. Cancellation, lost Accessibility trust and geometry changes disable input.
Printable symbols are resolved with the current host Unicode keyboard layout,
not a hard-coded US physical map. Releases use the physical key chosen on the
original down even if the layout changes. Unknown/unresolvable symbols fail
rather than typing a different key. Both clients' entire current 106-symbol set
has a resolution path; native object fixtures cover every non-printing mapping.
PC Insert/NumLock/ScrollLock/Pause use the Mac Help/Clear/F14/F15 counterparts;
this does not imply identical operating-system semantics.

Held keys/buttons are tracked per injector. Suspend/drop attempts every release,
even after one emit failure or cancellation. Trust/allocation failures prevent
retained-session resumption; tracked state is preserved for a subsequent cleanup
attempt instead of claiming all keys were released. The existing production
worker cancels input before capture destruction, including failed/changed capture
during a transport gap.

## ScreenCaptureKit video/audio ownership

The Objective-C bridge uses public API selectors with runtime framework loading,
so the build-only 11.3 SDK can still cross-build both architectures. It does not
require or ship an Apple SDK/framework at runtime beyond the system frameworks.
Only the macOS server feature compiles/links this bridge; client-only Flutter FFI
builds omit it and retain their existing export/dependency audits.

A serial native queue delivers sample buffers. Video accepts complete BGRA frames,
normalizes row padding and bounds allocations to the existing 512 MiB frame limit.
Only the newest complete image is retained. Normal polls return no frame when
unchanged; periodic keyframe refreshes can copy the current image using the last
native complete/idle observation. Lack of damage callbacks is not treated as a
heartbeat failure on an unchanged desktop. Blank/suspended/stopped states and
reported native errors fail closed; silent framework hangs are not separately
qualified. Native observation
timestamps are mapped to the server clock rather than restamping queued callbacks
as new captures. This is not a physical-presentation or latency qualification.

System audio requests 48 kHz stereo, excludes this process's audio, validates
Float32 PCM layout/stride, converts planar or interleaved samples to the existing
S16LE wire format, and caps queued PCM at one second. Saturation, non-finite
samples, little-endian output and invalid buffers have compiled conversion
controls. Unexpected audio format/errors stop the audio session. No invented
native sample-clock estimate is published; `sample_time_us` remains absent.
Native macOS client playback and A/V synchronization are not added by this pass.

Closing detaches the external Rust handle, clears image/PCM storage and stops
capture/removes its output. Native completion blocks retain their own objects,
never Rust buffers. Startup/stop waits are bounded at five seconds per operation;
a fatal native timeout blocks further native opens until process restart to avoid
repeated allocation against a stuck framework. A never-completing native stop may
retain its in-flight native object until process exit; deterministic teardown in
that broken-runtime case is **not** claimed.

## Automated evidence — and exact remaining gaps

| Area | What automated checks establish | Not established |
| --- | --- | --- |
| CoreGraphics streaming | Real Darwin server to Linux production decode, three changed source palettes/nine frames, colors/orientation, denied/invalid display, three connections | Apple/ARM64 runtime execution |
| Live source loss | Kill real PipeWire during a live stream; error instead of frozen viewer; six released workers; dead-source reopen rejected | Apple's TCC revocation UI or live display hotplug/resize |
| Lifecycle contracts | Production loop tests geometry/revocation online and offline, input cancellation and capture destruction | These scripted captures are not desktop-capture evidence |
| Native input | Real Accessibility-denial path; native CGEvent object/held-release fixtures without posting; complete client keysym mapping coverage | Granted OS injection or actual keyboard-layout typing under Accessibility authorization |
| ScreenCaptureKit | Actual Darwin framework startup failure path and fail-closed unapproved video/audio; cross-link/runtime ABI exercise | Positive ScreenCaptureKit desktop/audio streaming |
| System audio conversion | Compiled Float32 planar/interleaved to S16LE saturation, stereo, bounds and canary checks; real protocol negotiation boundary | These are not system-audio capture or playback fixtures |

The pinned Darling `HIServices` implements `AXIsProcessTrusted` as a false-returning
stub. Its ScreenCaptureKit video implementation depends on `CGDisplayStream`,
whose optional capture backend is disabled in this distribution; its stream-output
implementation explicitly rejects audio/microphone outputs. The gate exercises
and records these failures instead of patching trust to true, inventing successful
streams, or substituting Linux audio for native ScreenCaptureKit output.

The earlier disposable CoreGraphics portal/PipeWire adapter still intentionally
retains one authorized **process-scoped** source. Its fresh-callback, source-loss
and production-worker cleanup evidence is not per-session portal teardown.
Multi-display hotplug, live Apple resize/privacy behavior, positive SCK/audio and
granted native input remain deferred qualification. Hardware is not a prerequisite
for publishing honestly labeled cross-built applications. After this PR, work
returns to M4 rather than extending this macOS detour.
