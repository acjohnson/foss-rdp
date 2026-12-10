//! foss-rdp server daemon.
//!
//! Milestone 1: versioned handshake, liveness pings, X11 screen streaming
//! (capture → H.264 → frames over the transport), and input injection.
//! Wayland/portal capture and hardware encoders arrive in M2 (see
//! `ARCHITECTURE.md` §9).

mod cli;

use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use foss_rdp_core::capture::Capture;
use foss_rdp_core::codec::{OpenH264Encoder, VideoEncoder};
use foss_rdp_core::input::{InputError, InputInjector};
use foss_rdp_core::platform;
use foss_rdp_protocol::{ClientMessage, InputEvent, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::{FramedConnection, TransportError};
use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "arguments must be valid UTF-8".to_string())
        })
        .collect::<Result<Vec<_>, _>>();
    let action = args.and_then(|args| cli::parse_args(args, |key| env::var(key).ok()));
    let config = match action {
        Ok(cli::Action::Help) => {
            print!("{}", cli::help());
            return Ok(());
        }
        Ok(cli::Action::Version) => {
            println!("foss-rdp-server {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Ok(cli::Action::Run(config)) => Arc::new(config),
        Err(error) => {
            eprintln!("error: {error}\nTry --help for usage.");
            std::process::exit(2);
        }
    };
    let filter = tracing_subscriber::EnvFilter::try_new(&config.log)
        .map_err(|error| format!("invalid --log filter: {error}"))?;
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let listener = TcpListener::bind(&config.address).await?;
    info!("foss-rdp server listening on {}", listener.local_addr()?);
    warn!("server connections are unauthenticated and unencrypted; use only on a trusted network");

    loop {
        let (stream, peer) = listener.accept().await?;
        let config = Arc::clone(&config);
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream, config).await {
                warn!("connection from {peer} ended with error: {err}");
            } else {
                info!("connection from {peer} closed");
            }
        });
    }
}

