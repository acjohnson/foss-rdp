# Linux system-output audio (M4, PR #19)

## Scope and prerequisites

The initial path is Linux server → Linux **Rust or Flutter** viewer, using PulseAudio or
PipeWire's PulseAudio-compatible server through `parec` / `paplay`. Install
`pulseaudio-utils` on both machines (and a running user Pulse-compatible audio
server). Native PipeWire without Pulse compatibility, portal-only audio,
non-Linux playback is not implemented. Non-Linux clients remain video-only. No new compile-time Pulse library dependency is required.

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
Unavailable devices or missing utilities report an audio error rather than
selecting a recording source. Default monitor selection happens when capture
starts; an already running stream does not automatically switch output devices.
Use ordinary desktop audio settings to choose the client's output device;
`paplay` follows the default Pulse output (or `PULSE_SINK`). Avoid routing that
output back into the server's selected monitor on the same machine.

**There is still no network authentication/encryption.** Use only on trusted
networks or over an independently secured tunnel. Capture/input permission is
not audio permission. No microphone recording or automatic device fallback is
implemented. Physical speaker/headphone validation remains separate from CI.

## Troubleshooting missing playback helpers

The downloaded Linux bundles do not include the PulseAudio command-line tools.
A speaker tooltip saying `No such file or directory (os error 2)` on older
builds can mean the client could not launch `paplay` (or the server could not
launch `parec`), not that an audio recording is missing. New builds name the
missing helper and its package explicitly.

On Debian/Ubuntu, including PipeWire desktops:

```sh
sudo apt install pulseaudio-utils
command -v paplay parec
pactl info
```

Install the utilities on both machines; do not replace a working PipeWire setup
with the PulseAudio daemon. PipeWire needs its Pulse-compatible service
(`pipewire-pulse`). Run the viewer as your desktop user, not with `sudo`.
After installing, click the audio control to retry (or reconnect). If both tools
are already available, check that the launched application's PATH includes them
and that `pactl info` connects to the user's audio server. A helper that starts
but cannot connect normally produces a different utility-exit error.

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

Server capture uses a nonblocking utility pipe and bounded drain work (at most
32 packets/tick). Complete packets are admitted in order, including bursts from utility pipe
buffering; a full shared eight-message transport queue drops audio, **not H.264
video deltas**. Discarding all but one packet per normal pipe burst would create
unnecessary audible gaps and is deliberately avoided.
Client playback has at most five packets (100 ms) queued in application memory.
Unstarted packets older than 100 ms are discarded; overflow removes the oldest
unstarted packet. A partially written packet is retained to preserve channel /
sample alignment. Nonblocking writes cannot hold the receive loop waiting for
an audio device. Utility/OS pipes and the Pulse backend have their own buffers:
100 ms is **not a global audio latency bound**. Utility requested latency is
40 ms, not a guaranteed hardware latency. Closing playback discards the utility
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
PulseAudio and its utilities. It starts a **private** Pulse daemon with two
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
device testing. Existing ten-minute-per-profile stability runs are the accepted
soak-duration budget; longer audio/reconnect soaks are not an additional gate.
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
