# Independent Rust decode-to-window investigation

Follow-up to the byte-budget qualification in PR52. This is an **investigation**,
not a production renderer/pacing change or a claim of sustained 120 Hz. Flutter
is unchanged. The live reference stays camera/balanced, two threads/two slices,
codec frame skipping disabled, 7,000,000 requested bits/s (not a hard cap).

## Why isolate this path

Earlier live results showed both a large decoded/window-consumed gap and, on a
later host, a small gap while encoding was slower. Comparing those absolute
rates across hosts cannot establish a client bottleneck or its resolution.
The live encoder must not mask the client capacity experiment.

## Reproduce

On Linux with the same Xvfb, xdotool, ImageMagick and Mesa dependencies as the
existing Rust viewer CI probe:

```sh
cargo build --release -p foss-rdp-client --features native-gl --bin foss-rdp-client
cargo build --release -p foss-rdp-server --bin foss-rdp-server --example decode_feed
python3 scripts/test-rust-decode-window.py
```

CI uploads `rust-decode-window-evidence`; it is explicitly excluded from release
asset inventory. Generated corpus/logs/screenshots/results are ignored by Git.
Local Python accounting tests: `python3 -m unittest discover -s scripts -p 'test_*.py'`.

## Controls and endpoints

* The diagnostic example pre-encodes 48 1280×720 access units using the frozen
  qualified encoder settings. No skipped inputs are permitted. Check decoded
  corner colors, a moving identity marker and restart/keyframe correctness.
* Reuse those exact bytes in order for 480 inputs, resetting at the first IDR of
  each cycle. PTS increase monotonically at nominal 120 Hz even for an accelerated
  feed; no audio clock is advertised. A corpus hash accompanies every replay.
* Direct RGBA/YUV decode references exclude input cloning and output checks from
  decode timing; wall time/whole-process CPU include those costs. These are not
  interactive window throughput measurements. RGBA checks decoded color/identity;
  YUV additionally checks dimensions, PTS and plane lengths.
* Real framed/TCP headless RGBA controls at 120/240/unpaced offered rates retain
  production JSON/protocol/decode costs but remove window and mailbox costs.
* Production software, GL-RGBA and GL-YUV windows each run target and diagnostic
  unpaced window pacing, for all three offered rates, twice with reversed order.
  Target stays negotiated/capped 120; `FOSS_RDP_RUST_PACING=unpaced` explicitly
  calls minifb's documented zero-FPS limiter-disable setting. This does not
  disable compositor/driver waits. Unknown settings fail closed.
* Offered rate is not claimed achieved rate: feed span and JSON/socket send time
  disclose backpressure. Missed pacing ticks do not discard encoded inputs.
* Verify all 480 inputs decode, no errors, final PTS/marker, consumed + superseded
  equals decoded, each consumed fresh frame reaches a successful window update,
  orientation/color, graceful exit and owner-thread GL cleanup. Latest-wins
  decoded-mailbox replacement remains separately visible, not codec skipping.
* Per-process viewer CPU is sampled over startup through final-frame observation;
  first/last observation cadence excludes startup/drain. Neither means physical
  display cadence. First/last cadence is descriptive, not a steady-state fit.
* Finally compare the independent live profile under target/unpaced pacing for
  all renderers. This uses sequential changing live sources, not identical-frame
  A/B. Do not substitute it for prerecorded replay attribution.

## Instrumentation interpretation

`native.successful_decode_cadence` observes successful decode completion.
`consumption_cadence` and `unique_frames` observe mailbox polls, **before** update;
`successful_fresh_window_updates` separately counts fresh frames reaching a
successful window API update. They are not scanout or GPU completion counters.

Stage distributions cover mailbox poll, RGBA-to-minifb pixel packing,
GL present submission, window update **including minifb rate limiting**, and full
loop including input. Existing `upload_submission` is retained for compatibility:
it is resize/upload submission for GL, essentially empty for software; it does
not represent software packing or full presentation. Queue residence remains a
separate native metric. `stale_repacks` counts existing software repacking of an
unchanged frame; this investigation deliberately does not optimize it yet.

minifb's limiter sleeps only the residual interval since the previous completed
update, not an extra whole frame interval. A pacing hypothesis requires paired
measurements; do not infer a limiter defect from its mere presence. A large
window-update stage includes backend work and sleep, and GL present may block.
Neither timer isolates CPU from driver wait without the separate CPU evidence.

## Current evidence status

155 Python tests passed locally on the first implementation. Native build and
window replay validation are running in CI; this sandbox has no Cargo toolchain.
No measured Rust benefit, default change, Flutter change or 120 Hz claim is
justified yet. Capacity conclusions and any optimization decision must follow
completed evidence, including null/negative outcomes.
