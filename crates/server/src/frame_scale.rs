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
            let top = &frame.data[y.first * frame.stride..][..frame.stride];
            let bottom = &frame.data[y.second * frame.stride..][..frame.stride];
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(&self.columns) {
                let a = &top[x.first * 4..][..4];
                let b = &top[x.second * 4..][..4];
                let c = &bottom[x.first * 4..][..4];
                let d = &bottom[x.second * 4..][..4];
                for channel in 0..4 {
                    let top = mix(u32::from(a[channel]), u32::from(b[channel]), x.fraction);
                    let bottom = mix(u32::from(c[channel]), u32::from(d[channel]), x.fraction);
                    pixel[channel] = ((mix(top, bottom, y.fraction) + 32768) >> 16) as u8;
                }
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

fn mix(a: u32, b: u32, fraction: u32) -> u32 {
    a * (256 - fraction) + b * fraction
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
