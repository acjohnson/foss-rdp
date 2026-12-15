//! Sequential 1200p software encoder comparison. Input preparation, decode,
//! and quality scoring are outside the measured encode interval.
#[path = "../src/x264.rs"]
mod x264;

use std::{path::PathBuf, time::Instant};

use foss_rdp_core::{
    codec::{
        openh264::{
            EncoderFrameSkip, EncoderPreset, EncoderSlices, EncoderThreads, EncoderTuning,
            EncoderUsage, PreparedI420,
        },
        OpenH264Decoder, OpenH264Encoder, VideoDecoder,
    },
    PixelFormat,
};
use serde_json::json;

const WIDTH: usize = 1920;
const HEIGHT: usize = 1200;
const INPUTS: usize = 32;
const REFERENCE_STEP: usize = 8;

struct Input {
    i420: PreparedI420,
    rgb_samples: Vec<[u8; 3]>,
}

fn pixel(text: bool, frame: usize, x: usize, y: usize) -> [u8; 3] {
    if text {
        let y = y + frame * 3;
        let ink = x % 19 < 12
            && y % 24 < 12
            && ((x / 19 + y / 24).rotate_left((x % 5) as u32) ^ (y % 24)) % 7 < 3;
        if ink {
            [228, 232, 235]
        } else {
            [27, 31, 36]
        }
    } else {
        let x = x + frame * 9;
        let y = y + frame * 3;
        let tile = (x / 33) ^ (y / 29);
        [
            ((tile * 47) % 210 + 20) as u8,
            ((x / 31 * 17 + y / 29 * 5) % 210 + 20) as u8,
            ((tile * 23 + x / 45 * 7) % 210 + 20) as u8,
        ]
    }
}

