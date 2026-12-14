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
with workflow_dispatch after landing. This PR also triggers it directly. Three
cycles each execute the existing real Flutter probes in this order:

1. Open, verify pixels/progress, dispose viewer, check active registrations, and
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
full-suite gate. Workflow/harness changes still select full qualification on this
PR by design. Subsequent manual focused reruns do not require rerunning full CI.

## Follow-up

- Verify main build/inventory/edge publication after PR57.
- Validate actual selective skipping on a genuine narrowly scoped subsequent PR,
  rather than weakening CI/harness impact rules for this investigation.
- Establish a reproduction before a production fix; then add an appropriate
  targeted regression. Broader matched Rust/Flutter user-visible performance
  evaluation comes after this reliability investigation.
