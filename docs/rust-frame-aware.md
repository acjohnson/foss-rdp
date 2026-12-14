# Opt-in frame-aware Rust experiment

Follow-up to PR53's independent decode-to-window measurements. **No default or
Flutter change. No performance improvement claimed until matched CI evidence.**

`FOSS_RDP_RUST_PACING` now accepts two additional experimental modes:

* `target-cached`: existing minifb target/cap pacing, but pack software RGBA into
  the retained minifb buffer only when a new frame is consumed. This isolates
  duplicate packing from the scheduling experiment. GL controls stay unchanged.
* `frame-aware`: cached packing plus an absolute consumption-slot clock at the
  negotiated FPS, limited by `--max-fps`. Disable the minifb limiter to avoid
  sleeping **after** the mailbox poll. Poll the latest decoded mailbox only when
  eligible; do not skip encoded inputs or change decoder/mailbox policy. Empty
  polls do not advance the clock. A late cycle never triggers catch-up bursts.

Frame-aware idle cycles pump native events via `window.update()` without
software packing or GL present; GL resizes present the retained texture. Sleep
up to 2ms between event pumps (1ms when due but no frame available), not a busy
spin or a full frame interval blocking input. Generation/phase changes reset the
clock using current negotiated/capped FPS. Close, explicit quit chord, audio and
reconnect handling use the existing event loop. Actual native backend/driver work
can block; the 2ms bound is the explicit sleep budget, not a hard latency SLA.

Reproduce on the same Linux/Xvfb/Mesa environment as PR53:

```sh
cargo build --release -p foss-rdp-client --features native-gl --bin foss-rdp-client
cargo build --release -p foss-rdp-server --bin foss-rdp-server --example decode_feed
python3 -u scripts/test-rust-frame-aware.py
```

The production-window harness repeats all three renderers, 120/240/unpaced
prerecorded-feed rates, target/cache-only/frame-aware controls and reversed
round order: 54 cases × 480 ordered decoded inputs. In addition to the PR53
pixel/final-identity/queue-conservation/cleanup checks, cached software modes
must pack each consumed fresh frame exactly once and never repack stale pixels.
Then run independent frozen-profile live controls for all renderers/modes.
Full data is `rust-frame-aware-evidence`, excluded from release assets; compact
per-renderer annotations preserve CI diagnostic capacity. The existing PR53
experiment and all keyboard/reconnect/renderer gates remain enabled.

Evaluate consumption and supersession **with CPU cost**, not nominal feed rate
or decoded Hz alone. Finite first/last consumption cadence is not scanout or a
sustained live-120 claim. Mesa software GL does not establish hardware GPU gains.
Do not promote the opt-in merely because direct decode or prerecorded replay is
faster. A positive Rust live result precedes consideration of Flutter changes.

Additional functional controls run accelerated feeds with **30 and 60 FPS client
caps**, require observed consumption within 3% of each cap (finite interval and
scheduler tolerance), verify final identity and idle GL resize without new input,
and record idle local-quit time. Separate production reconnect/retention tests
run frame-aware on software, GL-RGBA and GL-YUV. These supplement—not replace—the
unchanged default keyboard and renderer acceptance gates.
