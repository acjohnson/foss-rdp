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

## Measured decision

CI [49165048268](https://github.com/acjohnson/foss-rdp/actions/runs/49165048268)
passed all applicable Linux/Windows, Flutter, Android, Linux-hosted Apple and
release-inventory gates. Local Python report/accounting tests: 132 passed.
Controlled 720p fixture medians on that Linux runner:

| Usage / requested threads | Tiles decoded outputs / encode second | Text decoded outputs / encode second | Quality/coverage/bytes eligible |
|---|---:|---:|---|
| camera / auto | 37.90 | 81.40 | yes (baseline) |
| camera / 1 | 38.03 | 81.42 | yes |
| camera / 2 | 37.94 | 80.87 | yes |
| screen / auto | 42.96 | 47.79 | **no**: text edge/ink error |
| screen / 1 | 43.00 | 47.80 | **no**: text edge/ink error |
| screen / 2 | 43.14 | 47.65 | **no**: text edge/ink error |

All three rounds agreed on emission/bytes: camera tiles 48/48, four IDRs,
797,798 bytes; camera text 43/48, two IDRs, 637,170 bytes. Screen tiles
48/48, **48 IDRs**, 562,554 bytes; screen text 47/48, two IDRs, 407,862 bytes.
All-intra output is a legitimate measured codec decision on the abrupt tile
fixture, not an audit failure or something to discard. Text overall RGB MAE
was camera 1.253 vs screen 1.691; common-output edge and foreground errors
failed the declared relative gates in every screen-content round. Screen
emitted more text outputs but took substantially longer, so reduced skipping
is not misreported as a speedup. Requested camera thread settings produced
identical byte counts/quality and essentially unchanged speed; effective
parallelism is not established.

Camera/1 was selected for diagnostic live verification with worse-fixture
paired median ratio **0.99992×**, not the required 1.10×. An earlier passing
run [49163403687](https://github.com/acjohnson/foss-rdp/actions/runs/49163403687)
selected camera/2 at only 1.00452×, illustrating noise rather than a stable
thread-count win. Its live baseline/camera-2 results were:

| Target | Baseline decoded / window consumed Hz | Camera/2 decoded / window consumed Hz |
|---|---:|---:|
| 60 | 59.75 / 56.26 | 54.51 / 51.08 |
| 90 | 78.82 / 75.15 | 77.03 / 73.73 |
| 120 | 76.94 / 72.79 | 76.66 / 73.31 |

At target 120 the server used about 0.996 CPU cores in both sessions; viewer
CPU was 0.400 vs 0.411 cores. These are sequential live windows, not identical
frames or a physical display measurement. **Neither usage nor the bounded
thread setting demonstrates a useful software throughput improvement.** Keep
camera/auto/balanced defaults. The opt-ins remain for reproducible diagnosis;
no 120 fps or newly effective encoder parallelism is claimed. The next server
experiment must examine a different bottleneck/parallelism mechanism rather
than assuming screen-content mode or this thread knob solves it.
