//! Fit capture pixels to OpenH264's coded-size limits, independently of input.

use foss_rdp_core::capture::{CaptureError, Frame, PixelFormat};

pub(super) struct FrameScale {
    source: (u32, u32),
    output: (u32, u32),
    columns: Vec<Sample>,
    rows: Vec<Sample>,
    buffer: Frame,
}

#[derive(Clone, Copy)]
struct Sample {
    first: usize,
    second: usize,
    fraction: u32,
}

impl FrameScale {
    pub(super) fn new(source: (u32, u32)) -> Result<Self, String> {
        let (width, height) = source;
        if width < 2 || height < 2 {
            return Err(format!("capture {width}x{height} is too small for H.264"));
        }
        // Same limits as the vendored encoder, oriented to match the source.
        let (max_w, max_h) = if width >= height {
            (3840_u64, 2160_u64)
        } else {
            (2160, 3840)
        };
        let (w, h) = (u64::from(width), u64::from(height));
        let (w, h) = if w <= max_w && h <= max_h {
            (w, h)
        } else if max_w * h <= max_h * w {
            (max_w, h * max_w / w)
        } else {
            (w * max_h / h, max_h)
        };
        // I420 has 2x2 chroma samples. Round down, never upscale.
        let output = (w as u32 & !1, h as u32 & !1);
        if output.0 == 0 || output.1 == 0 {
            return Err(format!(
                "capture {width}x{height} cannot fit an even H.264 frame"
            ));
        }
        let (columns, rows) = if output == source {
            (Vec::new(), Vec::new())
        } else {
            (samples(width, output.0), samples(height, output.1))
        };
        Ok(Self {
            source,
            output,
            columns,
            rows,
            buffer: Frame {
                width: output.0,
                height: output.1,
                format: PixelFormat::Bgra8,
                stride: output.0 as usize * 4,
                data: Vec::new(),
                timestamp_us: 0,
            },
        })
    }

    pub(super) fn output(&self) -> (u32, u32) {
        self.output
    }

    pub(super) fn frame<'a>(&'a mut self, frame: &'a Frame) -> Result<&'a Frame, CaptureError> {
        if (frame.width, frame.height) != self.source {
            return Err(CaptureError::Failed(
                "capture geometry changed; fresh authorization required".into(),
            ));
        }
        frame.sanity_check()?;
        if self.output == self.source {
            return Ok(frame);
        }
        self.buffer.format = frame.format;
        self.buffer.timestamp_us = frame.timestamp_us;
        self.buffer
            .data
            .resize(self.buffer.stride * self.rows.len(), 0);
        for (row, y) in self
            .buffer
            .data
            .chunks_exact_mut(self.buffer.stride)
            .zip(&self.rows)
        {
            let top = frame.data[y.first * frame.stride..][..frame.stride]
                .as_chunks::<4>()
                .0;
            let bottom = frame.data[y.second * frame.stride..][..frame.stride]
                .as_chunks::<4>()
                .0;
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(&self.columns) {
                let a = u32::from_le_bytes(top[x.first]);
                let b = u32::from_le_bytes(top[x.second]);
                let c = u32::from_le_bytes(bottom[x.first]);
                let d = u32::from_le_bytes(bottom[x.second]);
                *pixel = interpolate(a, b, c, d, x.fraction, y.fraction).to_le_bytes();
            }
        }
        Ok(&self.buffer)
    }
}

// Fixed-point bilinear weights sample at pixel centers, not padded row edges.
fn samples(source: u32, output: u32) -> Vec<Sample> {
    (0..u64::from(output))
        .map(|index| {
            let position =
                ((2 * index + 1) * u64::from(source) * 128 / u64::from(output)).saturating_sub(128);
            let first = (position >> 8) as usize;
            Sample {
                first,
                second: (first + 1).min(source as usize - 1),
                fraction: (position & 255) as u32,
            }
        })
        .collect()
}

