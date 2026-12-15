# Linux system-output audio (M4, PR #19)

## Scope and prerequisites

The initial path is Linux server → Linux **Rust or Flutter** viewer, using PulseAudio or
PipeWire's PulseAudio-compatible server through native `libpulse.so.0`.
No `paplay`, `parec`, or `pulseaudio-utils` package is required on either machine.
The runtime library (`libpulse0` on Debian/Ubuntu) and a running user
Pulse-compatible service are required. It is dynamically loaded, so missing
native audio support fails audio only, not client/server startup. Native
PipeWire without Pulse compatibility and non-Linux playback are not implemented.
Non-Linux clients remain video-only. No compile-time Pulse development package
is required.

Audio is **enabled by default** on supported Linux servers and Flutter clients.
The server uses Pulse's `@DEFAULT_MONITOR@`: the monitor of the default output
sink, **not** the default recording source or microphone. Capture starts when an
audio-capable client requests playback; the Linux Flutter client does this
automatically after video negotiation. There is no additional confirmation dialog.

Use **Mute remote audio** in the viewer to stop remote capture/playback, or click
again to resume. The control appears only when both peers support this audio
format. The Rust viewer uses Ctrl+Alt+M for mute/resume. Errors are audio-only: video continues, the toggle shows an error, and
retry is available through the control. Mute is per session; new connections
default to audio enabled.

Server overrides:

```sh
foss-rdp-server --no-audio                         # video/input only
foss-rdp-server --audio-monitor YOUR_OUTPUT.monitor # specific output monitor
```

The server's audio setting applies to all connections to that instance. System
output may contain private notifications or conversations. Explicit monitor
names must end in `.monitor`; there is no microphone/default-source fallback.
Unavailable devices or a missing runtime library report an audio error rather than
selecting a recording source. Default monitor selection happens when capture
starts; an already running stream does not automatically switch output devices.
Use ordinary desktop audio settings to choose the client's output device;
Native playback follows the default Pulse output (or `PULSE_SINK`). Avoid routing that
output back into the server's selected monitor on the same machine.

**There is still no network authentication/encryption.** Use only on trusted
networks or over an independently secured tunnel. Capture/input permission is
not audio permission. No microphone recording or automatic device fallback is
implemented. Physical speaker/headphone validation remains separate from CI.

## Troubleshooting native audio

Older releases used `paplay`/`parec`; their `No such file or directory` tooltip
usually meant a missing helper. Current builds do not spawn either native backend.
Update **both** server and client (including the Flutter native bridge).

On a PipeWire desktop, keep the existing audio stack and ensure `pipewire-pulse`
is running in the user's session. Do not replace it with a PulseAudio daemon.
Run the viewer as your desktop user, not with `sudo`. `PULSE_SERVER` and
`PULSE_SINK` overrides are supported. If the runtime library is missing, install
`libpulse0` on Debian/Ubuntu. Errors distinguish missing library, connection
failure, and bounded connection timeout. After fixing the service, click the
audio control to retry or reconnect.

The application mainloop is nonblocking and bounded per tick. Connection setup
has a five-second deadline; shutdown disconnects native streams immediately
without waiting for a helper, worker thread, or buffered drain. Queue admission
still does not measure physical speaker presentation.

## Negotiation, format and bounds

Protocol v1 Hello optionally includes `audio` with the exact capability
`pcm_s16le_48000_stereo_20ms_v1`. Missing capability means audio unavailable.
Older clients ignore the optional field and never receive new audio messages
unless they send `StartAudio` with this exact format. Supported Linux Rust and Flutter
clients request it automatically. New clients
never send audio controls to peers lacking the capability. Stop is explicit.
The C ABI adds `frdp_session_set_audio`; existing frame/stream-info layouts are
unchanged. Ship the Flutter client with its matching native bridge.

Packets are 48 kHz, stereo, signed 16-bit little-endian PCM, exactly 960 sample
frames / 3840 bytes / 20 ms. The PCM field deserializer enforces exact length and bounds its own output
allocation. The internally tagged JSON envelope may still buffer intermediate
values up to the existing **16 MiB** framed-message limit before field decoding;
this is not a 3840-byte total deserialization-memory limit. Uncompressed PCM costs
192 kB/s before the current JSON byte-array overhead (potentially roughly
0.8 MB/s before framing), per enabled viewer. Compressed audio is future work.

