# No-skip parallel byte-budget qualification (PR 52)

PR51 eliminated codec input loss and retained equivalent-output encoder speed,
but the parallel text fixture exceeded the existing total-byte allowance. This
slice tests a bounded **requested bitrate** adjustment before the next
independent decode-to-window investigation. No production codec, rate-control
algorithm, renderer, capture path or default changes.

## Reproduction and controls

```sh
mkdir -p encoder-byte-budget-results
cargo run --release -p foss-rdp-server --example encoder_tuning_audit -- encoder-byte-budget-results/matrix.json --byte-budget
cargo run --release -p foss-rdp-server --example encoder_tuning_audit -- encoder-byte-budget-results/matrix-short.json --byte-budget-short
python3 scripts/encoder-byte-budget-report.py encoder-byte-budget-results
# With Linux desktop CI prerequisites and release server/viewer:
python3 scripts/test-encoder-byte-budget-live.py
```

Five predeclared configurations, camera usage/balanced/120 target:

| Role | Requested threads / slices | Codec skipping | Requested bitrate |
|---|---|---|---|
| Current default control | auto / single | enabled | 8 Mbit/s |
| Equivalent-output serial control | auto / single | disabled | 8 Mbit/s |
| Unadjusted parallel control | 2 / 2 | disabled | 8 Mbit/s |
| Budget candidate | 2 / 2 | disabled | 7 Mbit/s |
| Lower bounded candidate | 2 / 2 | disabled | 6 Mbit/s |

Use existing `--bitrate`, `--encoder-threads`, `--encoder-slices` and
`--encoder-frame-skip` switches. OpenH264 **Quality** rate control is unchanged;
a requested bitrate is not a proven hard payload/network ceiling. The matrix
has a 48-input short-burst horizon and a 240-input longer horizon, each with the
same deterministic 1280×720 tile/text-like fixtures, three rotated-order rounds
and all five configurations: **60 rows**. The nominal source durations are
0.4s and 2s at 120 target, not long-running application/bandwidth certification.
The longer glyph trace repeats its deterministic motion/content pattern; it is
not an independent application-text corpus. Peak prebuilt source pixels are
about 885MB for one longer fixture, released before the next fixture/process.

Reusing both horizons matters: a longer average must not conceal PR51's known
initial-burst byte regression. Every configuration reuses identical source
pixels/PTS at its horizon. Every disabled-mode row must emit and decode **all**
inputs; actual VCL counts, geometry/PTS/alpha, midpoint IDR/fresh-decoder recovery,
per-input RGB/edge/foreground error, bytes and worker-inclusive process CPU are
retained. Encode wall time includes conversion/allocation and any skipped calls,
not separate decoding/quality evaluation. The midpoint gate is parameterized
by input count so a 48-input refresh cannot accidentally satisfy the 240-input
audit. Existing 48-input audits retain their original coverage and defaults.

## Unchanged qualification rules

Each candidate must pass **both** current-default and no-skip serial references
on **both** fixtures, all three rounds and **both** horizons:

- No fewer successfully decoded outputs; disabled means every input delivered.
- At least 80% common baseline emitted input identities, minimum six.
- Total bytes at most baseline×1.10, including newly delivered frames—not
  per-frame normalization that hides their cost.
- Common-input RGB/edge/foreground error at most baseline×1.10+1, retaining the
  existing heuristic thresholds, not subjective text-legibility equivalence.
- Worse-fixture paired median delivered-output/encode-time gain at least1.10×
  over both references at each horizon.

Select the **highest requested bitrate** that passes everything, rather than
the fastest noisy timing sample or the lowest-quality setting that runs fast.
If nothing qualifies, 7Mbit/s is the predeclared **diagnostic**, non-recommended
live fallback. No automatic default switch occurs even on a fixture pass.
`comparison.json` retains both full reference comparisons for each horizon;
selection eligibility is their intersection, never their average.

## Live measurements and limits

Four controls—current default, no-skip serial, unadjusted8Mbit/s no-skip parallel
and selected budget candidate—run sequential Rust software-viewer sessions at
60/90/120, rotating order across targets (12 sessions). An8Mbit/s selection
intentionally repeats the parallel control as a separately labeled session;
it does not claim an additional distinct setting. Reports include the requested
bitrate, successful decode vs unique window consumption, viewer/server CPU,
capture/encode/queue timing, codec vs native/unchanged skips, and encoded bytes.
Disabled sessions must have zero codec skips. Approximate codec payload over
viewer-loop duration is not wire bitrate; session boundaries differ slightly.

