# Linux audio implementation boundary

Status: **planned; not implemented or advertised yet**. Load measurement is
tracked in PR #18; audio is the next implementation slice. Video and remote
input currently do not capture or play audio.

## Initial Linux scope

- Optional system-output audio, not microphone capture. Support PulseAudio and
  PipeWire's PulseAudio-compatible server first. Native PipeWire/portal-only
  environments must be reported separately rather than silently selecting a
  microphone or claiming support.
- Explicit server-local opt-in and an explicitly selected output monitor;
  separately enabled client playback. Existing video/input permissions are not
  blanket audio consent. Disabling audio, stopping the stream or disconnecting
  must terminate capture and playback and release worker/device resources.
- Negotiate availability and an agreed format before transmitting audio. Older
  peers must remain video-only without receiving unknown audio messages. Avoid
  silently changing existing required wire fields or the C frame ABI.
- Start with a fixed, validated sample format, bounded packet duration/size,
  timestamps/sequence numbers and bounded capture/playout queues. Document
  bandwidth (including the current JSON byte-array overhead), queue limits,
  overflow behavior and stale-audio policy. PCM dropping is different from
  dropping dependent H.264 deltas.
- Audio failures should be visible and disable audio without freezing video or
  pretending playback succeeded. A shared TCP stream can head-of-line block;
  do not describe it as independent low-latency delivery.
- Establish an audio/video timing policy with explicit jitter/skew limits before
  claiming synchronization. Rust/Dart/server clocks are not interchangeable.

## Required validation before calling audio working

1. Protocol negotiation/default-off/older-peer tests; reject malformed or
   oversized packets and unsupported formats before allocation/playback.
2. Generated tone into a private virtual output sink, monitor capture through
   the production transport, playback into a different virtual sink, and
   recorded output verification (frequency, duration, channel/sample format).
   Starting a subprocess or seeing a nonempty PCM buffer alone is not proof
   that the remote playback path works.
3. Mute/unmute, repeated start/stop and reconnect; errors when a server/device
   disappears; bounded backlog under slow playback and CPU/network contention.
4. Verify video continues and queues/resources remain bounded, and quantify A/V
   skew using generated audiovisual stimuli. Report any remaining sync limit.
5. Preserve all-platform builds with Linux-only platform dependencies gated.
   Synthetic virtual-sink proof is not physical speaker/headphone validation.

No microphone recording, automatic device fallback, automatic audio telemetry,
or cross-platform playback support is implied by this first Linux scope.
