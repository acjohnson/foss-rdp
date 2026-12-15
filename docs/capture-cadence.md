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