Live source samples/host scheduling are not identical-frame A/B evidence.
More delivered live frames can increase total live bytes independently of the
controlled equal-input byte cost. Decode gains do not establish window-loop
or physical presentation gains. Existing software/RGBA/YUV, usage, parallelism
and frame-skip comparators remain; their raw artifacts are retained. Byte-budget
notices run before historical comparisons so GitHub's finite job annotation
budget does not hide the new evidence. CI uploads `encoder-byte-budget-evidence`
on failure as well as success.

After this qualification, the next independent slice is the Rust
decode-to-window gap: instrument handoff, latest-wins scheduling, window-loop
pacing and renderer work before another major encoder redesign. Sustained120
decoded,120 window-consumed and physical120Hz remain separate targets. Flutter
rendering changes stay deferred until a qualified Rust benefit is established;
Linux automated measurements are not Apple hardware evidence.

## Initial measured decision

The Linux desktop qualification job in
[CI49183449867](https://github.com/acjohnson/foss-rdp/actions/runs/49183449867)
passed on ff00cd9. **The overall workflow did not pass**: the separate Linux
Rust stability-dependency step exited100 before its test script. Added failure-
tail diagnostics to that dependency setup without weakening the stability gate;
complete final-revision CI remains required. Local Python suite: **150 passed**.

**7,000,000 requested bits/s** is the highest tested no-skip2/2 setting that
passes both serial references, both fixtures and both horizons. Every disabled
row emitted/decoded all48 or240inputs. The worst paired median output-rate gain
was **1.467×** across all references/fixtures/horizons (short1.467×, long1.575×).
This is accumulated encode-time throughput, not live FPS.

| 7Mbit/s-request no-skip2/2 | Tiles outputs / encode second | Text outputs / encode second | Tiles bytes | Text bytes |
|---|---:|---:|---:|---:|
| 48-input horizon | 67.06 | 150.31 | 703,856 | 691,834 |
| 240-input horizon | 67.25 | 180.59 | 3,499,110 | 3,334,522 |

On the short text sequence, bytes are **+8.58% vs current default** and **+7.67%
vs no-skip serial**, inside the unchanged10% allowance—not identical byte cost.
All common-input RGB/edge/foreground gates pass at both horizons. Text RGB MAE
is1.076(short)/1.132(long), and worker-inclusive encode CPU is about1.84cores
on tiles/1.64on text. These are fixture-level qualification results, not a
subjective text-quality or universal workload guarantee.

The alternatives explain why both horizons/references matter:

- **8Mbit/s parallel no-skip:** fails short text bytes against both references;
  at240inputs it still fails current-default bytes even though it passes the
  no-skip serial byte gate. A longer average cannot excuse the short burst.
- **6Mbit/s parallel no-skip:** passes the48-input gates but fails240-input text
  edge error against current defaults and edge/foreground error against no-skip
  serial. Lower requested bitrate is not automatically an acceptable solution.

Initial live120: no-skip serial47.81decoded/47.33consumed Hz, parallel8Mbit/s
67.57/65.76, selected7Mbit/s67.23/65.47. All12live sessions report zero codec
skips, including the skipping-enabled default control. This runner was slower
than PR51's runner; do not interpret cross-run absolute FPS as a code regression
or attribute the parallel gain to bitrate reduction. The selected profile keeps
the parallel benefit in this run, but does not reach120fps. Final live results
and full applicable CI are recorded in the PR.

The selected request still produces roughly14.08/13.84Mbit/s nominal short
payload (tiles/text), and14.00/13.34Mbit/s over the longer fixture. **The result
recovers the relative byte allowance; it does not establish a7Mbit/s hard
network cap.** Quality-mode targeting remains unchanged.

An explicit reproduction profile is:

```sh
foss-rdp-server --fps 120 --encoder-threads 2 --encoder-slices 2 --encoder-frame-skip disabled --bitrate 7000000
```

Keep production defaults unchanged. Freeze this fixture-qualified opt-in profile
for the next independent Rust handoff/pacing/window-consumption investigation;
use matched runs and a controlled decode-feed reference rather than assuming a
slower encoder-bound live run proves the earlier decode-to-window gap is fixed.
