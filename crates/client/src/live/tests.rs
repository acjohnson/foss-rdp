use super::*;
use foss_rdp_core::{
    capture::{Frame, PixelFormat},
    codec::{OpenH264Encoder, VideoEncoder},
};
use foss_rdp_protocol::PROTOCOL_VERSION;
use foss_rdp_transport::FramedConnection;
use std::sync::mpsc as sync;
use tokio::net::TcpListener;
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}
fn wait(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while !condition() {
        assert!(Instant::now() < deadline, "session condition timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}
async fn start(connection: &mut FramedConnection, width: u32, color: [u8; 4], audio: bool) {
    start_with_clipboard(connection, width, color, audio, false).await;
}
async fn start_with_clipboard(
    connection: &mut FramedConnection,
    width: u32,
    color: [u8; 4],
    audio: bool,
    clipboard: bool,
) {
    assert!(matches!(
        connection.recv_message::<ClientMessage>().await.unwrap(),
        Some(ClientMessage::Hello { .. })
    ));
    connection
        .send(&ServerMessage::Hello {
            version: PROTOCOL_VERSION,
            server_name: "reconnect-test".into(),
            auth_required: false,
            audio: audio.then(|| AUDIO_FORMAT.into()),
            resumption: None,
            clipboard: clipboard.then(|| CAPABILITY.into()),
        })
        .await
        .unwrap();
    assert!(matches!(
        connection.recv_message::<ClientMessage>().await.unwrap(),
        Some(ClientMessage::StartStream { display: 2 })
    ));
    picture(connection, width, color).await;
}
async fn picture(connection: &mut FramedConnection, width: u32, color: [u8; 4]) {
    connection
        .send(&ServerMessage::StreamStarted {
            session_id: "fresh".into(),
            width,
            height: 32,
            fps: 30,
            codec: "h264".into(),
        })
        .await
        .unwrap();
    let mut encoder = OpenH264Encoder::new(30, 1_000_000).unwrap();
    let encoded = encoder
        .encode(&Frame {
            width,
            height: 32,
            stride: width as usize * 4,
            format: PixelFormat::Bgra8,
            data: color.repeat(width as usize * 32),
            timestamp_us: 0,
        })
        .unwrap()
        .unwrap();
    assert!(encoded.key_frame);
    connection
        .send(&ServerMessage::VideoFrame {
            pts_us: 0,
            key_frame: true,
            data: encoded.data,
        })
        .await
        .unwrap();
}
// Keep draining until the test observes the terminal state. Socket EOF is not
// the acknowledgement: runtime teardown/compatibility layers can delay it.
// Dropping with an unread heartbeat before Bye is consumed can reset Windows
// sockets and turn this fixture into an unintended transport-failure test.
async fn bye_and_drain(
    connection: &mut FramedConnection,
    mut consumed: tokio::sync::oneshot::Receiver<()>,
) {
    connection.send(&ServerMessage::Bye).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut eof = false;
        loop {
            tokio::select! {
                ack = &mut consumed => { ack.expect("terminal-state observer dropped"); break; }
                next = connection.recv_message::<ClientMessage>(), if !eof => {
                    match next.unwrap() {
                        Some(ClientMessage::Ping { .. }) => {},
                        None => eof = true,
                        other => panic!("unexpected terminal message: {other:?}"),
                    }
                }
            }
        }
    })
    .await
    .expect("client did not observe terminal Bye");
}

// Test-only reference conversion keeps the same reconnect/color assertions
// for both outputs; production YUV rendering never traverses this function.
fn poll_output(live: &LiveSession) -> mailbox::Poll<Frame> {
    if let Some(frames) = &live.yuv_frames {
        frames.poll(Duration::ZERO).map(|f| {
            let mut data = Vec::with_capacity(f.width * f.height * 4);
            for y in 0..f.height {
                for x in 0..f.width {
                    let l = (f32::from(f.planes[0][y * f.width + x]) - 16.0) * 255.0 / 219.0;
                    let ci = (y / 2) * f.width.div_ceil(2) + x / 2;
                    let u = (f32::from(f.planes[1][ci]) - 128.0) * 255.0 / 224.0;
                    let v = (f32::from(f.planes[2][ci]) - 128.0) * 255.0 / 224.0;
                    data.extend_from_slice(&[
                        (l + 1.402 * v).clamp(0.0, 255.0) as u8,
                        (l - 0.344136 * u - 0.714136 * v).clamp(0.0, 255.0) as u8,
                        (l + 1.772 * u).clamp(0.0, 255.0) as u8,
                        255,
                    ]);
                }
            }
            Frame {
                width: f.width as u32,
                height: f.height as u32,
                stride: f.width * 4,
                format: PixelFormat::Rgba8,
                data,
                timestamp_us: f.timestamp_us,
            }
        })
    } else {
        live.frames.poll(Duration::ZERO)
    }
}
fn live(port: u16) -> LiveSession {
    live_mode(port, false)
}
fn live_mode(port: u16, yuv: bool) -> LiveSession {
    let runtime = runtime();
    let address = format!("127.0.0.1:{port}");
    let (client, info) = runtime.block_on(async {
        let mut client = Client::connect(&address, "test").await.unwrap();
        let info = client.request_stream(2).await.unwrap();
        (client, info)
    });
    LiveSession::start_output(
        runtime,
        client,
        info,
        Options {
            recording: None,
            address,
            name: "test".into(),
            display: 2,
            timeout: Duration::from_secs(30),
            auth_token: None,
        },
        yuv,
    )
    .unwrap()
}
#[test]
fn eof_reconnects_with_fresh_decoder_dimensions_safe_input_and_mute() {
    reconnect_output(false);
}
#[test]
fn yuv_reconnects_with_fresh_decoder_dimensions_safe_input_and_mute() {
    reconnect_output(true);
}
fn reconnect_output(yuv: bool) {
    let (ready, port) = sync::channel();
    let (seen, events) = sync::channel();
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap().port()).unwrap();
            for cycle in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut conn = FramedConnection::from_stream(socket);
                start(
                    &mut conn,
                    if cycle == 0 { 32 } else { 64 },
                    if cycle == 0 {
                        [0, 0, 255, 255]
                    } else {
                        [255, 0, 0, 255]
                    },
                    cfg!(target_os = "linux"),
                )
                .await;
                loop {
                    match conn.recv_message::<ClientMessage>().await {
                        Ok(Some(ClientMessage::Ping { seq })) => {
                            conn.send(&ServerMessage::Pong { seq }).await.unwrap()
                        }
                        Ok(Some(ClientMessage::StartAudio { .. })) => {
                            seen.send((cycle, "audio")).unwrap();
                            conn.send(&ServerMessage::AudioError {
                                message: "no device in unit test".into(),
                            })
                            .await
                            .unwrap();
                        }
                        Ok(Some(ClientMessage::Input {
                            event:
                                InputEvent::Key {
                                    keysym: 97,
                                    pressed: true,
                                    ..
                                },
                        })) => {
                            seen.send((cycle, "key")).unwrap();
                            if cycle == 0 {
                                break;
                            }
                        }
                        Ok(None) | Err(_) => break,
                        _ => {}
                    }
                }
            }
        })
    });
    let live = live_mode(port.recv().unwrap(), yuv);
    wait(|| matches!(poll_output(&live), mailbox::Poll::Frame(_)));
    if cfg!(target_os = "linux") {
        assert!(live.set_audio(false));
    }
    assert!(live.input(InputEvent::Key {
        keysym: 97,
        pressed: true,
        modifiers: 0
    }));
    wait(|| live.status.lock().unwrap().phase == "reconnecting");
    assert!(!live.input(InputEvent::Key {
        keysym: 98,
        pressed: true,
        modifiers: 0
    }));
    wait(|| live.status.lock().unwrap().generation == 2);
    let mut fresh = false;
    wait(|| {
        if let mailbox::Poll::Frame(queued) = poll_output(&live) {
            assert_eq!(queued.frame.width, 64);
            assert!(queued.frame.data[2] > 180 && queued.frame.data[0] < 80);
            fresh = true;
        }
        fresh
    });
    assert!(!live.input(InputEvent::Key {
        keysym: 97,
        pressed: true,
        modifiers: 0
    }));
    assert!(!live.input(InputEvent::Key {
        keysym: 98,
        pressed: true,
        modifiers: 0
    }));
    live.input(InputEvent::Key {
        keysym: 97,
        pressed: false,
        modifiers: 0,
    });
    assert!(live.input(InputEvent::Key {
        keysym: 97,
        pressed: true,
        modifiers: 0
    }));
    assert!(!live.audio.lock().unwrap().requested);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        assert_ne!(event, (1, "audio"));
        if event == (1, "key") {
            break;
        }
    }
    drop(live);
    server.join().unwrap();
}
#[test]
fn heartbeat_detects_silent_socket_and_close_cancels_a_stalled_handshake() {
    let (ready, port) = sync::channel();
    let (accepted, second) = sync::channel();
    let (shutdown, stop) = tokio::sync::oneshot::channel::<()>();
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap().port()).unwrap();
            let (socket, _) = listener.accept().await.unwrap();
            let mut conn = FramedConnection::from_stream(socket);
            start(&mut conn, 32, [0, 0, 255, 255], false).await;
            // Keep the first socket open but never answer heartbeats; accept a new
            // TCP connection and never answer its Hello either.
            let (pending, _) = listener.accept().await.unwrap();
            accepted.send(()).unwrap();
            let _ = stop.await;
            drop(pending);
            drop(conn);
        })
    });
    let live = live(port.recv().unwrap());
    second.recv_timeout(Duration::from_secs(12)).unwrap();
    assert_eq!(live.status.lock().unwrap().phase, "reconnecting");
    let at = Instant::now();
    drop(live);
    assert!(
        at.elapsed() < Duration::from_secs(2),
        "cancel waited for handshake timeout"
    );
    let _ = shutdown.send(());
    server.join().unwrap();
}
#[test]
fn explicit_remote_bye_stops_instead_of_retrying() {
    let (ready, port) = sync::channel();
    let (observed, consumed) = tokio::sync::oneshot::channel();
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap().port()).unwrap();
            let (socket, _) = listener.accept().await.unwrap();
            let mut conn = FramedConnection::from_stream(socket);
            start(&mut conn, 32, [0, 0, 255, 255], false).await;
            bye_and_drain(&mut conn, consumed).await;
            assert!(
                tokio::time::timeout(Duration::from_secs(1), listener.accept())
                    .await
                    .is_err()
            );
        })
    });
    let live = live(port.recv().unwrap());
    wait(|| live.status.lock().unwrap().phase == "stopped");
    observed.send(()).unwrap();
    drop(live);
    server.join().unwrap();
}

