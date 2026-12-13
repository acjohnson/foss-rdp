# Fixed-slice software encoder parallelism (PR 50)

PR49 showed that changing usage or requested threads alone did not solve the
server encoding bottleneck. This experiment changes **slice configuration**,
not codec, capture, renderer or hardware backend. The default stays
camera/auto/**single**/balanced.

## Why slices matter

The locked OpenH264 implementation's `InitSliceSettings` caps internal workers
at the lesser of requested threads and maximum slice count. The Rust wrapper
0.9.10 explicitly configures a single slice unless a maximum NAL size is set.
Therefore simply raising its thread setting cannot establish useful slice
parallelism. Size-limited slices are not equivalent to a controlled fixed
slice-count experiment.

A narrow local patch exposes native `SM_FIXEDSLCNUM_SLICE` and `uiSliceNum`
through `EncoderConfig::fixed_slice_count(NonZeroU16)`. It runs at the wrapper's
normal initialization and geometry-change site, not through unsafe application
pointer reconfiguration. Only the ~200KB Rust wrapper is vendored; the locked
native codec remains the unmodified registry `openh264-sys2`. See
[`vendor/openh264/FOSS-RDP-PATCHES.md`](../vendor/openh264/FOSS-RDP-PATCHES.md)
for pinned provenance, license and removal criteria. No new native codec fork
or dependency upgrade is included.

Native multi-thread configuration also disables loop filtering across slice
boundaries; speed, bytes and quality can all change. Requested workers and
observed slice NALs alone do **not** prove concurrent worker execution.

## Bounded controls and comparison

```sh
# Explicit experiment, not a new default:
foss-rdp-server --fps 120 --encoder-threads 2 --encoder-slices 2
mkdir -p encoder-parallelism-results
cargo run --release -p foss-rdp-server --example encoder_tuning_audit -- encoder-parallelism-results/matrix.json --parallelism
python3 scripts/encoder-parallelism-report.py encoder-parallelism-results
# With Linux desktop CI prerequisites and release server/viewer:
python3 scripts/test-encoder-parallelism-live.py
```

`--encoder-slices single|2|4` and `--encoder-threads auto|1|2|4` are bounded
opt-ins. Tiny image geometry may cause native slice-count reduction; observed
VCL count is required to match the requested count on the 720p audit fixtures.
Unit coverage verifies fixed slices, keyframe refresh, decoding/PTS and geometry
reconfiguration, while the existing independent legacy/default bitstream check
protects the unchanged default. Existing usage/preset/renderer gates remain.

The controlled matrix is camera usage/balanced, 120 target, 8 Mbit/s:

| Requested threads | Slices | Purpose |
|---|---|---|
| auto | single | current default baseline |
| 1 | single | explicit serial control |
| 2 | 2 | matched parallel candidate |
| 2 | 4 | extra slices with bounded workers |
| 4 | 4 | larger bounded parallel candidate |

Five configurations × two identical 48-input 1280×720 fixtures × three
rotated-order rounds = 30 rows. Fixtures/quality/accounting are the same as
[PR49](software-encoder-tuning.md): tile animation and moving text-like glyphs,
common input identities, emitted/decoded/skipped frames, bytes, RGB/edge/ink
error, forced midpoint refresh independently decodable after any skipped input.
Encode wall time includes pixel conversion and allocation, not decode/quality.
Every emitted frame additionally records its H.264 VCL NAL count. Process CPU
is the Linux `/proc/self/stat` user+system tick delta around each encode,
including encoder workers, divided by `getconf CLK_TCK`; it is coarse sampled
process CPU rather than thread-count attribution. CPU reads are outside timed
encode calls; their small observation cost can affect scheduling.

The report reuses PR49's explicit gates: no fewer decoded outputs; >=80% of
baseline emitted identities in common (minimum six); total bytes <=baseline
×1.1; common-input error <=baseline×1.1+1 for each gated metric. The worse
fixture's median paired delivered-output/encode-time ratio must reach 1.10×
to be potentially recommendable. The fastest eligible **multi-slice** candidate
is selected for live verification; if all multi-slice configurations fail,
2threads/2slices still runs as an explicitly non-recommended diagnostic. The
single-thread control cannot accidentally replace the multi-slice live test.