Server capture uses a nonblocking native stream and bounded drain work (at most
32 packets/tick). Complete packets are admitted in order, including bursts from native backend
buffering; a full shared eight-message transport queue drops audio, **not H.264
video deltas**. Discarding all but one packet per normal backend burst would create
unnecessary audible gaps and is deliberately avoided.
Client playback has at most five packets (100 ms) queued in application memory.
Unstarted packets older than 100 ms are discarded; overflow removes the oldest
unstarted packet. A partially written packet is retained to preserve channel /
sample alignment. Nonblocking writes cannot hold the receive loop waiting for
an audio device. The Pulse backend and hardware have their own buffers:
100 ms is **not a global audio latency bound**. Native playback requests a
40 ms target and 100 ms maximum server buffer, not guaranteed hardware latency. Closing playback discards the native backend
and its pending application queue rather than draining old sound indefinitely.

Sequence numbers detect backwards/repeated packets and count gaps. Timestamps
are server-local **packet collection times**, not hardware capture timestamps;
they are never subtracted from a client clock. Audio and video share TCP, so
video traffic can head-of-line block sound. Clock-drift correction, a common A/V
playout clock and a synchronization guarantee are **not implemented**. This is
best-effort live audio, not the final synchronized M4 audio feature. Gaps under
load are preferable to unbounded stale-audio accumulation, but may be audible.

## Automated acceptance and remaining work

`python3 scripts/test-linux-audio.py` requires built release server/FFI, Xvfb,
PulseAudio and its utilities **for independent fixtures only**. Application PATH
contains forbidden helper stubs, and the test fails if the production server or
shared Rust/Flutter engine invokes them. It starts a **private** Pulse daemon with two
virtual sinks. Distinct 440/660 Hz left/right tones go to the source sink; the
production Rust server captures only its monitor, transmits PCM over the real
transport, and the production native FFI receives/plays into a separate sink.
Recorded output must contain the correct tones in both channels. Video frames
are polled and checked concurrently. The probe covers default-on operation, mute,
reconnect and audio-daemon loss while video continues. It saves only generated
synthetic data to `linux-audio-evidence`, excluded from release assets.

Unit tests cover bounded packet deserialization, old Hello defaults, monitor
validation, bounded/stale playout queues, partial-write alignment and the tone
verifier's rejection of silence/wrong-channel content. All-platform builds gate
Linux-only code. The existing loaded-video probe remains enabled in CI.

Still required for full M4 synchronized-audio acceptance: measured A/V skew with
generated audiovisual stimuli, an explicit jitter/clock-drift synchronization
policy, targeted slow-device/network/CPU-contention checks and physical Linux
device testing. The standalone stability workflow runs two-minute clean and
impaired soaks; longer audio/reconnect soaks are not an additional gate.
Virtual-sink tone proof is deliberately not called physical speaker, synchronized
A/V, or cross-platform certification.

## M4 receiver timeline diagnostics (next slice)

The shared client timing JSON adds `media_timing`, available to both Rust and
Flutter through their existing diagnostics. It records video observations after
successful decode and audio observations only when PCM is admitted to the
playback queue. Neither endpoint is a physical presentation/playout timestamp.

Per stream it summarizes the signed difference between successive client
observation intervals and successive server timestamp intervals, plus relative
change from a segment's first observation. These compare **clock deltas**, not
absolute timestamps on unsynchronized hosts. Network/transport buffering,
decode/queue-admission work and clock-rate differences can all affect them; they
cannot be uniquely interpreted as network latency or hardware clock drift.
Equal server timestamps are allowed and counted (collection can be bursty).
Backwards stamps/observation clocks re-anchor the segment rather than underflow.

`latest_server_stamp_gap_video_minus_audio_us` compares only the latest two
server-local stamps. It is null unless both observations are at most two seconds
old, and is invalidated on disconnect, mute/stop/error, and audio restart. A
negative value means the latest audio collection stamp is newer than the latest
video capture stamp. Static-video refresh cadence alone can make this gap large:
it is **not measured lip-sync error**, hardware playout skew or an A/V guarantee.

Storage is constant-space; exported signed values saturate at i64 bounds.
Connection generations reset both histories. Audio restart resets its own
history/epoch without discarding video diagnostics. Mute/stop/error also clear
audio observation history; `audio_epoch` advances on each AudioStarted reply.
These counters are not the lifetime `audio.received_packets` count.
No PCM, image contents,
addresses, absolute clock origins, or resume secrets are exported by these new
fields. This slice does not alter wire timestamps, scheduling, buffers, or
physical-device coverage. Common-clock playout and drift correction remain next
implementation work, not a completed milestone.

## Native playback clock (M4 common-clock prerequisite)

