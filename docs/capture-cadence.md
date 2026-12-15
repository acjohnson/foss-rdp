# Measuring Wayland capture cadence

For a comparison, keep display/coded geometry, target fps, bitrate and encoder
preset fixed. Play continuously moving content at a verified 60 fps for around
30 seconds. Exit the viewer cleanly and collect these lines:

- Server `PIPEWIRE_CAPTURE_JSON`: the portal capture's lifetime, including the
  initial geometry probe. `buffers_dequeued` counts successful dequeues, not
  compositor presentations. `frames_published` counts images that made it into
  the latest-frame slot. `distinct_publications_observed` counts new slot
  sequences read by the capture consumer, before encode decisions.
- Server `M4_PIPELINE_JSON`: encode counts and stage timing.
- Server `X264_SETTINGS_JSON`: effective thread settings reported by the rebuilt
  external helper on stderr. An older helper still works but emits no settings.
- Client `RUST_VIEWER_TIMING`: decode and fresh window update cadence, not scanout.

For each stage with at least two events, compute interval fps as
`(count - 1) * 1000000 / span_us` using that stage's own first-to-last span.
`*_max_interval_us` gives the largest gap between events at that stage.
`repeated_observations` includes forced refresh reads of the same publication.
`unobserved_before_latest` counts publications skipped before the latest
observed sequence, including any before the first observation. `unobserved_tail`
counts newer publications after the last observation, including teardown. The
capture and encoding summaries have slightly different boundaries.

Low dequeue cadence does not prove that the compositor produced few frames:
callback scheduling or work on the capture thread can also limit dequeues.
A difference between dequeues and publications points to buffers that did not
become usable images; a difference between publications and observations points
to latest-slot replacement or shutdown. No capture or encoder policy changes
when these summaries are emitted.

## Diagnosing low dequeue cadence

Also collect `PipeWire negotiated frame` (including `framerate`) and
`PIPEWIRE_CALLBACK_JSON`. The negotiated fraction is a format property, not a
measurement of delivered frames; zero means it was unspecified.

The callback summary uses **non-cumulative** buckets. Each entry counts values
above the previous bound and at or below the corresponding `upper_bounds_us`
entry. The extra final entry is overflow. `dequeue_intervals` has one sample
per gap between successful dequeues; each duration histogram has one sample
per successfully published frame:

- `read`: the MemFd read or mapped-memory copy into the CPU buffer, including allocation or reuse.
- `normalize`: pixel normalization and validation inside the normalization routine.
- `normalize_end_to_slot`: frame assembly, slot lock acquisition, and replacement.
- `process_entry_to_slot`: elapsed time from process callback entry through slot replacement.
  This includes dequeue and processing but excludes notification, recycling and
  buffer return after replacement. Failed or empty callbacks are not timed here.

For example, a concentration of dequeue intervals in `(25, 35]` ms suggests
roughly 30 fps delivery to the callback. Compare it with the time spent in our
own code before concluding the source is pacing the stream.

### Comparing the mapped MemFd path against `pread`

The server automatically maps a validated, shrink-sealed range read-only for
MemFd when supported, copying and normalizing into owned pixels before requeue.
When an FD cannot be safely mapped it falls back to `pread`. Start the same server
with `FOSS_RDP_PIPEWIRE_MEMFD=pread` to force the old path for a matched comparison.
Keep geometry, content, preset, bitrate, and audio settings fixed.

`memfd_mapped_frames` and `memfd_pread_frames` count successful publications by
path. `mapped_copy_normalize` times the combined pass; `read` and `normalize`
now cover only the separate-copy paths. Compare `process_entry_to_slot` across
both runs, along with dequeue cadence and client decode cadence.

While the stream is running, look for `PipeWire MemFd capture path=mapped` or
`PipeWire MemFd capture path=pread reason=...`. The server logs each path only
on its first successful publication per capture session. `forced_pread` means
the environment override was used; other reasons describe why automatic
mapping was rejected. The end-of-session counters remain the source for how
many frames used each path.

The `pread` path writes directly into reusable owned storage without first
zero-filling bytes that the kernel will overwrite. Short reads are completed
in a loop; a truncated frame is not published. Pixel normalization and
publication policy are unchanged. For portal stacks that allocate unsealable
`shm_open` buffers, see the separate [experimental portal patch](../tools/portal-shm/README.md).

### Comparing native-layout `pread` with callback normalization

For a controlled comparison on the same build, set
`FOSS_RDP_PIPEWIRE_MEMFD=pread` for both server runs. Leave
`FOSS_RDP_PIPEWIRE_NORMALIZE` unset in the first run and set it to `legacy`
for the second. Use the same continuously moving segment, geometry, encoder
and client settings. The default preserves the native order and stride for
shared streaming frames with complete rows. The downstream encoder already
converts those layouts into I420. Truncated trailing padding that is still
valid for the compact layout uses the legacy normalization path.

`native_pread_frames` is a subset of `memfd_pread_frames`. Those frames do not
produce samples in the `normalize` histogram. Compare total callback time,
new publication gaps and decoded frame cadence, not just the normalize bucket.
The mapped path and encoder policy are unchanged.
