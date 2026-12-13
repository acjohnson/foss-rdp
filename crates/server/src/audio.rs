#[cfg(any(target_os = "linux", target_os = "macos"))]
use foss_rdp_protocol::audio::AudioPacket;
use foss_rdp_protocol::{audio::AUDIO_FORMAT, ServerMessage};
use tokio::sync::mpsc;
#[cfg(target_os = "linux")]
type NativeCapture = foss_rdp_core::audio::PulseCapture;
#[cfg(target_os = "macos")]
type NativeCapture = foss_rdp_core::platform::macos::screenkit::SystemAudioCapture;

pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        true
    }
    #[cfg(target_os = "macos")]
    {
        foss_rdp_core::platform::macos::screenkit::audio_available()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

#[derive(Default)]
pub struct AudioSession {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    capture: Option<NativeCapture>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    sequence: u64,
}
impl AudioSession {
    pub fn active(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.capture.is_some()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            false
        }
    }
    pub fn start(&mut self, monitor: Option<&str>, format: &str) -> Result<(), String> {
        self.stop();
        if format != AUDIO_FORMAT {
            return Err("unsupported audio format".into());
        }
        let monitor = monitor.ok_or("system audio is disabled on the server")?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            #[cfg(target_os = "linux")]
            {
                self.capture = Some(NativeCapture::open(monitor).map_err(|e| e.to_string())?);
            }
            #[cfg(target_os = "macos")]
            {
                let _ = monitor;
                self.capture = Some(NativeCapture::open().map_err(|e| e.to_string())?);
            }
            self.sequence = 0;
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = monitor;
            Err("system-output audio unavailable on this platform".into())
        }
    }
    pub fn stop(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.capture = None;
        }
    }
    pub fn tick(&mut self, tx: &mpsc::Sender<ServerMessage>) -> Result<(), String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(capture) = &mut self.capture {
            // Native Pulse capture can arrive in multi-packet bursts. Preserve
            // all complete packets in order while the bounded writer has room;
            // keeping only the newest packet here creates audible periodic gaps
            // even without overload. Only full-queue PCM is discarded.
            for _ in 0..32 {
                match capture.read_packet().map_err(|e| e.to_string())? {
                    Some(captured) => {
                        let packet = AudioPacket {
                            sequence: self.sequence,
                            pts_us: foss_rdp_core::capture::now_us(),
                            data: captured.data,
                            sample_time_us: captured.sample_time_us,
                        };
                        self.sequence += 1;
                        let _ = tx.try_send(ServerMessage::AudioPacket { packet });
                    }
                    None => break,
                }
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = tx;
        Ok(())
    }
}
