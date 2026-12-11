//! H.264 encode/decode via Cisco OpenH264.
//!
//! Chosen for M1 because it is **BSD-2 licensed** (compatible with this
//! project's MIT license — note that x264 is GPL and must never be linked),
//! ships its source and builds everywhere with a plain C++ toolchain, and
//! provides both the encoder and the decoder behind one dependency.
//!
//! Hardware encoders (NVENC / AMF / QSV / VA-API / VideoToolbox) replace
//! this on a per-platform basis in M2+; the [`VideoEncoder`] seam is where.

use std::borrow::Cow;

use openh264::decoder::Decoder;
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, FrameType};
use openh264::formats::{BgraSliceU8, YUVBuffer, YUVSource};
use openh264::OpenH264API;

use super::{CodecError, CodecId, EncodedFrame, VideoDecoder, VideoEncoder};
use crate::capture::{Frame, PixelFormat};

/// Software H.264 encoder (OpenH264).
pub struct OpenH264Encoder {
    encoder: Encoder,
}

impl OpenH264Encoder {
    /// Request an IDR for the next encode (wall-clock refresh, not frame count).
    pub fn force_keyframe(&mut self) {
        self.encoder.force_intra_frame();
    }

    /// Create an encoder for screen-content streaming.
    ///
    /// * `fps` — target frame rate (signals rate control and timing)
    /// * `bitrate_bps` — requested bitrate in bits per second
    pub fn new(fps: u32, bitrate_bps: u32) -> Result<Self, CodecError> {
        let config = EncoderConfig::new()
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .bitrate(BitRate::from_bps(bitrate_bps));
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config)
            .map_err(|e| CodecError::EncodeFailed(e.to_string()))?;
        Ok(Self { encoder })
    }
}

impl VideoEncoder for OpenH264Encoder {
    fn codec(&self) -> CodecId {
        CodecId::H264
    }

    fn encode(&mut self, frame: &Frame) -> Result<Option<EncodedFrame>, CodecError> {
        let (w, h) = (frame.width as usize, frame.height as usize);
        if w == 0 || h == 0 {
            return Err(CodecError::EncodeFailed("zero-sized frame".into()));
        }

        // OpenH264 wants tightly packed BGRA; repack if the capture backend
        // padded the stride or produced RGBA instead.
        let packed: Cow<'_, [u8]> = if frame.format == PixelFormat::Bgra8 && frame.stride == w * 4 {
            Cow::Borrowed(&frame.data)
        } else {
            let mut tight = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                let row = &frame.data[y * frame.stride..];
                match frame.format {
                    PixelFormat::Bgra8 => tight.extend_from_slice(&row[..w * 4]),
                    PixelFormat::Rgba8 => {
                        for px in row[..w * 4].as_chunks::<4>().0 {
                            tight.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                        }
                    }
                }
            }
            Cow::Owned(tight)
        };

        let bgra = BgraSliceU8::new(&packed, (w, h));
        let yuv = YUVBuffer::from_rgb_source(bgra);
        let stream = self
            .encoder
            .encode(&yuv)
            .map_err(|e| CodecError::EncodeFailed(e.to_string()))?;

        let key_frame = !matches!(stream.frame_type(), FrameType::P);
        let data = stream.to_vec();
        if data.is_empty() {
            return Ok(None);
        }
        Ok(Some(EncodedFrame {
            codec: CodecId::H264,
            data,
            key_frame,
            pts_us: frame.timestamp_us,
        }))
    }
}

/// Software H.264 decoder (OpenH264).
pub struct OpenH264Decoder {
    decoder: Decoder,
}

impl OpenH264Decoder {
    pub fn new() -> Result<Self, CodecError> {
        let decoder = Decoder::new().map_err(|e| CodecError::DecodeFailed(e.to_string()))?;
        Ok(Self { decoder })
    }
}

impl VideoDecoder for OpenH264Decoder {
    fn codec(&self) -> CodecId {
        CodecId::H264
    }