// Keep two channels per u64 in non-overlapping 32-bit lanes. The largest
// intermediate is 255 * 256 * 256 plus rounding, so neither lane carries into
// its neighbour. This is the scalar bilinear result with one final rounding.
fn interpolate(a: u32, b: u32, c: u32, d: u32, x: u32, y: u32) -> u32 {
    fn lanes(pixel: u32) -> u64 {
        u64::from(pixel & 255) | (u64::from(pixel & 0x00ff_0000) << 16)
    }
    fn mix(a: u64, b: u64, fraction: u32) -> u64 {
        a * u64::from(256 - fraction) + b * u64::from(fraction)
    }
    let pair = |a, b, c, d| {
        let top = mix(lanes(a), lanes(b), x);
        let bottom = mix(lanes(c), lanes(d), x);
        let rounded = (mix(top, bottom, y) + 0x0000_8000_0000_8000) >> 16;
        (rounded as u32 & 255) | ((rounded >> 16) as u32 & 0x00ff_0000)
    };
    pair(a, b, c, d) | (pair(a >> 8, b >> 8, c >> 8, d >> 8) << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_landscape_portrait_square_and_odd_capture_without_upscaling() {
        for (input, expected) in [
            ((3840, 2400), (3456, 2160)),
            ((2400, 3840), (2160, 3456)),
            ((5120, 1440), (3840, 1080)),
            ((4096, 4096), (2160, 2160)),
            ((3840, 2160), (3840, 2160)),
            ((721, 481), (720, 480)),
            ((1280, 720), (1280, 720)),
        ] {
            assert_eq!(FrameScale::new(input).unwrap().output(), expected);
        }
        assert!(FrameScale::new((0, 2400)).is_err());
        assert!(FrameScale::new((u32::MAX, 2)).is_err());
    }

    #[test]
    fn bilinear_scaling_preserves_format_timestamp_and_ignores_padding() {
        for format in [PixelFormat::Rgba8, PixelFormat::Bgra8] {
            let mut scaler = FrameScale::new((3, 2)).unwrap();
            let frame = Frame {
                width: 3,
                height: 2,
                stride: 16,
                format,
                timestamp_us: 123,
                data: [
                    0, 40, 80, 255, 40, 80, 120, 255, 80, 120, 160, 255, 255, 255, 255, 255,
                ]
                .repeat(2),
            };
            let out = scaler.frame(&frame).unwrap();
            assert_eq!((out.width, out.height, out.stride), (2, 2, 8));
            assert_eq!((out.format, out.timestamp_us), (format, 123));
            assert_eq!(out.data, [10, 50, 90, 255, 70, 110, 150, 255].repeat(2));
            let mut invalid = frame.clone();
            invalid.data.truncate(4);
            assert!(scaler.frame(&invalid).is_err());
            invalid.width = 2;
            assert!(scaler.frame(&invalid).is_err());
        }
    }

    #[test]
    fn packed_lanes_match_independent_channels_and_rounding() {
        let mut random = 1234_u32;
        let mut sample = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            random
        };
        for [a, b, c, d] in std::iter::once([u32::MAX; 4])
            .chain((0..256).map(|_| [sample(), sample(), sample(), sample()]))
        {
            let [a_bytes, b_bytes, c_bytes, d_bytes] = [a, b, c, d].map(u32::to_le_bytes);
            for x in [0, 1, 63, 128, 192, 255] {
                for y in [0, 1, 63, 128, 192, 255] {
                    let expected = std::array::from_fn(|i| {
                        let top = u32::from(a_bytes[i]) * (256 - x) + u32::from(b_bytes[i]) * x;
                        let bottom = u32::from(c_bytes[i]) * (256 - x) + u32::from(d_bytes[i]) * x;
                        ((top * (256 - y) + bottom * y + 32768) >> 16) as u8
                    });
                    assert_eq!(interpolate(a, b, c, d, x, y).to_le_bytes(), expected);
                }
            }
        }
    }

    #[test]
    fn supported_sizes_borrow_the_original_capture() {
        let mut scaler = FrameScale::new((2, 2)).unwrap();
        let frame = Frame {
            width: 2,
            height: 2,
            format: PixelFormat::Bgra8,
            stride: 8,
            data: vec![42; 16],
            timestamp_us: 7,
        };
        assert!(std::ptr::eq(scaler.frame(&frame).unwrap(), &frame));
    }
}