#[test]
fn shared_engine_negotiates_rotates_and_falls_back_only_after_rejection() {
    let (ready, port) = sync::channel();
    let (observed, mut consumed) = {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (tx, Some(rx))
    };
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap().port()).unwrap();
            for cycle in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut connection = FramedConnection::from_stream(socket);
                assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::Hello { .. })));
                connection.send(&ServerMessage::Hello {
                    version: PROTOCOL_VERSION, server_name: "resumable".into(),
                    auth_required: false, audio: None, resumption: Some(format!("capability-{cycle}")), clipboard: None,
                }).await.unwrap();
                let request = connection.recv_message::<ClientMessage>().await.unwrap();
                if cycle == 0 {
                    assert!(matches!(request, Some(ClientMessage::StartResumableStream { display: 2 })));
                } else {
                    assert!(matches!(request, Some(ClientMessage::ResumeStream { token, display: 2 }) if token == format!("capability-{}", cycle - 1)));
                    if cycle == 2 {
                        // Expiry/restart/revocation requires a fresh approval,
                        // not a silently accepted old capability.
                        connection.send(&ServerMessage::ResumeRejected).await.unwrap();
                        assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::StartResumableStream { display: 2 })));
                    }
                }
                picture(&mut connection, 32, [0, 0, 255, 255]).await;
                assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::ConfirmResumption)));
                if cycle < 2 {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    continue; // real EOF triggers the shared recovery engine
                }
                bye_and_drain(&mut connection, consumed.take().unwrap()).await;
            }
            // Intentional/terminal shutdown revokes the latest capability over
            // a fresh transport, even though the streaming socket has closed.
            let (socket, _) = listener.accept().await.unwrap();
            let mut connection = FramedConnection::from_stream(socket);
            assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::Hello { .. })));
            connection.send(&ServerMessage::Hello { version: PROTOCOL_VERSION, server_name: "cleanup".into(), auth_required: false, audio: None, resumption: Some("unused".into()), clipboard: None }).await.unwrap();
            assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::RevokeResume { token }) if token == "capability-2"));
        });
    });
    let live = live(port.recv().unwrap());
    wait(|| live.status.lock().unwrap().generation == 3);
    wait(|| live.status.lock().unwrap().phase == "stopped");
    observed.send(()).unwrap();
    drop(live);
    server.join().unwrap();
}

