//! Length-prefixed frame encoding and incremental decoding.

use serde::de::DeserializeOwned;
use serde::Serialize;
use thiserror::Error;

/// Maximum accepted frame size (16 MiB).
///
/// Guards against a hostile or buggy peer forcing unbounded allocations.
/// Video frames are far smaller than this at any sane resolution/bitrate.
pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

const LEN_PREFIX_SIZE: usize = 4;

/// Errors produced while framing or unframing messages.
#[derive(Debug, Error)]
pub enum FramingError {
    #[error("frame of {0} bytes exceeds the maximum of {MAX_FRAME_SIZE} bytes")]
    FrameTooLarge(usize),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("connection closed mid-frame ({0} bytes buffered)")]
    TruncatedFrame(usize),
}

/// Encode a message into a complete frame (length prefix + payload).
pub fn frame_message<T: Serialize>(msg: &T) -> Result<Vec<u8>, FramingError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FramingError::FrameTooLarge(payload.len()));
    }
    let mut out = Vec::with_capacity(LEN_PREFIX_SIZE + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decode a single payload (without the length prefix) into a message.
pub fn decode_message<T: DeserializeOwned>(payload: &[u8]) -> Result<T, FramingError> {
    Ok(serde_json::from_slice(payload)?)
}

/// Incremental frame decoder: push raw bytes in, pull complete frames out.
///
/// The decoder owns its buffer, so callers may push arbitrarily sized
/// reads (including partial frames and coalesced frames).
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append freshly read bytes to the buffer.
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Bytes currently buffered that do not yet form a complete frame.
    pub fn pending_bytes(&self) -> usize {
        self.buf.len()
    }

    /// Extract the next complete frame, if one is available.
    ///
    /// Returns `Ok(None)` when more data is needed. Errors if the length
    /// prefix declares a frame larger than [`MAX_FRAME_SIZE`].
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FramingError> {
        if self.buf.len() < LEN_PREFIX_SIZE {
            return Ok(None);
        }
        let len =
            u32::from_be_bytes(self.buf[..LEN_PREFIX_SIZE].try_into().expect("4 bytes")) as usize;
        if len > MAX_FRAME_SIZE {
            return Err(FramingError::FrameTooLarge(len));
        }
        let total = LEN_PREFIX_SIZE + len;
        if self.buf.len() < total {
            return Ok(None);
        }
        let payload = self.buf[LEN_PREFIX_SIZE..total].to_vec();
        self.buf.drain(..total);
        Ok(Some(payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ClientMessage, InputEvent};

    #[test]
    fn roundtrip_single_message() {
        let msg = ClientMessage::Ping { seq: 42 };
        let frame = frame_message(&msg).unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&frame);
        let payload = dec.next_frame().unwrap().expect("frame available");
        let out: ClientMessage = decode_message(&payload).unwrap();
        assert!(matches!(out, ClientMessage::Ping { seq: 42 }));
        assert_eq!(dec.pending_bytes(), 0);
    }

    #[test]
    fn handles_partial_and_coalesced_frames() {
        let a = frame_message(&ClientMessage::Ping { seq: 1 }).unwrap();
        let b = frame_message(&ClientMessage::Bye).unwrap();
        let mut both = a.clone();
        both.extend_from_slice(&b);

        let mut dec = FrameDecoder::new();
        // Push byte-by-byte: no frame until the last byte of the first frame.
        for byte in &a {
            dec.push(&[*byte]);
        }
        let first = dec.next_frame().unwrap().expect("first frame complete");
        let msg: ClientMessage = decode_message(&first).unwrap();
        assert!(matches!(msg, ClientMessage::Ping { seq: 1 }));
        assert!(dec.next_frame().unwrap().is_none());

        dec.push(&b);
        let second = dec.next_frame().unwrap().expect("second frame complete");
        let msg: ClientMessage = decode_message(&second).unwrap();
        assert!(matches!(msg, ClientMessage::Bye));
    }

    #[test]
    fn rejects_oversized_frames() {
        let mut dec = FrameDecoder::new();
        let huge = (MAX_FRAME_SIZE as u32 + 1).to_be_bytes();
        dec.push(&huge);
        assert!(matches!(
            dec.next_frame(),
            Err(FramingError::FrameTooLarge(_))
        ));
    }

    #[test]
    fn input_event_roundtrips() {
        let msg = ClientMessage::Input {
            event: InputEvent::PointerMove { x: 0.5, y: 0.25 },
        };
        let frame = frame_message(&msg).unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&frame);
        let payload = dec.next_frame().unwrap().unwrap();
        let out: ClientMessage = decode_message(&payload).unwrap();
        match out {
            ClientMessage::Input {
                event: InputEvent::PointerMove { x, y },
            } => {
                assert_eq!(x, 0.5);
                assert_eq!(y, 0.25);
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }
}
