//! Identical-input software-codec matrix. Not a live FPS/scanout benchmark.
use foss_rdp_core::{
    capture::{Frame, PixelFormat},
    codec::{
        openh264::{
            EncoderFrameSkip, EncoderPreset, EncoderSlices, EncoderThreads, EncoderTuning,
            EncoderUsage,
        },
        OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder,
    },
};
use serde_json::json;
use std::time::{Duration, Instant};
const W: usize = 1280;
const H: usize = 720;
const INPUTS: usize = 48;
// Small deterministic 5x7 glyph fixture, not an OCR/legibility certification.
const GLYPHS: [[u8; 7]; 10] = [
    [31, 16, 16, 30, 16, 16, 16],
    [14, 17, 17, 17, 17, 17, 14],
    [15, 16, 16, 14, 1, 1, 30],
    [30, 17, 17, 30, 20, 18, 17],
    [30, 17, 17, 17, 17, 17, 30],
    [30, 17, 17, 30, 16, 16, 16],
    [4, 12, 4, 4, 4, 4, 14],
    [14, 17, 1, 2, 4, 8, 31],
    [14, 17, 19, 21, 25, 17, 14],
    [0, 0, 0, 0, 0, 0, 0],
];
fn fixture(text: bool, index: usize) -> Frame {
    let mut data = vec![24u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            let p = &mut data[(y * W + x) * 4..][..4];
            if text {
                let gx = (x + (index / 4) * 2) % 20;
                let gy = y % 24;
                let glyph = GLYPHS[(x / 20 + y / 24 + index / 12) % GLYPHS.len()];
                let ink = gx < 10 && gy < 14 && glyph[gy / 2] & (1 << (4 - gx / 2)) != 0;
                p[..3].fill(if ink { 230 } else { 24 });
            } else {
                p[0] = ((x / 32 * 17 + index * 11) % 256) as u8;
                p[1] = ((y / 24 * 23 + index * 7) % 256) as u8;
                p[2] = (((x / 64 + y / 48 + index) * 19) % 256) as u8;
            }
            p[3] = 255;
        }
    }
    Frame {
        width: W as u32,
        height: H as u32,
        stride: W * 4,
        format: PixelFormat::Bgra8,
        data,
        timestamp_us: index as u64 * 8333,
    }
}
fn quality(source: &Frame, decoded: &Frame) -> (f64, f64, f64) {
    let mut sum = 0u64;
    let mut ink_sum = 0u64;
    let mut ink_count = 0u64;
    let mut edges = 0u64;
    let mut edge_error = 0u64;
    for y in 0..H {
        for x in 0..W {
            let i = (y * W + x) * 4;
            let a = &source.data[i..i + 4];
            let b = &decoded.data[i..i + 4];
            let e = u64::from(a[0].abs_diff(b[2]))
                + u64::from(a[1].abs_diff(b[1]))
                + u64::from(a[2].abs_diff(b[0]));
            sum += e;
            if a[..3] == [230; 3] {
                ink_sum += e;
                ink_count += 3;
            }
            if x > 0 {
                let expected = i32::from(a[1]) - i32::from(source.data[i - 3]);
                if expected.abs() > 80 {
                    let actual = i32::from(b[1]) - i32::from(decoded.data[i - 3]);
                    edge_error += u64::from((expected - actual).unsigned_abs());
                    edges += 1;
                }
            }
            assert_eq!(b[3], 255);
        }
    }
    (
        sum as f64 / (W * H * 3) as f64,
        edge_error as f64 / edges.max(1) as f64,
        ink_sum as f64 / ink_count.max(1) as f64,
    )
}
fn process_ticks() -> Result<u64, Box<dyn std::error::Error>> {
    let stat = std::fs::read_to_string("/proc/self/stat")?;
    let fields: Vec<_> = stat
        .rsplit_once(')')
        .ok_or("invalid proc stat")?
        .1
        .split_whitespace()
        .collect();
    // Fields start at process state (field 3), utime/stime are fields 14/15.
    Ok(fields[11].parse::<u64>()? + fields[12].parse::<u64>()?)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if cfg!(debug_assertions) {
        return Err("run this finite audit with --release".into());
    }
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "encoder-tuning-matrix.json".into());
    let mode = std::env::args().nth(2);
    let byte_budget = matches!(
        mode.as_deref(),
        Some("--byte-budget" | "--byte-budget-short")
    );
    let inputs = if mode.as_deref() == Some("--byte-budget") {
        240
    } else {
        INPUTS
    };
    let skip_audit = mode.as_deref() == Some("--frame-skip");
    let parallelism = byte_budget || skip_audit || mode.as_deref() == Some("--parallelism");
    let configs: Vec<_> = [EncoderUsage::Camera, EncoderUsage::Screen]
        .into_iter()
        .flat_map(|usage| {
            [
                EncoderThreads::Auto,
                EncoderThreads::One,
                EncoderThreads::Two,
            ]
            .into_iter()
            .map(move |threads| EncoderTuning {
                usage,
                threads,
                ..EncoderTuning::default()
            })
        })
        .collect();
    let configs = if skip_audit {
        [EncoderFrameSkip::Enabled, EncoderFrameSkip::Disabled]
            .into_iter()
            .flat_map(|frame_skip| {
                [
                    (EncoderThreads::Auto, EncoderSlices::Single),
                    (EncoderThreads::Two, EncoderSlices::Two),
                ]
                .into_iter()
                .map(move |(threads, slices)| EncoderTuning {
                    frame_skip,
                    threads,
                    slices,
                    ..EncoderTuning::default()
                })
            })
            .collect()
    } else if parallelism {
        [
            (EncoderThreads::Auto, EncoderSlices::Single),
            (EncoderThreads::One, EncoderSlices::Single),
            (EncoderThreads::Two, EncoderSlices::Two),
            (EncoderThreads::Two, EncoderSlices::Four),
            (EncoderThreads::Four, EncoderSlices::Four),
        ]
        .into_iter()
        .map(|(threads, slices)| EncoderTuning {
            usage: EncoderUsage::Camera,
            threads,
            slices,
            ..EncoderTuning::default()
        })
        .collect()
    } else {
        configs
    };
    let configs: Vec<(EncoderTuning, u32)> = if byte_budget {
        let serial = EncoderTuning {
            frame_skip: EncoderFrameSkip::Disabled,
            ..EncoderTuning::default()
        };
        let parallel = EncoderTuning {
            threads: EncoderThreads::Two,
            slices: EncoderSlices::Two,
            ..serial
        };
        vec![
            (EncoderTuning::default(), 8_000_000),
            (serial, 8_000_000),
            (parallel, 8_000_000),
            (parallel, 7_000_000),
            (parallel, 6_000_000),
        ]
    } else {
        configs
            .into_iter()
            .map(|tuning| (tuning, 8_000_000))
            .collect()
    };
    // Linux process CPU accounts for all encoder workers, not just the caller.
    let ticks_per_second: f64 = if parallelism {
        String::from_utf8(
            std::process::Command::new("getconf")
                .arg("CLK_TCK")
                .output()?
                .stdout,
        )?
        .trim()
        .parse()?
    } else {
        1.0
    };
    let mut results = Vec::new();
    for text in [false, true] {
        // Build once, reuse exactly the same pixels/PTS for every configuration.
        let frames: Vec<_> = (0..inputs).map(|i| fixture(text, i)).collect();
        for round in 0..3 {
            // Rotate order rather than always giving the baseline a cold host.
            for offset in 0..configs.len() {
                let (tuning, bitrate) = configs[(offset + round * 2) % configs.len()];
                let mut encoder =
                    OpenH264Encoder::with_tuning(120, bitrate, EncoderPreset::Balanced, tuning)?;
                let mut decoder = OpenH264Decoder::new()?;
                let mut encode = Duration::ZERO;
                let mut encode_cpu_ticks = 0u64;
                let mut vcl_counts = Vec::new();
                let mut decode = Duration::ZERO;
                let mut samples = Vec::new();
                let mut bytes = 0usize;
                let mut keyframes = 0usize;
                let mut refresh_pending = false;
                for (index, frame) in frames.iter().enumerate() {
                    if index == inputs / 2 {
                        refresh_pending = true;
                    }
                    if refresh_pending {
                        encoder.force_keyframe();
                    }
                    let cpu_before = if parallelism { process_ticks()? } else { 0 };
                    let at = Instant::now();
                    let encoded = encoder.encode(frame)?;
                    let elapsed = at.elapsed();
                    encode += elapsed;
                    if parallelism {
                        encode_cpu_ticks += process_ticks()? - cpu_before;
                    }
                    let Some(encoded) = encoded else {
                        samples.push(json!({"index":index,"emitted":false,"encode_us":elapsed.as_secs_f64()*1e6}));
                        continue;
                    };
                    let vcl = encoded
                        .data
                        .windows(4)
                        .filter(|w| w[..3] == [0, 0, 1] && matches!(w[3] & 31, 1 | 5))
                        .count();
                    vcl_counts.push(vcl);
                    if parallelism {
                        let expected = match tuning.slices {
                            EncoderSlices::Single => 1,
                            EncoderSlices::Two => 2,
                            EncoderSlices::Four => 4,
                        };
                        assert_eq!(
                            vcl, expected,
                            "720p VCL slice count differs from requested fixed count"
                        );
                    }
                    bytes += encoded.data.len();
                    keyframes += usize::from(encoded.key_frame);
                    if refresh_pending {
                        assert!(encoded.key_frame, "forced refresh did not emit IDR");
                        OpenH264Decoder::new()?.decode(&encoded)?;
                        refresh_pending = false;
                    }
                    let at = Instant::now();
                    let decoded = decoder.decode(&encoded)?;
                    decode += at.elapsed();
                    assert_eq!(
                        (decoded.width, decoded.height, decoded.timestamp_us),
                        (W as u32, H as u32, frame.timestamp_us)
                    );
                    let (mae, edge, ink) = quality(frame, &decoded);
                    assert!(mae < 35.0, "gross pixel corruption: {mae}");
                    samples.push(json!({"index":index,"emitted":true,"bytes":encoded.data.len(),"keyframe":encoded.key_frame,"encode_us":elapsed.as_secs_f64()*1e6,"rgb_mae":mae,"edge_gradient_mae":edge,"ink_rgb_mae":ink}));
                }
                let emitted = samples.iter().filter(|s| s["emitted"] == true).count();
                // Screen usage may legitimately choose all IDRs on abrupt tile changes.
                // Account for those bytes rather than aborting the comparison.
                assert!(
                    emitted >= 6 && keyframes >= 2 && !refresh_pending,
                    "emitted={emitted} keyframes={keyframes} refresh_pending={refresh_pending}"
                );
                if tuning.frame_skip == EncoderFrameSkip::Disabled {
                    assert_eq!(
                        emitted, inputs,
                        "disabled codec skipping must deliver every audit input"
                    );
                }
                let report = json!({"bitrate_bps":bitrate,"target_fps":120,"preset":"balanced","rate_control":"quality","fixture":if text {"text"}else{"tiles"},"round":round,"usage":tuning.usage.name(),"threads":tuning.threads.name(),"slices":tuning.slices.name(),"frame_skip":tuning.frame_skip.name(),"vcl_counts":vcl_counts,"encode_process_cpu_seconds":encode_cpu_ticks as f64/ticks_per_second,"width":W,"height":H,"inputs":inputs,"emitted":emitted,"decoded":emitted,"skipped":inputs-emitted,"bytes":bytes,"keyframes":keyframes,"encode_seconds":encode.as_secs_f64(),"decode_seconds":decode.as_secs_f64(),"decoded_outputs_per_encode_second":emitted as f64/encode.as_secs_f64(),"samples":samples,"endpoint":"validated outputs per encode time; excludes capture/network/quality evaluation; not live fps"});
                println!("ENCODER_TUNING_ROW fixture={} round={} usage={} threads={} emitted={} skipped={} encode_us_per_input={:.1} bytes={}",if text {"text"}else{"tiles"},round,tuning.usage.name(),tuning.threads.name(),emitted,inputs-emitted,encode.as_secs_f64()*1e6/inputs as f64,bytes);
                results.push(report);
            }
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(&results)?)?;
    Ok(())
}
