# CI packaging / qualification separation

> Subsequent [active selection](qualification-selection.md) changes only step
> IDs/conditions; original test bodies/order remain SHA256-checked.

## Scope and invariants

This is a structural extraction from `9c52221`, not benchmark deduplication.
Every step between **Precompile native corrected-PCM acceptance** and **Upload
client timing evidence** moves verbatim and in the same order from the Linux
`flutter-desktop` matrix entry into `linux-qualification`. No script, assertion,
threshold, fixture, horizon, encoder control, renderer, timeout or evidence
artifact in that suite is removed or combined. The executable inventory is
[`linux-qualification-move.json`](linux-qualification-move.json); Python tests
check each original step's SHA256 and order against the destination workflow.
Future intentional acceptance changes must update that snapshot under review.

Functional and performance steps remain together **for this first extraction**:
the current sequence shares generated diagnostic Flutter bundles, release/debug
native builds and timing baselines. Splitting those internally without first
mapping those dependencies would risk the coverage we are trying to preserve.
They are now isolated from packaging; further subdivision is a separate change,
not hidden benchmark consolidation. CPU-sensitive measurements remain serial on
one runner, not competing concurrent processes on the same host.

## Event / dependency graph

| Event | Packaging + artifact smoke | Full extracted suite | Inventory gate | Edge publication |
|---|---|---|---|---|
| Pull request | unchanged | required by inventory, after desktop artifacts | requires all builds + qualification success | never |
| Manual dispatch | unchanged | full suite | requires all builds + qualification success | never |
| Main push | unchanged | deliberately skipped | requires all builds success and qualification skipped | only after inventory success |

The inventory job explicitly evaluates all dependency results rather than
letting GitHub's skipped-needs behavior skip its checks. Missing, failed,
cancelled, unknown or unexpectedly skipped build dependencies fail closed.
A skipped qualification is accepted **only** for main push, never PR/manual.
The publisher still depends only on successful inventory and remains restricted
to main push. It publishes the complete synchronized eight-asset set.

No path filtering, partial matrices, benchmark sampling or reduced repetitions
is introduced. Rust unit/Clippy/X11/Wayland/stability checks in the Rust job,
Flutter analysis/tests, keyboard workflow, Windows and Apple checks remain
unchanged. Main still runs those existing checks, plus packaged Linux/Windows
native-library checks, Linux production-screen capture, and extracted native
GL-capability checks. This is not moving every main correctness gate to PR-only.

**Repository rules:** require the existing `Release inventory (dry-run, native
macOS and unsigned iOS IPA)` check before merging. It now transitively gates on
qualification. The new named qualification check may also be required directly.
This session's GitHub integration returned HTTP 403 when inspecting branch
protection, so repository rules have **not** been verified or modified. The
workflow does not by itself prevent an administrator from merging a red PR.
No claim is made that main-push qualification was executed: its omission is the
explicit policy change, relying on successful pre-merge validation. Main's exact
merge commit still gets all retained build/smoke checks.

## Artifact and setup boundary

Desktop packaging uploads the production Linux archive before qualification.
The qualification runner downloads that exact artifact from the **same workflow
run** and restores its `libfoss_rdp_ffi.so` to the path expected by the unchanged
acceptance scripts. It regenerates the Linux Flutter shell and installs the
original prerequisites. The later diagnostic Flutter entrypoint only replaces a
local qualification bundle, never the already-uploaded production archive.
Existing evidence names and collection exclusions are unchanged. No new build
payload is accidentally added to release inventory.

## Performance expectation and validation

In the reported job `151359776366`, packaging/upload completed about 2m08s into
a ~30m56s desktop job. The extracted suite accounted for most of the remaining
wall time (and PR54 subsequently added its own experiment). This change removes
that suite from **main edge's dependency path**, not from required PR validation
or manual execution. It does not promise a particular edge latency: other
platform builds and remaining Rust gates can become the critical path.

PR validation must prove the new packaging job, restored-artifact suite and
fail-closed inventory all work. Local tests exercise the event/status truth
table and verbatim step inventory. The actual main-push skip/publication path
can only be observed after merge; do not publish from a PR to simulate it.

## Complete moved-step map

All rows previously lived in Linux `Desktop builds`; all now live in **Linux
acceptance and performance qualification**, retaining their original conditions
and bodies:

| # | Step |
|---|---|
| 1 | Precompile native corrected-PCM acceptance |
| 2 | Verify Linux system audio through private virtual sinks |
| 3 | Verify native audio through PipeWire-Pulse (no application CLI helpers) |
| 4 | Upload Linux audio evidence (not a release asset) |
| 5 | Rust native GL interactive reconnect, pixels and retained input |
| 6 | Upload Rust interactive renderer evidence |
| 7 | Independent Rust decode-to-window controlled replay and qualified live profile |
| 8 | Upload Rust decode-to-window evidence |
| 9 | Rust frame-aware pacing and cache-only controls |
| 10 | Frame-aware Rust reconnect, resize, input and teardown |
| 11 | Upload Rust frame-aware evidence |
| 12 | Controlled no-skip parallel byte-budget qualification |
| 13 | Live byte-budget controls at 60/90/120 |
| 14 | Upload encoder byte-budget evidence |
| 15 | Controlled software encoder usage and thread audit |
| 16 | Live software encoder baseline and selected candidate at 60/90/120 |
| 17 | Upload software encoder tuning evidence |
| 18 | Controlled fixed-slice encoder parallelism audit |
| 19 | Live fixed-slice baseline and selected candidate at 60/90/120 |
| 20 | Upload encoder parallelism evidence |
| 21 | Controlled codec frame-skip isolation with serial and parallel controls |
| 22 | Live frame-skip serial and parallel controls at 60/90/120 |
| 23 | Upload encoder frame-skip evidence |
| 24 | Validate actual Flutter viewer stage timings (synthetic source) |
| 25 | Compare old and direct RGBA conversion cost (release) |
| 26 | Compare encoder preparation and native encode cost (release) |
| 27 | Compare software encoder presets including bytes and decoded color error |
| 28 | Observe high-refresh targets without throughput certification |
| 29 | Validate opt-in Linux texture pixels, ownership and throughput |
| 30 | Verify reconnect in actual Rust and Flutter viewers |
| 31 | Verify default Linux texture reconnect pixels and teardown |
| 32 | Verify retained consent in actual Rust and Flutter viewers |
| 33 | Verify Linux Flutter wheel and touchpad scrolling through production viewer |
| 34 | Upload reconnect evidence (not a release asset) |
| 35 | Upload client timing evidence (not a release asset) |
