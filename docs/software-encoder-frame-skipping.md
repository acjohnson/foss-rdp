# Isolating codec frame skips (PR 51)

PR50 demonstrated real OpenH264 slice parallelism, but the parallel text fixture
emitted fewer inputs and failed equivalent-output acceptance. This experiment
compares **codec skipping enabled vs disabled** on serial and two-thread/two-slice
paths without changing codec, rate-control algorithm, capture or renderer.

## Controls and boundaries

```sh
# Explicit experiment. Existing defaults remain unchanged:
foss-rdp-server --fps 120 --encoder-threads 2 --encoder-slices 2 --encoder-frame-skip disabled
mkdir -p encoder-frame-skip-results
cargo run --release -p foss-rdp-server --example encoder_tuning_audit -- encoder-frame-skip-results/matrix.json --frame-skip
python3 scripts/encoder-frame-skip-report.py encoder-frame-skip-results
# With Linux desktop CI prerequisites and release server/viewer:
python3 scripts/test-encoder-frame-skip-live.py
```

`--encoder-frame-skip enabled|disabled` controls OpenH264's existing
`EncoderConfig::skip_frames(bool)`. Default **enabled** preserves legacy
behavior. Usage stays camera, effort balanced, requested bitrate 8 Mbit/s;
the wrapper's existing **Quality** rate-control mode is unchanged. Requested
bitrate is not a proven hard bandwidth ceiling, especially on these short
synthetic sequences. Disabling codec skips can increase bytes or reduce quality.
No default change follows merely from eliminating skips.

This option does not disable unchanged-screen/damage suppression, latest-wins
client scheduling or stale-frame dropping under transport backpressure. Those
are different mechanisms: sending a redundant screen is wasteful, and retaining
stale frames under overload can increase interactive latency. The objective is
to avoid losing changing inputs to codec rate control when capacity permits,
not promise every requested frame reaches physical presentation under all loads.

## Equivalent-input audit

The 24-row matrix is four configurations × two fixtures × three rotated-order
rounds. Configurations are serial auto/single and parallel 2threads/2slices,
each with codec skipping enabled and disabled. Reuse the same prebuilt 48-input
1280×720 tiled and text-like pixels/PTS for every configuration; 120 target,
8 Mbit/s, balanced, no network involved. Every emitted output is decoded;
geometry, PTS, alpha and forced midpoint IDR/fresh-decoder recovery are checked.
Actual VCL counts and process CPU across native workers are retained as in
[PR50](software-encoder-parallelism.md). No native codec or vendored wrapper
changes are needed for this experiment.

**Every disabled-mode row must emit and decode all 48 inputs with zero codec
skips.** Both the Rust audit and Python report enforce this. The report tests
the specific no-skip parallel candidate against two references:

1. **No-skip serial:** all 48 matching input identities, isolating parallelism without
   skipping as a confounder.
2. **Current default (serial, skipping enabled):** preserves the migration
   cost, comparing error on common emitted input identities and total bytes
   including all newly delivered frames. The latter is intentionally strict;
   equal quality per frame does not erase a bandwidth increase.

Both comparisons reuse the declared gates: no fewer delivered frames; at least
80% common baseline output identities/minimum six; total bytes at most 1.1×
baseline; common-input RGB/edge/foreground-ink errors at most baseline×1.1+1.
A potentially recommendable candidate must pass both references and have at
least 1.10× worse-fixture median output-rate gain over **both** references. Selection
never substitutes a skipping candidate; a failure remains diagnostic.

Encode wall time includes conversion/allocation and any skipped calls, but
excludes separate decode/quality work. Reports retain per-input errors, bytes,
emissions and timings. `nominal_sequence_payload_mbps` is encoded bytes over
48/120 seconds of nominal input duration, **not encode-call throughput, wire
bitrate or a long-run rate-control certification**. The glyph fixture is not a
text-legibility certification.

## Live controls and accounting

