//! foss-rdp CLI client.
//!
//! ```sh
//! cargo run -p foss-rdp-client -- [addr]              # interactive viewer
//! cargo run -p foss-rdp-client -- [addr] --smoke      # handshake + pings only
//! cargo run -p foss-rdp-client -- [addr] --frames 60  # headless: decode N frames
//! ```
//!
//! The interactive mode opens a window rendering the remote screen and
//! forwards local mouse/keyboard input. `--frames` is the headless variant
//! used for integration testing (e.g. under Xvfb in CI).

mod auth;
mod cli;
#[cfg(target_os = "linux")]
mod focused_clipboard;
mod input_map;
mod keyboard;
mod overlay;
mod replay;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use foss_rdp_client::viewer_clipboard;
mod viewer_pacing;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use foss_rdp_client::{
    live::{mailbox::Poll, LiveSession, Options},
    Client,
};
use foss_rdp_core::capture::Frame;
use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
use foss_rdp_core::input::modifiers;
use foss_rdp_protocol::{ClientMessage, InputEvent, ServerMessage};
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
#[cfg(all(target_os = "linux", feature = "native-gl"))]
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
enum ViewFrame {
    Rgba(Frame),
    Yuv(foss_rdp_core::codec::openh264::Yuv420Frame),
}
impl ViewFrame {
    fn timestamp_us(&self) -> u64 {
        match self {
            Self::Rgba(f) => f.timestamp_us,
            Self::Yuv(f) => f.timestamp_us,
        }
    }
    fn dimensions(&self) -> (usize, usize) {
        match self {
            Self::Rgba(f) => (f.width as usize, f.height as usize),
            Self::Yuv(f) => (f.width, f.height),
        }
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "arguments must be valid UTF-8".to_string())
        })
        .collect::<Result<Vec<_>, _>>();
    let action = args.and_then(|args| cli::parse_args(args, |key| std::env::var(key).ok()));
    let config = match action {
        Ok(cli::Action::Help) => {
            print!("{}", cli::help());
            return Ok(());
        }
        Ok(cli::Action::Version) => {
            println!(
                "foss-rdp-client {VERSION} ({})",
                foss_rdp_core::BUILD_COMMIT
            );
            return Ok(());
        }
        Ok(cli::Action::Run(config)) => config,
        Err(error) => {
            eprintln!("error: {error}\nTry --help for usage.");
            std::process::exit(2);
        }
    };
    if let Some(path) = config.replay.as_deref() {
        return replay::run(path, config.replay_decode_only, config.replay_arrivals);
    }
    match config.mode {
        cli::Mode::Smoke { pings } => smoke(config, pings),
        cli::Mode::Frames(n) => frames(config, n),
        cli::Mode::Interactive => interactive(config),
    }
}

/// Handshake + pings + best-effort stream request. No window.
fn smoke(config: cli::Config, pings: u32) -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async move {
        println!("connecting to {} ...", config.address);
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect_with_auth(
                &config.address,
                &config.name,
                config.auth_token.as_deref().map(|token| token.expose()),
            ),
        )
        .await??;
        println!("connected to server '{}'", client.server_name);
        for i in 1..=pings {
            let rtt = tokio::time::timeout(config.timeout, client.ping()).await??;
            println!("ping {i}: {rtt} ms");
        }
        match tokio::time::timeout(config.timeout, client.request_stream(config.display)).await {
            Ok(Ok(info)) => println!(
                "stream: {}x{} @ {} fps ({})",
                info.width, info.height, info.fps, info.codec
            ),
            Ok(Err(err)) => println!("stream request: {err}"),
            Err(err) => println!("stream request timed out: {err}"),
        }
        client.bye().await?;
        println!("bye");
        Ok(())
    })
}

