//! Opt-in, bounded capture of complete access units before live decode.
use foss_rdp_core::codec::{replay, EncodedFrame};
use std::{
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::Path,
    time::{Duration, Instant},
};

pub struct Recording {
    pub duration: Duration,
    started: Option<Instant>,
    frames: Vec<EncodedFrame>,
    arrivals: Vec<u64>,
    bytes: usize,
    limit: bool,
}

impl Recording {
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            started: None,
            frames: Vec::new(),
            arrivals: Vec::new(),
            bytes: 0,
            limit: false,
        }
    }

    pub fn elapsed(&self) -> Option<Duration> {
        self.started.map(|at| at.elapsed())
    }
    pub fn finished(&self) -> bool {
        self.limit
            || self
                .elapsed()
                .is_some_and(|elapsed| elapsed >= self.duration)
    }

    pub(super) fn observe(&mut self, packet: &EncodedFrame, at: Instant) {
        if self.started.is_none() && !packet.key_frame {
            return;
        }
        let elapsed = at.saturating_duration_since(*self.started.get_or_insert(at));
        if elapsed >= self.duration || self.limit {
            return;
        }
        if self.frames.len() >= 7200 || self.bytes + packet.data.len() > 128 * 1024 * 1024 {
            self.limit = true;
            return;
        }
        self.bytes += packet.data.len();
        self.frames.push(packet.clone());
        self.arrivals.push(elapsed.as_micros() as u64);
    }

    pub fn save(&self, path: &Path, info: &crate::StreamInfo) -> io::Result<()> {
        if self.limit || self.frames.is_empty() {
            return Err(io::Error::other(
                "recording hit its size limit or did not receive a keyframe",
            ));
        }
        let timing = path.with_extension("arrivals.json");
        if timing.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "recording timing file exists",
            ));
        }
        let create = |path: &Path| {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            opts.open(path)
        };
        replay::write(
            BufWriter::new(create(path)?),
            info.width,
            info.height,
            info.fps,
            &self.frames,
        )?;
        let mut sidecar = BufWriter::new(create(&timing)?);
        serde_json::to_writer(&mut sidecar, &self.arrivals)?;
        sidecar.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starts_on_keyframe_and_excludes_packets_after_duration() {
        let mut recording = Recording::new(Duration::from_secs(2));
        let at = Instant::now();
        let mut packet = EncodedFrame {
            codec: foss_rdp_core::codec::CodecId::H264,
            data: vec![1],
            key_frame: false,
            pts_us: 42,
        };
        recording.observe(&packet, at);
        assert!(recording.elapsed().is_none());
        packet.key_frame = true;
        recording.observe(&packet, at);
        packet.key_frame = false;
        recording.observe(&packet, at + Duration::from_millis(50));
        recording.observe(&packet, at + Duration::from_secs(2));
        assert_eq!(recording.arrivals, [0, 50_000]);
        assert_eq!(recording.frames[0].pts_us, 42);
    }
}
