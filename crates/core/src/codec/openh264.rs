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
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, UsageType,
};
use openh264::formats::{BgraSliceU8, RgbaSliceU8, YUVBuffer, YUVSource};
use openh264::OpenH264API;

use super::{CodecError, CodecId, EncodedFrame, VideoDecoder, VideoEncoder};
use crate::capture::{Frame, PixelFormat};

/// Software encode effort. Fast trades compression efficiency for CPU time;
/// neither preset changes the requested frame rate or enables hardware codecs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncoderPreset {
    #[default]
    Balanced,
    Fast,
}

/// Explicit software-codec usage; no hardware encoder or scheduling change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncoderUsage {
    #[default]
    Camera,
    Screen,
}
impl std::str::FromStr for EncoderUsage {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "camera" => Ok(Self::Camera),
            "screen" => Ok(Self::Screen),
            _ => Err("encoder usage must be camera or screen"),
        }
    }
}
impl EncoderUsage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Screen => "screen",
        }
    }
}
/// Requested OpenH264 internal thread setting. This does not prove effective
/// parallelism: effective workers also depend on slice settings and geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncoderThreads {
    #[default]
    Auto,
    One,
    Two,
    Four,
}
impl std::str::FromStr for EncoderThreads {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "1" => Ok(Self::One),
            "2" => Ok(Self::Two),
            "4" => Ok(Self::Four),
            _ => Err("encoder threads must be auto, 1, 2 or 4"),
        }
    }
}
impl EncoderThreads {
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::One => "1",
            Self::Two => "2",
            Self::Four => "4",
        }
    }
    fn count(self) -> u16 {
        match self {
            Self::Auto => 0,
            Self::One => 1,
            Self::Two => 2,
            Self::Four => 4,
        }
    }
}
/// Bounded fixed-slice experiment; single preserves the upstream default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncoderSlices {
    #[default]
    Single,
    Two,
    Four,
}
impl std::str::FromStr for EncoderSlices {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "single" => Ok(Self::Single),
            "2" => Ok(Self::Two),
            "4" => Ok(Self::Four),
            _ => Err("encoder slices must be single, 2 or 4"),
        }
    }
}
impl EncoderSlices {
    pub fn name(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Two => "2",
            Self::Four => "4",
        }
    }
}
/// Codec-internal rate-control skips, independent of unchanged capture or
/// stale-frame congestion dropping. Enabled preserves the legacy default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncoderFrameSkip {
    #[default]
    Enabled,
    Disabled,
}
impl std::str::FromStr for EncoderFrameSkip {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "enabled" => Ok(Self::Enabled),
            "disabled" => Ok(Self::Disabled),
            _ => Err("encoder frame skip must be enabled or disabled"),
        }
    }
}
impl EncoderFrameSkip {
    pub fn name(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncoderTuning {
    pub usage: EncoderUsage,
    pub threads: EncoderThreads,
    pub slices: EncoderSlices,
    pub frame_skip: EncoderFrameSkip,
}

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
        Self::with_preset(fps, bitrate_bps, EncoderPreset::Balanced)
    }

    pub fn with_preset(
        fps: u32,
        bitrate_bps: u32,
        preset: EncoderPreset,
    ) -> Result<Self, CodecError> {
        Self::with_tuning(fps, bitrate_bps, preset, EncoderTuning::default())
    }
    pub fn with_tuning(
        fps: u32,
        bitrate_bps: u32,
        preset: EncoderPreset,
        tuning: EncoderTuning,
    ) -> Result<Self, CodecError> {
        let config = EncoderConfig::new()
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .bitrate(BitRate::from_bps(bitrate_bps))
            .usage_type(match tuning.usage {
                EncoderUsage::Camera => UsageType::CameraVideoRealTime,
                EncoderUsage::Screen => UsageType::ScreenContentRealTime,
            })
            .num_threads(tuning.threads.count())
            .skip_frames(tuning.frame_skip == EncoderFrameSkip::Enabled)
            .complexity(match preset {
                EncoderPreset::Balanced => Complexity::Medium,
                EncoderPreset::Fast => Complexity::Low,
            });
        let config = match tuning.slices {
            EncoderSlices::Single => config,
            EncoderSlices::Two => config.fixed_slice_count(std::num::NonZeroU16::new(2).unwrap()),
            EncoderSlices::Four => config.fixed_slice_count(std::num::NonZeroU16::new(4).unwrap()),
        };
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config)
            .map_err(|e| CodecError::EncodeFailed(e.to_string()))?;
        Ok(Self { encoder })
    }
}