/// Headless: decode `count` frames, report throughput, exit 0 on success.
fn frames(config: cli::Config, count: usize) -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect_with_auth(
                &config.address,
                &config.name,
                config.auth_token.as_deref().map(|token| token.expose()),
            ),
        )
        .await??;
        let info =
            tokio::time::timeout(config.timeout, client.request_stream(config.display)).await??;
        println!(
            "streaming {}x{} @ {} fps ({}, session {})",
            info.width, info.height, info.fps, info.codec, info.session_id
        );

        let (mut reader, mut writer) = client.split();
        let mut decoder = OpenH264Decoder::new()?;
        let mut decoded = 0usize;
        let mut bytes = 0u64;
        let started = Instant::now();

        while decoded < count {
            match reader.recv_message::<ServerMessage>().await? {
                Some(ServerMessage::VideoFrame {
                    pts_us,
                    key_frame,
                    data,
                }) => {
                    bytes += data.len() as u64;
                    let encoded = EncodedFrame {
                        codec: CodecId::H264,
                        data,
                        key_frame,
                        pts_us,
                    };
                    match decoder.decode(&encoded) {
                        Ok(frame) => {
                            decoded += 1;
                            if decoded == 1 {
                                println!(
                                    "first frame {}x{} after {:.1} ms",
                                    frame.width,
                                    frame.height,
                                    started.elapsed().as_secs_f64() * 1000.0
                                );
                            }
                        }
                        Err(err) => println!("decode (retrying): {err}"),
                    }
                }
                Some(ServerMessage::Error { message }) => {
                    return Err(format!("server error: {message}").into());
                }
                Some(ServerMessage::StreamStopped) | Some(ServerMessage::Bye) | None => break,
                Some(_) => {}
            }
        }

        let elapsed = started.elapsed().as_secs_f64();
        println!(
            "decoded {decoded}/{count} frames, {bytes} encoded bytes in {elapsed:.2}s ({:.1} fps)",
            decoded as f64 / elapsed.max(f64::EPSILON)
        );
        writer.send(&ClientMessage::Bye).await.ok();

        if decoded == count {
            Ok(())
        } else {
            Err("stream ended before all frames arrived".into())
        }
    })
}

#[cfg(all(target_os = "linux", feature = "native-gl"))]
fn open_gl(
    window: &Window,
    renderer_mode: &str,
    w: usize,
    h: usize,
) -> Result<foss_rdp_core::render::native_gl::Renderer, Box<dyn std::error::Error>> {
    match (
        window
            .display_handle()
            .map_err(|e| format!("display handle: {e}"))?
            .as_raw(),
        window
            .window_handle()
            .map_err(|e| format!("window handle: {e}"))?
            .as_raw(),
    ) {
        (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(handle)) => {
            let display = display.display.ok_or("missing Xlib display")?;
            // SAFETY: window/display stay live until explicit renderer close.
            Ok(unsafe {
                foss_rdp_core::render::native_gl::Renderer::window(
                    w,
                    h,
                    renderer_mode == "gl-rgba",
                    display.as_ptr(),
                    handle.window,
                )
            }?)
        }
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(handle)) => {
            // SAFETY: system-backed libwayland objects stay live in window;
            // configure acknowledgement and native resize precede each swap.
            Ok(unsafe {
                foss_rdp_core::render::native_gl::Renderer::wayland(
                    w,
                    h,
                    renderer_mode == "gl-rgba",
                    display.display.as_ptr(),
                    handle.surface.as_ptr(),
                )
            }?)
        }
        _ => Err("GL viewer requires native Linux X11 or Wayland handles".into()),
    }
}

