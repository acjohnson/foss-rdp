//! Session-local playback, enabled by default when negotiated. Errors are audio-only.
use foss_rdp_protocol::audio::{AudioPacket, AUDIO_FORMAT};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct AudioStatus {
    pub available: bool,
    pub requested: bool,
    pub playing: bool,
    pub packets: u64,
    pub gaps: u64,
    pub dropped: u64,
    pub error: Option<String>,
}
impl AudioStatus {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"available":self.available,"requested":self.requested,
            "playing":self.playing,"received_packets":self.packets,
            "sequence_gaps":self.gaps,"playback_dropped_packets":self.dropped,"error":self.error})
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
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .playing = false;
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
            self.status.lock().unwrap_or_else(|e| e.into_inner()).gaps +=
                packet.sequence - last - 1;
        }
        self.sequence = Some(packet.sequence);
        #[cfg(target_os = "linux")]
        if let Some(device) = &mut self.device {
            device.enqueue(packet.data).map_err(|e| e.to_string())?;
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .packets += 1;
            return Ok(true);
        }
        Ok(false)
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
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .dropped += device.dropped - self.dropped_seen;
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
    fn muted_and_device_less_packets_are_not_reported_as_queue_admissions() {
        let status = Arc::new(Mutex::new(AudioStatus::default()));
        let mut playback = Playback::new(Arc::clone(&status));
        let packet = || AudioPacket {
            sequence: 0,
            pts_us: 1,
            data: vec![0; AUDIO_PACKET_BYTES],
        };
        assert!(!playback.packet(packet()).unwrap());
        assert!(playback.sequence.is_none());
        status.lock().unwrap().requested = true;
        assert!(!playback.packet(packet()).unwrap());
        assert_eq!(status.lock().unwrap().packets, 0);
    }
}
