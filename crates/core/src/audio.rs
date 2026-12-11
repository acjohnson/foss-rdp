//! Linux PulseAudio/PipeWire-Pulse utility backend. No shell, microphone fallback,
//! blocking pipe I/O, or unbounded PCM queue. Utilities are optional at runtime.
use foss_rdp_protocol::audio::AUDIO_PACKET_BYTES;
use std::os::fd::{AsRawFd, RawFd};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: descriptor is owned by a live child pipe; only its status flags change.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
struct Process(Child);
impl Process {
    fn check(&mut self) -> io::Result<()> {
        if let Some(status) = self.0.try_wait()? {
            return Err(io::Error::other(format!("Pulse utility exited: {status}")));
        }
        Ok(())
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn utility_spawn_error(name: &str, error: io::Error) -> io::Error {
    let guidance = if error.kind() == io::ErrorKind::NotFound {
        "not found; install pulseaudio-utils (Debian/Ubuntu) or pulseaudio-utils (Fedora), and ensure it is on PATH"
    } else {
        "could not start"
    };
    io::Error::new(
        error.kind(),
        format!("audio helper {name}: {guidance}: {error}"),
    )
}
fn utility(name: &str) -> Command {
    let mut command = Command::new(name);
    command.args([
        "--raw",
        "--format=s16le",
        "--rate=48000",
        "--channels=2",
        "--latency-msec=40",
        "--client-name=foss-rdp",
    ]);
    command.stderr(Stdio::null());
    command
}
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
    process: Process,
    output: ChildStdout,
    partial: Vec<u8>,
}
impl PulseCapture {
    pub fn open(monitor: &str) -> io::Result<Self> {
        if !valid_monitor(monitor) {
            return Err(io::Error::other(
                "an explicit output .monitor source is required",
            ));
        }
        let mut child = Process(
            utility("parec")
                .arg(format!("--device={monitor}"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| utility_spawn_error("parec", e))?,
        );
        let output = child.0.stdout.take().unwrap();
        nonblocking(output.as_raw_fd())?;
        Ok(Self {
            process: child,
            output,
            partial: Vec::with_capacity(AUDIO_PACKET_BYTES),
        })
    }
    /// Read at most one fixed packet; caller bounds drain work per tick.
    pub fn read_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.process.check()?;
        let mut bytes = [0u8; AUDIO_PACKET_BYTES];
        match self
            .output
            .read(&mut bytes[..AUDIO_PACKET_BYTES - self.partial.len()])
        {
            Ok(0) => return Err(io::Error::other("audio capture pipe closed")),
            Ok(n) => self.partial.extend_from_slice(&bytes[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(None),
            Err(e) => return Err(e),
        }
        if self.partial.len() == AUDIO_PACKET_BYTES {
            return Ok(Some(std::mem::replace(
                &mut self.partial,
                Vec::with_capacity(AUDIO_PACKET_BYTES),
            )));
        }
        Ok(None)
    }
}
struct Pending {
    data: Vec<u8>,
    offset: usize,
    at: Instant,
}
pub struct PulsePlayback {
    process: Process,
    input: ChildStdin,
    queue: VecDeque<Pending>,
    pub dropped: u64,
}
impl PulsePlayback {
    pub fn open() -> io::Result<Self> {
        let mut child = Process(
            utility("paplay")
                .arg("--playback")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .map_err(|e| utility_spawn_error("paplay", e))?,
        );
        let input = child.0.stdin.take().unwrap();
        nonblocking(input.as_raw_fd())?;
        Ok(Self {
            process: child,
            input,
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
        self.process.check()?;
        for _ in 0..5 {
            let Some(packet) = self.queue.front_mut() else {
                break;
            };
            if packet.offset == 0 && packet.at.elapsed() > Duration::from_millis(100) {
                self.queue.pop_front();
                self.dropped += 1;
                continue;
            }
            match self.input.write(&packet.data[packet.offset..]) {
                Ok(0) => return Err(io::Error::other("audio playback pipe closed")),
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
    fn missing_audio_helper_reports_dependency_and_preserves_error_kind() {
        for name in ["paplay", "parec"] {
            let error = utility_spawn_error(name, io::Error::from(io::ErrorKind::NotFound));
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            assert!(error.to_string().contains(name));
            assert!(error.to_string().contains("pulseaudio-utils"));
            assert!(error.to_string().contains("PATH"));
        }
        let error = utility_spawn_error("paplay", io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("could not start"));
        assert!(!error.to_string().contains("install"));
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
    fn fake_playback() -> PulsePlayback {
        let mut process = Process(
            Command::new("cat")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let input = process.0.stdin.take().unwrap();
        nonblocking(input.as_raw_fd()).unwrap();
        PulsePlayback {
            process,
            input,
            queue: VecDeque::new(),
            dropped: 0,
        }
    }
    #[test]
    fn playback_queue_is_bounded_and_stale_unstarted_audio_is_removed() {
        let mut playback = fake_playback();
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
        let mut playback = fake_playback();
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