/// Interactive viewer: window + input forwarding.
fn interactive(config: cli::Config) -> Result<(), Box<dyn std::error::Error>> {
    let renderer_mode =
        std::env::var("FOSS_RDP_RUST_RENDERER").unwrap_or_else(|_| "software".into());
    if !matches!(renderer_mode.as_str(), "software" | "gl-rgba" | "gl-yuv") {
        return Err("unknown FOSS_RDP_RUST_RENDERER".into());
    }
    if renderer_mode != "software" && !cfg!(all(target_os = "linux", feature = "native-gl")) {
        return Err("Native GL rendering requires Linux and a binary built with GL support. Use a GL-enabled Linux release, or build from source with: cargo build --release -p foss-rdp-client --features native-gl --bin foss-rdp-client. --features is a Cargo build option, not a client runtime option.".into());
    }
    let pacing = std::env::var("FOSS_RDP_RUST_PACING")
        .unwrap_or_else(|_| "target".into())
        .parse::<viewer_pacing::Pacing>()?;
    let progress = std::env::var("FOSS_RDP_RUST_PROBE_PROGRESS").as_deref() == Ok("1");
    let start_session = LiveSession::start;
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    let start_session = if renderer_mode == "gl-yuv" {
        LiveSession::start_yuv
    } else {
        start_session
    };
    // Phase 1: handshake and stream setup (blocking, before any window).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let (client, info) = rt.block_on(async {
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect_with_auth(
                &config.address,
                &config.name,
                config.auth_token.as_deref().map(|token| token.expose()),
            ),
        )
        .await??;
        let info =
            tokio::time::timeout(config.timeout, client.request_stream(config.display)).await??;
        Ok::<_, Box<dyn std::error::Error>>((client, info))
    })?;
    println!(
        "streaming {}x{} @ {} fps ({})",
        info.width, info.height, info.fps, info.codec
    );

    let recording = config.record.as_ref().map(|_| {
        Arc::new(Mutex::new(
            foss_rdp_client::live::recording::Recording::new(Duration::from_secs(30)),
        ))
    });
    let mut last_recording_second = None;
    let session = start_session(
        rt,
        client,
        info.clone(),
        Options {
            address: config.address.clone(),
            name: config.name.clone(),
            display: config.display,
            timeout: config.timeout,
            recording: recording.clone(),
            auth_token: config.auth_token.clone(),
        },
    )?;

    // Phase 3: UI loop on the main thread.
    let (mut w, mut h) = (info.width as usize, info.height as usize);
    let mut window = Window::new(
        &format!("foss-rdp — {}", config.address),
        w,
        h,
        WindowOptions {
            resize: renderer_mode != "software",
            use_gpu: if renderer_mode != "software" {
                minifb::UseGPU::Disabled
            } else {
                minifb::UseGPU::Auto
            },
            ..WindowOptions::default()
        },
    )
    .map_err(|e| format!("failed to open window: {e}"))?;
    // X11 uses _NET_WM_ICON; Wayland resolves icons via installed desktop IDs.
    #[cfg(target_os = "linux")]
    if matches!(
        window.window_handle().map(|handle| handle.as_raw()),
        Ok(RawWindowHandle::Xlib(_)) | Ok(RawWindowHandle::Xcb(_))
    ) {
        let pixels: &[u64] = include!("../../../assets/icons/client-argb.rs");
        if let Ok(icon) = minifb::Icon::try_from(pixels) {
            window.set_icon(icon);
        }
    }
    // Created after the window, explicitly closed before it. The renderer
    // never outlives the borrowed Xlib display/window and never crosses threads.
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    let mut gl = if renderer_mode != "software" {
        Some(open_gl(&window, &renderer_mode, w, h)?)
    } else {
        None
    };
    let window_backend = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => "wayland",
        Ok(RawWindowHandle::Xlib(_)) => "x11",
        _ => "other",
    };
    println!("RUST_WINDOW_BACKEND {window_backend}");
    let target_fps = config.max_fps.map_or(info.fps, |limit| info.fps.min(limit));
    window.set_target_fps(pacing.window_fps(target_fps));
    // minifb's Wayland backend reports scroll in Wayland surface coordinates;
    // its X11 and other desktop backends report wheel ticks with the opposite
    // sign. Use the actual window handle, not WAYLAND_DISPLAY, because minifb
    // can fall back to X11 even in a Wayland session.
    let scroll_backend = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => ScrollBackend::Wayland,
        Ok(RawWindowHandle::Win32(_)) => ScrollBackend::Windows,
        _ => ScrollBackend::Ticks,
    };

    let mut frame_clock = viewer_pacing::FrameClock::new(Instant::now(), target_fps);
    let mut buf = vec![0u32; w * h];
    let mut latest: Option<Frame> = None;
    let key_edges = keyboard::Edges::default();
    window.set_input_callback(Box::new(key_edges.clone()));
    let mut keyboard = keyboard::Keyboard::default();
    let mut prev_buttons = [false; 3];
    let mut prev_mouse: Option<(f32, f32)> = None;
    let viewer_start = Instant::now();
    let mut unique_frames = 0u64;
    let mut successful_fresh_window_updates = 0u64;
    let mut last_consumed_pts = None;
    let mut consumption_cadence = foss_rdp_client::live::metrics::Cadence::default();
    let mut poll_cost = foss_rdp_client::live::metrics::Distribution::default();
    let mut rgba_pack_cost = foss_rdp_client::live::metrics::Distribution::default();
    let mut window_cost = foss_rdp_client::live::metrics::Distribution::default();
    #[allow(unused_mut)] // GL submission is compiled only on supported Linux builds.
    let mut present_cost = foss_rdp_client::live::metrics::Distribution::default();
    let mut loop_cost = foss_rdp_client::live::metrics::Distribution::default();
    let mut stale_repacks = 0u64;
    let mut empty_polls = 0u64;
    let mut last_progress = Instant::now();
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    let mut previous_surface_size = None;
    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    let mut last_presented_size = (0, 0);
    let mut update_cost = foss_rdp_client::live::metrics::Distribution::default();
    let initial_decoded = session
        .metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .decoded;

    let mut last_generation = 0;
    let mut last_phase = String::new();
    let mut last_notice: Option<String> = None;
    let mut audio_shortcut_down = false;
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let mut clipboard = viewer_clipboard::ViewerClipboard::new(recording.is_none());
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let mut clipboard_shortcut_down = false;
    #[cfg(target_os = "linux")]
    let mut focused_clipboard = if recording.is_none() && !clipboard.available() {
        focused_clipboard::FocusedClipboard::for_window(&window)
    } else {
        None
    };
    'viewer: while window.is_open() {
        let _loop_sample = foss_rdp_client::live::metrics::ScopedObservation::new(&mut loop_cost);
        let state = session
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        clipboard.tick(&session, state.generation, state.phase == "connected");
        #[cfg(target_os = "linux")]
        if let Some(focused) = focused_clipboard.as_mut() {
            focused.tick(
                &mut window,
                &session,
                state.generation,
                state.phase == "connected",
            );
        }
        let notice = overlay::notice(
            state.phase,
            state.reason.as_deref(),
            state.reconnect_attempts,
        );
        if let Some(recording) = &recording {
            let capture = recording.lock().unwrap_or_else(|e| e.into_inner());
            if capture.finished()
                || state.generation > 1
                || matches!(state.phase, "reconnecting" | "stopped")
            {
                break;
            }
            if let Some(second) = capture.elapsed().map(|elapsed| elapsed.as_secs()) {
                if last_recording_second != Some(second) {
                    last_recording_second = Some(second);
                    let prompt = match second {
                        0..=9 => "Scroll a web page",
                        10..=19 => "Click links or move a window",
                        _ => "Play a video",
                    };
                    window.set_title(&format!("Recording {second}/30 — {prompt}"));
                    if second.is_multiple_of(10) {
                        eprintln!("Recording {second}/30: {prompt}");
                    }
                }
            }
        }
        if state.generation != last_generation || state.phase != last_phase {
            let target_fps = config
                .max_fps
                .map_or(state.info.fps, |limit| state.info.fps.min(limit));
            window.set_target_fps(pacing.window_fps(target_fps));
            frame_clock = viewer_pacing::FrameClock::new(Instant::now(), target_fps);
            window.set_title(&format!("foss-rdp — {} — {}", config.address, state.phase));
            println!("session {} generation {}", state.phase, state.generation);
            key_edges.drain();
            keyboard.reset(window.get_keys());
            prev_buttons = POINTER_BUTTONS.map(|(button, _)| window.get_mouse_down(button));
            prev_mouse = None;
            last_generation = state.generation;
            last_phase = state.phase.to_owned();
        }
        let poll_at = Instant::now();
        let mut fresh = false;
        let polled =
            if pacing == viewer_pacing::Pacing::FrameAware && !frame_clock.due(Instant::now()) {
                Poll::Timeout
            } else if let Some(frames) = &session.yuv_frames {
                frames.poll(std::time::Duration::ZERO).map(ViewFrame::Yuv)
            } else {
                session
                    .frames
                    .poll(std::time::Duration::ZERO)
                    .map(ViewFrame::Rgba)
            };
        poll_cost.observe(poll_at.elapsed());
        match polled {
            Poll::Frame(queued) => {
                fresh = true;
                frame_clock.consumed(Instant::now());
                last_consumed_pts = Some(queued.frame.timestamp_us());
                consumption_cadence.observe();
                {
                    let mut metrics = session.metrics.lock().unwrap_or_else(|e| e.into_inner());
                    metrics.polled += 1;
                    metrics.queue_residence.observe(queued.queued_at.elapsed());
                }
                (w, h) = queued.frame.dimensions();
                let at = Instant::now();
                #[cfg(all(target_os = "linux", feature = "native-gl"))]
                if let Some(gl) = &mut gl {
                    gl.resize(w, h)?;
                    match &queued.frame {
                        ViewFrame::Rgba(frame) => gl.rgba(frame)?,
                        ViewFrame::Yuv(frame) => gl.yuv(frame)?,
                    }
                }
                unique_frames += 1;
                update_cost.observe(at.elapsed());
                if let ViewFrame::Rgba(frame) = queued.frame {
                    buf.resize(w * h, 0);
                    latest = Some(frame);
                }
            }
            Poll::Error(error) => {
                eprintln!("session stopped: {error}");
                break;
            }
            _ => {
                empty_polls += 1;
            }
        }
        if renderer_mode == "software" {
            let shown = notice.as_ref().map(|notice| notice.text.as_str());
            let changed = shown != last_notice.as_deref();
            // A reconnect can last minutes, so repaint the band only when it or
            // the pixels underneath it change instead of on every frozen poll.
            let mut repacked = false;
            if let Some(frame) = latest
                .as_ref()
                .filter(|_| fresh || !pacing.cached() || changed)
            {
                let at = Instant::now();
                rgba_to_buffer(&frame.data, &mut buf);
                rgba_pack_cost.observe(at.elapsed());
                repacked = true;
                if !fresh {
                    stale_repacks += 1;
                }
            }
            let redraw = changed || repacked;
            if redraw {
                if let Some(notice) = &notice {
                    overlay::draw(notice, &mut buf, w);
                } else if !repacked {
                    buf.fill(0);
                }
                last_notice = shown.map(str::to_owned);
            }
            let at = Instant::now();
            if pacing == viewer_pacing::Pacing::FrameAware && !fresh && !redraw {
                window.update();
            } else {
                window
                    .update_with_buffer(&buf, w, h)
                    .map_err(|e| format!("window update: {e}"))?;
            }
            window_cost.observe(at.elapsed());
        } else {
            #[cfg(all(target_os = "linux", feature = "native-gl"))]
            if let Some(gl) = &gl {
                window.prepare_external_gl();
                let (surface_w, surface_h) = window.get_size();
                if previous_surface_size != Some((surface_w, surface_h)) {
                    println!("RUST_SURFACE_SIZE {surface_w} {surface_h}");
                    previous_surface_size = Some((surface_w, surface_h));
                }
                gl.surface_size(surface_w, surface_h)?;
                // Redraw retained texture on resize; idle updates still pump
                // native events. Target controls retain the original behavior.
                if fresh
                    || pacing != viewer_pacing::Pacing::FrameAware
                    || window.get_size() != last_presented_size
                {
                    let at = Instant::now();
                    gl.present()?;
                    present_cost.observe(at.elapsed());
                    last_presented_size = window.get_size();
                }
            }
            let at = Instant::now();
            window.update();
            window_cost.observe(at.elapsed());
        }
        if fresh {
            successful_fresh_window_updates += 1;
        }
        if progress && last_progress.elapsed() >= std::time::Duration::from_millis(250) {
            let metrics = session.metrics.lock().unwrap_or_else(|e| e.into_inner());
            println!(
                "RUST_VIEWER_PROGRESS {}",
                serde_json::json!({"decoded":metrics.decoded,"unique_frames":unique_frames,"last_consumed_pts_us":last_consumed_pts})
            );
            last_progress = Instant::now();
        }
        // Native callbacks preserve every edge, even a complete tap between
        // video frames. Modifier masks reflect each edge, not the final frame.
        for (key, pressed) in key_edges.drain() {
            let forward = keyboard.edge(
                key,
                pressed,
                state.phase == "connected" && !config.view_only,
            );
            if pressed && keyboard.quit_requested() {
                break 'viewer;
            }
            let shortcut = keyboard.held.contains(&Key::M)
                && keyboard.held.contains(&Key::LeftCtrl)
                && keyboard.held.contains(&Key::LeftAlt);
            if shortcut && !audio_shortcut_down {
                let enabled = session
                    .audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .requested;
                let _ = session.set_audio(!enabled);
            }
            audio_shortcut_down = shortcut;
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            {
                let shortcut = keyboard.held.contains(&Key::B)
                    && keyboard.held.contains(&Key::LeftCtrl)
                    && keyboard.held.contains(&Key::LeftAlt);
                if shortcut && !clipboard_shortcut_down && recording.is_none() {
                    #[cfg(target_os = "linux")]
                    if let Some(focused) = focused_clipboard.as_mut() {
                        focused.toggle(&session);
                    }
                    clipboard.toggle(&session);
                }
                clipboard_shortcut_down = shortcut;
            }
            if forward {
                if let Some(keysym) = input_map::keysym(key) {
                    session.input(InputEvent::Key {
                        keysym,
                        pressed,
                        modifiers: modifiers_from(&keyboard.held),
                    });
                }
            }
        }
        if state.phase != "connected" {
            continue;
        }
        if !config.view_only {
            // Pointer (normalized 0..=1; the server maps to screen pixels).
            if let Some((mx, my)) = window.get_mouse_pos(MouseMode::Pass) {
                let (window_w, window_h) = window.get_size();
                let nx = (mx / window_w.max(1) as f32).clamp(0.0, 1.0);
                let ny = (my / window_h.max(1) as f32).clamp(0.0, 1.0);
                let moved = prev_mouse
                    .map(|(px, py)| (px - nx).abs() > 0.0004 || (py - ny).abs() > 0.0004)
                    .unwrap_or(true);
                if moved {
                    session.input(InputEvent::PointerMove { x: nx, y: ny });
                    prev_mouse = Some((nx, ny));
                }
            }

            // Buttons.
            for (idx, (mb, code)) in POINTER_BUTTONS.into_iter().enumerate() {
                let down = window.get_mouse_down(mb);
                if down != prev_buttons[idx] {
                    session.input(InputEvent::PointerButton {
                        button: code,
                        pressed: down,
                    });
                    prev_buttons[idx] = down;
                }
            }

            if let Some((x, y)) = window.get_scroll_wheel() {
                let (dx, dy) = normalize_scroll(x, y, scroll_backend);
                if dx != 0.0 || dy != 0.0 {
                    session.input(InputEvent::Wheel { dx, dy });
                }
            }
        }
        if pacing == viewer_pacing::Pacing::FrameAware {
            std::thread::sleep(frame_clock.wait(Instant::now()));
        }
    }

    #[cfg(all(target_os = "linux", feature = "native-gl"))]
    if let Some(gl) = gl.take() {
        gl.close()?;
        if foss_rdp_core::render::native_gl::Renderer::live_contexts() != 0 {
            return Err("GL viewer context leaked".into());
        }
    }
    let metrics = session.metrics.lock().unwrap_or_else(|e| e.into_inner());
    println!(
        "RUST_VIEWER_TIMING {}",
        serde_json::json!({"backend":renderer_mode,"window_backend":window_backend,"pacing":pacing.name(),"successful_fresh_window_updates":successful_fresh_window_updates,"consumption_cadence":consumption_cadence.json(),"last_consumed_pts_us":last_consumed_pts,"stages":{"mailbox_poll":poll_cost.json(),"rgba_pack":rgba_pack_cost.json(),"window_update_including_pacing":window_cost.json(),"gl_present_submission":present_cost.json(),"loop_including_input":loop_cost.json(),"empty_polls":empty_polls,"stale_repacks":stale_repacks},"elapsed_seconds":viewer_start.elapsed().as_secs_f64(),"unique_frames":unique_frames,"decoded_during_loop":metrics.decoded.saturating_sub(initial_decoded),"upload_submission":update_cost.json(),"native":metrics.json(),"endpoint":"unique frames consumed by window loop; EGL swap submission or minifb update; not physical scanout","gl_cleanup":if renderer_mode=="software" {"not_applicable"}else{"closed_on_owner_before_window"}})
    );
    drop(metrics);
    drop(session);
    if let (Some(path), Some(recording)) = (&config.record, recording) {
        recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save(path, &info)?;
        println!("Saved local video recording: {}", path.display());
    }
    println!("disconnected");
    Ok(())
}