/// Reusable I420 input populated with resized RGB bands. The same color
/// converter as the regular encoder path writes directly into its final planes.
pub struct PreparedI420(YUVBuffer);

impl PreparedI420 {
    pub fn new(width: usize, height: usize) -> Self {
        Self(YUVBuffer::new(width, height))
    }

    /// Tight Y, U and V planes, in wire order for the external encoder.
    pub fn planes(&self) -> [&[u8]; 3] {
        [self.0.y(), self.0.u(), self.0.v()]
    }

    pub fn write_rgb_rows(
        &mut self,
        first_row: usize,
        rows: &[u8],
        height: usize,
        format: PixelFormat,
    ) {
        let dimensions = (self.0.dimensions().0, height);
        match format {
            PixelFormat::Bgra8 | PixelFormat::Bgrx8 => self
                .0
                .write_rgb8_rows(first_row, BgraSliceU8::new(rows, dimensions)),
            PixelFormat::Rgba8 | PixelFormat::Rgbx8 => self
                .0
                .write_rgb8_rows(first_row, RgbaSliceU8::new(rows, dimensions)),
        }
    }
}

impl OpenH264Encoder {
    pub fn encode_prepared(
        &mut self,
        input: &PreparedI420,
        timestamp_us: u64,
    ) -> Result<Option<EncodedFrame>, CodecError> {
        self.encode_yuv(&input.0, timestamp_us)
    }

    fn encode_yuv(
        &mut self,
        input: &YUVBuffer,
        timestamp_us: u64,
    ) -> Result<Option<EncodedFrame>, CodecError> {
        let stream = self
            .encoder
            .encode(input)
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
            pts_us: timestamp_us,
        }))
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
        let packed: Cow<'_, [u8]> =
            if matches!(frame.format, PixelFormat::Bgra8 | PixelFormat::Bgrx8)
                && frame.stride == w * 4
            {
                Cow::Borrowed(&frame.data)
            } else {
                let mut tight = Vec::with_capacity(w * h * 4);
                for y in 0..h {
                    let row = &frame.data[y * frame.stride..];
                    match frame.format {
                        PixelFormat::Bgra8 | PixelFormat::Bgrx8 => {
                            tight.extend_from_slice(&row[..w * 4])
                        }
                        PixelFormat::Rgba8 | PixelFormat::Rgbx8 => {
                            for px in row[..w * 4].as_chunks::<4>().0 {
                                tight.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                            }
                        }
                    }
                }
                Cow::Owned(tight)
            };

        let bgra = BgraSliceU8::new(&packed, (w, h));
        // The generic RGBSource path performs per-pixel floating-point
        // access. The contiguous BGRA path uses the wrapper's optimized
        // RGB8/SIMD conversion with the same I420 output contract.
        let yuv = YUVBuffer::from_bgra8_source(bgra);
        self.encode_yuv(&yuv, frame.timestamp_us)
    }
}

/// Software H.264 decoder (OpenH264).
pub struct OpenH264Decoder {
    decoder: Decoder,
}

/// Owned, tightly packed decoder output for shader presentation. This is
/// separate from `Frame`: capture/FFI contracts remain RGBA/BGRA only.
#[derive(Clone, Debug)]
pub struct Yuv420Frame {
    pub width: usize,
    pub height: usize,
    pub planes: [Vec<u8>; 3],
    pub timestamp_us: u64,
}