/// Handle one client connection: handshake, then the session loop.
async fn handle_client(stream: TcpStream, config: Arc<cli::Config>) -> Result<(), TransportError> {
    let (mut reader, mut writer) = FramedConnection::from_stream(stream).split();

    // All outgoing messages funnel through one channel so the session loop
    // (Pong, control replies) and the streaming task (VideoFrame) never
    // write to the socket concurrently.
    let (out_tx, mut out_rx) = mpsc::channel::<ServerMessage>(64);
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if writer.send(&msg).await.is_err() {
                break;
            }
        }
    });

    // --- Handshake -----------------------------------------------------
    match reader.recv_message::<ClientMessage>().await? {
        Some(ClientMessage::Hello {
            version,
            client_name,
        }) => {
            info!("hello from client '{client_name}' (protocol v{version})");
            if version != PROTOCOL_VERSION {
                out_tx
                    .send(ServerMessage::Error {
                        message: format!(
                            "unsupported protocol version {version}; server speaks v{PROTOCOL_VERSION}"
                        ),
                    })
                    .await
                    .ok();
                drop(out_tx);
                writer_task.await.ok();
                return Ok(());
            }
            out_tx
                .send(ServerMessage::Hello {
                    version: PROTOCOL_VERSION,
                    server_name: config.name.clone(),
                    // Pairing/token authentication is planned (ARCHITECTURE.md §5).
                    auth_required: false,
                })
                .await
                .ok();
        }
        other => {
            warn!("expected hello as first message, got: {other:?}");
            out_tx
                .send(ServerMessage::Error {
                    message: "expected hello as first message".into(),
                })
                .await
                .ok();
            drop(out_tx);
            writer_task.await.ok();
            return Ok(());
        }
    }

    // --- Session loop --------------------------------------------------
    let mut input: Option<InputJob> = None;
    let mut job: Option<StreamJob> = None;

    let result = loop {
        let msg = match reader.recv_message::<ClientMessage>().await {
            Ok(Some(msg)) => msg,
            Ok(None) => break Ok(()),
            Err(err) => break Err(err),
        };
        match msg {
            ClientMessage::Ping { seq } => {
                if out_tx.send(ServerMessage::Pong { seq }).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::StartStream { display } => {
                if job.is_some() {
                    out_tx
                        .send(ServerMessage::Error {
                            message: "already streaming; send stop_stream first".into(),
                        })
                        .await
                        .ok();
                    continue;
                }
                match start_stream(config.display.unwrap_or(display), &out_tx, &config).await {
                    Ok(new_job) => job = Some(new_job),
                    Err(message) => {
                        out_tx.send(ServerMessage::Error { message }).await.ok();
                    }
                }
            }
            ClientMessage::StopStream => {
                stop_stream(&mut job).await;
                if out_tx.send(ServerMessage::StreamStopped).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::Input { event } => {
                if !config.no_input {
                    let worker = input
                        .get_or_insert_with(|| start_input_worker(config.input_backend.clone()));
                    if worker.sender.send(event).await.is_err() {
                        warn!("input worker stopped unexpectedly");
                    }
                }
            }
            ClientMessage::Auth { .. } => {
                out_tx
                    .send(ServerMessage::AuthDenied {
                        reason: "authentication not implemented yet".into(),
                    })
                    .await
                    .ok();
            }
            ClientMessage::Hello { .. } => {
                warn!("duplicate hello ignored");
            }
            ClientMessage::Bye => {
                out_tx.send(ServerMessage::Bye).await.ok();
                break Ok(());
            }
        }
    };

    // --- Teardown ------------------------------------------------------
    stop_stream(&mut job).await;
    if let Some(input) = input {
        drop(input.sender);
        if let Err(err) = input.handle.await {
            warn!("input worker failed: {err}");
        }
    }
    drop(out_tx);
    writer_task.await.ok();
    result
}

/// A running capture→encode→send pipeline.
struct StreamJob {
    stop: Arc<AtomicBool>,
    handle: tokio::task::JoinHandle<()>,
}

/// Set up capture + encoder, announce the stream, spawn the stream task.
async fn start_stream(
    display_index: u32,
    out_tx: &mpsc::Sender<ServerMessage>,
    config: &cli::Config,
) -> Result<StreamJob, String> {
    let fps = config.fps;
    let bitrate = config.bitrate;
    let capture_backend = config.capture_backend.clone();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_task = stop.clone();
    let tx = out_tx.clone();
    let (ready_tx, ready_rx) = oneshot::channel();
    // Capture setup, use, and drop must all run outside async tasks: the
    // Wayland backend owns a Tokio runtime and blocks on portal operations.
    let handle = tokio::task::spawn_blocking(move || {
        let setup = || -> Result<_, String> {
            let capture = platform::create_capture(capture_backend.as_deref(), display_index)
                .map_err(|e| e.to_string())?;
            let (width, height) = capture.dimensions();
            if width == 0 || height == 0 {
                return Err(format!("display {display_index} reports {width}x{height}"));
            }
            let encoder = OpenH264Encoder::new(fps, bitrate).map_err(|e| e.to_string())?;
            let session_id = format!(
                "m1-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            tx.blocking_send(ServerMessage::StreamStarted {
                session_id,
                width,
                height,
                fps,
                codec: "h264".into(),
            })
            .map_err(|_| "connection closed".to_string())?;
            info!("stream started: display {display_index} {width}x{height} @ {fps} fps, {bitrate} bps");
            Ok((capture, encoder))
        };
        match setup() {
            Ok((capture, encoder)) => {
                // If the session disappeared during setup, drop capture here.
                if ready_tx.send(Ok(())).is_ok() {
                    stream_loop(capture, encoder, fps, stop_task, tx);
                }
            }
            Err(err) => {
                let _ = ready_tx.send(Err(err));
            }
        }
    });
    match ready_rx.await {
        Ok(Ok(())) => Ok(StreamJob { stop, handle }),
        Ok(Err(err)) => {
            let _ = handle.await;
            Err(err)
        }
        Err(_) => {
            let err = handle.await.err();
            Err(format!("capture worker failed: {err:?}"))
        }
    }
}

/// Input backends are synchronous too; keep their entire lifecycle on a
/// blocking worker, preserving input order without blocking Tokio's executor.
struct InputJob {
    sender: mpsc::Sender<InputEvent>,
    handle: tokio::task::JoinHandle<()>,
}

fn start_input_worker(backend: Option<String>) -> InputJob {
    start_input_worker_with(move || platform::create_input_injector(backend.as_deref()))
}

