#[cfg(target_os = "linux")]
use foss_rdp_protocol::audio::AudioPacket;
use foss_rdp_protocol::{audio::AUDIO_FORMAT, ServerMessage};
use tokio::sync::mpsc;

#[derive(Default)]
pub struct AudioSession {
    #[cfg(target_os = "linux")]
    capture: Option<foss_rdp_core::audio::PulseCapture>,
    #[cfg(target_os = "linux")]
    sequence: u64,
}
impl AudioSession {
    pub fn active(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.capture.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
    pub fn start(&mut self, monitor: Option<&str>, format: &str) -> Result<(), String> {
        self.stop();
        if format != AUDIO_FORMAT {
            return Err("unsupported audio format".into());
        }
        let monitor = monitor.ok_or("server has not opted in to system audio")?;
        #[cfg(target_os = "linux")]
        {
            self.capture =
                Some(foss_rdp_core::audio::PulseCapture::open(monitor).map_err(|e| e.to_string())?);
            self.sequence = 0;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = monitor;
            Err("audio capture is Linux-only".into())
        }
    }
    pub fn stop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.capture = None;
        }
    }
    pub fn tick(&mut self, tx: &mpsc::Sender<ServerMessage>) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Some(capture) = &mut self.capture {
            // Drain bounded work and retain freshest complete PCM packet. Never
            // block capture/video on the audio queue, never drop encoded video.
            let mut newest = None;
            for _ in 0..32 {
                match capture.read_packet().map_err(|e| e.to_string())? {
                    Some(data) => {
                        newest = Some(AudioPacket {
                            sequence: self.sequence,
                            pts_us: foss_rdp_core::capture::now_us(),
                            data,
                        });
                        self.sequence += 1;
                    }
                    None => break,
                }
            }
            if let Some(packet) = newest {
                let _ = tx.try_send(ServerMessage::AudioPacket { packet });
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = tx;
        Ok(())
    }
}