#[test]
fn clipboard_reconnect_drops_pending_updates_and_stale_write_acknowledgments() {
    fn text(value: &str) -> ClipboardText {
        ClipboardText::try_from(value.to_owned()).unwrap()
    }
    let (ready, port) = sync::channel();
    let (close_first, closed) = tokio::sync::oneshot::channel();
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            tokio::time::timeout(Duration::from_secs(20), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                ready.send(listener.local_addr().unwrap().port()).unwrap();
                let mut closed = Some(closed);
                for generation in 1..=2 {
                    let (socket, _) = listener.accept().await.unwrap();
                    let mut conn = FramedConnection::from_stream(socket);
                    start_with_clipboard(&mut conn, 32, [0, 0, 0, 255], false, true).await;
                    let mut negotiated = false;
                    loop {
                        match conn.recv_message::<ClientMessage>().await {
                            Ok(Some(ClientMessage::Ping { seq })) => {
                                conn.send(&ServerMessage::Pong { seq }).await.unwrap();
                            }
                            Ok(Some(ClientMessage::ClipboardConsent { enabled: true, .. })) => {
                                assert!(!negotiated);
                                negotiated = true;
                                conn.send(&ServerMessage::ClipboardConsent {
                                    enabled: true,
                                    png: false,
                                })
                                .await
                                .unwrap();
                                let value = if generation == 1 {
                                    "old in-flight"
                                } else {
                                    "new clipboard"
                                };
                                conn.send(&ServerMessage::ClipboardUpdate {
                                    text: text(value),
                                    html: None,
                                })
                                .await
                                .unwrap();
                            }
                            Ok(Some(ClientMessage::Input { .. })) if generation == 1 => {
                                assert!(negotiated);
                                conn.send(&ServerMessage::ClipboardUpdate {
                                    html: None,
                                    text: text("old pending"),
                                })
                                .await
                                .unwrap();
                                closed.take().unwrap().await.unwrap();
                                break;
                            }
                            Ok(Some(ClientMessage::ClipboardUpdate { .. })) => {
                                panic!("unexpected clipboard export")
                            }
                            Ok(None) | Err(_) => break,
                            _ => {}
                        }
                    }
                }
            })
            .await
            .expect("clipboard reconnect server timed out");
        });
    });
    let live = live(port.recv_timeout(Duration::from_secs(8)).unwrap());
    wait(|| live.clipboard_supported());
    assert!(live.set_clipboard(true));
    let mut delivery = None;
    wait(|| {
        delivery = live.take_clipboard();
        delivery.is_some()
    });
    let (old_generation, old_id, old) = delivery.take().unwrap();
    assert_eq!(old, text("old in-flight"));
    assert!(live.input(InputEvent::PointerMove { x: 0.5, y: 0.5 }));
    wait(|| live.clipboard.lock().unwrap().pending.as_ref() == Some(&text("old pending").into()));
    close_first.send(()).unwrap();
    wait(|| {
        let state = live.clipboard.lock().unwrap();
        state.generation > old_generation && state.supported
    });
    assert!(!live.clipboard_active());
    assert!(live.take_clipboard().is_none());
    assert!(live.set_clipboard(true));
    wait(|| {
        delivery = live.take_clipboard();
        delivery.is_some()
    });
    let (generation, id, value) = delivery.unwrap();
    assert_eq!(value, text("new clipboard"));
    live.finish_clipboard(old_generation, old_id, true);
    // Only the current generation may complete this new write.
    assert!(live.clipboard.lock().unwrap().in_flight.is_some());
    live.finish_clipboard(generation, id, true);
    assert!(live.clipboard.lock().unwrap().in_flight.is_none());
    assert!(!live.observe_clipboard(value));
    drop(live);
    server.join().unwrap();
}