fn start_input_worker_with(
    create: impl Fn() -> Result<Box<dyn InputInjector>, InputError> + Send + 'static,
) -> InputJob {
    let (sender, mut receiver) = mpsc::channel::<InputEvent>(64);
    let handle = tokio::task::spawn_blocking(move || {
        // Initialize only after the first input, and at most once per client
        // connection. A missing portal or rejected consent is not fixed by
        // trying again for every mouse movement; doing so floods logs and may
        // repeatedly prompt the local user. A new connection can retry.
        let mut injector: Option<Box<dyn InputInjector>> = None;
        let mut attempted = false;
        while let Some(event) = receiver.blocking_recv() {
            if !attempted {
                attempted = true;
                match create() {
                    Ok(inj) => injector = Some(inj),
                    Err(err) => warn!(
                        "input backend unavailable: {err}; remote input is disabled for this connection, but video can continue. Fix the input backend or permissions and reconnect to retry"
                    ),
                }
            }
            if let Some(inj) = injector.as_mut() {
                if let Err(err) = inj.inject(&event) {
                    tracing::debug!("input injection failed: {err}");
                }
            }
        }
        // `injector` drops here, not on an async runtime worker.
    });
    InputJob { sender, handle }
}

/// Stop a running stream, if any, and wait for its thread to finish.
async fn stop_stream(job: &mut Option<StreamJob>) {
    if let Some(job) = job.take() {
        job.stop.store(true, Ordering::Relaxed);
        let _ = job.handle.await;
    }
}