impl OpenH264Decoder {
    /// Software decode without CPU RGB conversion. Copy visible rows before
    /// the next decoder call invalidates OpenH264's borrowed output buffers.
    pub fn decode_yuv(&mut self, encoded: &EncodedFrame) -> Result<Yuv420Frame, CodecError> {
        let mut out = None;
        for packet in openh264::nal_units(&encoded.data) {
            if let Ok(Some(yuv)) = self.decoder.decode(packet) {
                let (width, height) = yuv.dimensions();
                let strides = yuv.strides();
                let planes = [
                    (yuv.y(), strides.0, width, height),
                    (yuv.u(), strides.1, width.div_ceil(2), height.div_ceil(2)),
                    (yuv.v(), strides.2, width.div_ceil(2), height.div_ceil(2)),
                ]
                .map(|(data, stride, w, h)| {
                    let mut plane = Vec::with_capacity(w * h);
                    for row in 0..h {
                        plane.extend_from_slice(&data[row * stride..row * stride + w]);
                    }
                    plane
                });
                out = Some(Yuv420Frame {
                    width,
                    height,
                    planes,
                    timestamp_us: encoded.pts_us,
                });
            }
        }
        out.ok_or_else(|| CodecError::DecodeFailed("no picture in access unit".into()))
    }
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
                    // Convert directly into the client/mailbox/FFI format. The
                    // former RGB24 intermediate allocated another full image
                    // and expanded every pixel in a second scalar pass.
                    let mut rgba = vec![0u8; w * h * 4];
                    yuv.write_rgba8(&mut rgba);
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

    #[test]
    fn prepared_rgb_bands_match_whole_frame_i420_conversion() {
        let (width, height) = (66, 18);
        let bytes: Vec<_> = (0..width * height * 4).map(|n| (n * 23) as u8).collect();
        for format in [
            PixelFormat::Bgra8,
            PixelFormat::Rgba8,
            PixelFormat::Bgrx8,
            PixelFormat::Rgbx8,
        ] {
            let expected = match format {
                PixelFormat::Bgra8 | PixelFormat::Bgrx8 => {
                    YUVBuffer::from_bgra8_source(BgraSliceU8::new(&bytes, (width, height)))
                }
                PixelFormat::Rgba8 | PixelFormat::Rgbx8 => {
                    YUVBuffer::from_rgba8_source(RgbaSliceU8::new(&bytes, (width, height)))
                }
            };
            let mut prepared = PreparedI420::new(width, height);
            let split = width * 4 * 16;
            prepared.write_rgb_rows(0, &bytes[..split], 16, format);
            prepared.write_rgb_rows(16, &bytes[split..], 2, format);
            assert_eq!(prepared.0.y(), expected.y());
            assert_eq!(prepared.0.u(), expected.u());
            assert_eq!(prepared.0.v(), expected.v());
        }
    }