All four configurations run live at targets 60/90/120 (12 bounded sessions),
rotating configuration order across targets. The common Rust software-viewer
harness still verifies composited pixels, successful decoding, unique window
consumption and viewer/server CPU independently. Existing software/RGBA/YUV,
usage and parallelism comparators remain in CI. Live source samples and host
scheduling are not identical-frame A/B evidence.

Server summaries now expose `encoded_bytes` and `codec_skipped` separately from
native-damage and unchanged suppression. `codec_skipped` equals encode-call
samples minus emitted frames, not capture attempts minus emitted frames. Live
disabled-mode sessions require zero codec skips. Payload bytes divided by the
viewer loop duration are an **approximate codec payload rate** because stream
and viewer-loop boundaries differ slightly; not transport overhead or a network
capacity test. Capture, encode and queue-wait timings remain separate.

CI uploads `encoder-frame-skip-evidence` with matrix, both full quality/byte
comparisons, fixed candidate selection, live reports/logs and compact notices.
Linux measurements are not Apple hardware or physical scanout results. Flutter
rendering remains deferred; sustained120 decoded, window consumption and
physical120Hz are distinct acceptance targets.

## Initial measured decision

CI [49175560914](https://github.com/acjohnson/foss-rdp/actions/runs/49175560914)
passed all applicable jobs on revision e4a7d73. The Linux desktop job needed
one unchanged retry after private PipeWire's test setup failed to select its
default sink, before codec acceptance ran. The successful retry passed audio
and every codec/live gate; no audio test was weakened. Local Python suite:
**142 passed**.

Controlled medians of three rounds:

| Configuration | Tiles decoded outputs / encode second | Text decoded outputs / encode second | Text outputs | Text bytes |
|---|---:|---:|---:|---:|
| Serial, no codec skipping | 44.25 | 114.65 | **48/48** | 642,572 |
| 2threads/2slices, skipping enabled | 79.74 | 161.38 | 39/48 | 700,681 |
| 2threads/2slices, no codec skipping | 78.62 | **185.58** | **48/48** | 718,755 |

Every disabled-mode row emitted/decoded all 48 inputs in all three rounds.
The no-skip parallel/serial worse-fixture paired median gain was **1.617×**;
compared with current skipping-enabled serial defaults it was **1.758×**.
These ratios are outputs per accumulated encode time, not live FPS. Tile bytes
were 797,798 serial-no-skip vs800,271 parallel-no-skip, a small increase.
Encode process CPU was serial1.00/0.93cores (tiles/text) vsparallel1.83/1.63.

Common-input RGB/edge/foreground quality gates passed against **both**
references. Text overall RGB MAE was1.168 serial-no-skip vs1.077 parallel-no-skip;
this does not certify subjective text legibility. However, no-skip parallel
text bytes increased **11.86% over no-skip serial**, and **12.80% over current
defaults** (637,170bytes). It therefore fails the unchanged10% byte gate in
every round and is **diagnostic, not recommendable as a default replacement**.
The equivalent-output speedup is now demonstrated without codec skips; the
remaining controlled acceptance issue is bandwidth, not missing encoded inputs.

The parallel-no-skip text payload equates to14.375Mbit/s over the nominal0.4s
input sequence, despite an8Mbit/s request. Even serial-no-skip is12.851Mbit/s
on this short fixture. These Quality-mode burst observations are not sustained
network bitrate or evidence that the requested bitrate is a hard cap.

**Decision:** retain current defaults and the explicit no-skip opt-in. Before
default switching, the next bounded investigation should test whether the
parallel no-skip path can recover the byte budget without losing its quality
and equivalent-output speed advantage. Live throughput/consumption and physical
scanout remain distinct; final-revision live measurements are recorded in the PR.

The older usage/parallelism live probes retain their validation, full logs and
compact summaries but no longer emit six duplicate full-report notices each.
This preserves room under GitHub's job annotation limit for the new matrix and
12-session live summaries; raw evidence artifacts remain unchanged in scope.
