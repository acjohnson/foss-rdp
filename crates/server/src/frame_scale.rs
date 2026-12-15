//! Fit capture pixels to OpenH264's coded-size limits, independently of input.

use foss_rdp_core::capture::{CaptureError, Frame};
use foss_rdp_core::codec::openh264::PreparedI420;

const BAND_ROWS: usize = 16;

pub(super) struct FrameScale {
    source: (u32, u32),
    output: (u32, u32),
    columns: Vec<Sample>,
    rows: Vec<Sample>,
    half: bool,
    band: Vec<u8>,
    planar: Option<PreparedI420>,
    #[cfg(target_arch = "x86_64")]
    vertical: Vec<u16>,
}

#[derive(Clone, Copy)]
struct Sample {
    first: usize,
    second: usize,
    fraction: u32,
}

impl FrameScale {
    pub(super) fn new(source: (u32, u32), cap: Option<(u32, u32)>) -> Result<Self, String> {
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
        let (max_w, max_h) = cap.map_or((max_w, max_h), |(w, h)| {
            (max_w.min(u64::from(w)), max_h.min(u64::from(h)))
        });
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
            half: width == 2 * output.0 && height == 2 * output.1,
            band: Vec::new(),
            planar: None,
            #[cfg(target_arch = "x86_64")]
            vertical: Vec::new(),
        })
    }

    pub(super) fn output(&self) -> (u32, u32) {
        self.output
    }

    pub(super) fn prepare_planar(&mut self, frame: &Frame) -> Result<&PreparedI420, CaptureError> {
        if self.output != self.source {
            return self
                .prepare(frame)
                .map(|input| input.expect("scaled frames are planar"));
        }
        frame.sanity_check()?;
        if (frame.width, frame.height) != self.source {
            return Err(CaptureError::Failed(
                "capture geometry changed; fresh authorization required".into(),
            ));
        }
        let (width, height) = (frame.width as usize, frame.height as usize);
        let stride = width * 4;
        let planar = self
            .planar
            .get_or_insert_with(|| PreparedI420::new(width, height));
        if frame.stride == stride {
            planar.write_rgb_rows(0, &frame.data[..stride * height], height, frame.format);
        } else {
            self.band.resize(stride * 2, 0);
            for y in (0..height).step_by(2) {
                self.band[..stride].copy_from_slice(&frame.data[y * frame.stride..][..stride]);
                self.band[stride..]
                    .copy_from_slice(&frame.data[(y + 1) * frame.stride..][..stride]);
                planar.write_rgb_rows(y, &self.band, 2, frame.format);
            }
        }
        Ok(planar)
    }

    pub(super) fn prepare(&mut self, frame: &Frame) -> Result<Option<&PreparedI420>, CaptureError> {
        if (frame.width, frame.height) != self.source {
            return Err(CaptureError::Failed(
                "capture geometry changed; fresh authorization required".into(),
            ));
        }
        frame.sanity_check()?;
        if self.output == self.source {
            return Ok(None);
        }
        let (width, height) = (self.output.0 as usize, self.output.1 as usize);
        let stride = width * 4;
        self.band.resize(stride * BAND_ROWS, 0);
        let source_bytes = self.source.0 as usize * 4;
        #[cfg(target_arch = "x86_64")]
        if !self.half {
            self.vertical.resize(source_bytes + 4, 0);
        }
        let planar = self
            .planar
            .get_or_insert_with(|| PreparedI420::new(width, height));
        for (band_index, rows) in self.rows.chunks(BAND_ROWS).enumerate() {
            let band = &mut self.band[..stride * rows.len()];
            for (row, y) in band.chunks_exact_mut(stride).zip(rows) {
                let top = &frame.data[y.first * frame.stride..][..source_bytes];
                let bottom = &frame.data[y.second * frame.stride..][..source_bytes];
                if self.half {
                    half_row(top, bottom, row);
                } else {
                    #[cfg(target_arch = "x86_64")]
                    resample_row_with_scratch(
                        top,
                        bottom,
                        row,
                        &self.columns,
                        y.fraction,
                        &mut self.vertical,
                    );
                    #[cfg(not(target_arch = "x86_64"))]
                    resample_row(top, bottom, row, &self.columns, y.fraction);
                }
            }
            planar.write_rgb_rows(band_index * BAND_ROWS, band, rows.len(), frame.format);
        }
        Ok(Some(planar))
    }
}