    #[test]
    fn owned_yuv_matches_rgba_and_survives_decoder_reuse() {
        let mut encoder = OpenH264Encoder::new(60, 2_000_000).unwrap();
        let encoded = encoder
            .encode(&solid_frame(30, 80, 170, 123))
            .unwrap()
            .unwrap();
        let mut decoder = OpenH264Decoder::new().unwrap();
        let frame = decoder.decode_yuv(&encoded).unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.timestamp_us),
            (64, 48, 123)
        );
        assert_eq!(
            frame.planes.iter().map(Vec::len).collect::<Vec<_>>(),
            [64 * 48, 32 * 24, 32 * 24]
        );
        let saved = frame.planes.clone();
        let _ = decoder.decode_yuv(&encoded).unwrap();
        drop(decoder);
        assert_eq!(frame.planes, saved);
        let rgba = OpenH264Decoder::new().unwrap().decode(&encoded).unwrap();
        // Independent limited-range BT.601 conversion checks U/V ordering.
        let y = (f32::from(frame.planes[0][0]) - 16.0) * 255.0 / 219.0;
        let u = (f32::from(frame.planes[1][0]) - 128.0) * 255.0 / 224.0;
        let v = (f32::from(frame.planes[2][0]) - 128.0) * 255.0 / 224.0;
        for (expected, actual) in [
            y + 1.402 * v,
            y - 0.344136 * u - 0.714136 * v,
            y + 1.772 * u,
        ]
        .into_iter()
        .zip(&rgba.data[..3])
        {
            assert!((expected.clamp(0.0, 255.0) - f32::from(*actual)).abs() < 3.0);
        }
        assert!(OpenH264Decoder::new()
            .unwrap()
            .decode_yuv(&EncodedFrame {
                data: vec![],
                ..encoded
            })
            .is_err());
    }

    #[test]
    fn disabled_codec_skipping_delivers_each_input_and_refresh() {
        assert_eq!(EncoderFrameSkip::default(), EncoderFrameSkip::Enabled);
        for skip in [EncoderFrameSkip::Enabled, EncoderFrameSkip::Disabled] {
            assert_eq!(skip.name().parse::<EncoderFrameSkip>().unwrap(), skip);
        }
        for bad in ["0", "false", "off", "", "auto"] {
            assert!(bad.parse::<EncoderFrameSkip>().is_err());
        }
        for (threads, slices) in [
            (EncoderThreads::Auto, EncoderSlices::Single),
            (EncoderThreads::Two, EncoderSlices::Two),
        ] {
            let mut encoder = OpenH264Encoder::with_tuning(
                120,
                100_000,
                EncoderPreset::Balanced,
                EncoderTuning {
                    threads,
                    slices,
                    frame_skip: EncoderFrameSkip::Disabled,
                    ..EncoderTuning::default()
                },
            )
            .unwrap();
            let mut decoder = OpenH264Decoder::new().unwrap();
            for i in 0..12 {
                let mut frame = solid_frame(i * 17, i * 13, i * 11, u64::from(i) * 8333);
                frame.width = 320;
                frame.height = 192;
                frame.stride = 1280;
                frame.data = [i * 17, i * 13, i * 11, 255].repeat(320 * 192);
                if i == 6 {
                    encoder.force_keyframe();
                }
                let encoded = encoder
                    .encode(&frame)
                    .unwrap()
                    .expect("no codec-internal skip");
                let decoded = decoder.decode(&encoded).unwrap();
                assert_eq!(
                    (decoded.width, decoded.height, decoded.timestamp_us),
                    (320, 192, frame.timestamp_us)
                );
                if i == 6 {
                    assert!(encoded.key_frame);
                    OpenH264Decoder::new().unwrap().decode(&encoded).unwrap();
                }
            }
        }
    }

    #[test]
    fn fixed_slices_decode_refresh_and_reconfigure_geometry() {
        for slices in [EncoderSlices::Two, EncoderSlices::Four] {
            assert_eq!(slices.name().parse::<EncoderSlices>().unwrap(), slices);
            let mut encoder = OpenH264Encoder::with_tuning(
                120,
                8_000_000,
                EncoderPreset::Balanced,
                EncoderTuning {
                    threads: EncoderThreads::Four,
                    slices,
                    ..EncoderTuning::default()
                },
            )
            .unwrap();
            for (width, height) in [(640u32, 368u32), (1280, 720)] {
                let mut frame = solid_frame(30, 80, 170, 456);
                frame.width = width;
                frame.height = height;
                frame.stride = width as usize * 4;
                frame.data = [30, 80, 170, 255].repeat(width as usize * height as usize);
                let mut decoder = OpenH264Decoder::new().unwrap();
                for i in 0..3 {
                    if i == 2 {
                        encoder.force_keyframe();
                    }
                    let encoded = encoder.encode(&frame).unwrap().unwrap();
                    let decoded = decoder.decode(&encoded).unwrap();
                    assert_eq!(
                        (decoded.width, decoded.height, decoded.timestamp_us),
                        (width, height, 456)
                    );
                    let count = encoded
                        .data
                        .windows(4)
                        .filter(|w| w[..3] == [0, 0, 1] && matches!(w[3] & 31, 1 | 5))
                        .count();
                    assert_eq!(count, if slices == EncoderSlices::Two { 2 } else { 4 });
                    if i == 2 {
                        assert!(encoded.key_frame);
                        OpenH264Decoder::new().unwrap().decode(&encoded).unwrap();
                    }
                }
            }
        }
        for s in ["0", "1", "3", "auto", "-1", ""] {
            assert!(s.parse::<EncoderSlices>().is_err());
        }
    }

    #[test]
    fn tuning_defaults_parsing_and_codec_refresh() {
        assert_eq!(
            EncoderTuning::default(),
            EncoderTuning {
                usage: EncoderUsage::Camera,
                threads: EncoderThreads::Auto,
                slices: EncoderSlices::Single,
                frame_skip: EncoderFrameSkip::Enabled
            }
        );
        assert!("other".parse::<EncoderUsage>().is_err());
        for s in ["0", "3", "-1", "65536", ""] {
            assert!(s.parse::<EncoderThreads>().is_err());
        }
        for usage in [EncoderUsage::Camera, EncoderUsage::Screen] {
            for threads in [
                EncoderThreads::Auto,
                EncoderThreads::One,
                EncoderThreads::Two,
            ] {
                assert_eq!(usage.name().parse::<EncoderUsage>().unwrap(), usage);
                assert_eq!(threads.name().parse::<EncoderThreads>().unwrap(), threads);
                let mut encoder = OpenH264Encoder::with_tuning(
                    120,
                    8_000_000,
                    EncoderPreset::Balanced,
                    EncoderTuning {
                        usage,
                        threads,
                        ..EncoderTuning::default()
                    },
                )
                .unwrap();
                let frame = solid_frame(30, 80, 170, 456);
                let mut decoder = OpenH264Decoder::new().unwrap();
                for index in 0..4 {
                    if index == 3 {
                        encoder.force_keyframe();
                    }
                    let encoded = encoder.encode(&frame).unwrap().unwrap();
                    let decoded = decoder.decode(&encoded).unwrap();
                    assert_eq!(
                        (decoded.width, decoded.height, decoded.timestamp_us),
                        (64, 48, 456)
                    );
                    if index == 3 {
                        assert!(encoded.key_frame);
                        OpenH264Decoder::new().unwrap().decode(&encoded).unwrap();
                    }
                }
            }
        }
        let frame = solid_frame(30, 80, 170, 123);
        let old = OpenH264Encoder::new(120, 8_000_000)
            .unwrap()
            .encode(&frame)
            .unwrap()
            .unwrap();
        // Independent pre-tuning configuration protects the actual legacy
        // defaults, not just two constructors that delegate to the same code.
        let mut legacy = Encoder::with_api_config(
            OpenH264API::from_source(),
            EncoderConfig::new()
                .max_frame_rate(FrameRate::from_hz(120.0))
                .bitrate(BitRate::from_bps(8_000_000))
                .complexity(Complexity::Medium),
        )
        .unwrap();
        let yuv = YUVBuffer::from_bgra8_source(BgraSliceU8::new(&frame.data, (64, 48)));
        let explicit = legacy.encode(&yuv).unwrap().to_vec();
        assert_eq!(old.data, explicit);
    }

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
    fn patterned_frame(w: u32, h: u32) -> Frame {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[
                    ((x / 8 * 37 + y / 8 * 13) % 256) as u8,
                    ((x / 8 * 17 + y / 8 * 53) % 256) as u8,
                    ((x / 8 * 71 + y / 8 * 29) % 256) as u8,
                    255,
                ]);
            }
        }
        Frame {
            width: w,
            height: h,
            stride: w as usize * 4,
            format: PixelFormat::Bgra8,
            data,
            timestamp_us: 987654,
        }
    }

    // Retain the previous conversion only as a test/reference path, never as
    // a runtime switch or a second shipping decoder implementation.
    fn legacy_rgba(yuv: &openh264::decoder::DecodedYUV<'_>) -> Vec<u8> {
        let mut rgb = vec![0u8; yuv.rgb8_len()];
        yuv.write_rgb8(&mut rgb);
        let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
        for px in rgb.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        rgba
    }

    #[test]
    fn direct_rgba_matches_legacy_colors_alpha_stride_and_resolution_changes() {
        let mut actual = OpenH264Decoder::new().unwrap();
        let mut reference = Decoder::new().unwrap();
        // 66-wide exercises the non-eight-pixel SIMD fallback and padded
        // decoder planes. New SPS/IDR units change dimensions on one decoder.
        for (w, h) in [(64, 48), (66, 50), (128, 72), (64, 48)] {
            let mut encoder = OpenH264Encoder::new(120, 8_000_000).unwrap();
            for _ in 0..3 {
                let encoded = encoder.encode(&patterned_frame(w, h)).unwrap().unwrap();
                let frame = actual.decode(&encoded).unwrap();
                frame.sanity_check().unwrap();
                assert_eq!(
                    (frame.width, frame.height, frame.stride),
                    (w, h, w as usize * 4)
                );
                assert_eq!(frame.timestamp_us, 987654);
                assert_eq!(frame.format, PixelFormat::Rgba8);
                let mut expected = None;
                for packet in openh264::nal_units(&encoded.data) {
                    if let Some(yuv) = reference.decode(packet).unwrap() {
                        expected = Some(legacy_rgba(&yuv));
                    }
                }
                let expected = expected.unwrap();
                assert_eq!(frame.data.len(), expected.len());
                for (a, b) in frame
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(expected.as_chunks::<4>().0)
                {
                    assert_eq!(a[3], 255);
                    for channel in 0..3 {
                        assert!(
                            a[channel].abs_diff(b[channel]) <= 1,
                            "RGBA channel mismatch {a:?} vs {b:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "release-only conversion cost comparison; not a throughput gate"]
    fn compare_direct_and_legacy_rgba_conversion_cost() {
        if cfg!(debug_assertions) {
            return;
        }
        let mut encoder = OpenH264Encoder::new(120, 8_000_000).unwrap();
        let encoded = encoder
            .encode(&patterned_frame(1280, 720))
            .unwrap()
            .unwrap();
        let mut decoder = Decoder::new().unwrap();
        for packet in openh264::nal_units(&encoded.data) {
            let Some(yuv) = decoder.decode(packet).unwrap() else {
                continue;
            };
            let mut legacy = std::time::Duration::ZERO;
            let mut direct = std::time::Duration::ZERO;
            // Alternate order over rounds, include allocation in both paths.
            for round in 0..6 {
                for path in [round % 2, (round + 1) % 2] {
                    let start = std::time::Instant::now();
                    for _ in 0..25 {
                        if path == 0 {
                            std::hint::black_box(legacy_rgba(std::hint::black_box(&yuv)));
                        } else {
                            let mut rgba = vec![0; 1280 * 720 * 4];
                            std::hint::black_box(&yuv).write_rgba8(&mut rgba);
                            std::hint::black_box(rgba);
                        }
                    }
                    if path == 0 {
                        legacy += start.elapsed();
                    } else {
                        direct += start.elapsed();
                    }
                }
            }
            println!(
                "RGBA_CONVERSION_COMPARISON legacy_mean_us={:.1} direct_mean_us={:.1} iterations=150 width=1280 height=720",
                legacy.as_secs_f64() * 1e6 / 150.0,
                direct.as_secs_f64() * 1e6 / 150.0
            );
        }
    }
    #[test]
    fn contiguous_bgra_yuv_matches_generic_reference() {
        for (w, h) in [(2, 2), (66, 50), (128, 72)] {
            let frame = patterned_frame(w, h);
            let source = BgraSliceU8::new(&frame.data, (w as usize, h as usize));
            let reference = YUVBuffer::from_rgb_source(source);
            let optimized = YUVBuffer::from_bgra8_source(BgraSliceU8::new(
                &frame.data,
                (w as usize, h as usize),
            ));
            for (a, b) in [
                (reference.y(), optimized.y()),
                (reference.u(), optimized.u()),
                (reference.v(), optimized.v()),
            ] {
                assert_eq!(a.len(), b.len());
                for (&old, &new) in a.iter().zip(b) {
                    assert!(old.abs_diff(new) <= 1, "YUV mismatch {old} vs {new}");
                }
            }
        }
    }

    #[test]
    fn encoder_repack_preserves_rgba_and_padded_bgra_colors() {
        for format in [PixelFormat::Bgra8, PixelFormat::Rgba8] {
            let mut frame = patterned_frame(66, 50);
            let tight = frame.data.clone();
            frame.stride += 12;
            frame.format = format;
            frame.data = vec![0xA5; frame.stride * frame.height as usize];
            for (source, dest) in tight
                .as_chunks::<264>()
                .0
                .iter()
                .zip(frame.data.chunks_exact_mut(frame.stride))
            {
                dest[..66 * 4].copy_from_slice(source);
                if format == PixelFormat::Rgba8 {
                    for pixel in dest[..66 * 4].as_chunks_mut::<4>().0 {
                        pixel.swap(0, 2);
                    }
                }
            }
            let mut a = OpenH264Encoder::new(120, 8_000_000).unwrap();
            let mut b = OpenH264Encoder::new(120, 8_000_000).unwrap();
            let encoded_a = a.encode(&patterned_frame(66, 50)).unwrap().unwrap();
            let encoded_b = b.encode(&frame).unwrap().unwrap();
            let decoded_a = OpenH264Decoder::new().unwrap().decode(&encoded_a).unwrap();
            let decoded_b = OpenH264Decoder::new().unwrap().decode(&encoded_b).unwrap();
            assert_eq!(decoded_a.data, decoded_b.data);
        }
    }

    #[test]
    #[ignore = "release-only encoder preparation/native encode comparison"]
    fn compare_encoder_preparation_and_native_cost() {
        if cfg!(debug_assertions) {
            return;
        }
        let frame = patterned_frame(1280, 720);
        let mut generic = std::time::Duration::ZERO;
        let mut contiguous = std::time::Duration::ZERO;
        for round in 0..6 {
            for path in [round % 2, (round + 1) % 2] {
                let start = std::time::Instant::now();
                for _ in 0..25 {
                    let source = BgraSliceU8::new(std::hint::black_box(&frame.data), (1280, 720));
                    let yuv = if path == 0 {
                        YUVBuffer::from_rgb_source(source)
                    } else {
                        YUVBuffer::from_bgra8_source(source)
                    };
                    drop(std::hint::black_box(yuv));
                }
                if path == 0 {
                    generic += start.elapsed();
                } else {
                    contiguous += start.elapsed();
                }
            }
        }
        let yuv = YUVBuffer::from_bgra8_source(BgraSliceU8::new(&frame.data, (1280, 720)));
        let mut encoder = Encoder::with_api_config(
            OpenH264API::from_source(),
            EncoderConfig::new()
                .max_frame_rate(FrameRate::from_hz(120.0))
                .bitrate(BitRate::from_bps(8_000_000)),
        )
        .unwrap();
        let mut alternate = patterned_frame(1280, 720);
        for pixel in alternate.data.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let alternate_yuv =
            YUVBuffer::from_bgra8_source(BgraSliceU8::new(&alternate.data, (1280, 720)));
        let start = std::time::Instant::now();
        for index in 0..150 {
            let source = if index % 2 == 0 { &yuv } else { &alternate_yuv };
            std::hint::black_box(encoder.encode(source).unwrap().to_vec());
        }
        println!(
            "ENCODER_COST_COMPARISON generic_prepare_mean_us={:.1} contiguous_prepare_mean_us={:.1} native_encode_alternating_mean_us={:.1} iterations=150 width=1280 height=720",
            generic.as_secs_f64() * 1e6 / 150.0,
            contiguous.as_secs_f64() * 1e6 / 150.0,
            start.elapsed().as_secs_f64() * 1e6 / 150.0
        );
    }
    #[test]
    fn fast_preset_preserves_interframes_and_forced_refresh() {
        let mut encoder =
            OpenH264Encoder::with_preset(120, 8_000_000, EncoderPreset::Fast).unwrap();
        let mut decoder = OpenH264Decoder::new().unwrap();
        let mut p_frames = 0;
        for index in 0..12 {
            let frame = patterned_frame(128, 72);
            let encoded = encoder.encode(&frame).unwrap().unwrap();
            p_frames += usize::from(!encoded.key_frame);
            let decoded = decoder.decode(&encoded).unwrap();
            assert_eq!(
                (decoded.width, decoded.height, decoded.timestamp_us),
                (128, 72, frame.timestamp_us)
            );
            assert!(decoded
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[3] == 255));
            if index == 11 {
                encoder.force_keyframe();
                let key = encoder.encode(&frame).unwrap().unwrap();
                assert!(key.key_frame);
                OpenH264Decoder::new().unwrap().decode(&key).unwrap();
            }
        }
        assert!(p_frames > 0);
    }

    #[test]
    #[ignore = "release-only encode effort/bytes/quality comparison"]
    fn compare_software_encoder_presets() {
        if cfg!(debug_assertions) {
            return;
        }
        let mut frames = Vec::new();
        for index in 0..12 {
            let mut frame = patterned_frame(1280, 720);
            frame.data.rotate_left(index * 160 * 4);
            frame.timestamp_us = index as u64 * 8333;
            frames.push(frame);
        }
        // Same synthetic frame sequence, alternating preset order. Include
        // preparation, codec and compressed allocation, exclude validation.
        for round in 0..4 {
            let presets = if round % 2 == 0 {
                [EncoderPreset::Balanced, EncoderPreset::Fast]
            } else {
                [EncoderPreset::Fast, EncoderPreset::Balanced]
            };
            for preset in presets {
                let mut encoder = OpenH264Encoder::with_preset(120, 8_000_000, preset).unwrap();
                let mut decoder = OpenH264Decoder::new().unwrap();
                let mut elapsed = std::time::Duration::ZERO;
                let mut bytes = 0;
                let mut error = 0u64;
                let mut count = 0u64;
                let mut skipped = 0;
                let mut decoded_frames = 0;
                for frame in &frames {
                    let start = std::time::Instant::now();
                    let encoded = encoder.encode(frame).unwrap();
                    elapsed += start.elapsed();
                    let Some(encoded) = encoded else {
                        skipped += 1;
                        continue;
                    };
                    bytes += encoded.data.len();
                    let decoded = decoder.decode(&encoded).unwrap();
                    decoded_frames += 1;
                    assert_eq!((decoded.width, decoded.height), (1280, 720));
                    for (bgra, rgba) in frame
                        .data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(decoded.data.as_chunks::<4>().0)
                    {
                        error += u64::from(bgra[0].abs_diff(rgba[2]))
                            + u64::from(bgra[1].abs_diff(rgba[1]))
                            + u64::from(bgra[2].abs_diff(rgba[0]));
                        count += 3;
                        assert_eq!(rgba[3], 255);
                    }
                }
                assert!(
                    decoded_frames >= 2,
                    "preset did not produce enough decodable frames"
                );
                let mae = error as f64 / count as f64;
                assert!(mae < 35.0, "synthetic color fidelity regression: {mae}");
                println!(
                    "ENCODER_PRESET_COMPARISON preset={preset:?} round={round} mean_encode_us={:.1} bytes={bytes} rgb_mae={mae:.3} decoded_frames={decoded_frames} skipped_inputs={skipped} inputs=12 width=1280 height=720",
                    elapsed.as_secs_f64() * 1e6 / 12.0
                );
            }
        }
    }
}