The shared Rust/Flutter `audio.playback_clock` diagnostic is null while inactive.
When active it contains:

- `stream_time_us`: native server-estimated stream time, monotonically clamped
  by Pulse and interpolated between asynchronous timing updates; null until available.
- `backend_latency_us`: signed native latency estimate; a negative value is
  preserved, not converted to a huge unsigned delay. Null if unavailable.
- `submitted_frames`: cumulative stereo sample frames copied to the native stream,
  **not** frames confirmed audible. Drops/underruns prevent direct mapping to server packets.
- `application_queue_frames`: exact remaining application queue sample frames.
- `estimated_queue_delay_us`: native latency plus queued frames at 48 kHz;
  null when native latency is unavailable, signed and saturating.

Timing updates share the existing nonblocking native mainloop; querying does not
perform a synchronous server roundtrip. All values are local to one playback
stream and clear on mute/stop/error/reconnect. This clock is explicitly labeled
`native_server_estimate_not_physical_presentation`. It is not lip-sync error,
physical speaker position or a clock directly comparable to server video PTS.
This step does not yet change scheduling, resample audio or correct A/V skew.

## Source sample timestamp mapping

New servers optionally include `sample_time_us` with each PCM packet: the
estimated server-clock time of its first sample, computed from native recording
latency (including the native read queue), with owner-local partial-peek offset
accounted for. It is **not a hardware timestamp**. Negative/out-of-range startup
results are omitted; packets without native timing remain playable. `pts_us`
keeps its old collection-time meaning, and no optional-field negotiation or new
PCM format is required: old readers ignore the field, new readers accept its
absence. Source estimates may jitter or be corrected; hidden backend data loss
cannot be certified from this estimate.

The receiver's `audio.playback_clock.estimated_server_sample_time_us` maps its
native clock through an actually written, timestamped sample span back into that
server clock domain. A maximum of 128 metadata-only spans is retained, independent
of session length. Partial writes advance the packet's sample-time offset.
Overflow/stale packet removal never manufactures a contiguous source timeline.
The mapping is absent outside a covered span, when timing is missing, or at
zero/negative native latency; it does not extrapolate across underruns. Timing
corrections can overlap span estimates; the newest covering estimate wins.

PR27 supplied a common-domain **estimate** for video scheduling. The following
section describes the now-enabled bounded video-release policy; audio resampling
and long-term rate correction are still not implemented.
Native estimates, collection timestamps and physical screen/speaker timestamps
remain distinct. Both peers must be updated to obtain source mapping; audio still
works without it. Playback restart/mute/error/reconnect clears the mapping.

## Bounded video release policy

Both interactive Rust and Flutter clients use the same default-on native policy
when an advancing estimated audio source clock is available. Decoded video more
than 20 ms ahead of audio waits in one latest-wins pending slot until within the
20 ms window. An entire hold batch has a 100 ms policy deadline; replacing its
frame does not extend the deadline. Deadline checks occur on receive-loop work
or the existing 5 ms audio tick, not a blocking sleep. A busy decoder/OS/UI can
still delay actual release/presentation beyond that policy budget.

If a batch reaches its deadline after replacing an earlier decoded frame, the
client stops holding subsequent early frames. Otherwise a continuously
advancing but consistently behind audio estimate can turn the one-slot queue
into roughly ten releases per second. In this cadence fallback, video is
released immediately while audio continues playing. It resumes holding only
when the qualified clock and video return to the 20 ms window, or on audio
restart. The fallback does not claim to correct persistent A/V skew.
`cadence_bypass_active` and `cadence_bypass_releases` make this visible.

All compressed frames are decoded in order. Only superseded *decoded images*
are discarded. Late video is released immediately rather than dropping a lone
update and freezing a static/low-FPS screen. The policy does not slow audio,
resample PCM or implement a long-term drift/rate servo.

Without metadata or a qualified clock, playback retains immediate video release.
A clock stalled beyond 50 ms, backward/discontinuous clocks, an absolute estimated
skew beyond 250 ms, mute, stop or audio failure also bypass holding. Native audio
restart requalifies the clock; reconnect destroys the old pending image and clock.
These fallbacks prioritize remote-desktop responsiveness over speculative sync.

The shared JSON `video_playout` object exports policy thresholds, offered/held/
superseded images, aligned/late/fallback/deadline releases, pending-frame count
(always zero or one), maximum observed hold and last release-time video-minus-
audio estimate. Counters are connection-local. The measurement endpoint is native
mailbox release, **not Flutter raster, display scanout or speaker presentation**.
Physical lip-sync and long-term rate correction remain unverified/open.
