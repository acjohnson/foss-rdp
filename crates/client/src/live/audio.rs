//! Session-local playback, enabled by default when negotiated. Errors are audio-only.
use foss_rdp_protocol::audio::{AudioPacket, AUDIO_FORMAT};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct PlaybackClock {
    stream_time_us: Option<u64>,
    backend_latency_us: Option<i64>,
    application_queue_frames: u64,
    submitted_frames: u64,
    estimated_queue_delay_us: Option<i64>,
    estimated_server_sample_time_us: Option<u64>,
    rate: serde_json::Value,
}
impl PlaybackClock {
    fn json(&self) -> serde_json::Value {
        serde_json::json!({"measurement":"native_server_estimate_not_physical_presentation",
            "sample_rate_hz":48000,"interpolated":true,
            "stream_time_us":self.stream_time_us,"backend_latency_us":self.backend_latency_us,
            "application_queue_frames":self.application_queue_frames,"submitted_frames":self.submitted_frames,
            "estimated_queue_delay_us":self.estimated_queue_delay_us,
            "rate_correction":self.rate,
            "estimated_server_sample_time_us":self.estimated_server_sample_time_us})
    }
}
#[derive(Default)]
pub struct AudioStatus {
    pub available: bool,
    pub requested: bool,
    pub playing: bool,
    pub packets: u64,
    pub gaps: u64,
    pub dropped: u64,
    pub error: Option<String>,
    pub(super) clock: Option<PlaybackClock>,
}
impl AudioStatus {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"available":self.available,"requested":self.requested,
            "playing":self.playing,"received_packets":self.packets,
            "sequence_gaps":self.gaps,"playback_dropped_packets":self.dropped,"error":self.error,
            "playback_clock":self.clock.as_ref().map(PlaybackClock::json)})
    }
}
pub struct Playback {
    pub status: Arc<Mutex<AudioStatus>>,
    #[cfg(target_os = "linux")]
    device: Option<foss_rdp_core::audio::PulsePlayback>,
    sequence: Option<u64>,
    #[cfg(target_os = "linux")]
    dropped_seen: u64,
}
impl Playback {
    pub fn new(status: Arc<Mutex<AudioStatus>>) -> Self {
        Self {
            status,
            #[cfg(target_os = "linux")]
            device: None,
            sequence: None,
            #[cfg(target_os = "linux")]
            dropped_seen: 0,
        }
    }
    pub fn active(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.device.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
    pub fn stop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if let Some(device) = &self.device {
                self.status
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .dropped += device.dropped - self.dropped_seen;
            }
            self.dropped_seen = 0;
            self.device = None;
        }
        self.sequence = None;
        let mut state = self.status.lock().unwrap_or_else(|e| e.into_inner());
        state.playing = false;
        state.clock = None;
    }
    pub fn start(&mut self, format: &str) -> Result<(), String> {
        self.stop();
        let state = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if !state.requested {
            return Ok(());
        }
        if format != AUDIO_FORMAT {
            return Err("unsupported audio format".into());
        }
        drop(state);
        #[cfg(target_os = "linux")]
        {
            self.device =
                Some(foss_rdp_core::audio::PulsePlayback::open().map_err(|e| e.to_string())?);
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .playing = true;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        Err("audio playback is Linux-only".into())
    }
    pub fn packet(&mut self, packet: AudioPacket) -> Result<bool, String> {
        if !packet.valid() {
            return Err("invalid PCM packet".into());
        }
        if !self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .requested
        {
            return Ok(false);
        }
        if let Some(last) = self.sequence {
            if packet.sequence <= last {
                return Err("audio sequence moved backwards".into());
            }
            let gap = packet.sequence - last - 1;
            self.status.lock().unwrap_or_else(|e| e.into_inner()).gaps += gap;
            #[cfg(target_os = "linux")]
            if let Some(device) = self.device.as_mut().filter(|_| gap != 0) {
                device.sequence_gap();
            }
        }
        self.sequence = Some(packet.sequence);
        #[cfg(target_os = "linux")]
        if let Some(device) = &mut self.device {
            device
                .enqueue_timed(packet.data, packet.sample_time_us)
                .map_err(|e| e.to_string())?;
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .packets += 1;
            return Ok(true);
        }
        Ok(false)
    }
    /// Fresh native estimate for scheduling. Never use the last JSON snapshot
    /// as a clock, and never schedule against a muted/inactive audio stream.
    pub fn source_time(&mut self) -> Option<u64> {
        if !self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .requested
        {
            return None;
        }
        #[cfg(target_os = "linux")]
        {
            self.device
                .as_mut()?
                .timing()
                .estimated_server_sample_time_us
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
    pub fn tick(&mut self) -> Result<(), String> {
        if !self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .requested
        {
            self.stop();
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if let Some(device) = &mut self.device {
            device.pump().map_err(|e| e.to_string())?;
            let timing = device.timing();
            let mut state = self.status.lock().unwrap_or_else(|e| e.into_inner());
            state.dropped += device.dropped - self.dropped_seen;
            state.clock = Some(PlaybackClock {
                rate: serde_json::json!({"measurement":"bounded_queue_servo_not_hardware_drift",
                    "ppm":timing.rate.ppm,"limit_ppm":1000,
                    "warmup_packets":timing.rate.warmup_packets,
                    "target_queue_us":timing.rate.target_queue_us,
                    "filtered_queue_us":timing.rate.filtered_queue_us,
                    "updates":timing.rate.updates,"resets":timing.rate.resets,
                    "invalid_timing_observations":timing.rate.invalid_timing_observations,
                    "queue_drop_events":timing.rate.queue_drop_events,
                    "sequence_gap_events":timing.rate.sequence_gap_events,
                    "input_frames":timing.rate.input_frames,"output_frames":timing.rate.output_frames,
                    "shortened_packets":timing.rate.shortened_packets,
                    "lengthened_packets":timing.rate.lengthened_packets}),
                stream_time_us: timing.stream_time_us,
                backend_latency_us: timing.backend_latency_us,
                application_queue_frames: timing.application_queue_frames,
                submitted_frames: timing.submitted_frames,
                estimated_queue_delay_us: timing.estimated_queue_delay_us(),
                estimated_server_sample_time_us: timing.estimated_server_sample_time_us,
            });
            self.dropped_seen = device.dropped;
        }
        Ok(())
    }
    pub fn fail(&mut self, message: String) {
        self.stop();
        let mut state = self.status.lock().unwrap_or_else(|e| e.into_inner());
        state.requested = false;
        state.error = Some(message);
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foss_rdp_protocol::audio::AUDIO_PACKET_BYTES;

    #[test]
    fn sequence_loss_is_counted_independently_of_source_timestamp_noise() {
        let status = Arc::new(Mutex::new(AudioStatus::default()));
        status.lock().unwrap().requested = true;
        let mut playback = Playback::new(Arc::clone(&status));
        for (sequence, stamp) in [(1, Some(100_000)), (2, Some(0)), (5, None)] {
            assert!(!playback
                .packet(AudioPacket {
                    sequence,
                    pts_us: 1,
                    sample_time_us: stamp,
                    data: vec![0; AUDIO_PACKET_BYTES],
                })
                .unwrap());
        }
        assert_eq!(status.lock().unwrap().gaps, 2);
        assert!(playback
            .packet(AudioPacket {
                sequence: 4,
                pts_us: 1,
                sample_time_us: None,
                data: vec![0; AUDIO_PACKET_BYTES],
            })
            .is_err());
        playback.stop();
        assert!(playback.sequence.is_none());
    }
    #[test]
    fn clock_is_absent_before_native_data_and_cleared_on_stop_or_error() {
        let status = Arc::new(Mutex::new(AudioStatus::default()));
        let mut playback = Playback::new(Arc::clone(&status));
        assert!(status.lock().unwrap().json()["playback_clock"].is_null());
        status.lock().unwrap().clock = Some(PlaybackClock::default());
        assert!(status.lock().unwrap().json()["playback_clock"]["stream_time_us"].is_null());
        playback.stop();
        assert!(status.lock().unwrap().json()["playback_clock"].is_null());
        status.lock().unwrap().clock = Some(PlaybackClock::default());
        playback.fail("device lost".into());
        assert!(status.lock().unwrap().json()["playback_clock"].is_null());
    }
    #[test]
    fn muted_and_device_less_packets_are_not_reported_as_queue_admissions() {
        let status = Arc::new(Mutex::new(AudioStatus::default()));
        let mut playback = Playback::new(Arc::clone(&status));
        let packet = || AudioPacket {
            sequence: 0,
            pts_us: 1,
            sample_time_us: None,
            data: vec![0; AUDIO_PACKET_BYTES],
        };
        assert!(!playback.packet(packet()).unwrap());
        assert!(playback.sequence.is_none());
        status.lock().unwrap().requested = true;
        assert!(!playback.packet(packet()).unwrap());
        assert_eq!(status.lock().unwrap().packets, 0);
    }
}
