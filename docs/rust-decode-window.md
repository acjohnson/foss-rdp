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

## Measured investigation result

Measurements below are from commit `c4c0369`,
[CI 49194122834](https://github.com/acjohnson/foss-rdp/actions/runs/49194122834).
Its new replay/live step, Linux archive capability check and Rust checks passed;
the overall run failed later in the existing Flutter texture test. This is
**not** an assertion that the entire run passed. Final validation is linked in
[PR53](https://github.com/acjohnson/foss-rdp/pull/53). The separate keyboard
workflow passed all six 120-case source/renderer combinations.

### Controlled prerecorded feed

All 36 replay cases decoded **480/480**, had no decode errors, reached the final
PTS/marker, conserved consumed + superseded counts, and completed window/GL
cleanup. Headless framed controls also decoded 480/480 at each offered rate.
Direct decode was **226.62 RGBA** and **239.91 YUV420** frames per decode-second;
these exclude JSON, sockets, handoff, windows and checks, not an interactive FPS
claim. The two-round medians below are observation cadences:

| Renderer | Pacing | 120 offered: decoded / consumed Hz | Consumed in each round (of 480) | Viewer CPU cores | Unpaced feed: decoded / consumed Hz |
|---|---|---:|---|---:|---:|
| Software | target | 120.17 / 112.06 | 450, 446 | 0.782 | 180.50 / 118.49 |
| Software | unpaced | 120.21 / 120.24 | 480, 480 | 1.624 | 183.12 / 183.12 |
| GL-RGBA | target | 120.19 / 110.72 | 440, 444 | 1.250 | 166.59 / 118.69 |
| GL-RGBA | unpaced | 120.28 / 120.24 | 480, 480 | 2.206 | 156.47 / 156.26 |
| GL-YUV | target | 120.14 / 108.92 | 436, 434 | 1.943 | 164.14 / 118.91 |
| GL-YUV | unpaced | 120.24 / 119.39 | 478, 476 | 2.723 | 152.18 / 149.00 |

Every superseded count is decoded-mailbox replacement, not codec input skipping.
At 240 offered, target consumption was 118.87/118.98/118.89 Hz for
software/GL-RGBA/GL-YUV. Unpaced consumption was 185.74/157.93/145.99 Hz.
The offered 240 Hz was not achieved: sender spans of roughly 2.30–2.86 seconds
for 480 inputs expose JSON/socket/receiver backpressure, not 240 Hz capacity.

At 120 offered, target full loops averaged 8.40–8.42 ms. Window update including
pacing averaged 7.88 ms software, 6.39 ms GL-RGBA, 4.65 ms GL-YUV; GL present
added 1.82/3.65 ms. Unpaced full loops were 1.87/3.27/4.80 ms, with window update
about 1.37–1.44 ms and GL present 1.74/3.34 ms. Queue residence fell from roughly
4 ms to 1.00/1.43/2.39 ms. These separate submissions/waits, not physical display.
Software repacked unchanged frames 85/90 times with target pacing and
1810/1883 times unpaced, identifying avoidable duplicate work, not proving its
removal improves live delivery. Timings include the fixture's startup/drain
iterations; cadence uses first/last observations.

### Qualified live profile remains independently server-limited

Single sequential live sessions, target 120, frozen two-thread/two-slice/no-skip
7Mbps-request profile; the sources are not identical replay A/B:

| Renderer | Target pacing: decoded / consumed Hz | Unpaced: decoded / consumed Hz | Viewer cores target → unpaced | Server cores target → unpaced |
|---|---:|---:|---:|---:|
| Software | 86.56 / 76.87 | 72.11 / 71.56 | 0.587 → 1.119 | 1.669 → 1.557 |
| GL-RGBA | 75.74 / 72.84 | 67.70 / 65.70 | 0.973 → 1.307 | 1.541 → 1.451 |
| GL-YUV | 66.33 / 64.15 | 62.10 / 60.83 | 1.477 → 1.643 | 1.403 → 1.359 |

The controlled reference reveals a genuine consumption/pacing loss independent
of encoding, but simply disabling the limiter is **not** a qualified live
optimization: CPU rises and live consumption is lower in these runs. The Mesa
software-GL host does not establish hardware GPU performance or a GL-YUV win.
Do not use this result to promise 120 Hz or change defaults.

### Decision and follow-up

Keep software rendering and target pacing as defaults. Keep unpaced available
only as an explicit diagnostic. Include optional native GL in Linux edge
archives so users can test their actual drivers without rebuilding. Escape now
forwards to the server; window close/left Ctrl+Alt+Shift+Q quits locally.

The next optimization experiment should independently test event-driven/frame-
availability-aware window pacing and avoiding unchanged-frame CPU packing,
while preserving explicit FPS caps, timely input/close/reconnect handling and
all ordered decode inputs. Compare paired identical access units and CPU/queue
loss first, then the frozen live reference. Do not change Flutter until a
useful Rust benefit is demonstrated. This PR supplies instrumentation and
negative/positive attribution evidence, not that optimization itself.
