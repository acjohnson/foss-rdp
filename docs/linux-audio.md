# Linux system-output audio (M4, PR #19)

## Scope and prerequisites

The initial path is Linux server → Linux **Flutter** viewer, using PulseAudio or
PipeWire's PulseAudio-compatible server through `parec` / `paplay`. Install
`pulseaudio-utils` on both machines (and a running user Pulse-compatible audio
server). Native PipeWire without Pulse compatibility, portal-only audio,
non-Linux playback and the Rust CLI viewer are not implemented. They remain
video-only. No new compile-time Pulse library dependency is required.

Audio is **off by default at both ends**. On the server, inspect
`pactl list short sources` and explicitly select an output-monitor source:

```sh
foss-rdp-server --audio-monitor alsa_output.YOUR_OUTPUT.monitor
```

This is server-local consent to share that output monitor with clients that
request it; it applies to **all connections to that server instance**. It is not
a per-connection permission dialog. Do not use this option unless system audio
(including private notifications/conversations) may be shared. Only explicit
`.monitor` names are accepted; there is no default-source/microphone fallback.
A misconfigured source fails audio rather than selecting another source.

In the Linux Flutter viewer, click **Play remote audio**, read the consent dialog
and confirm playback. The toggle is shown only when the server advertises the
supported optional format and the native viewer is Linux. Click **Mute remote
audio** to stop capture/playback. Audio-only failures appear in the toggle's
error tooltip and the **Client timing** JSON audio section; video continues.
Retry requires explicit playback opt-in. Disconnect/stream stop also releases
audio processes. Use ordinary desktop audio settings to choose the client's
output device; `paplay` follows the default Pulse output (or `PULSE_SINK`). Avoid
routing that output back into the server's chosen monitor on the same machine.

**There is still no network authentication/encryption.** Use only on trusted
networks or over an independently secured tunnel. Capture/input permission is
not audio permission. No microphone recording or automatic device fallback is
implemented. Physical speaker/headphone validation remains separate from CI.

## Negotiation, format and bounds

Protocol v1 Hello optionally includes `audio` with the exact capability
`pcm_s16le_48000_stereo_20ms_v1`. Missing capability means audio unavailable.
Older clients ignore the optional field and never receive new audio messages
unless they explicitly send `StartAudio` with this exact format. New clients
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
32 packets/tick). On backlog it keeps the newest complete PCM packet; a full
shared eight-message transport queue drops audio, **not H.264 video deltas**.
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
are polled and checked concurrently. The probe covers default-off, mute,
reconnect and audio-daemon loss while video continues. It saves only generated
synthetic data to `linux-audio-evidence`, excluded from release assets.

Unit tests cover bounded packet deserialization, old Hello defaults, monitor
validation, bounded/stale playout queues, partial-write alignment and the tone
verifier's rejection of silence/wrong-channel content. All-platform builds gate
Linux-only code. The existing loaded-video probe remains enabled in CI.

Still required for full M4 synchronized-audio acceptance: measured A/V skew with
generated audiovisual stimuli, an explicit jitter/clock-drift synchronization
policy, long-running slow-device/network/CPU-contention soak and physical Linux
device testing. Virtual-sink tone proof is deliberately not called physical
speaker, synchronized A/V, or cross-platform certification.