Live Rust software-viewer baseline/candidate sessions at 60/90/120 reverse
order at 90 and report successful decoding, unique window consumption, process
CPU and server capture/encode/queue timing separately. These are sequential
animated sources, not identical live frames or physical scanout. Existing
software/RGBA/YUV comparisons remain; Flutter rendering changes remain deferred.

CI uploads `encoder-parallelism-evidence` with matrix, full quality comparison,
selection, live logs/reports and compact notices. Applicable CI and measured
decisions are recorded in the PR; no default or 120fps claim follows merely
from requesting more slices/threads.

## Measured result: real parallelism, not an equivalent-output replacement

Initial full CI [49169303766](https://github.com/acjohnson/foss-rdp/actions/runs/49169303766)
passed (Linux/Windows Rust and desktop, Flutter/Android, Linux-hosted Apple,
release inventory). All 30 rows decoded and verified the requested VCL counts.
Local Python suite: **136 passed**.

| Threads / slices | Tiles outputs per encode second | Text outputs per encode second | Tiles / text encode CPU cores | Eligible |
|---|---:|---:|---:|---|
| auto / single | 50.94 | 111.70 | 1.02 / 0.99 | baseline |
| 1 / single | 50.95 | 112.13 | 1.00 / 1.02 | serial control |
| 2 / 2 | 88.88 | 173.43 | 1.77 / 1.58 | **no: fewer text outputs** |
| 2 / 4 | 86.13 | 177.34 | 1.80 / 1.64 | **no: fewer text outputs, >10% bytes** |
| 4 / 4 | 91.05 | 168.68 | 2.69 / 2.06 | **no: fewer text outputs, >10% bytes** |

These are medians of three rounds, outputs divided by accumulated encode time,
not live FPS. Process CPU above one core together with observed 2/4 VCL NALs
supports actual encoder parallelism. It does not establish exact worker
utilization. Four requested workers cost more CPU and do not reliably beat two.

All configurations emitted 48/48 tile inputs with four IDRs. Tile byte counts
were baseline797,798; 2/2 799,965; 2/4 800,340; 4/4 801,748. On text,
baseline emitted43/48 (five skips), while **every multi-slice configuration
emitted39/48 (nine skips)** in all three rounds. Text byte counts were
baseline637,170; 2/2 700,632 (+9.96%); 2/4 709,844 (+11.41%);
4/4 710,574 (+11.52%). Common-input image/edge/foreground gates passed,
but that does not compensate for lost outputs. No multi-slice option qualifies
for an equivalent-output recommendation; 2/2 is an explicitly diagnostic live
candidate despite a 1.553× worse-fixture median output-rate ratio.

| Live target | Baseline decoded / consumed Hz | Diagnostic 2/2 decoded / consumed Hz |
|---|---:|---:|
| 60 | 57.98 / 53.64 | 38.83 / 37.48 |
| 90 | 74.08 / 70.90 | 82.45 / 69.05 |
| 120 | 72.94 / 70.38 | 98.80 / 80.77 |

Live120 mean encode time fell13.06→9.16ms, with capture0.638→0.612ms;
server CPU rose0.984→1.599cores, viewer0.417→0.512cores. This is a real
higher-target diagnostic gain, but neither sustained120 decoded nor120 consumed
fps. At60 the candidate was worse: its source/capture pipeline recorded
345 native-damage skips out of982 capture attempts (635 outputs), not a
codec speedup; at120 it recorded48 native-damage skips/1671 attempts and1623
outputs. Live sources are not identical temporal sequences. Do not extrapolate
one target's decode gain into an across-target or presentation claim.

**Decision:** retain camera/auto/single/balanced defaults and opt-in fixed slices
for reproducible diagnosis. The next focused experiment should isolate the
slice/rate-control skip behavior and bandwidth cost with equivalent delivered
inputs before default switching. This PR establishes a usable parallelism lever,
not an accepted equivalent-output replacement. Flutter rendering stays deferred
until the Rust path has a qualified benefit; physical120Hz remains separate.
