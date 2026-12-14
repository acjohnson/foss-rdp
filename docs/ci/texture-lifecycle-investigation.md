# Focused native texture lifecycle investigation

## Evidence, not a diagnosis

PR57 run 49233185828 failed the texture timing probe after it printed its report.
The source prints that report only after color/tile checks and texture bypass/
progress checks, but before viewer disposal, active-registration assertions, and
three extra texture create/dispose cycles. Subsequent unchanged assertions passed,
including PR57's final parallel run. No root cause is established. AT-SPI/ATK
warnings alone do not identify the failure; neither does the presence of a timing
report prove successful cleanup. We must distinguish a Dart failure, native process
signal, and timeout before changing production ownership or synchronization.

The probe now flushes lifecycle boundary markers to stdout. Its wrapper already
preserves full failed stdout/stderr and process return code (negative on POSIX
signal termination). Explicit Dart failures are also flushed before disconnect.
No assertion, threshold, runtime horizon or production lifecycle code is changed.

## Reproduce without the entire qualification suite

The `Focused texture lifecycle investigation` workflow is independently runnable
with workflow_dispatch. PRs changing the probe, focused harness or focused
workflow also trigger it directly. Three
cycles each execute the existing real Flutter probes in this order:

1. Open with the existing 60-target / 15-second tiled source, verify pixels/progress,
   dispose viewer, check active registrations, and
   create/dispose three extra textures.
2. Repeat with the existing 120-target / 15-second tiled changing source.
3. Server restart/reconnect, then the same cleanup assertions.
4. Retained-session recovery, then the same cleanup assertions.

These are separate processes and include real viewer teardown and repeated texture
registration; this is not yet a repeated full session open/close loop inside one
process. The first probe freshly builds the diagnostic entrypoint; later probes
reuse that exact build. Baseline performance qualifications remain unchanged.

Locally on a Linux desktop-build environment:

```
python3 scripts/test-texture-lifecycle.py --cycles 3
```

The bounded harness stops at the **first failure**, retains every attempted
probe's raw logs in a unique output tree and writes `execution.json`. It never
retries a failure to green and rejects reuse of an existing output directory.
A successful 12-probe run is additional evidence, not proof that the intermittent
issue is resolved. A failing run's last flushed marker and return status determine
the next investigation (Dart stack, disposal ordering, or native backtrace).

The focused workflow publishes no release assets and does not alter the required
full-suite gate. Workflow/harness changes select full qualification by design. Subsequent manual focused reruns do not require rerunning full CI.

## Follow-up

- PR57 main build/inventory/edge publication was verified successful at merge
  `570a23c`, with heavy qualification intentionally skipped and eight release
  assets present. Verify the corresponding post-merge checks for PR58 separately.
- Validate actual selective skipping on a genuine narrowly scoped subsequent PR,
  rather than weakening CI/harness impact rules for this investigation.
- Establish a reproduction before a production fix; then add an appropriate
  targeted regression. Broader matched Rust/Flutter user-visible performance
  evaluation comes after this reliability investigation.

## First focused-run finding

Run 49307196599 failed before teardown in the zero-duration startup variant:
three submitted textures but only two raster acquisitions at the immediate check.
This is not reproduction of the original post-report failure. The focused harness
now uses the existing 15-second 60-target variant for open/close (and still the
120-target variant next); no progress threshold is lowered and the generic probe
is not changed to silently wait or retry. The lifecycle sequence remains 12 probes.

The accompanying full qualification run also failed setting the default PipeWire
fixture sink after module creation. Added diagnostic context (pactl stderr and
available sink names), without changing readiness policy or acceptance checks.
That separate failure needs evidence before choosing a fixture fix.

## Validated PR58 results

PR58 merged as `976788f`. Its final tested head was `e20542e`.

| Validation | Result |
|---|---|
| [Full CI 49311236449](https://github.com/acjohnson/foss-rdp/actions/runs/49311236449) | Success; all 35 original qualification steps executed exactly once and passed; platform checks and release inventory passed |
| [Focused run 49311236454, attempt 1](https://github.com/acjohnson/foss-rdp/actions/runs/49311236454/attempts/1) | Success; 12 probes; job elapsed 5m55s |
| [Same focused workflow, attempt 2](https://github.com/acjohnson/foss-rdp/actions/runs/49311236454/attempts/2) | Success; 12 probes; job elapsed 4m44s; full CI was not rerun for this repetition |
| Local Python suite | 184 tests passed, including bounded repetition, fail-on-first-error, timeout, and evidence-retention tests |

Across the two completed focused runs, **24 lifecycle probes passed**. These counts
refer to the four existing probe cases repeated three times per run, not 24
independent stress configurations or proof that every teardown interleaving was
covered. The high-refresh cases retain their sequential headless decoder reference.

During setup, the 15-second probe exposed a missing Rust reference-client build
prerequisite in the standalone workflow. That prerequisite was added before these
successful runs; the existing probe checks were not removed or bypassed.

Neither the original post-report texture failure nor the separate PipeWire fixture
failure was reproduced in the final full CI run. **Both remain unexplained; no
production lifecycle fix or audio readiness fix is claimed.** The new tooling is
for collecting better evidence if either recurs. Do not treat a timing report as
successful cleanup without the process exit status and final lifecycle checks.

## Documentation-only selection validation

Updating this Markdown record is a narrowly scoped qualification-selection case:
it changes no probe, fixture, threshold, executable example, workflow, or dependency
map. The expected result is zero of the 35 qualification steps selected, with SDK/
build setup skipped, explicit per-runner skip ledgers accepted, and the ordinary
build checks and release inventory still required. This expectation is not itself
execution evidence; verify the actual PR job outcomes before declaring the
no-work path validated. CI/harness changes must continue to require full coverage.
