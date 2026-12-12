//! Slow bounded queue-centering servo. Occupancy is not an identifiable hardware
//! clock-drift measurement: jitter/loss can affect it too. Never chase video PTS.
const LIMIT_PPM: i32 = 1000;
const WARMUP: u64 = 100; // two seconds of complete source packets
const UPDATE_PACKETS: u64 = 25;

#[derive(Clone, Copy, Default, Debug)]
pub struct RateStatus {
    pub ppm: i32,
    pub warmup_packets: u64,
    pub target_queue_us: Option<u64>,
    pub filtered_queue_us: Option<u64>,
    pub updates: u64,
    pub resets: u64,
    pub invalid_timing_observations: u64,
    pub queue_drop_events: u64,
    pub sequence_gap_events: u64,
    pub input_frames: u64,
    pub output_frames: u64,
    pub shortened_packets: u64,
    pub lengthened_packets: u64,
}
#[derive(Default)]
pub(super) struct Control {
    status: RateStatus,
    filtered: Option<f64>,
    target: Option<f64>,
    integral: f64,
    credit: i64,
    cadence: u64,
}
impl Control {
    pub fn status(&self) -> RateStatus {
        self.status
    }
    pub fn reset(&mut self) {
        if self.status.warmup_packets != 0 || self.status.ppm != 0 {
            self.status.resets = self.status.resets.saturating_add(1);
        }
        self.status.ppm = 0;
        self.status.warmup_packets = 0;
        self.status.target_queue_us = None;
        self.status.filtered_queue_us = None;
        self.filtered = None;
        self.target = None;
        self.integral = 0.0;
        self.credit = 0;
        self.cadence = 0;
    }
    pub fn queue_drop(&mut self) {
        self.status.queue_drop_events = self.status.queue_drop_events.saturating_add(1);
        self.reset();
    }
    pub fn sequence_gap(&mut self) {
        self.status.sequence_gap_events = self.status.sequence_gap_events.saturating_add(1);
        self.reset();
    }
    fn observe(&mut self, occupancy_us: Option<i64>) {
        let Some(occupancy) = occupancy_us.filter(|v| *v > 0 && *v <= 200_000) else {
            self.status.invalid_timing_observations =
                self.status.invalid_timing_observations.saturating_add(1);
            self.reset();
            return;
        };
        let filtered = self.filtered.map_or(occupancy as f64, |previous| {
            previous + (occupancy as f64 - previous) / 32.0
        });
        self.filtered = Some(filtered);
        self.status.filtered_queue_us = Some(filtered.round() as u64);
        if self.status.warmup_packets < WARMUP {
            self.status.warmup_packets += 1;
            if self.status.warmup_packets == WARMUP {
                self.target = Some(filtered);
                self.status.target_queue_us = Some(filtered.round() as u64);
            }
            return;
        }
        self.cadence += 1;
        if self.cadence < UPDATE_PACKETS {
            return;
        }
        self.cadence = 0;
        let error = filtered - self.target.unwrap_or(filtered);
        let effective = if error.abs() <= 2000.0 {
            0.0
        } else {
            error - error.signum() * 2000.0
        };
        let candidate = self.integral + effective * 0.001;
        let demand = effective * 0.05 + candidate;
        // Conditional integration prevents winding up against the rate limit.
        if demand.abs() <= LIMIT_PPM as f64
            || (demand > LIMIT_PPM as f64 && effective < 0.0)
            || (demand < -(LIMIT_PPM as f64) && effective > 0.0)
        {
            self.integral = candidate.clamp(-(LIMIT_PPM as f64), LIMIT_PPM as f64);
        }
        let demand =
            (effective * 0.05 + self.integral).clamp(-(LIMIT_PPM as f64), LIMIT_PPM as f64);
        let step = (demand - self.status.ppm as f64).clamp(-100.0, 100.0);
        self.status.ppm = (self.status.ppm as f64 + step).round() as i32;
        self.status.updates = self.status.updates.saturating_add(1);
    }
    pub fn process(&mut self, data: Vec<u8>, occupancy_us: Option<i64>) -> Vec<u8> {
        self.observe(occupancy_us);
        self.status.input_frames = self.status.input_frames.saturating_add(960);
        self.credit += 960 * self.status.ppm as i64;
        let adjustment = self.credit / 1_000_000;
        self.credit %= 1_000_000;
        let frames = (960 - adjustment) as usize;
        self.status.output_frames = self.status.output_frames.saturating_add(frames as u64);
        if frames < 960 {
            self.status.shortened_packets = self.status.shortened_packets.saturating_add(1);
        }
        if frames > 960 {
            self.status.lengthened_packets = self.status.lengthened_packets.saturating_add(1);
        }
        resample(data, frames)
    }
}

