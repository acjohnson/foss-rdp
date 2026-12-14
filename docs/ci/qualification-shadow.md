# Qualification impact selector — shadow mode only

> Historical PR56 design. Active selection supersedes this phase; see
> [evaluation and execution safeguards](qualification-selection.md).

**No test skipping is implemented.** Every one of the 35 steps preserved by
PR55 still runs on PR/manual validation, regardless of this report. The report
has no step ID, job outputs, `GITHUB_OUTPUT` values or consumers in test `if`
conditions. The existing verbatim step/order test remains unchanged.

## Purpose

Collect reviewable dependency decisions on real PRs before approving selective
execution. A hypothetical `skip` is a recommendation to review, not evidence
that a family ran, passed or was safely omitted. All acceptance assertions,
fixtures, horizons, baseline controls, quality/byte budgets and repetitions stay
intact. Whole families are selected, never individual baseline/candidate rows.

## Families and prerequisite closure

The auditable [`qualification-families.json`](qualification-families.json) maps
all 35 named steps exactly once. Startup/artifact restoration remains common
setup and is not proposed for skipping.

| Family | Preserved steps | Prerequisites |
|---|---:|---|
| audio | 4 | common setup |
| rust-viewer | 2 | common setup; builds native GL client/server |
| decode-window | 2 | rust-viewer |
| frame-aware | 3 | decode-window → rust-viewer (including decode-feed binary) |
| encoder | 12 | rust-viewer (live controls need client/server) |
| flutter-pipeline | 12 | rust-viewer; internally retains diagnostic build, load baseline, conversion/encoder comparisons, high-refresh, texture, reconnect/retention, scrolling and uploads |

This is intentionally broad. In particular, the Flutter family includes its
historical encoder comparisons because they share diagnostic-build/output
prerequisites. Grouping describes execution dependencies; it does **not**
consolidate measurements. Cycles, unknown prerequisite IDs, missing/duplicate
step assignments or malformed configuration fail validation, not silently emit
a partial family map.

## Initial conservative classification

- Only root `README.md`, `M4.md`, `ARCHITECTURE.md` and `docs/**/*.md` are
  allowlisted prose. Documentation JSON, HTML, fixtures and other extensions
  select full qualification. Markdown is assumed prose for **review purposes
  only**; any executable-markdown dependency must be mapped before enabling
  real skips.
- Core video codec changes select encoder + downstream decode/window/frame-aware
  + Flutter families, plus prerequisite closure.
- Core audio changes select audio + Flutter integration and prerequisites.
- Explicit Rust viewer/pacing/keyboard/input-map files select Rust viewer,
  decode/window, frame-aware and Flutter integration families.
- Flutter `lib/` or `linux/` changes select the full Flutter family and its
  Rust viewer prerequisite.
- Shared client sessions/mailbox/playout/metrics, FFI, protocol/transport, shared
  frame/types, platform capture/input, **all** dependency manifests/lockfiles,
  vendor code, workflows/harnesses/selector configuration and unclassified
  paths select **all six families**. Server changes are full initially too.
- Mixed changes union impacts; one uncertain path expands the report to full.

These are conservative hypotheses, not a proven dependency map. Review shadow
reports over several representative PRs; expand rules whenever a consumer is
missing. No file-based conditions are introduced into any existing test step.

## PR-wide diff and fallbacks

Checkout uses full history. The selector reads trusted GitHub event metadata
for the PR base/head SHAs (validated as 40 hex digits), resolves their merge
base, and computes the **entire PR diff**, not the newest commit or only the
synthetic merge commit. It never fetches arbitrary refs or executes changed
files. `git diff --no-ext-diff --no-textconv --name-status -z --find-renames`
preserves spaces/newlines and both old/new rename paths, additions and deletions.
Unresolved commits, missing/invalid metadata, unsupported statuses/encoding,
shallow-history failures, empty diffs or other uncertainty report full scope.

Manual workflow dispatch reports full scope. A boolean `shadow_force_full`
manual input and local `--force-full` option make the intent explicit (actual
execution is already full). An invalid family map fails the reporting check,
keeping the gate red rather than claiming qualification success.

The Actions summary lists hypothetical decisions, prerequisite expansion and
per-file reasons. Paths are JSON-escaped, never echoed as Actions commands.
`qualification-shadow-evidence` contains the full JSON report and Markdown;
it is excluded from the synchronized release asset inventory. Very large path
lists are abbreviated only in the summary, not in the JSON evidence.

Local validation:

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/qualification-shadow.py --force-full
```

Tests cover whole-PR/multi-commit diffs with unrelated base advancement,
rename/delete handling, odd filenames, missing history, full fallbacks, mixed
paths, prerequisite closure, manual override, step inventory and absence of
execution-output wiring. Temporary Git histories exist only in temporary test
repositories; the working branch is never switched by the selector.

## Activation is a later decision

Before real skipping, require review of shadow accuracy, a scheduled full-suite
backstop, a full-run override, tests for each dependency edge, and fail-closed
selected-family result aggregation. Existing PR/manual full execution provides
the baseline here; this PR adds no scheduled run, no reduced repetitions and no
optional required checks. Main retains PR55's explicit qualification skip and
all existing artifact/build/smoke gates.

## PR55 main/edge validation

Main merge commit: `c24773e`. Validation run:
[CI 49216189541](https://github.com/acjohnson/foss-rdp/actions/runs/49216189541).
Linux desktop packaging passed in **2m18s** (05:00:16–05:02:34 UTC in the job API),
versus the reported pre-split 30m56s job. This is **packaging-job** duration,
not whole-release latency. The main workflow completed successfully in about
**7m57s**, including the intended qualification skip and successful release
inventory. However, **Publish edge release was unexpectedly skipped** too.
The edge tag remained at `9c52221` (PR54), not PR55's `c24773e`.

The publisher previously used only the main-push event/ref condition, leaving
GitHub's implicit `success()` handling in effect across a deliberately skipped
qualification ancestor. This PR adds an explicit status predicate:
`!cancelled() && needs.release-layout.result == 'success'` alongside the unchanged
main-push restriction. It overrides skip propagation without allowing failed,
cancelled or skipped inventory to publish. A static regression requires all
four guards. No release credentials, assets, tag commands or permissions change.

The PR event intentionally cannot exercise real publication. After merge,
observe inventory success, the publisher actually running, and edge tag/assets
pointing to the new main commit. Do not call edge publication validated until
those conditions hold. This PR does not force-publish the old run or bypass
branch protections; it records and corrects the main-path defect explicitly.
