//! Video encode/decode abstraction.

pub mod openh264;
pub mod replay;

pub use openh264::{OpenH264Decoder, OpenH264Encoder};

use crate::capture::Frame;
use thiserror::Error;

/// Video codecs used by foss-rdp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecId {
    /// H.264 — the v0 codec: hardware-decodable everywhere, including phones.
    H264,
    /// AV1 — planned once client-side hardware decode is ubiquitous.
    Av1,
}

impl CodecId {
    /// Wire identifier used in [`crate::protocol`] messages.
    pub fn as_str(self) -> &'static str {
        match self {
            CodecId::H264 => "h264",
            CodecId::Av1 => "av1",
        }
    }
}

/// An encoded video frame ready for transport.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub codec: CodecId,
    pub data: Vec<u8>,
    pub key_frame: bool,
    /// Presentation timestamp in microseconds (monotonic per stream).
    pub pts_us: u64,
}

/// Encodes captured frames for the wire.
///
/// Implementations wrap hardware encoders (NVENC, AMF, QSV, VA-API,
/// VideoToolbox) and a software fallback. The encoder is expected to run
/// with low-latency settings: no B-frames, short GOP, bounded keyframe
/// interval — see `ARCHITECTURE.md` §4.
pub trait VideoEncoder: Send {
    fn codec(&self) -> CodecId;

    /// Encode one frame. Returns `Ok(None)` when the encoder buffered the
    /// frame (e.g. rate-control lookahead) and will emit it later.
    fn encode(&mut self, frame: &Frame) -> Result<Option<EncodedFrame>, CodecError>;
}

/// Decodes wire frames into drawable frames (client side).
pub trait VideoDecoder: Send {
    fn codec(&self) -> CodecId;

    /// Decode one encoded frame. Key frames must reset decoder state.
    fn decode(&mut self, encoded: &EncodedFrame) -> Result<Frame, CodecError>;
}

/// Codec failures.
#[derive(Debug, Error)]
pub enum CodecError {
    /// The backend exists as a seam but is not implemented yet.
    #[error("codec backend not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("encode failed: {0}")]
    EncodeFailed(String),
    #[error("decode failed: {0}")]
    DecodeFailed(String),
    #[error("unsupported codec: {0}")]
    Unsupported(String),
}