#[cfg(all(target_arch = "x86_64", test))]
fn resample_row(top: &[u8], bottom: &[u8], row: &mut [u8], columns: &[Sample], y: u32) {
    // Test rows may be padded differently. Derive the last source pixel read.
    let source_bytes = (columns.last().unwrap().second + 1) * 4;
    let mut vertical = vec![0; source_bytes + 4];
    resample_row_with_scratch(
        &top[..source_bytes],
        &bottom[..source_bytes],
        row,
        columns,
        y,
        &mut vertical,
    );
}

#[cfg(target_arch = "x86_64")]
fn resample_row_with_scratch(
    top: &[u8],
    bottom: &[u8],
    row: &mut [u8],
    columns: &[Sample],
    y: u32,
    vertical: &mut [u16],
) {
    use std::arch::x86_64::*;
    let (scratch, repeat) = vertical.split_at_mut(top.len());
    let (blocks, rem) = scratch.as_chunks_mut::<16>();
    let tail_offset = blocks.len() * 16;
    // SAFETY: SSE2 is baseline on x86-64; loads and stores use unaligned
    // operations and vector-sized arrays or checked slices.
    unsafe {
        let zero = _mm_setzero_si128();
        let first = _mm_set1_epi16((256 - y) as i16);
        let second = _mm_set1_epi16(y as i16);
        for ((out, a), b) in blocks
            .iter_mut()
            .zip(top.as_chunks::<16>().0)
            .zip(bottom.as_chunks::<16>().0)
        {
            let a = _mm_loadu_si128(a.as_ptr().cast());
            let b = _mm_loadu_si128(b.as_ptr().cast());
            let mix = |a, b| _mm_add_epi16(_mm_mullo_epi16(a, first), _mm_mullo_epi16(b, second));
            let lo = mix(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero));
            let hi = mix(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero));
            _mm_storeu_si128(out.as_mut_ptr().cast(), lo);
            _mm_storeu_si128(out[8..].as_mut_ptr().cast(), hi);
        }
        for ((sample, &a), &b) in rem
            .iter_mut()
            .zip(&top[tail_offset..])
            .zip(&bottom[tail_offset..])
        {
            *sample = (u32::from(a) * (256 - y) + u32::from(b) * y) as u16;
        }
        repeat.copy_from_slice(&scratch[scratch.len() - 4..]);
        let sign = _mm_set1_epi16(i16::MIN);
        let bias = _mm_set1_epi32(32768 * 256 + 32768);
        for (output, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
            let weights = _mm_set1_epi32(((x.fraction << 16) | (256 - x.fraction)) as i32);
            let values = _mm_xor_si128(
                _mm_loadu_si128(vertical[x.first * 4..][..8].as_ptr().cast()),
                sign,
            );
            let paired = _mm_unpacklo_epi16(values, _mm_srli_si128::<8>(values));
            let sum = _mm_madd_epi16(paired, weights);
            let rounded = _mm_srli_epi32::<16>(_mm_add_epi32(sum, bias));
            *output = _mm_cvtsi128_si32(_mm_packus_epi16(_mm_packs_epi32(rounded, zero), zero))
                .to_le_bytes();
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn resample_row(top: &[u8], bottom: &[u8], row: &mut [u8], columns: &[Sample], y: u32) {
    let top = top.as_chunks::<4>().0;
    let bottom = bottom.as_chunks::<4>().0;
    for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
        let a = u32::from_le_bytes(top[x.first]);
        let b = u32::from_le_bytes(top[x.second]);
        let c = u32::from_le_bytes(bottom[x.first]);
        let d = u32::from_le_bytes(bottom[x.second]);
        *pixel = interpolate(a, b, c, d, x.fraction, y).to_le_bytes();
    }
}