/// Capture → encode → send loop, running on a blocking thread.
///
/// Paced to a fixed frame rate; when the loop falls behind it resets the
/// schedule instead of bursting (no catch-up stampede after a stall).
fn stream_loop(
    mut capture: Box<dyn Capture>,
    mut encoder: OpenH264Encoder,
    fps: u32,
    stop: Arc<AtomicBool>,
    tx: mpsc::Sender<ServerMessage>,
) {
    let period = Duration::from_nanos(1_000_000_000 / u64::from(fps));
    let mut next = Instant::now();
    let mut n: u64 = 0;
    let mut t_capture_ms: u64 = 0;
    let mut t_encode_ms: u64 = 0;
    let mut t_send_ms: u64 = 0;
    let mut t_start = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        // Capture and codec have distinct error types; unify at this seam.
        let t0 = Instant::now();
        let captured = capture.capture();
        let t1 = Instant::now();
        let outcome: Result<Option<(u64, foss_rdp_core::codec::EncodedFrame)>, String> =
            match captured {
                Ok(frame) => {
                    let pts_us = frame.timestamp_us;
                    encoder
                        .encode(&frame)
                        .map(|encoded| encoded.map(|e| (pts_us, e)))
                        .map_err(|e| e.to_string())
                }
                Err(err) => Err(err.to_string()),
            };
        let t2 = Instant::now();
        t_capture_ms += t1.duration_since(t0).as_millis() as u64;
        t_encode_ms += t2.duration_since(t1).as_millis() as u64;

        match outcome {
            Ok(Some((pts_us, encoded))) => {
                let msg = ServerMessage::VideoFrame {
                    pts_us,
                    key_frame: encoded.key_frame,
                    data: encoded.data,
                };
                let t3 = Instant::now();
                if tx.blocking_send(msg).is_err() {
                    break; // client gone
                }
                t_send_ms += Instant::now().duration_since(t3).as_millis() as u64;
                n += 1;
            }
            Ok(None) => {} // encoder buffered; nothing to send yet
            Err(err) => {
                warn!("stream stopped: {err}");
                let _ = tx.blocking_send(ServerMessage::Error {
                    message: format!("stream aborted: {err}"),
                });
                break;
            }
        }

        if n >= 30 {
            info!(
                fps = (n as f64 / t_start.elapsed().as_secs_f64()).round(),
                avg_capture_ms = t_capture_ms / n,
                avg_encode_ms = t_encode_ms / n,
                avg_send_ms = t_send_ms / n,
                "stage timing"
            );
            n = 0;
            t_capture_ms = 0;
            t_encode_ms = 0;
            t_send_ms = 0;
            t_start = Instant::now();
        }

        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    // Like the portal backend, this mock owns a runtime and blocks during
    // creation, injection and teardown. Any async-thread call would panic.
    struct RuntimeInput {
        runtime: tokio::runtime::Runtime,
        calls: Arc<AtomicUsize>,
    }

    impl InputInjector for RuntimeInput {
        fn backend_name(&self) -> &'static str {
            "test-runtime"
        }

        fn inject(&mut self, _event: &InputEvent) -> Result<(), InputError> {
            self.runtime.block_on(async {});
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    impl Drop for RuntimeInput {
        fn drop(&mut self) {
            self.runtime.block_on(async {});
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn input_runtime_lifecycle_stays_on_blocking_worker() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let worker = start_input_worker_with(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {});
            Ok(Box::new(RuntimeInput {
                runtime,
                calls: worker_calls.clone(),
            }))
        });
        worker
            .sender
            .send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .await
            .unwrap();
        worker
            .sender
            .send(InputEvent::PointerMove { x: 0.3, y: 0.3 })
            .await
            .unwrap();
        drop(worker.sender);
        worker.handle.await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn input_creation_failure_is_attempted_once_per_connection() {
        let attempts = Arc::new(AtomicUsize::new(0));
        for expected_attempts in 1..=2 {
            let worker_attempts = Arc::clone(&attempts);
            let worker = start_input_worker_with(move || {
                worker_attempts.fetch_add(1, Ordering::SeqCst);
                Err(InputError::Failed("portal unavailable".into()))
            });
            for _ in 0..100 {
                worker
                    .sender
                    .send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
                    .await
                    .unwrap();
            }
            drop(worker.sender);
            worker.handle.await.unwrap();
            assert_eq!(attempts.load(Ordering::SeqCst), expected_attempts);
        }
    }

    #[tokio::test]
    async fn input_creation_is_lazy_without_events() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let worker_attempts = Arc::clone(&attempts);
        let worker = start_input_worker_with(move || {
            worker_attempts.fetch_add(1, Ordering::SeqCst);
            Err(InputError::Failed("unexpected creation".into()))
        });
        drop(worker.sender);
        worker.handle.await.unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
    }

    // Run under Xvfb and, separately, headless sway/portal in CI. Unlike a
    // direct backend test this exercises the real async server lifecycle.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires an X11 or Wayland desktop session"]
    async fn server_stream_lifecycle_with_desktop() {
        tokio::time::timeout(Duration::from_secs(90), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let cli::Action::Run(config) = cli::parse_args(
                    [
                        "--fps",
                        "11",
                        "--display",
                        "0",
                        "--name",
                        "configured-server",
                        "--no-input",
                    ]
                    .into_iter()
                    .map(str::to_owned),
                    |_| None,
                )
                .unwrap() else {
                    panic!("expected config")
                };
                handle_client(stream, Arc::new(config)).await.unwrap();
            });
            let mut client = FramedConnection::connect(&addr.to_string()).await.unwrap();
            client
                .send(&ClientMessage::Hello {
                    version: PROTOCOL_VERSION,
                    client_name: "integration-test".into(),
                })
                .await
                .unwrap();
            assert!(matches!(
                client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Hello { server_name, .. }) if server_name == "configured-server"
            ));
            for attempt in 0..2 {
                client
                    .send(&ClientMessage::StartStream { display: 999 })
                    .await
                    .unwrap();
                let started = client.recv_message::<ServerMessage>().await.unwrap();
                assert!(
                    matches!(started, Some(ServerMessage::StreamStarted { fps: 11, .. })),
                    "{started:?}"
                );
                let frame = client.recv_message::<ServerMessage>().await.unwrap();
                assert!(
                    matches!(frame, Some(ServerMessage::VideoFrame { .. })),
                    "{frame:?}"
                );
                // Headless compositors may send no damage after the first
                // frame. Ensure a static desktop outlives the old 15s timeout.
                if attempt == 0 && std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(17);
                    while tokio::time::Instant::now() < deadline {
                        let msg = client.recv_message::<ServerMessage>().await.unwrap();
                        assert!(
                            matches!(msg, Some(ServerMessage::VideoFrame { .. })),
                            "{msg:?}"
                        );
                    }
                }
                client.send(&ClientMessage::StopStream).await.unwrap();
                loop {
                    let msg = client.recv_message::<ServerMessage>().await.unwrap();
                    match msg {
                        Some(ServerMessage::StreamStopped) => break,
                        Some(ServerMessage::VideoFrame { .. }) => {}
                        other => panic!("unexpected message: {other:?}"),
                    }
                }
            }
            client.send(&ClientMessage::Bye).await.unwrap();
            assert!(matches!(
                client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Bye)
            ));
            server.await.unwrap();
        })
        .await
        .expect("server stream lifecycle timed out");
    }
}
