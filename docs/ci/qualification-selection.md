# Active qualification selection: evaluation and safeguards

This supersedes the **reporting-only** phase of PR56. The user approved active
file-based skipping after evaluating the shadow design. The full 35-step suite
is preserved: only step IDs/selection conditions are added. SHA256 tests restore
those two metadata lines and still verify every original command, threshold,
timeout and step order against PR55's unchanged snapshot. No benchmark rows,
fixtures, horizons, controls, repetitions or assertions are deduplicated.

## Evaluation performed

Reviewed all six families' commands and their file/output prerequisites:

- The Rust viewer family builds the native GL client and server needed by live
  controls. Decode/window additionally builds the prerecorded-feed example;
  frame-aware depends on both via dependency closure.
- All twelve encoder audit/live/upload steps remain a single unit. Codec changes
  select that whole unit and downstream decode/window/frame-aware/Flutter checks.
  Viewer-pacing or Flutter UI changes do not change native encoder implementation,
  so those long encoder matrices need not repeat. General client `main.rs` changes
  are now widened to **full scope**, because this file includes connection/audio/
  stream configuration, not just pacing. This deliberately tightens the shadow
  rule before activation.
- The Flutter family retains its twelve-step sequence: diagnostic build and
  load baseline precede conversion/encoder comparisons, high-refresh, texture,
  reconnect/retention, scrolling and their uploads. It selects Rust viewer first
  for required native executables. Nothing splits consumers from setup/output
  producers. The production FFI artifact and generated shell remain common setup.
- The audio family installs its private daemon tools and owns its audio artifacts.
  Non-audio reconnect controls explicitly use `--no-audio`; no other family reads
  the audio acceptance outputs. Core audio changes still select audio plus the
  full Flutter integration family and its Rust prerequisite.
- Searched repository references to allowlisted Markdown. README is packaged and
  checked for presence; the qualification suite does not execute its examples.
  Documentation JSON/HTML/fixtures remain **full scope**, not prose. Shared code,
  FFI, transport/protocol, platform code, manifests/lockfiles/vendor, harness/CI
  changes and unknown paths still require **all families**.

The existing PR56 real shadow run involved workflow/selector changes and therefore
selected everything; it did **not** provide empirical proof of every partial
combination. This activation adds reviewed dependency analysis, deterministic
scenario tests and real GitHub control-flow contracts instead of pretending that
one full shadow report validated all skip cases.

## Evaluated decisions

The machine-readable [evaluation snapshot](qualification-evaluation.json) and
unit tests lock these decisions, including full fallback/mixed-path cases:

| Changed files | Real steps selected | Steps intentionally skipped | Largest omitted work |
|---|---:|---:|---|
| Allowlisted prose only | 0 | 35 | all qualification; heavyweight setup also skipped |
| Flutter `lib/` / Linux shell | 14 | 21 | encoder matrices, decode/window, frame-aware, audio |
| Core audio implementation | 18 | 17 | encoder matrices, decode/window, frame-aware |
| Dedicated Rust pacing/keyboard/input-map | 19 | 16 | encoder matrices and audio |
| Core video codec | 31 | 4 | audio only (deliberately broad downstream scope) |
| Client `main.rs` / shared sessions / protocol / lockfile / CI / unknown | 35 | 0 | nothing |

These counts cover the **35 extracted steps**, not all repository CI jobs.
Packaging, ordinary Rust tests, Flutter analysis/tests and other platform checks
remain unchanged. Qualification still waits for desktop artifacts; skipping all
35 is not a claim that the entire PR pipeline finishes instantly. Timing savings
must be measured on subsequent relevant PRs, not inferred as a certified duration.

## Execution and fail-closed gate

`qualification-shadow.py --activate` (legacy filename) resolves the whole-PR
merge-base diff and emits **fixed family-name boolean outputs only**. The existing
manual `shadow_force_full` input is retained for compatibility. Manual runs are
always full; the input also documents explicit full-run intent. Unknown/empty/
unavailable diff, malformed metadata, unsupported statuses or encoding and mixed
unclassified paths resolve to full. Invalid family maps fail the gate.

Every preserved test has a stable `q_00`…`q_34` ID and a family condition. Selected
uploads retain `always()` to collect failure evidence. Ordinary selected test
steps retain fail-fast `success()` semantics; their unexpected subsequent skips
cannot turn the qualification green. When no family is selected, SDK/native-build
setup and artifact restoration also skip. Checkout/planning/reporting remain.

An **always-run result gate** reads the plan and actual GitHub step outcomes:

- selected step: both outcome and conclusion **must be success**;
- unselected step: both **must be skipped**;
- missing results/plan, malformed booleans, unknown family IDs, changed step map,
  missing prerequisites, failure, cancellation, or continue-on-error masking:
  **fail qualification**.

The report artifact retains the initial reasons and final verified execution
ledger (`execution.json`). Its historical name is `qualification-shadow-evidence`,
still excluded from release inventory. The existing required inventory job needs
successful qualification on PR/manual/schedule and rejects unexpected job skips.
Main retains PR55/56's deliberate qualification skip and strict publisher guard.

## Real skip-semantics contracts

A lightweight `qualification-contract` matrix checks **docs / partial-viewer /
full** cases with GitHub's actual conditional-step outcomes and the same 35 IDs,
conditions and result gate. Sentinels are cheap `echo` operations, **not duplicate
benchmarks or substitutes for acceptance tests**. They demonstrate that GitHub
supplies the expected skipped outcomes and that an all-skipped selection can pass
only with a valid explicit plan. The release inventory requires this contract job
as well. Unit tests additionally reject every individual selected failure/skip/
cancellation, missing result and masked failure across the full 35-step ledger.

This PR changes CI/selector files, so the actual qualification planner must select
**all 35 real tests** here. Future docs-only PRs will actually skip them, while the
control-flow contracts already exercise the no-work path in this PR.

## Full-suite backstop and rollback

A weekly Monday **07:23 UTC** schedule runs all 35 steps, plus the existing CI
build graph. Scheduled runs cannot publish edge; inventory's event guard explicitly
supports schedule, with full qualification required. GitHub may delay schedules;
manual dispatch is the immediate full-run escape hatch. The separate keyboard
workflow keeps its existing triggers; this schedule is a full backstop for this
qualification suite, not a new claim about that independent workflow.

To roll back selective execution, run the planner with `--force-full` or remove
`--activate` only together with restoring unconditional step gates. Do not merely
remove outputs: missing decisions intentionally fail closed. No existing full-run
capability or measurement implementation has been removed.