// At exactly 2× reduction pixel-centred bilinear filtering is a rounded
// 2x2 average. SSE2 is baseline on x86-64; other targets use the same integer
// filter. Ignore source padding by slicing to exactly twice the output width.
fn half_row(top: &[u8], bottom: &[u8], row: &mut [u8]) {
    let top = &top[..row.len() * 2];
    let bottom = &bottom[..row.len() * 2];
    #[cfg(target_arch = "x86_64")]
    let (top, bottom, row) = if std::arch::is_x86_feature_detected!("avx2") {
        let (blocks, tail) = row.as_chunks_mut::<16>();
        let count = blocks.len() * 32;
        // SAFETY: AVX2 support checked above; the source slices contain twice
        // the byte count of the destination, so every input vector is in bounds.
        unsafe { half_row_avx2(&top[..count], &bottom[..count], blocks) };
        (&top[count..], &bottom[count..], tail)
    } else {
        (top, bottom, row)
    };
    #[cfg(target_arch = "x86_64")]
    let (done, row) = {
        use std::arch::x86_64::*;
        let (pairs, rest) = row.as_chunks_mut::<8>();
        let mut top_blocks = top.as_chunks::<16>().0.iter();
        let mut bottom_blocks = bottom.as_chunks::<16>().0.iter();
        // SAFETY: SSE2 is mandatory on x86-64. Each unaligned load reads a
        // complete 16-byte array. Two resulting pixels fit in each 8-byte pair.
        unsafe {
            let zero = _mm_setzero_si128();
            let two = _mm_set1_epi16(2);
            for ((pixels, a), b) in pairs
                .iter_mut()
                .zip(&mut top_blocks)
                .zip(&mut bottom_blocks)
            {
                let a = _mm_loadu_si128(a.as_ptr().cast());
                let b = _mm_loadu_si128(b.as_ptr().cast());
                let lo = _mm_add_epi16(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero));
                let hi = _mm_add_epi16(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero));
                let lo = _mm_add_epi16(lo, _mm_srli_si128::<8>(lo));
                let hi = _mm_add_epi16(hi, _mm_srli_si128::<8>(hi));
                let both = _mm_srli_epi16::<2>(_mm_add_epi16(_mm_unpacklo_epi64(lo, hi), two));
                *pixels = _mm_cvtsi128_si64(_mm_packus_epi16(both, zero)).to_le_bytes();
            }
        }
        (pairs.len() * 16, rest)
    };
    #[cfg(not(target_arch = "x86_64"))]
    let done = 0;
    for ((pixel, a), b) in row
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(top[done..].as_chunks::<8>().0)
        .zip(bottom[done..].as_chunks::<8>().0)
    {
        for (i, channel) in pixel.iter_mut().enumerate() {
            *channel = ((u16::from(a[i])
                + u16::from(a[i + 4])
                + u16::from(b[i])
                + u16::from(b[i + 4])
                + 2)
                >> 2) as u8;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn half_row_avx2(top: &[u8], bottom: &[u8], output: &mut [[u8; 16]]) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let two = _mm256_set1_epi16(2);
    for ((pixels, a), b) in output
        .iter_mut()
        .zip(top.as_chunks::<32>().0)
        .zip(bottom.as_chunks::<32>().0)
    {
        // SAFETY: each unaligned load/store has a whole vector-sized array.
        unsafe {
            let a = _mm256_loadu_si256(a.as_ptr().cast());
            let b = _mm256_loadu_si256(b.as_ptr().cast());
            let lo = _mm256_add_epi16(_mm256_unpacklo_epi8(a, zero), _mm256_unpacklo_epi8(b, zero));
            let hi = _mm256_add_epi16(_mm256_unpackhi_epi8(a, zero), _mm256_unpackhi_epi8(b, zero));
            let lo = _mm256_add_epi16(lo, _mm256_srli_si256::<8>(lo));
            let hi = _mm256_add_epi16(hi, _mm256_srli_si256::<8>(hi));
            let both = _mm256_srli_epi16::<2>(_mm256_add_epi16(_mm256_unpacklo_epi64(lo, hi), two));
            let packed = _mm256_packus_epi16(both, zero);
            let ordered = _mm_unpacklo_epi64(
                _mm256_castsi256_si128(packed),
                _mm256_extracti128_si256::<1>(packed),
            );
            _mm_storeu_si128(pixels.as_mut_ptr().cast(), ordered);
        }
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
#[cfg(any(not(target_arch = "x86_64"), test))]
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
            assert_eq!(FrameScale::new(input, None).unwrap().output(), expected);
        }
        assert!(FrameScale::new((0, 2400), None).is_err());
        assert!(FrameScale::new((u32::MAX, 2), None).is_err());
    }

    #[test]
    fn cap_combines_with_codec_limits_and_never_upscales() {
        for (source, cap, output) in [
            ((3840, 2400), (1920, 1200), (1920, 1200)),
            ((2400, 3840), (1200, 1920), (1200, 1920)),
            ((3840, 2400), (1920, 1080), (1728, 1080)),
            ((3840, 2400), (8000, 8000), (3456, 2160)),
            ((1280, 720), (1920, 1200), (1280, 720)),
        ] {
            assert_eq!(FrameScale::new(source, Some(cap)).unwrap().output(), output);
        }
    }

    #[test]
    fn filtering_ignores_source_padding() {
        let columns = samples(3, 2);
        let input = [
            0, 40, 80, 255, 40, 80, 120, 255, 80, 120, 160, 255, 255, 255, 255, 255,
        ];
        let mut out = [0; 8];
        resample_row(&input, &input, &mut out, &columns, 128);
        assert_eq!(out, [10, 50, 90, 255, 70, 110, 150, 255]);
    }

    #[test]
    fn half_size_filter_matches_generic_including_remainder_and_padding() {
        for width in 2..=33 {
            let source = width * 2;
            let top: Vec<u8> = (0..source * 4 + 16).map(|i| (i * 37) as u8).collect();
            let bottom: Vec<u8> = (0..source * 4 + 20).map(|i| (i * 53 + 101) as u8).collect();
            let mut fast = vec![0; width * 4];
            let mut generic = fast.clone();
            half_row(&top, &bottom, &mut fast);
            resample_row(
                &top,
                &bottom,
                &mut generic,
                &samples(source as u32, width as u32),
                128,
            );
            assert_eq!(fast, generic);
        }
    }

    #[test]
    fn generic_rows_match_packed_reference_at_fractional_scales() {
        let top: Vec<u8> = (0..61 * 4).map(|i| (i * 67 + (i >> 2)) as u8).collect();
        let bottom: Vec<u8> = (0..61 * 4).map(|i| (i * 31 + 17) as u8).collect();
        for width in 2..=61 {
            let columns = samples(61, width);
            for y in [0, 1, 63, 128, 192, 255] {
                let mut row = vec![0; width as usize * 4];
                resample_row(&top, &bottom, &mut row, &columns, y);
                let top = top.as_chunks::<4>().0;
                let bottom = bottom.as_chunks::<4>().0;
                for (actual, x) in row.as_chunks::<4>().0.iter().zip(&columns) {
                    let expected = interpolate(
                        u32::from_le_bytes(top[x.first]),
                        u32::from_le_bytes(top[x.second]),
                        u32::from_le_bytes(bottom[x.first]),
                        u32::from_le_bytes(bottom[x.second]),
                        x.fraction,
                        y,
                    );
                    assert_eq!(*actual, expected.to_le_bytes());
                }
            }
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
    fn native_padded_layouts_match_normalized_i420() {
        use foss_rdp_core::PixelFormat;
        let (width, height) = (68, 36);
        let row = width as usize * 4;
        let stride = row + 12;
        for format in [
            PixelFormat::Bgra8,
            PixelFormat::Rgba8,
            PixelFormat::Bgrx8,
            PixelFormat::Rgbx8,
        ] {
            let native = Frame {
                width,
                height,
                format,
                stride,
                data: (0..stride * height as usize)
                    .map(|i| (i * 53 + i / 11) as u8)
                    .collect(),
                timestamp_us: 0,
            };
            let mut normalized = Frame {
                format: PixelFormat::Bgra8,
                stride: row,
                data: Vec::new(),
                ..native.clone()
            };
            for bytes in native.data.chunks_exact(stride) {
                for &[r, g, b, a] in bytes[..row].as_chunks::<4>().0 {
                    let alpha = if format.has_unused_alpha() { 255 } else { a };
                    let pixel = if matches!(format, PixelFormat::Rgba8 | PixelFormat::Rgbx8) {
                        [b, g, r, alpha]
                    } else {
                        [r, g, b, alpha]
                    };
                    normalized.data.extend_from_slice(&pixel);
                }
            }
            for cap in [None, Some((34, 18)), Some((40, 20))] {
                let mut native_scale = FrameScale::new((width, height), cap).unwrap();
                let mut normalized_scale = FrameScale::new((width, height), cap).unwrap();
                assert_eq!(
                    native_scale.prepare_planar(&native).unwrap().planes(),
                    normalized_scale
                        .prepare_planar(&normalized)
                        .unwrap()
                        .planes(),
                    "{format:?} {cap:?}"
                );
            }
        }
    }

    #[test]
    fn supported_sizes_bypass_planar_preparation() {
        let mut scaler = FrameScale::new((2, 2), None).unwrap();
        let frame = Frame {
            width: 2,
            height: 2,
            format: foss_rdp_core::PixelFormat::Bgra8,
            stride: 8,
            data: vec![42; 16],
            timestamp_us: 7,
        };
        assert!(scaler.prepare(&frame).unwrap().is_none());
        let mut malformed = frame;
        malformed.data.truncate(4);
        assert!(scaler.prepare(&malformed).is_err());
    }
}
