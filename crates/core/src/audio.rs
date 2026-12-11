//! Nonblocking native libpulse backend, including PipeWire-Pulse. No helper processes.
use foss_rdp_protocol::audio::AUDIO_PACKET_BYTES;
use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};
mod native;

pub fn valid_monitor(name: &str) -> bool {
    name == "@DEFAULT_MONITOR@"
        || (name.ends_with(".monitor")
            && name.len() <= 256
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}
pub struct PulseCapture {
    device: native::Stream,
    partial: Vec<u8>,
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
        })
    }
    pub fn read_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.device.poll()?;
        self.device.read(&mut self.partial)?;
        if self.partial.len() == AUDIO_PACKET_BYTES {
            Ok(Some(std::mem::replace(
                &mut self.partial,
                Vec::with_capacity(AUDIO_PACKET_BYTES),
            )))
        } else {
            Ok(None)
        }
    }
}
struct Pending {
    data: Vec<u8>,
    offset: usize,
    at: Instant,
}
pub struct PulsePlayback {
    device: Option<native::Stream>,
    queue: VecDeque<Pending>,
    pub dropped: u64,
}
impl PulsePlayback {
    pub fn open() -> io::Result<Self> {
        Ok(Self {
            device: Some(native::Stream::open(None)?),
            queue: VecDeque::new(),
            dropped: 0,
        })
    }
    pub fn enqueue(&mut self, data: Vec<u8>) -> io::Result<()> {
        if data.len() != AUDIO_PACKET_BYTES {
            return Err(io::Error::other("invalid PCM length"));
        }
        // Keep a partially written packet to preserve sample/channel alignment.
        if self.queue.len() >= 5 {
            let index = usize::from(self.queue.front().is_some_and(|p| p.offset != 0));
            self.queue.remove(index);
            self.dropped += 1;
        }
        self.queue.push_back(Pending {
            data,
            offset: 0,
            at: Instant::now(),
        });
        Ok(())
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
                continue;
            }
            match self.device.as_mut().map_or_else(
                || Ok(packet.data.len() - packet.offset),
                |device| device.write(&packet.data[packet.offset..]),
            ) {
                Ok(0) => return Err(io::Error::other("native audio playback closed")),
                Ok(n) => {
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
