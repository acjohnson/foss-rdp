//! Identical-access-unit, software-decoder + completed-offscreen-GL comparison.
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use foss_rdp_core::{
        capture::{Frame, PixelFormat},
        codec::{OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder},
        render::native_gl::Renderer,
    };
    use std::time::{Duration, Instant};
    let (w, h) = (1280, 720);
    let mut encoder = OpenH264Encoder::new(120, 8_000_000)?;
    let mut fixture = Vec::new();
    for index in 0..40 {
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[
                    ((x / 32 * 17 + index * 11) % 256) as u8,
                    ((y / 24 * 23 + index * 7) % 256) as u8,
                    ((x / 64 + y / 48 + index) * 19 % 256) as u8,
                    255,
                ]);
            }
        }
        if let Some(encoded) = encoder.encode(&Frame {
            width: w as u32,
            height: h as u32,
            stride: w * 4,
            format: PixelFormat::Bgra8,
            data,
            timestamp_us: index as u64 * 8333,
        })? {
            fixture.push(encoded);
        }
    }
    if fixture.len() < 10 {
        return Err("fixture emitted too few access units".into());
    }
    let mut results = Vec::new();
    for round in 0..4 {
        for rgba in [round % 2 == 0, round % 2 != 0] {
            let mut decoder = OpenH264Decoder::new()?;
            let mut reference = OpenH264Decoder::new()?;
            let mut renderer = Renderer::new(w, h, rgba)?;
            let mut process_cpu = 0.0;
            let mut decode = Duration::ZERO;
            let mut render = Duration::ZERO;
            let mut max_error = 0u8;
            let mut total_error = 0u64;
            let mut samples = 0usize;
            for encoded in &fixture {
                let cpu_start = Renderer::cpu_seconds();
                let at = Instant::now();
                if rgba {
                    let frame = decoder.decode(encoded)?;
                    decode += at.elapsed();
                    let at = Instant::now();
                    renderer.rgba(&frame)?;
                    renderer.finish()?;
                    render += at.elapsed();
                } else {
                    let frame = decoder.decode_yuv(encoded)?;
                    decode += at.elapsed();
                    let at = Instant::now();
                    renderer.yuv(&frame)?;
                    renderer.finish()?;
                    render += at.elapsed();
                }
                process_cpu += Renderer::cpu_seconds() - cpu_start;
                // Readback/reference conversion excluded from timing, required
                // for EVERY frame so stale content and chroma swaps fail.
                let expected = reference.decode(encoded)?;
                let actual = renderer.read()?;
                for (a, b) in actual.iter().zip(&expected.data) {
                    let error = a.abs_diff(*b);
                    max_error = max_error.max(error);
                    total_error += u64::from(error);
                    samples += 1;
                }
            }
            renderer.close()?;
            if Renderer::live_contexts() != 0 {
                return Err("EGL context leaked".into());
            }
            let mae = total_error as f64 / samples as f64;
            if max_error > 5 || mae > 1.5 {
                return Err(format!("shader pixel mismatch max={max_error} mae={mae}").into());
            }
            let frames = fixture.len();
            let report = serde_json::json!({"round":round,"backend":if rgba {"rgba_gl"}else{"yuv_gl"},"frames":frames,"decode_us_per_frame":decode.as_secs_f64()*1e6/frames as f64,"completed_upload_draw_us_per_frame":render.as_secs_f64()*1e6/frames as f64,"pipeline_hz":frames as f64/(decode+render).as_secs_f64(),"timed_process_cpu_seconds":process_cpu,"rgba_mae":mae,"rgba_max_error":max_error,"live_contexts":Renderer::live_contexts(),"endpoint":"software decode plus glFinish offscreen; excludes correctness readback; not swap/scanout or live session"});
            println!("::notice::RUST_GL_REFERENCE {report}");
            results.push(report);
        }
    }
    // Fixed-size contexts are intentionally recreated for size changes. Check
    // odd plane geometry, rejection before FFI, and repeated cleanup too.
    for (width, height) in [(2, 2), (67, 51), (128, 72)] {
        let mut renderer = Renderer::new(width, height, false)?;
        if Renderer::new(width, height, false).is_ok() {
            return Err("overlapping EGL owner accepted".into());
        }
        let mut frame = foss_rdp_core::codec::openh264::Yuv420Frame {
            width,
            height,
            timestamp_us: 0,
            planes: [
                vec![96; width * height],
                vec![64; width.div_ceil(2) * height.div_ceil(2)],
                vec![176; width.div_ceil(2) * height.div_ceil(2)],
            ],
        };
        frame.planes[0].pop();
        if renderer.yuv(&frame).is_ok() {
            return Err("short plane accepted".into());
        }
        frame.planes[0].push(96);
        for (i, pixel) in frame.planes[1].iter_mut().enumerate() {
            *pixel = (i % 200 + 20) as u8;
        }
        renderer.yuv(&frame)?;
        let pixels = renderer.read()?;
        for y in 0..height {
            for x in 0..width {
                let luma = (96.0 - 16.0) * 255.0 / 219.0;
                let u = (f64::from(frame.planes[1][(y / 2) * width.div_ceil(2) + x / 2]) - 128.0)
                    * 255.0
                    / 224.0;
                let v = (176.0 - 128.0) * 255.0 / 224.0;
                for (channel, expected) in [
                    luma + 1.402 * v,
                    luma - 0.344136 * u - 0.714136 * v,
                    luma + 1.772 * u,
                ]
                .into_iter()
                .enumerate()
                {
                    if (f64::from(pixels[(y * width + x) * 4 + channel])
                        - expected.clamp(0.0, 255.0))
                    .abs()
                        > 2.0
                    {
                        return Err("odd-plane chroma geometry mismatch".into());
                    }
                }
            }
        }
        renderer.close()?;
    }
    if Renderer::live_contexts() != 0 {
        return Err("repeated cleanup leaked".into());
    }
    std::fs::write(
        "rust-gl-reference.json",
        serde_json::to_vec_pretty(&results)?,
    )?;
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The native GL reference probe currently supports Linux only.");
    std::process::exit(2);
}