// Positive values mean scrolling right/down; one conventional wheel step is
// approximately 10 Wayland surface units. This is an approximation for
// minifb's non-Wayland backends, which report wheel ticks rather than pixels.
#[derive(Clone, Copy)]
enum ScrollBackend {
    Wayland,
    Windows,
    Ticks,
}

fn normalize_scroll(x: f32, y: f32, backend: ScrollBackend) -> (f32, f32) {
    match backend {
        ScrollBackend::Wayland => (x, y),
        // minifb scales Windows' 120-unit wheel detent by 0.1, to 12.
        ScrollBackend::Windows => (-x * (10.0 / 12.0), -y * (10.0 / 12.0)),
        ScrollBackend::Ticks => (-x * 10.0, -y * 10.0),
    }
}

// Protocol button numbers follow X11: left = 1, middle = 2, right = 3.
const POINTER_BUTTONS: [(MouseButton, u8); 3] = [
    (MouseButton::Left, 1),
    (MouseButton::Middle, 2),
    (MouseButton::Right, 3),
];

/// Convert an RGBA frame into minifb's `0x00RRGGBB` buffer.
fn rgba_to_buffer(rgba: &[u8], buf: &mut [u32]) {
    for (px, out) in rgba.as_chunks::<4>().0.iter().zip(buf.iter_mut()) {
        *out = (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]);
    }
}