fn prepare(text: bool) -> Vec<Input> {
    let mut pixels = vec![0; WIDTH * HEIGHT * 4];
    (0..INPUTS)
        .map(|index| {
            for (i, dest) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let [r, g, b] = pixel(text, index, i % WIDTH, i / WIDTH);
                *dest = [b, g, r, 255];
            }
            let mut i420 = PreparedI420::new(WIDTH, HEIGHT);
            i420.write_rgb_rows(0, &pixels, HEIGHT, PixelFormat::Bgra8);
            let rgb_samples = pixels
                .as_chunks::<{ WIDTH * 4 }>()
                .0
                .iter()
                .step_by(REFERENCE_STEP)
                .flat_map(|row| row.as_chunks::<4>().0.iter().step_by(REFERENCE_STEP))
                .map(|p| [p[2], p[1], p[0]])
                .collect();
            Input { i420, rgb_samples }
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: prepared_encoder_probe REPORT.json")?,
    );
    let baseline = EncoderTuning {
        usage: EncoderUsage::Camera,
        threads: EncoderThreads::Two,
        slices: EncoderSlices::Two,
        frame_skip: EncoderFrameSkip::Disabled,
    };
    let helper = std::env::args_os().nth(2).map(PathBuf::from);
    let mut profiles = vec![
        ("balanced-2t-2s", EncoderPreset::Balanced, baseline),
        ("fast-2t-2s", EncoderPreset::Fast, baseline),
        (
            "balanced-4t-2s",
            EncoderPreset::Balanced,
            EncoderTuning {
                threads: EncoderThreads::Four,
                ..baseline
            },
        ),
        (
            "balanced-2t-4s",
            EncoderPreset::Balanced,
            EncoderTuning {
                slices: EncoderSlices::Four,
                ..baseline
            },
        ),
    ];
    if helper.is_some() {
        for name in ["ultrafast", "superfast"] {
            profiles.push((name, EncoderPreset::Fast, baseline));
        }
    }
    let fixtures = std::env::var_os("FOSS_RDP_REPLAY_DIR").map(PathBuf::from);
    let mut results = Vec::new();
    for (name, text) in [("scroll-text", true), ("moving-color-tiles", false)] {
        let inputs = prepare(text);
        for round in 0..2 {
            // Reverse order for the second pass on the same isolated runner.
            for (profile, preset, tuning) in (0..profiles.len()).map(|index| {
                profiles[if round == 0 {
                    index
                } else {
                    profiles.len() - 1 - index
                }]
            }) {
                let external = matches!(profile, "ultrafast" | "superfast");
                let mut x264 = if external {
                    Some(x264::X264::new(
                        helper.as_deref().unwrap(),
                        profile,
                        (WIDTH as u32, HEIGHT as u32),
                        60,
                        7_000_000,
                    )?)
                } else {
                    None
                };
                let mut encoder = OpenH264Encoder::with_tuning(60, 7_000_000, preset, tuning)?;
                let mut outputs = Vec::with_capacity(inputs.len());
                let mut costs = Vec::with_capacity(inputs.len());
                for (index, input) in inputs.iter().enumerate() {
                    if index == inputs.len() / 2 {
                        if let Some(x264) = &mut x264 {
                            x264.force_keyframe();
                        } else {
                            encoder.force_keyframe();
                        }
                    }
                    let at = Instant::now();
                    let pts = index as u64 * 16_667;
                    let encoded = match &mut x264 {
                        Some(x264) => x264.encode(&input.i420, pts),
                        None => encoder.encode_prepared(&input.i420, pts),
                    }?;
                    costs.push(at.elapsed().as_secs_f64() * 1e6);
                    let packet =
                        encoded.ok_or("encoder dropped an input with frame skipping disabled")?;
                    if index == 0 || index == inputs.len() / 2 {
                        assert!(
                            packet.key_frame,
                            "startup and refresh must be independently decodable"
                        );
                    }
                    outputs.push(packet);
                }
                if let Some(dir) = fixtures.as_ref().filter(|_| round == 0) {
                    std::fs::create_dir_all(dir)?;
                    foss_rdp_core::codec::replay::write(
                        std::io::BufWriter::new(std::fs::File::create(
                            dir.join(format!("{name}-{profile}.frdp")),
                        )?),
                        WIDTH as u32,
                        HEIGHT as u32,
                        60,
                        &outputs,
                    )?;
                }
                let mut decoder = OpenH264Decoder::new()?;
                let mut bytes = 0usize;
                let mut error = 0u64;
                let mut count = 0usize;
                let mut keyframes = 0usize;
                for (index, (input, output)) in inputs.iter().zip(&outputs).enumerate() {
                    if index == inputs.len() / 2 {
                        decoder = OpenH264Decoder::new()?;
                    }
                    keyframes += usize::from(output.key_frame);
                    let decoded = decoder.decode(output)?;
                    decoded.sanity_check()?;
                    assert_eq!(
                        (decoded.width, decoded.height, decoded.timestamp_us),
                        (WIDTH as u32, HEIGHT as u32, index as u64 * 16_667)
                    );
                    assert_eq!(decoded.format, PixelFormat::Rgba8);
                    let rgb = decoded
                        .data
                        .chunks_exact(decoded.stride)
                        .step_by(REFERENCE_STEP)
                        .flat_map(|row| {
                            row[..WIDTH * 4]
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .step_by(REFERENCE_STEP)
                        });
                    for (actual, expected) in rgb.zip(&input.rgb_samples) {
                        error += actual[..3]
                            .iter()
                            .zip(expected)
                            .map(|(&a, &b)| u64::from(a.abs_diff(b)))
                            .sum::<u64>();
                        count += 3;
                    }
                    bytes += output.data.len();
                }
                let mae = error as f64 / count as f64;
                assert!(mae < 35.0, "gross decoded fixture error: {mae}");
                costs.sort_by(f64::total_cmp);
                let mean = costs.iter().sum::<f64>() / costs.len() as f64;
                let row = json!({"fixture":name,"round":round+1,"profile":profile,
                    "coded_size":[WIDTH,HEIGHT],"target_fps":60,"requested_bits_per_second":7000000,
                    "backend":if external {"x264-helper"} else {"openh264"},"frame_skip":"disabled","encoded":outputs.len(),"decoded":outputs.len(),"keyframes":keyframes,
                    "encoded_bytes":bytes,"sampled_rgb_mae":mae,"mean_encode_us":mean,
                    "p50_encode_us":costs[costs.len().div_ceil(2)-1],
                    "p95_encode_us":costs[(costs.len()*95).div_ceil(100)-1],
                    "encode_only_frames_per_second":1e6/mean});
                println!("::notice title=Prepared software encoder probe::{row}");
                results.push(row);
            }
        }
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&results)? + "\n")?;
    Ok(())
}
