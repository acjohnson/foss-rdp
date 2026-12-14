//! Persistent external encoder process. No libx264 linkage in the MIT server.
use std::{
    io::{BufWriter, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use foss_rdp_core::codec::{openh264::PreparedI420, CodecError, CodecId, EncodedFrame};

pub struct X264 {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: ChildStdout,
    refresh: bool,
}

impl X264 {
    pub fn new(
        helper: &Path,
        profile: &str,
        size: (u32, u32),
        fps: u32,
        bitrate: u32,
    ) -> Result<Self, String> {
        let mut child = Command::new(helper)
            .args([
                profile,
                &size.0.to_string(),
                &size.1.to_string(),
                &fps.to_string(),
                &bitrate.div_ceil(1000).to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|err| format!("cannot start x264 helper {}: {err}", helper.display()))?;
        let input = BufWriter::new(child.stdin.take().expect("piped stdin"));
        let output = child.stdout.take().expect("piped stdout");
        let mut encoder = Self {
            child,
            input,
            output,
            refresh: true,
        };
        let mut ready = [0];
        encoder
            .output
            .read_exact(&mut ready)
            .map_err(|err| format!("x264 helper did not initialize: {err}"))?;
        if ready != [1] {
            return Err("invalid x264 helper handshake".into());
        }
        Ok(encoder)
    }

    pub fn force_keyframe(&mut self) {
        self.refresh = true;
    }

    pub fn encode(
        &mut self,
        input: &PreparedI420,
        pts_us: u64,
    ) -> Result<Option<EncodedFrame>, CodecError> {
        self.encode_io(input, pts_us)
            .map(Some)
            .map_err(|err| CodecError::EncodeFailed(format!("x264 helper: {err}")))
    }

    fn encode_io(&mut self, input: &PreparedI420, pts_us: u64) -> std::io::Result<EncodedFrame> {
        self.input.write_all(&[u8::from(self.refresh)])?;
        for plane in input.planes() {
            self.input.write_all(plane)?;
        }
        self.input.flush()?;
        let mut header = [0; 5];
        self.output.read_exact(&mut header)?;
        let length = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        if !(1..=2 * 1024 * 1024).contains(&length)
            || header[4] > 1
            || (self.refresh && header[4] != 1)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid x264 access unit header",
            ));
        }
        let mut data = vec![0; length];
        self.output.read_exact(&mut data)?;
        self.refresh = false;
        Ok(EncodedFrame {
            codec: CodecId::H264,
            data,
            key_frame: header[4] == 1,
            pts_us,
        })
    }
}

impl Drop for X264 {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
