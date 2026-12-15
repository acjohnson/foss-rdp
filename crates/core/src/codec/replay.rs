//! Bounded, local H.264 replay fixtures. Not a media container or wire format.
use super::{CodecId, EncodedFrame};
use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"FRDPREP1";
const MAX_PACKET: usize = 2 * 1024 * 1024;
const MAX_TOTAL: usize = 128 * 1024 * 1024;
const MAX_FRAMES: usize = 7200;

pub struct Replay {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frames: Vec<EncodedFrame>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid H.264 replay fixture")
}

fn word(r: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    r.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read(mut r: impl Read) -> io::Result<Replay> {
    let mut magic = [0; 8];
    r.read_exact(&mut magic)?;
    let (width, height, fps, count) = (
        word(&mut r)?,
        word(&mut r)?,
        word(&mut r)?,
        word(&mut r)? as usize,
    );
    if &magic != MAGIC
        || !(2..=4096).contains(&width)
        || !(2..=4096).contains(&height)
        || !(1..=240).contains(&fps)
        || !(1..=MAX_FRAMES).contains(&count)
    {
        return Err(invalid());
    }
    let mut frames = Vec::with_capacity(count);
    let mut total = 0;
    for i in 0..count {
        let n = word(&mut r)? as usize;
        let mut meta = [0; 9];
        r.read_exact(&mut meta)?;
        if !(1..=MAX_PACKET).contains(&n)
            || total + n > MAX_TOTAL
            || meta[0] > 1
            || (i == 0 && meta[0] != 1)
        {
            return Err(invalid());
        }
        total += n;
        let mut data = vec![0; n];
        r.read_exact(&mut data)?;
        frames.push(EncodedFrame {
            codec: CodecId::H264,
            key_frame: meta[0] == 1,
            pts_us: u64::from_le_bytes(meta[1..].try_into().unwrap()),
            data,
        });
    }
    if r.read(&mut [0])? != 0 {
        return Err(invalid());
    }
    Ok(Replay {
        width,
        height,
        fps,
        frames,
    })
}

pub fn write(
    mut w: impl Write,
    width: u32,
    height: u32,
    fps: u32,
    frames: &[EncodedFrame],
) -> io::Result<()> {
    if !(1..=MAX_FRAMES).contains(&frames.len()) || !frames[0].key_frame {
        return Err(invalid());
    }
    w.write_all(MAGIC)?;
    for v in [width, height, fps, frames.len() as u32] {
        w.write_all(&v.to_le_bytes())?;
    }
    let mut total = 0;
    for f in frames {
        if !(1..=MAX_PACKET).contains(&f.data.len()) || total + f.data.len() > MAX_TOTAL {
            return Err(invalid());
        }
        total += f.data.len();
        w.write_all(&(f.data.len() as u32).to_le_bytes())?;
        w.write_all(&[u8::from(f.key_frame)])?;
        w.write_all(&f.pts_us.to_le_bytes())?;
        w.write_all(&f.data)?;
    }
    w.flush()
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip_and_truncation() {
        let mut bytes = Vec::new();
        let frame = super::EncodedFrame {
            codec: super::CodecId::H264,
            key_frame: true,
            pts_us: 42,
            data: vec![1, 2, 3],
        };
        super::write(&mut bytes, 1920, 1200, 60, &[frame]).unwrap();
        let replay = super::read(bytes.as_slice()).unwrap();
        assert_eq!(replay.frames[0].pts_us, 42);
        assert_eq!(replay.frames[0].data, [1, 2, 3]);
        bytes.pop();
        assert!(super::read(bytes.as_slice()).is_err());
    }
}
