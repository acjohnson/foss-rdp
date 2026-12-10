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

mod cli;
mod input_map;

use std::collections::HashSet;
use std::sync::mpsc as std_mpsc;
use std::time::Instant;

use foss_rdp_client::Client;
use foss_rdp_core::capture::Frame;
use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
use foss_rdp_core::input::modifiers;
use foss_rdp_protocol::{ClientMessage, InputEvent, ServerMessage};
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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
            println!("foss-rdp-client {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Ok(cli::Action::Run(config)) => config,
        Err(error) => {
            eprintln!("error: {error}\nTry --help for usage.");
            std::process::exit(2);
        }
    };
    match config.mode {
        cli::Mode::Smoke { pings } => smoke(config, pings),
        cli::Mode::Frames(n) => frames(config, n),
        cli::Mode::Interactive => interactive(config),
    }
}

/// Handshake + pings + best-effort stream request. No window.
fn smoke(config: cli::Config, pings: u32) -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        println!("connecting to {} ...", config.address);
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect(&config.address, &config.name),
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
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect(&config.address, &config.name),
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

/// Interactive viewer: window + input forwarding.
fn interactive(config: cli::Config) -> Result<(), Box<dyn std::error::Error>> {
    // Phase 1: handshake and stream setup (blocking, before any window).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (client, info) = rt.block_on(async {
        let mut client = tokio::time::timeout(
            config.timeout,
            Client::connect(&config.address, &config.name),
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

    // Phase 2: network worker — receives frames (decodes) and sends input.
    let (frame_tx, frame_rx) = std_mpsc::channel::<Frame>();
    let (input_tx, mut input_rx) = tokio::sync::mpsc::channel::<InputEvent>(256);
    let (reader, mut writer) = client.split();

    let worker = std::thread::spawn(move || {
        rt.block_on(async move {
            let mut reader = reader;
            let writer_task = tokio::spawn(async move {
                while let Some(event) = input_rx.recv().await {
                    if writer.send(&ClientMessage::Input { event }).await.is_err() {
                        break;
                    }
                }
                let _ = writer.send(&ClientMessage::Bye).await;
            });

            let mut decoder = match OpenH264Decoder::new() {
                Ok(decoder) => decoder,
                Err(err) => {
                    eprintln!("decoder init failed: {err}");
                    return;
                }
            };
            loop {
                match reader.recv_message::<ServerMessage>().await {
                    Ok(Some(ServerMessage::VideoFrame {
                        pts_us,
                        key_frame,
                        data,
                    })) => {
                        let encoded = EncodedFrame {
                            codec: CodecId::H264,
                            data,
                            key_frame,
                            pts_us,
                        };
                        match decoder.decode(&encoded) {
                            Ok(frame) => {
                                if frame_tx.send(frame).is_err() {
                                    break;
                                }
                            }
                            Err(err) => eprintln!("decode: {err}"),
                        }
                    }
                    Ok(Some(ServerMessage::Error { message })) => {
                        eprintln!("server: {message}");
                    }
                    Ok(Some(ServerMessage::StreamStopped))
                    | Ok(Some(ServerMessage::Bye))
                    | Ok(None) => break,
                    Ok(Some(_)) => {}
                    Err(err) => {
                        eprintln!("connection: {err}");
                        break;
                    }
                }
            }
            writer_task.abort();
        });
    });

    // Phase 3: UI loop on the main thread.
    let (w, h) = (info.width as usize, info.height as usize);
    let mut window = Window::new(
        &format!("foss-rdp — {}", config.address),
        w,
        h,
        WindowOptions::default(),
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
    let target_fps = config.max_fps.map_or(info.fps, |limit| info.fps.min(limit));
    window.set_target_fps(target_fps.max(1) as usize);
    // minifb's Wayland backend reports scroll in Wayland surface coordinates;
    // its X11 and other desktop backends report wheel ticks with the opposite
    // sign. Use the actual window handle, not WAYLAND_DISPLAY, because minifb
    // can fall back to X11 even in a Wayland session.
    let scroll_backend = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => ScrollBackend::Wayland,
        Ok(RawWindowHandle::Win32(_)) => ScrollBackend::Windows,
        _ => ScrollBackend::Ticks,
    };

    let mut buf = vec![0u32; w * h];
    let mut latest: Option<Frame> = None;
    let mut prev_keys: HashSet<Key> = HashSet::new();
    let mut prev_buttons = [false; 3];
    let mut prev_mouse: Option<(f32, f32)> = None;

    while window.is_open() && !window.is_key_down(Key::Escape) {
        while let Ok(frame) = frame_rx.try_recv() {
            latest = Some(frame);
        }
        if let Some(frame) = &latest {
            rgba_to_buffer(&frame.data, &mut buf);
        }
        window
            .update_with_buffer(&buf, w, h)
            .map_err(|e| format!("window update: {e}"))?;

        if !config.view_only {
            // Pointer (normalized 0..=1; the server maps to screen pixels).
            if let Some((mx, my)) = window.get_mouse_pos(MouseMode::Pass) {
                let nx = (mx / w as f32).clamp(0.0, 1.0);
                let ny = (my / h as f32).clamp(0.0, 1.0);
                let moved = prev_mouse
                    .map(|(px, py)| (px - nx).abs() > 0.0004 || (py - ny).abs() > 0.0004)
                    .unwrap_or(true);
                if moved {
                    input_tx
                        .blocking_send(InputEvent::PointerMove { x: nx, y: ny })
                        .ok();
                    prev_mouse = Some((nx, ny));
                }
            }

            // Buttons.
            for (idx, (mb, code)) in POINTER_BUTTONS.into_iter().enumerate() {
                let down = window.get_mouse_down(mb);
                if down != prev_buttons[idx] {
                    input_tx
                        .blocking_send(InputEvent::PointerButton {
                            button: code,
                            pressed: down,
                        })
                        .ok();
                    prev_buttons[idx] = down;
                }
            }

            if let Some((x, y)) = window.get_scroll_wheel() {
                let (dx, dy) = normalize_scroll(x, y, scroll_backend);
                if dx != 0.0 || dy != 0.0 {
                    input_tx.blocking_send(InputEvent::Wheel { dx, dy }).ok();
                }
            }

            // Keys: diff the currently-down set against the previous frame.
            let current: HashSet<Key> = window.get_keys().into_iter().collect();
            let mods = modifiers_from(&current);
            for key in current.difference(&prev_keys) {
                if let Some(keysym) = input_map::keysym(*key) {
                    input_tx
                        .blocking_send(InputEvent::Key {
                            keysym,
                            pressed: true,
                            modifiers: mods,
                        })
                        .ok();
                }
            }
            for key in prev_keys.difference(&current) {
                if let Some(keysym) = input_map::keysym(*key) {
                    input_tx
                        .blocking_send(InputEvent::Key {
                            keysym,
                            pressed: false,
                            modifiers: mods,
                        })
                        .ok();
                }
            }
            prev_keys = current;
        }
    }

    drop(input_tx);
    drop(frame_rx);
    let _ = worker.join();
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
