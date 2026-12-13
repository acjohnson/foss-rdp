# Software encoder usage/thread audit (PR 49)

This is an independent server-side software H.264 experiment, not a new
renderer, codec, hardware encoder, capture redesign or 120 fps promise.
Defaults remain **camera / auto / balanced**. The production opt-ins are:

```sh
foss-rdp-server --fps 120 --encoder-usage screen --encoder-threads 1
```

`--encoder-usage` accepts `camera|screen`; `--encoder-threads` accepts
`auto|1|2`. Invalid values fail configuration. These select OpenH264 usage
and **requested** internal threads; the wrapper retains its existing single
slice configuration, so a two-thread request does not establish two effective
workers. Existing presets are independent of these options.

## Controlled comparison

```sh
mkdir -p encoder-tuning-results
cargo run --release -p foss-rdp-server --example encoder_tuning_audit -- encoder-tuning-results/matrix.json
python3 scripts/encoder-tuning-report.py encoder-tuning-results
# Requires the Linux desktop CI dependencies, release server/viewer and Xvfb:
python3 scripts/test-encoder-tuning-live.py
```

The finite audit prebuilds exactly the same 48 BGRA inputs/PTS for each
1280×720 tiled-color and moving 5×7-glyph fixture. It compares six usage/thread
combinations in three rotated-order rounds (36 rows), balanced effort, target
120 and 8 Mbit/s. These short synthetic fixtures do not certify arbitrary
application text legibility. Encode timing includes conversion/allocation and
all skipped calls, but excludes separate decode and quality evaluation.
Each output must decode with the expected dimensions, PTS and opaque alpha;
a forced midpoint IDR is kept pending across skipped inputs and checked with
a fresh decoder. Reports retain per-input emissions, bytes, encode time, RGB
MAE, horizontal green-channel edge-gradient error and foreground-ink MAE.

Ranking is by successfully decoded outputs per accumulated encode wall time,
**not input-call rate**. Eligibility requires no fewer outputs than camera/auto,
at least 80% common baseline input identities (minimum six), no more than 10%
total byte increase and, on common emitted inputs, each quality error no worse
than baseline × 1.1 + 1. Text also gates foreground-ink error. These explicit
heuristics are not perceptual-quality equivalence. All three rounds and both
fixtures must pass. A potentially useful candidate additionally needs at least
1.10× median output-rate gain on its worse fixture. No automatic default
switch occurs. If nothing qualifies, screen/auto still receives an explicitly
**diagnostic**, non-recommended live comparison.

## Live endpoints and limits

The selected nondefault and camera/auto baseline run sequential software-viewer
sessions at targets 60, 90 and 120; order reverses at 90. Reports separate
client decoding during the measurement loop from unique frames consumed by the
window loop, include viewer/server CPU, and preserve server capture, encode and
queue timing summaries. Live animated source samples are not identical-frame
A/B evidence. Existing software/RGBA-GL/YUV-GL comparisons remain in CI.
Window consumption is not physical presentation or 120 Hz scanout. Linux
software-runner results are not macOS hardware results; Apple validation stays
on Linux hosts. Flutter renderer work remains deferred pending a demonstrated
Rust-path benefit.

CI uploads `encoder-tuning-evidence` (matrix, selection, full comparison, live
reports and logs), including on failure. Applicable final validation/results
are recorded below and in the PR rather than inferred from configuration names.