#[test]
fn clipboard_png_reconnect_discards_partial_transfer_and_stale_write_ack() {
    use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, encode_clipboard_png, RgbaImage};
    use foss_rdp_protocol::clipboard_transfer::{outgoing, Format, Transfer};

    let image = |red| {
        encode_clipboard_png(&RgbaImage {
            width: 1,
            height: 1,
            rgba: vec![red, 20, 30, 128],
        })
        .unwrap()
    };
    let old = image(10);
    let new = image(42);
    let (ready, port) = sync::channel();
    let (close_first, closed) = tokio::sync::oneshot::channel();
    let (disabled_tx, disabled_rx) = sync::channel();
    let server = std::thread::spawn(move || {
        runtime().block_on(async {
            tokio::time::timeout(Duration::from_secs(20), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                ready.send(listener.local_addr().unwrap().port()).unwrap();
                let mut closed = Some(closed);
                for generation in 1..=2 {
                    let (socket, _) = listener.accept().await.unwrap();
                    let mut conn = FramedConnection::from_stream(socket);
                    start_with_clipboard(&mut conn, 32, [0, 0, 0, 255], false, true).await;
                    loop {
                        match conn.recv_message::<ClientMessage>().await {
                            Ok(Some(ClientMessage::Ping { seq })) => {
                                conn.send(&ServerMessage::Pong { seq }).await.unwrap();
                            }
                            Ok(Some(ClientMessage::ClipboardConsent {
                                enabled: true,
                                png: true,
                            })) => {
                                conn.send(&ServerMessage::ClipboardConsent {
                                    enabled: true,
                                    png: true,
                                })
                                .await
                                .unwrap();
                                if generation == 2 {
                                    conn.send(&ServerMessage::ClipboardImage {
                                        transfer: Transfer::Finish { id: 2 },
                                    })
                                    .await
                                    .unwrap();
                                }
                                let png = if generation == 1 { &old } else { &new };
                                for transfer in outgoing(1, &[(Format::Png, png)]).unwrap() {
                                    conn.send(&ServerMessage::ClipboardImage { transfer })
                                        .await
                                        .unwrap();
                                }
                                if generation == 1 {
                                    for transfer in outgoing(2, &[(Format::Png, png)]).unwrap() {
                                        if matches!(transfer, Transfer::Finish { .. }) {
                                            break;
                                        }
                                        conn.send(&ServerMessage::ClipboardImage { transfer })
                                            .await
                                            .unwrap();
                                    }
                                    closed.take().unwrap().await.unwrap();
                                    break;
                                }
                            }
                            Ok(Some(ClientMessage::ClipboardConsent {
                                enabled: false, ..
                            })) if generation == 2 => {
                                // Finish on a wire-level opt-out, not on an
                                // emulator-dependent socket close notification.
                                disabled_tx.send(()).unwrap();
                                break;
                            }
                            Ok(Some(ClientMessage::ClipboardImage { .. })) => {
                                panic!("clipboard image echoed back to the peer");
                            }
                            Ok(None) | Err(_) => break,
                            _ => {}
                        }
                    }
                }
            })
            .await
            .expect("PNG reconnect server timed out");
        });
    });
    let live = live(port.recv_timeout(Duration::from_secs(8)).unwrap());
    wait(|| live.clipboard_supported());
    assert!(live.set_clipboard_formats(true, true));
    let mut delivery = None;
    wait(|| {
        delivery = live.take_clipboard_png();
        delivery.is_some()
    });
    let (old_generation, old_id, old) = delivery.take().unwrap();
    assert_eq!(decode_clipboard_png(&old).unwrap().rgba, [10, 20, 30, 128]);
    close_first.send(()).unwrap();
    wait(|| {
        let state = live.clipboard.lock().unwrap();
        state.generation > old_generation && state.supported
    });
    assert!(live.take_clipboard_png().is_none());
    assert!(live.set_clipboard_formats(true, true));
    wait(|| {
        delivery = live.take_clipboard_png();
        delivery.is_some()
    });
    let (generation, id, new) = delivery.unwrap();
    assert_eq!(decode_clipboard_png(&new).unwrap().rgba, [42, 20, 30, 128]);
    live.finish_clipboard_png(old_generation, old_id, true);
    assert!(live.clipboard.lock().unwrap().image_in_flight.is_some());
    live.finish_clipboard_png(generation, id, true);
    live.observe_clipboard_png(Some(new));
    assert!(live.set_clipboard(false));
    assert!(live.take_clipboard_png().is_none());
    disabled_rx
        .recv_timeout(Duration::from_secs(8))
        .expect("server did not receive clipboard opt-out after reconnect");
    drop(live);
    server.join().unwrap();
}