/// Modifier bitfield from the currently held keys.
fn modifiers_from(keys: &HashSet<Key>) -> u8 {
    let mut m = 0;
    if keys.contains(&Key::LeftShift) || keys.contains(&Key::RightShift) {
        m |= modifiers::SHIFT;
    }
    if keys.contains(&Key::LeftCtrl) || keys.contains(&Key::RightCtrl) {
        m |= modifiers::CTRL;
    }
    if keys.contains(&Key::LeftAlt) || keys.contains(&Key::RightAlt) {
        m |= modifiers::ALT;
    }
    if keys.contains(&Key::LeftSuper) || keys.contains(&Key::RightSuper) {
        m |= modifiers::META;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_is_normalized_for_wayland_and_tick_backends() {
        assert_eq!(
            normalize_scroll(2.0, -15.0, ScrollBackend::Wayland),
            (2.0, -15.0)
        );
        assert_eq!(
            normalize_scroll(-1.0, 1.0, ScrollBackend::Ticks),
            (10.0, -10.0)
        );
        let (_, dy) = normalize_scroll(0.0, 12.0, ScrollBackend::Windows);
        assert!((dy + 10.0).abs() < 0.001);
    }

    #[test]
    fn mouse_buttons_follow_protocol_numbering() {
        assert_eq!(POINTER_BUTTONS[0].1, 1);
        assert!(matches!(POINTER_BUTTONS[0].0, MouseButton::Left));
        assert_eq!(POINTER_BUTTONS[1].1, 2);
        assert!(matches!(POINTER_BUTTONS[1].0, MouseButton::Middle));
        assert_eq!(POINTER_BUTTONS[2].1, 3);
        assert!(matches!(POINTER_BUTTONS[2].0, MouseButton::Right));
    }

    #[test]
    fn rgba_buffer_conversion() {
        let rgba = [10u8, 20, 30, 255, 1, 2, 3, 255];
        let mut buf = [0u32; 1];
        rgba_to_buffer(&rgba, &mut buf);
        assert_eq!(buf[0], (10 << 16) | (20 << 8) | 30);
    }

    #[test]
    fn modifier_bits() {
        let mut keys = HashSet::new();
        assert_eq!(modifiers_from(&keys), 0);
        keys.insert(Key::LeftShift);
        keys.insert(Key::RightCtrl);
        assert_eq!(modifiers_from(&keys), modifiers::SHIFT | modifiers::CTRL);
    }
}