    fn decode(&mut self, encoded: &EncodedFrame) -> Result<Frame, CodecError> {
        // A VideoFrame carries one access unit: possibly SPS/PPS + slice
        // NALs. Feed them one by one; only the slice NAL yields a picture.
        // Per the OpenH264 FAQ, individual bad packets are tolerated — only
        // "no picture at all" is an error.
        let mut out: Option<Frame> = None;
        for packet in openh264::nal_units(&encoded.data) {
            match self.decoder.decode(packet) {
                Ok(Some(yuv)) => {
                    let (w, h) = yuv.dimensions();
                    let mut rgb = vec![0u8; yuv.rgb8_len()];
                    yuv.write_rgb8(&mut rgb);
                    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
                    for px in rgb.as_chunks::<3>().0 {
                        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                    out = Some(Frame {
                        width: w as u32,
                        height: h as u32,
                        format: PixelFormat::Rgba8,
                        stride: w * 4,
                        data: rgba,
                        timestamp_us: encoded.pts_us,
                    });
                }
                Ok(None) => {}
                Err(_) => {} // transient decode error; keep going
            }
        }
        out.ok_or_else(|| CodecError::DecodeFailed("no picture in access unit".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_frame(b: u8, g: u8, r: u8, ts: u64) -> Frame {
        let (w, h) = (64u32, 48u32);
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            data.extend_from_slice(&[b, g, r, 255]);
        }
        Frame {
            width: w,
            height: h,
            format: PixelFormat::Bgra8,
            stride: w as usize * 4,
            data,
            timestamp_us: ts,
        }
    }

    #[test]
    fn encode_decode_roundtrip_preserves_geometry_and_color() {
        let mut encoder = OpenH264Encoder::new(30, 2_000_000).expect("encoder");
        let mut decoder = OpenH264Decoder::new().expect("decoder");

        let mut last: Option<Frame> = None;
        for i in 0..8 {
            let frame = solid_frame(0, 0, 255, i * 33_000); // BGRA red
            if let Some(encoded) = encoder.encode(&frame).expect("encode") {
                last = Some(decoder.decode(&encoded).expect("decode"));
            }
        }
        let out = last.expect("at least one decoded frame");
        assert_eq!((out.width, out.height), (64, 48));
        assert_eq!(out.format, PixelFormat::Rgba8);
        out.sanity_check().expect("valid geometry");

        // Center pixel should be red within H.264 tolerance.
        let cx = out.stride * 24 + 32 * 4;
        let [r, g, b, a] = [
            out.data[cx],
            out.data[cx + 1],
            out.data[cx + 2],
            out.data[cx + 3],
        ];
        assert!(
            r > 180 && g < 80 && b < 80 && a == 255,
            "pixel = {r},{g},{b},{a}"
        );
    }

    #[test]
    fn forced_refresh_is_independently_decodable() {
        let mut encoder = OpenH264Encoder::new(30, 4_000_000).unwrap();
        for i in 0..3 {
            encoder.encode(&solid_frame(0, 0, 255, i)).unwrap();
        }
        encoder.force_keyframe();
        let encoded = encoder
            .encode(&solid_frame(255, 0, 0, 1_000_000))
            .unwrap()
            .unwrap();
        assert!(encoded.key_frame);
        let mut fresh_decoder = OpenH264Decoder::new().unwrap();
        let frame = fresh_decoder.decode(&encoded).unwrap();
        assert_eq!((frame.width, frame.height), (64, 48));
        let center = 24 * frame.stride + 32 * 4;
        assert!(frame.data[center + 2] > 180 && frame.data[center] < 80);
    }

    #[test]
    fn p_frames_after_keyframe_decode() {
        let mut encoder = OpenH264Encoder::new(30, 4_000_000).expect("encoder");
        let mut decoder = OpenH264Decoder::new().expect("decoder");

        let mut key_seen = false;
        let mut p_seen = false;
        let mut frames_decoded = 0;
        for i in 0..16 {
            // Alternate two colors so inter-frames have something to do.
            let frame = if i % 2 == 0 {
                solid_frame(0, 0, 255, i * 33_000)
            } else {
                solid_frame(255, 0, 0, i * 33_000)
            };
            if let Some(encoded) = encoder.encode(&frame).expect("encode") {
                key_seen |= encoded.key_frame;
                p_seen |= !encoded.key_frame;
                decoder.decode(&encoded).expect("decode");
                frames_decoded += 1;
            }
        }
        assert!(key_seen, "expected at least one key frame");
        assert!(p_seen, "expected at least one inter frame");
        assert_eq!(frames_decoded, 16);
    }
}
