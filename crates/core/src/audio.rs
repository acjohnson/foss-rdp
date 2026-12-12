//! Nonblocking native libpulse backend, including PipeWire-Pulse. No helper processes.
use foss_rdp_protocol::audio::AUDIO_PACKET_BYTES;
use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};
mod native;
mod rate;
mod timeline;
pub use rate::RateStatus;

pub fn valid_monitor(name: &str) -> bool {
    name == "@DEFAULT_MONITOR@"
        || (name.ends_with(".monitor")
            && name.len() <= 256
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}
pub struct CapturedAudio {
    pub data: Vec<u8>,
    pub sample_time_us: Option<u64>,
}
pub struct PulseCapture {
    device: native::Stream,
    partial: Vec<u8>,
    sample_time_us: Option<u64>,
}
impl PulseCapture {
    pub fn open(monitor: &str) -> io::Result<Self> {
        if !valid_monitor(monitor) {
            return Err(io::Error::other(
                "an explicit output .monitor source is required",
            ));
        }
        Ok(Self {
            device: native::Stream::open(Some(monitor))?,
            partial: Vec::with_capacity(AUDIO_PACKET_BYTES),
            sample_time_us: None,
        })
    }
    pub fn read_packet(&mut self) -> io::Result<Option<CapturedAudio>> {
        self.device.poll()?;
        let was_empty = self.partial.is_empty();
        let sample_time = if was_empty {
            self.device.capture_sample_time()
        } else {
            None
        };
        self.device.read(&mut self.partial)?;
        if was_empty && !self.partial.is_empty() {
            self.sample_time_us = sample_time;
        }
        if self.partial.len() == AUDIO_PACKET_BYTES {
            Ok(Some(CapturedAudio {
                data: std::mem::replace(&mut self.partial, Vec::with_capacity(AUDIO_PACKET_BYTES)),
                sample_time_us: self.sample_time_us.take(),
            }))
        } else {
            Ok(None)
        }
    }
}
/// Native-server estimates plus exact application sample counts. Values are
/// local to one playback stream; they cannot be compared across reconnects.
#[derive(Clone, Copy, Debug)]
pub struct PlaybackTiming {
    pub stream_time_us: Option<u64>,
    pub backend_latency_us: Option<i64>,
    pub application_queue_frames: u64,
    pub submitted_frames: u64,
    pub estimated_server_sample_time_us: Option<u64>,
    pub rate: RateStatus,
}
impl PlaybackTiming {
    pub fn estimated_queue_delay_us(&self) -> Option<i64> {
        self.backend_latency_us.map(|backend| {
            let application = self.application_queue_frames as i128 * 1_000_000 / 48_000;
            (backend as i128 + application).clamp(i64::MIN as i128, i64::MAX as i128) as i64
        })
    }
}
struct Pending {
    data: Vec<u8>,
    offset: usize,
    at: Instant,
    sample_time_us: Option<u64>,
}
pub struct PulsePlayback {
    device: Option<native::Stream>,
    queue: VecDeque<Pending>,
    pub dropped: u64,
    submitted_bytes: u64,
    timeline: timeline::Timeline,
    rate: rate::Control,
}
impl PulsePlayback {
    pub fn open() -> io::Result<Self> {
        Ok(Self {
            device: Some(native::Stream::open(None)?),
            queue: VecDeque::new(),
            dropped: 0,
            submitted_bytes: 0,
            timeline: timeline::Timeline::default(),
            rate: rate::Control::default(),
        })
    }
    pub fn enqueue(&mut self, data: Vec<u8>) -> io::Result<()> {
        self.enqueue_timed(data, None)
    }
    pub fn enqueue_timed(&mut self, data: Vec<u8>, sample_time_us: Option<u64>) -> io::Result<()> {
        self.enqueue_observed(data, sample_time_us, |playback| {
            let timing = playback.timing();
            if timing.stream_time_us.is_some() && timing.backend_latency_us.is_some_and(|v| v > 0) {
                timing.estimated_queue_delay_us()
            } else {
                None
            }
        })
    }
    fn enqueue_observed(
        &mut self,
        data: Vec<u8>,
        sample_time_us: Option<u64>,
        observe: impl FnOnce(&mut Self) -> Option<i64>,
    ) -> io::Result<()> {
        if data.len() != AUDIO_PACKET_BYTES {
            return Err(io::Error::other("invalid PCM length"));
        }
        // Keep a partially written packet to preserve sample/channel alignment.
        if self.queue.len() >= 5 {
            let index = usize::from(self.queue.front().is_some_and(|p| p.offset != 0));
            self.queue.remove(index);
            self.dropped += 1;
            self.rate.queue_drop();
        }
        // Source PTS is an estimate used only by the A/V timeline. Its jitter,
        // absence or metadata discontinuities cannot identify PCM loss and must
        // not repeatedly erase an occupancy-only controller's qualification.
        let occupancy = observe(self);
        let data = self.rate.process(data, occupancy);
        self.queue.push_back(Pending {
            data,
            offset: 0,
            at: Instant::now(),
            sample_time_us,
        });
        Ok(())
    }
    /// Actual protocol packet loss, unlike source timestamp estimation jitter.
    pub fn sequence_gap(&mut self) {
        self.rate.sequence_gap();
    }
    pub fn timing(&mut self) -> PlaybackTiming {
        let (stream_time_us, backend_latency_us) = self
            .device
            .as_mut()
            .map_or((None, None), native::Stream::timing);
        let queued_bytes: usize = self
            .queue
            .iter()
            .map(|packet| packet.data.len() - packet.offset)
            .sum();
        PlaybackTiming {
            stream_time_us,
            backend_latency_us,
            application_queue_frames: queued_bytes as u64 / 4,
            submitted_frames: self.submitted_bytes / 4,
            rate: self.rate.status(),
            estimated_server_sample_time_us: if backend_latency_us.is_some_and(|v| v > 0) {
                self.timeline.at(stream_time_us)
            } else {
                None
            },
        }
    }
    pub fn pump(&mut self) -> io::Result<()> {
        if let Some(device) = &mut self.device {
            device.poll()?;
        }
        for _ in 0..5 {
            let Some(packet) = self.queue.front_mut() else {
                break;
            };
            if packet.offset == 0 && packet.at.elapsed() > Duration::from_millis(100) {
                self.queue.pop_front();
                self.dropped += 1;
                self.rate.queue_drop();
                continue;
            }
            match self.device.as_mut().map_or_else(
                || Ok(packet.data.len() - packet.offset),
                |device| device.write(&packet.data[packet.offset..]),
            ) {
                Ok(0) => return Err(io::Error::other("native audio playback closed")),
                Ok(n) => {
                    self.submitted_bytes = self.submitted_bytes.saturating_add(n as u64);
                    let server_start = packet.sample_time_us.and_then(|pts| {
                        pts.checked_add(packet.offset as u64 * 20_000 / packet.data.len() as u64)
                    });
                    let (time, latency) = self
                        .device
                        .as_mut()
                        .map_or((None, None), native::Stream::timing);
                    let source_end = (packet.offset + n) as u64 * 20_000 / packet.data.len() as u64;
                    let source_start = packet.offset as u64 * 20_000 / packet.data.len() as u64;
                    self.timeline.submitted_scaled(
                        server_start,
                        n / 4,
                        source_end - source_start,
                        time,
                        latency,
                    );
                    packet.offset += n;
                    if packet.offset == packet.data.len() {
                        self.queue.pop_front();
                    }
                }
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        || e.kind() == io::ErrorKind::Interrupted =>
                {
                    break
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn observed_playback() -> PulsePlayback {
        PulsePlayback {
            device: None,
            queue: VecDeque::new(),
            dropped: 0,
            submitted_bytes: 0,
            timeline: timeline::Timeline::default(),
            rate: rate::Control::default(),
        }
    }
    #[test]
    fn source_estimate_jitter_and_metadata_changes_do_not_starve_rate_qualification() {
        let mut playback = observed_playback();
        // Small alternating capture timestamp estimation errors produce 12/28 ms
        // stamp deltas despite complete 20 ms PCM and stable native occupancy.
        // The old 18..22 ms source-stamp check reset on every such packet.
        for n in 0..551_u64 {
            let stamp = match n {
                200..=219 => None,
                220..=239 => Some(0),         // frozen metadata
                240..=259 => Some(9_000_000), // metadata jump, not PCM loss
                _ => Some(1_000_000 + n * 20_000 + if n % 2 == 0 { 8000 } else { 0 }),
            };
            playback
                .enqueue_observed(vec![0; AUDIO_PACKET_BYTES], stamp, |_| Some(60_000))
                .unwrap();
            playback.pump().unwrap();
        }
        let status = playback.rate.status();
        assert_eq!(status.warmup_packets, 100);
        assert!(status.updates > 0);
        assert_eq!(status.resets, 0);
        assert_eq!(status.input_frames, 528_960);
        assert_eq!(playback.dropped, 0);
    }
    #[test]
    fn real_loss_and_invalid_native_timing_still_reset_and_requalify() {
        let mut playback = observed_playback();
        let qualify = |playback: &mut PulsePlayback| {
            for _ in 0..125 {
                playback
                    .enqueue_observed(vec![0; AUDIO_PACKET_BYTES], None, |_| Some(60_000))
                    .unwrap();
                playback.pump().unwrap();
            }
            assert_eq!(playback.rate.status().warmup_packets, 100);
        };
        qualify(&mut playback);
        playback.sequence_gap();
        assert_eq!(playback.rate.status().warmup_packets, 0);
        assert_eq!(playback.rate.status().sequence_gap_events, 1);
        qualify(&mut playback);
        playback
            .enqueue_observed(vec![0; AUDIO_PACKET_BYTES], None, |_| None)
            .unwrap();
        assert_eq!(playback.rate.status().warmup_packets, 0);
        assert_eq!(playback.rate.status().invalid_timing_observations, 1);
        playback.pump().unwrap();
        qualify(&mut playback);
        for _ in 0..6 {
            playback
                .enqueue_observed(vec![0; AUDIO_PACKET_BYTES], None, |_| Some(60_000))
                .unwrap();
        }
        assert_eq!(playback.rate.status().queue_drop_events, 1);
        assert_eq!(playback.rate.status().warmup_packets, 1);
        assert_eq!(playback.dropped, 1);
        assert_eq!(playback.rate.status().resets, 3);
    }
    #[test]
    fn queue_clock_counts_only_unwritten_samples_and_keeps_missing_timing_missing() {
        let mut playback = PulsePlayback {
            device: None,
            queue: VecDeque::new(),
            dropped: 0,
            submitted_bytes: 0,
            timeline: timeline::Timeline::default(),
            rate: rate::Control::default(),
        };
        playback.enqueue(vec![0; AUDIO_PACKET_BYTES]).unwrap();
        playback.queue.front_mut().unwrap().offset = 4;
        let timing = playback.timing();
        assert_eq!(timing.application_queue_frames, 959);
        assert_eq!(timing.submitted_frames, 0);
        assert_eq!(timing.stream_time_us, None);
        assert_eq!(timing.estimated_queue_delay_us(), None);
        playback.pump().unwrap();
        let timing = playback.timing();
        assert_eq!(timing.application_queue_frames, 0);
        assert_eq!(timing.submitted_frames, 959);
    }
    #[test]
    fn estimated_delay_preserves_negative_backend_latency_and_saturates() {
        let mut timing = PlaybackTiming {
            stream_time_us: None,
            backend_latency_us: Some(-30_000),
            application_queue_frames: 960,
            submitted_frames: 0,
            estimated_server_sample_time_us: None,
            rate: RateStatus::default(),
        };
        assert_eq!(timing.estimated_queue_delay_us(), Some(-10_000));
        timing.application_queue_frames = u64::MAX;
        assert_eq!(timing.estimated_queue_delay_us(), Some(i64::MAX));
    }
    #[test]
    fn microphone_or_shell_options_are_never_valid_monitors() {
        for name in [
            "@DEFAULT_SOURCE@",
            "alsa_input.mic",
            "--device=x.monitor",
            "foo;bar.monitor",
            "",
        ] {
            assert!(!valid_monitor(name));
        }
        assert!(valid_monitor("foss_rdp_test.monitor"));
        assert!(valid_monitor("@DEFAULT_MONITOR@"));
    }
    #[test]
    fn playback_queue_is_bounded_and_stale_unstarted_audio_is_removed() {
        let mut playback = PulsePlayback {
            device: None,
            queue: VecDeque::new(),
            dropped: 0,
            submitted_bytes: 0,
            timeline: timeline::Timeline::default(),
            rate: rate::Control::default(),
        };
        for _ in 0..20 {
            playback.enqueue(vec![0; AUDIO_PACKET_BYTES]).unwrap();
        }
        assert_eq!(playback.queue.len(), 5);
        assert_eq!(playback.dropped, 15);
        for packet in &mut playback.queue {
            packet.at = Instant::now() - Duration::from_secs(1);
        }
        playback.pump().unwrap();
        assert!(playback.queue.is_empty());
        assert_eq!(playback.dropped, 20);
        assert!(playback.enqueue(vec![0; AUDIO_PACKET_BYTES + 1]).is_err());
    }
    #[test]
    fn overflow_preserves_partially_written_packet_alignment() {
        let mut playback = PulsePlayback {
            device: None,
            queue: VecDeque::new(),
            dropped: 0,
            submitted_bytes: 0,
            timeline: timeline::Timeline::default(),
            rate: rate::Control::default(),
        };
        playback.enqueue(vec![1; AUDIO_PACKET_BYTES]).unwrap();
        playback.queue.front_mut().unwrap().offset = 2;
        for _ in 0..10 {
            playback.enqueue(vec![2; AUDIO_PACKET_BYTES]).unwrap();
        }
        assert_eq!(playback.queue.len(), 5);
        assert_eq!(playback.queue.front().unwrap().data[0], 1);
        assert_eq!(playback.queue.front().unwrap().offset, 2);
        assert_eq!(playback.dropped, 6);
    }
}
