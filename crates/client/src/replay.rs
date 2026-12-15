//! Local source diagnostic. No network or live mailbox is involved.
use std::{
    io::BufReader,
    path::Path,
    time::{Duration, Instant},
};

use super::{rgba_to_buffer, OpenH264Decoder, VideoDecoder, ViewFrame};
use foss_rdp_client::live::metrics::Distribution;
use minifb::{Window, WindowOptions};

pub fn run(
    path: &Path,
    decode_only: bool,
    recorded_timing: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = foss_rdp_core::codec::replay::read(BufReader::new(std::fs::File::open(path)?))?;
    let arrival_offsets: Option<Vec<u64>> = if recorded_timing {
        let file = std::fs::File::open(path.with_extension("arrivals.json"))?;
        if file.metadata()?.len() > 256 * 1024 {
            return Err("arrival sidecar exceeds size limit".into());
        }
        let offsets: Vec<u64> = serde_json::from_reader(BufReader::new(file))?;
        if offsets.len() != fixture.frames.len()
            || offsets.first() != Some(&0)
            || offsets.last().is_some_and(|&end| end > 30_000_000)
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err("invalid replay arrival offsets".into());
        }
        Some(offsets)
    } else {
        None
    };
    let mode = std::env::var("FOSS_RDP_RUST_RENDERER").unwrap_or_else(|_| "software".into());
    if !matches!(mode.as_str(), "software" | "gl-rgba" | "gl-yuv") {
        return Err("unknown FOSS_RDP_RUST_RENDERER".into());
    }
    if !decode_only && mode != "software" && !cfg!(all(target_os = "linux", feature = "native-gl"))
    {
        return Err("GL replay requires a Linux client built with native-gl".into());
    }
    let (w, h) = (fixture.width as usize, fixture.height as usize);
    if !decode_only {
        eprintln!("Local replay: opening viewer window");
    }
    let mut window = if decode_only {
        None
    } else {
        let mut window = Window::new(
            "foss-rdp — local replay",
            w,
            h,
            WindowOptions {
                resize: mode != "software",
                use_gpu: if mode == "software" {
                    minifb::UseGPU::Auto
                } else {
                    minifb::UseGPU::Disabled
                },
                ..WindowOptions::default()
            },
        )?;
        window.set_target_fps(0);
        Some(window)
    };
    if !decode_only {
        eprintln!("Local replay: viewer window opened");
    }
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    let mut gl = if mode != "software" {
        window
            .as_ref()
            .map(|window| super::open_gl(window, &mode, w, h))
            .transpose()?
    } else {
        None
    };
    let mut buf = vec![
        0;
        if decode_only || mode != "software" {
            0
        } else {
            w * h
        }
    ];
    let mut decoder = OpenH264Decoder::new()?;
    let mut key_decode = Distribution::default();
    let mut delta_decode = Distribution::default();
    let mut render = Distribution::default();
    let mut start_lag = Distribution::default();
    let mut decoded = 0;
    let mut submitted = 0;
    let mut missed = 0;
    let mut missed_keyframes = 0;
    let mut missed_other_frames = 0;
    if !decode_only {
        eprintln!("Local replay: beginning timed playback");
    }
    let start = Instant::now();
    for (index, packet) in fixture.frames.iter().enumerate() {
        if window.as_ref().is_some_and(|w| !w.is_open()) {
            break;
        }
        let at_slot = |i: usize| {
            if let Some(offsets) = &arrival_offsets {
                if let Some(&offset) = offsets.get(i) {
                    return start + Duration::from_micros(offset);
                }
                return start
                    + Duration::from_micros(offsets[i - 1])
                    + Duration::from_nanos(1_000_000_000 / u64::from(fixture.fps));
            }
            start + Duration::from_nanos(i as u64 * 1_000_000_000 / u64::from(fixture.fps))
        };
        if !decode_only {
            let due = at_slot(index);
            while let Some(remaining) = due.checked_duration_since(Instant::now()) {
                if remaining <= Duration::from_millis(10) {
                    std::thread::sleep(remaining);
                    break;
                }
                if let Some(window) = &mut window {
                    window.update();
                    if !window.is_open() {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if window.as_ref().is_some_and(|w| !w.is_open()) {
                break;
            }
            start_lag.observe(Instant::now().saturating_duration_since(due));
        }
        let at = Instant::now();
        let frame = if mode == "gl-yuv" {
            ViewFrame::Yuv(decoder.decode_yuv(packet)?)
        } else {
            ViewFrame::Rgba(decoder.decode(packet)?)
        };
        let elapsed = at.elapsed();
        if packet.key_frame {
            key_decode.observe(elapsed);
        } else {
            delta_decode.observe(elapsed);
        }
        if frame.dimensions() != (w, h) {
            return Err("replay decoded geometry differs from fixture header".into());
        }
        decoded += 1;
        if let Some(window) = &mut window {
            let at = Instant::now();
            if mode == "software" {
                let ViewFrame::Rgba(frame) = &frame else {
                    unreachable!()
                };
                rgba_to_buffer(&frame.data, &mut buf);
                window.update_with_buffer(&buf, w, h)?;
            } else {
                #[cfg(all(target_os = "linux", feature = "native-gl"))]
                if let Some(gl) = &mut gl {
                    match &frame {
                        ViewFrame::Yuv(frame) => gl.yuv(frame)?,
                        ViewFrame::Rgba(frame) => gl.rgba(frame)?,
                    }
                    window.prepare_external_gl();
                    let (sw, sh) = window.get_size();
                    gl.surface_size(sw, sh)?;
                    gl.present()?;
                    window.update();
                }
            }
            render.observe(at.elapsed());
            submitted += 1;
            if Instant::now() > at_slot(index + 1) {
                missed += 1;
                if packet.key_frame {
                    missed_keyframes += 1;
                } else {
                    missed_other_frames += 1;
                }
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    if let Some(gl) = gl.take() {
        gl.close()?;
    }
    println!(
        "RUST_REPLAY_TIMING {}",
        serde_json::json!({
            "renderer":mode,"decode_only":decode_only,"coded_size":[w,h],"source_fps":fixture.fps,
            "input_frames":fixture.frames.len(),"decoded":decoded,"submitted":submitted,
            "missed_submission_deadlines":if decode_only { None } else { Some(missed) },
            "timing":if decode_only {"unpaced"} else if recorded_timing {"recorded_arrivals"} else {"fixed"},
            "missed_keyframe_deadlines":(!decode_only).then_some(missed_keyframes),
            "missed_delta_deadlines":(!decode_only).then_some(missed_other_frames),
            "elapsed_seconds":elapsed,"decoded_per_second":decoded as f64 / elapsed.max(f64::EPSILON),
            "keyframe_decode":key_decode.json(),"delta_decode":delta_decode.json(),"slot_start_lag":start_lag.json(),
            "render_submission": render.json(),"endpoint":"serial local replay; render submission, not scanout; no TCP, disk I/O, or live mailbox in timed interval"
        })
    );
    if decoded != fixture.frames.len() {
        return Err("replay stopped before all frames decoded".into());
    }
    Ok(())
}