/// Packet-local linear interpolation. Endpoints map to the original 20 ms
/// source interval; fractional frame credit is carried across packets above.
/// At ±1000 ppm this produces only 959, 960 or 961 stereo frames per packet.
fn resample(data: Vec<u8>, frames: usize) -> Vec<u8> {
    if frames == 960 {
        return data;
    }
    let mut output = Vec::with_capacity(frames * 4);
    for frame in 0..frames {
        let position = frame * 960;
        let index = position / frames;
        let remainder = (position % frames) as i64;
        for channel in 0..2 {
            let read = |at: usize| {
                let at = at.min(959) * 4 + channel * 2;
                i16::from_le_bytes([data[at], data[at + 1]]) as i64
            };
            let a = read(index);
            let b = read(index + 1);
            let value = a + (b - a) * remainder / frames as i64;
            output.extend_from_slice(&(value as i16).to_le_bytes());
        }
    }
    output
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pcm() -> Vec<u8> {
        (0..960)
            .flat_map(|n| [n as i16, -(n as i16)])
            .flat_map(i16::to_le_bytes)
            .collect()
    }
    /// Real native transport of corrected PCM, not a hardware-drift measurement.
    /// Invoked by the private Pulse and PipeWire fixtures, never by normal tests.
    #[test]
    #[ignore]
    fn native_resampled_tones() {
        if std::env::var("FRDP_AUDIO_RATE_TEST").as_deref() != Ok("1") {
            return;
        }
        use crate::audio::{native, PulseCapture};
        use std::time::{Duration, Instant};
        for ppm in [-1000, 1000] {
            let mut control = Control::default();
            control.status.ppm = ppm;
            // Keep the prescribed test correction; the servo itself is exercised
            // by the independent ten-minute deterministic occupancy models.
            control.status.warmup_packets = WARMUP;
            control.filtered = Some(60_000.0);
            control.target = Some(60_000.0);
            control.integral = ppm as f64;
            let mut bytes = Vec::new();
            for packet in 0..100 {
                let mut data = Vec::new();
                for n in packet * 960..(packet + 1) * 960 {
                    for frequency in [440.0, 660.0] {
                        let sample = (10_000.0
                            * (std::f64::consts::TAU * frequency * n as f64 / 48_000.0).sin())
                            as i16;
                        data.extend_from_slice(&sample.to_le_bytes());
                    }
                }
                bytes.extend(control.process(data, Some(60_000)));
            }
            assert_eq!(
                control.status.output_frames as i64,
                96_000 - 96 * ppm as i64 / 1000
            );
            let mut capture = PulseCapture::open("frdp_playback.monitor").unwrap();
            let mut playback = native::Stream::open(None).unwrap();
            let mut offset = 0;
            let mut recording = Vec::new();
            let started = Instant::now();
            let mut completed: Option<Instant> = None;
            // Connection/sink wakeup is asynchronous. Bound startup separately
            // from the two seconds of PCM and allow the final native tail to drain.
            while started.elapsed() < Duration::from_secs(8) {
                playback.poll().unwrap();
                if offset < bytes.len() {
                    match playback.write(&bytes[offset..]) {
                        Ok(n) => offset += n,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(e) => panic!("native corrected write: {e}"),
                    }
                }
                for _ in 0..10 {
                    if let Some(packet) = capture.read_packet().unwrap() {
                        recording.extend_from_slice(&packet.data);
                    } else {
                        break;
                    }
                }
                if offset == bytes.len() {
                    let done = completed.get_or_insert_with(Instant::now);
                    if done.elapsed() > Duration::from_millis(500) {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(offset, bytes.len());
            for (channel, frequency) in [440.0, 660.0].into_iter().enumerate() {
                let mut best: f64 = 0.0;
                for block in recording.as_chunks::<{ 4800 * 4 }>().0 {
                    let mut real = 0.0;
                    let mut imag = 0.0;
                    let mut power = 0.0;
                    for (n, frame) in block.as_chunks::<4>().0.iter().enumerate() {
                        let sample =
                            i16::from_le_bytes([frame[channel * 2], frame[channel * 2 + 1]]) as f64;
                        let phase = std::f64::consts::TAU * frequency * n as f64 / 48_000.0;
                        real += sample * phase.cos();
                        imag += sample * phase.sin();
                        power += sample * sample;
                    }
                    if power > 4800.0 * 500.0 * 500.0 {
                        best = best.max(2.0 * (real * real + imag * imag) / (4800.0 * power));
                    }
                }
                assert!(best > 0.75, "{ppm} ppm channel {channel}: {best}");
            }
            println!("::notice::Native corrected PCM accepted ppm={ppm} input_frames=96000 output_frames={} recorded_frames={}", control.status.output_frames, recording.len() / 4);
        }
    }
    #[test]
    fn identity_missing_timing_and_reset_preserve_pcm() {
        let mut control = Control::default();
        let data = pcm();
        assert_eq!(control.process(data.clone(), None), data);
        for _ in 0..200 {
            assert_eq!(control.process(data.clone(), Some(60_000)), data);
        }
        assert_eq!(control.status().ppm, 0);
        for bad in [None, Some(0), Some(-1), Some(i64::MAX)] {
            control.process(data.clone(), bad);
            assert_eq!(control.status().ppm, 0);
            assert_eq!(control.status().target_queue_us, None);
        }
    }
    #[test]
    fn resampling_preserves_stereo_alignment_and_sample_bounds() {
        for frames in [959, 960, 961] {
            let output = resample(pcm(), frames);
            assert_eq!(output.len(), frames * 4);
            for sample in output.as_chunks::<4>().0 {
                let left = i16::from_le_bytes([sample[0], sample[1]]);
                let right = i16::from_le_bytes([sample[2], sample[3]]);
                assert_eq!(left, -right);
                assert!((0..=959).contains(&left));
            }
        }
    }
    #[test]
    fn ten_minute_clock_models_stay_bounded_in_both_directions() {
        for drift in [-900.0, -400.0, 400.0, 900.0] {
            let mut control = Control::default();
            let mut queue = 60_000.0;
            let mut min: f64 = queue;
            let mut max: f64 = queue;
            for _ in 0..30_000 {
                queue -= 20_000.0 / (1.0 + drift / 1_000_000.0);
                let output = control.process(vec![0; 3840], Some((queue + 20_000.0) as i64));
                queue += (output.len() / 4) as f64 * 1_000_000.0 / 48_000.0;
                min = min.min(queue);
                max = max.max(queue);
                assert!(control.status().ppm.abs() <= LIMIT_PPM);
            }
            assert!(min > 40_000.0 && max < 80_000.0, "{drift}: {min}..{max}");
            assert!((control.status().ppm as f64 - drift).abs() < 30.0);
            assert!((queue - 60_000.0).abs() < 3000.0);
            let uncorrected = 60_000.0 + drift * 600.0;
            assert!(!(0.0..=100_000.0).contains(&uncorrected));
        }
    }
    #[test]
    fn jitter_saturation_and_frame_credit_remain_bounded() {
        let mut control = Control::default();
        for n in 0..2000 {
            let queue = if n < 100 {
                60_000
            } else if n < 1000 {
                150_000
            } else {
                20_000
            };
            let output = control.process(vec![0; 3840], Some(queue));
            assert!((959 * 4..=961 * 4).contains(&output.len()));
            assert!(control.credit.abs() < 1_000_000);
            assert!(control.status().ppm.abs() <= 1000);
        }
        assert!(control.status().shortened_packets > 0);
        assert!(control.status().lengthened_packets > 0);
        control.reset();
        assert_eq!(control.credit, 0);
        assert_eq!(control.status().ppm, 0);
    }
}
