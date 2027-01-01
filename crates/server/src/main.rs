//! foss-rdp server daemon.
//!
//! Milestone 1: versioned handshake, liveness pings, X11 screen streaming
//! (capture → H.264 → frames over the transport), and input injection.
//! Wayland/portal capture and hardware encoders arrive in M2 (see
//! `ARCHITECTURE.md` §9).

mod audio;
mod auth;
mod cli;
mod frame_policy;
mod frame_scale;
mod pipeline_metrics;
mod resumption;
mod x264;

use std::env;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use foss_rdp_core::capture::{Capture, WaylandMonitor};
use foss_rdp_core::codec::{OpenH264Encoder, VideoEncoder};
use foss_rdp_core::input::{InputConnection, InputError, InputInjector};
use foss_rdp_core::platform;
use foss_rdp_protocol::{ClientMessage, InputEvent, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::{FramedConnection, TransportError};
use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Consecutive stateless injection failures (pointer moves, wheel deltas)
/// tolerated before input is disabled for the stream.
const INPUT_INJECTION_TOLERANCE: u32 = 32;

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
            println!(
                "foss-rdp-server {VERSION} ({})",
                foss_rdp_core::BUILD_COMMIT
            );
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
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    if config.request_capture_permission {
        #[cfg(target_os = "macos")]
        platform::macos::request_capture_permission()?;
        #[cfg(not(target_os = "macos"))]
        return Err("capture permission requests are macOS-only".into());
    }
    let listener = TcpListener::bind(&config.address).await?;
    info!(
        version = VERSION,
        commit = foss_rdp_core::BUILD_COMMIT,
        "foss-rdp server listening on {}",
        listener.local_addr()?
    );
    if config.auth.is_some() {
        info!("connections require the shared auth token; the transport is still unencrypted");
    } else {
        warn!(
            "server connections are unauthenticated and unencrypted; use only on a trusted network \
             (pass --auth-token-file or --auth-token-generate to require a token)"
        );
    }

    let leases = Arc::new(resumption::Leases::default());
    resumption::start_reaper(Arc::clone(&leases));
    loop {
        let (stream, peer) = listener.accept().await?;
        let leases = Arc::clone(&leases);
        let config = Arc::clone(&config);
        tokio::spawn(async move {
            if let Err(err) = handle_client_with_leases(stream, config, leases).await {
                warn!("connection from {peer} ended with error: {err}");
            } else {
                info!("connection from {peer} closed");
            }
        });
    }
}

/// Handle one client connection: handshake, then the session loop.
#[cfg(test)]
async fn handle_client(stream: TcpStream, config: Arc<cli::Config>) -> Result<(), TransportError> {
    handle_client_with_leases(stream, config, Arc::new(resumption::Leases::default())).await
}

type SessionLeases = resumption::Leases<RetainedSession>;
struct RetainedSession {
    job: StreamJob,
    input: Option<InputJob>,
}

use foss_rdp_protocol::clipboard::TextItem;
use foss_rdp_protocol::clipboard_transfer::{self, Format};

type ClipboardText = foss_rdp_protocol::clipboard::ClipboardText;
type ClipboardBackend = Box<dyn foss_rdp_protocol::clipboard::ClipboardBackend<Error = ()> + Send>;

struct ServerClipboard(ClipboardBackend);
impl foss_rdp_protocol::clipboard::ClipboardBackend for ServerClipboard {
    type Error = ();

    fn set_active(&mut self, active: bool) {
        self.0.set_active(active);
    }

    fn observes_changes_only(&self) -> bool {
        self.0.observes_changes_only()
    }

    fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
        self.0.read_text()
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        self.0.write_text(text)
    }

    fn supports_png(&self) -> bool {
        self.0.supports_png()
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
        self.0.read_png()
    }

    fn write_png(&mut self, bytes: &[u8]) -> Result<bool, ()> {
        self.0.write_png(bytes)
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
        self.0.read_item()
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
        self.0.write_item(item)
    }
}

// Keep the session's backend on the retained input job, while each transport
// owns a fresh consent endpoint. Detaching a transport deactivates the worker.
struct SharedPortalClipboard(Arc<std::sync::Mutex<Option<ClipboardBackend>>>);

impl SharedPortalClipboard {
    fn with<T>(
        &self,
        operation: impl FnOnce(&mut ClipboardBackend) -> Result<T, ()>,
    ) -> Result<T, ()> {
        operation(self.0.lock().map_err(|_| ())?.as_mut().ok_or(())?)
    }
}

impl foss_rdp_protocol::clipboard::ClipboardBackend for SharedPortalClipboard {
    type Error = ();

    fn set_active(&mut self, active: bool) {
        let _ = self.with(|backend| {
            backend.set_active(active);
            Ok(())
        });
    }

    fn observes_changes_only(&self) -> bool {
        self.with(|backend| Ok(backend.observes_changes_only()))
            .unwrap_or(false)
    }

    fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
        self.with(|backend| backend.read_text())
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        self.with(|backend| backend.write_text(text))
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
        self.with(|backend| backend.read_item())
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
        self.with(|backend| backend.write_item(item))
    }

    fn supports_png(&self) -> bool {
        self.with(|backend| Ok(backend.supports_png()))
            .unwrap_or(false)
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
        self.with(|backend| backend.read_png())
    }

    fn write_png(&mut self, bytes: &[u8]) -> Result<bool, ()> {
        self.with(|backend| backend.write_png(bytes))
    }
}

impl Drop for SharedPortalClipboard {
    fn drop(&mut self) {
        let _ = self.with(|backend| {
            backend.set_active(false);
            Ok(())
        });
    }
}

async fn handle_client_with_leases(
    stream: TcpStream,
    config: Arc<cli::Config>,
    leases: Arc<SessionLeases>,
) -> Result<(), TransportError> {
    let allowed = matches!(
        env::var("FOSS_RDP_SERVER_CLIPBOARD").as_deref(),
        Ok("1") | Err(env::VarError::NotPresent)
    );
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let backend = allowed
        .then(platform::clipboard::SystemClipboard::detect)
        .flatten()
        .map(|backend| Box::new(backend) as ClipboardBackend);
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let backend = None;
    #[cfg(target_os = "linux")]
    let portal_clipboard = allowed
        && backend.is_none()
        && !config.no_input
        && matches!(config.input_backend.as_deref(), None | Some("wayland"))
        && env::var_os("WAYLAND_DISPLAY").is_some()
        && env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
            desktop
                .split(':')
                .any(|name| name.eq_ignore_ascii_case("gnome"))
        })
        && platform::linux::clipboard_portal_available().await;
    #[cfg(not(target_os = "linux"))]
    let portal_clipboard = false;
    handle_client_with_clipboard_backend(stream, config, leases, backend, portal_clipboard).await
}

#[cfg(test)]
async fn handle_client_with_clipboard(
    stream: TcpStream,
    config: Arc<cli::Config>,
    leases: Arc<SessionLeases>,
    backend: Option<ClipboardBackend>,
) -> Result<(), TransportError> {
    handle_client_with_clipboard_backend(stream, config, leases, backend, false).await
}

async fn handle_client_with_clipboard_backend(
    stream: TcpStream,
    config: Arc<cli::Config>,
    leases: Arc<SessionLeases>,
    backend: Option<ClipboardBackend>,
    portal_clipboard: bool,
) -> Result<(), TransportError> {
    use foss_rdp_protocol::clipboard::{ClipboardEndpoint, CAPABILITY};

    // A backend is supplied only after server-side permission is granted.
    let mut clipboard = backend.map(|backend| ClipboardEndpoint::new(ServerClipboard(backend)));
    let mut portal_consent = None;
    let mut image_receiver = clipboard_transfer::Receiver::default();
    let mut image_enabled = false;
    let mut image_baseline = None;
    let mut image_id = 0u64;
    let mut clipboard_tick = tokio::time::interval(Duration::from_millis(100));
    clipboard_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let resume_token = resumption::token();
    let revoked = resume_token.as_deref().map(|token| leases.register(token));
    let peer = stream.peer_addr()?;
    let (mut reader, mut writer) = FramedConnection::from_stream(stream).split();

    // All outgoing messages funnel through one channel so the session loop
    // (Pong, control replies) and the streaming task (VideoFrame) never
    // write to the socket concurrently.
    let (out_tx, mut out_rx) = mpsc::channel::<ServerMessage>(8);
    let (writer_finished_tx, mut writer_finished) = oneshot::channel();
    let mut writer_task = tokio::spawn(async move {
        let mut write_time = pipeline_metrics::Histogram::default();
        let mut stamp_age = pipeline_metrics::Histogram::default();
        while let Some(msg) = out_rx.recv().await {
            if let ServerMessage::VideoFrame { pts_us, .. } = &msg {
                // Both timestamps originate in this server process. This
                // includes encode + admission + queue dwell, not network time.
                stamp_age.observe(Duration::from_micros(
                    foss_rdp_core::capture::now_us().saturating_sub(*pts_us),
                ));
            }
            let write_at = Instant::now();
            // A peer that stops reading must not retain its capture worker
            // indefinitely. Timed-out partial frames cannot be resumed safely.
            let result = tokio::time::timeout(Duration::from_secs(5), writer.send(&msg)).await;
            write_time.observe(write_at.elapsed());
            if !matches!(result, Ok(Ok(()))) {
                warn!("socket writer failed or exceeded 5s deadline");
                break;
            }
        }
        info!(
            "M4_WRITER_JSON {}",
            serde_json::json!({"schema_version": 1,
            "serialize_and_socket_write": write_time.json(),
            "capture_stamp_age_at_write_start": stamp_age.json()})
        );
        // End of output is end of connection. Dropping the writer would only
        // release its share of the socket, so a peer waiting for EOF after a
        // refusal or a goodbye would wait for the reader half as well.
        let _ = writer.shutdown().await;
        let _ = writer_finished_tx.send(());
    });
    // Also covers handshake errors/early returns, not only normal teardown.
    let _abort_writer = AbortOnDrop(writer_task.abort_handle());

    // --- Handshake -----------------------------------------------------
    match tokio::time::timeout(
        Duration::from_secs(10),
        reader.recv_message::<ClientMessage>(),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "hello deadline"))??
    {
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
                    auth_required: config.auth.is_some(),
                    resumption: resume_token.clone(),
                    clipboard: (clipboard.is_some() || portal_clipboard).then(|| CAPABILITY.into()),
                    audio: config
                        .audio_monitor
                        .as_ref()
                        .filter(|_| audio::available())
                        .map(|_| foss_rdp_protocol::audio::AUDIO_FORMAT.to_owned()),
                })
                .await
                .ok();
            // --- Authentication gate (ARCHITECTURE.md §5) -----------------
            // Runs before the session loop, so no command is reachable
            // unauthenticated. The token gates the connection; it does not
            // encrypt it.
            if let Some(auth) = config.auth.as_deref() {
                let verdict = tokio::time::timeout(
                    Duration::from_secs(10),
                    reader.recv_message::<ClientMessage>(),
                )
                .await;
                let refusal = match verdict {
                    Ok(Ok(Some(ClientMessage::Auth { token }))) => {
                        if auth.matches(&token) {
                            None
                        } else {
                            Some("invalid auth token")
                        }
                    }
                    Ok(Ok(Some(_))) => Some("send an auth token before any command"),
                    Ok(Ok(None)) => Some("client closed before authenticating"),
                    Err(_) => Some("auth deadline expired"),
                    Ok(Err(error)) => {
                        drop(out_tx);
                        writer_task.await.ok();
                        return Err(error);
                    }
                };
                match refusal {
                    None => {
                        let session_id = resumption::token().unwrap_or_default();
                        info!("client '{client_name}' authenticated");
                        out_tx.send(ServerMessage::AuthOk { session_id }).await.ok();
                    }
                    Some(reason) => {
                        // A fixed delay makes repeated guessing expensive
                        // without stalling a peer that mistyped once.
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        warn!("rejecting connection from {peer}: {reason}");
                        out_tx
                            .send(ServerMessage::AuthDenied {
                                reason: reason.into(),
                            })
                            .await
                            .ok();
                        drop(out_tx);
                        writer_task.await.ok();
                        return Ok(());
                    }
                }
            }
        }
        other => {
            let _ = other;
            warn!("expected hello as first message");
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
    let mut audio = audio::AudioSession::default();
    let mut audio_tick = tokio::time::interval(Duration::from_millis(5));
    audio_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut input: Option<InputJob> = None;
    let mut input_disabled = false;
    let mut queue_drop_warned = false;
    let mut job: Option<StreamJob> = None;
    let mut resumable = false;
    let mut resume_offered = false;
    let mut stream_display = 0;
    let mut unexpected_loss = true;
    let mut revoke_tick = tokio::time::interval(Duration::from_millis(100));

    let result = loop {
        let received = tokio::select! {
            _ = revoke_tick.tick() => {
                if revoked.as_ref().is_some_and(|flag| flag.revoked.load(Ordering::Acquire)) {
                    unexpected_loss = false;
                    break Ok(());
                }
                if revoked.as_ref().is_some_and(|flag| flag.detach.load(Ordering::Acquire)) {
                    break Ok(());
                }
                continue;
            }
            _ = audio_tick.tick(), if audio.active() => {
                if let Err(message) = audio.tick(&out_tx) {
                    audio.stop();
                    let _ = out_tx.send(ServerMessage::AudioError { message }).await;
                }
                continue;
            }
            _ = clipboard_tick.tick(), if (clipboard.is_some() || portal_clipboard) && job.is_some() => {
                if portal_clipboard {
                    let input_ready = input.as_ref().is_some_and(|worker| worker.ready.load(Ordering::Acquire));
                    if !input_ready && clipboard.take().is_some() {
                        image_enabled = false;
                        image_receiver.reset();
                        if out_tx.send(ServerMessage::ClipboardConsent { enabled: false, png: false }).await.is_err() {
                            break Ok(());
                        }
                    }
                    if clipboard.is_none() && input_ready {
                        if let Some(backend) = input.as_ref().and_then(InputJob::clipboard) {
                            let mut endpoint = ClipboardEndpoint::new(ServerClipboard(backend));
                            if let Some(png) = portal_consent {
                                endpoint.reset(Some(CAPABILITY));
                                endpoint.set_local(true);
                                endpoint.set_peer(true);
                                let _ = endpoint.poll();
                                image_enabled = png && endpoint.supports_png();
                                image_baseline = None;
                                if out_tx.send(ServerMessage::ClipboardConsent { enabled: true, png: image_enabled }).await.is_err() {
                                    break Ok(());
                                }
                            }
                            clipboard = Some(endpoint);
                        }
                    }
                }
                if let Some(endpoint) = clipboard.as_mut() {
                    if let Ok(Some(TextItem { text, html })) = endpoint.poll_item() {
                        if out_tx.send(ServerMessage::ClipboardUpdate { text, html }).await.is_err() {
                            break Ok(());
                        }
                    }
                    if image_enabled {
                        if let Ok(png) = endpoint.read_png() {
                            if png != image_baseline {
                                image_baseline = png;
                                if let Some(bytes) = &image_baseline {
                                    image_id = image_id.wrapping_add(1);
                                    if let Ok(messages) = clipboard_transfer::outgoing(
                                        image_id, &[(Format::Png, bytes)],
                                    ) {
                                        for transfer in messages {
                                            if out_tx.send(ServerMessage::ClipboardImage { transfer }).await.is_err() {
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                continue;
            }
            result = reader.recv_message::<ClientMessage>() => result,
            _ = &mut writer_finished => break Ok(()),
            _ = async {
                match job.as_mut() {
                    Some(active) => { let _ = (&mut active.finished).await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                unexpected_loss = false;
                warn!("stream worker ended; closing session rather than leaving a frozen viewer");
                break Ok(());
            }
        };
        let msg = match received {
            Ok(Some(msg)) => msg,
            Ok(None) => break Ok(()),
            Err(err) => break Err(err),
        };
        match msg {
            ClientMessage::ClipboardConsent { enabled, png } => {
                if portal_clipboard {
                    portal_consent = (enabled && job.is_some()).then_some(png);
                    if clipboard.is_none()
                        && out_tx
                            .send(ServerMessage::ClipboardConsent {
                                enabled: false,
                                png: false,
                            })
                            .await
                            .is_err()
                    {
                        break Ok(());
                    }
                }
                if let Some(endpoint) = clipboard.as_mut() {
                    let enabled = enabled && job.is_some();
                    image_receiver.reset();
                    endpoint.reset(enabled.then_some(CAPABILITY));
                    endpoint.set_local(enabled);
                    endpoint.set_peer(enabled);
                    // Establish the baseline before acknowledging consent.
                    let _ = endpoint.poll();
                    image_enabled = enabled && png && endpoint.supports_png();
                    image_baseline = if image_enabled {
                        endpoint.read_png().ok().flatten()
                    } else {
                        None
                    };
                    if out_tx
                        .send(ServerMessage::ClipboardConsent {
                            enabled,
                            png: image_enabled,
                        })
                        .await
                        .is_err()
                    {
                        break Ok(());
                    }
                }
            }
            ClientMessage::ClipboardImage { transfer } => {
                if image_enabled && job.is_some() {
                    if let Ok(Some(item)) = image_receiver.receive(transfer) {
                        if let Some(bytes) = item.into_png() {
                            if let Some(endpoint) = clipboard.as_mut() {
                                if endpoint.write_png(&bytes).unwrap_or(false) {
                                    image_baseline = Some(bytes);
                                }
                            }
                        }
                    }
                }
            }
            ClientMessage::ClipboardUpdate { text, html } => {
                if let Some(endpoint) = clipboard.as_mut().filter(|_| job.is_some()) {
                    let _ = endpoint.receive_item(TextItem { text, html });
                }
            }
            ClientMessage::StartAudio { format } => {
                let result = if job.is_none() {
                    Err("start video before audio".into())
                } else {
                    audio.start(config.audio_monitor.as_deref(), &format)
                };
                let reply = match result {
                    Ok(()) => ServerMessage::AudioStarted {
                        format: foss_rdp_protocol::audio::AUDIO_FORMAT.into(),
                    },
                    Err(message) => ServerMessage::AudioError { message },
                };
                if out_tx.send(reply).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::StopAudio => {
                audio.stop();
                if out_tx.send(ServerMessage::AudioStopped).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::Ping { seq } => {
                if out_tx.send(ServerMessage::Pong { seq }).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::ConfirmResumption => {
                resumable = resume_offered && job.is_some();
            }
            ClientMessage::RevokeResume { token } => {
                leases.revoke(&token);
                if resume_token.as_deref() == Some(&token) {
                    resumable = false;
                    drop(input.take());
                    if let Some(endpoint) = clipboard.as_mut() {
                        image_enabled = false;
                        image_receiver.reset();
                        endpoint.reset(None);
                    }
                    stop_stream(&mut job).await;
                }
            }
            ClientMessage::ResumeStream { token, display } => {
                if job.is_some() {
                    out_tx
                        .send(ServerMessage::Error {
                            message: "already streaming".into(),
                        })
                        .await
                        .ok();
                    continue;
                }
                let display = config.display.unwrap_or(display);
                // A half-open old TCP connection may not have failed yet.
                // Ask its owner to quiesce, then claim only after release ack.
                let known = leases.request_detach(&token);
                let deadline = Instant::now() + Duration::from_secs(2);
                let retained = loop {
                    if let Some(session) = leases.take(&token, display) {
                        break Some(session);
                    }
                    if !known || Instant::now() >= deadline {
                        break None;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                };
                let retained = retained.filter(|session| {
                    !session.job.input_cancel.load(Ordering::Acquire)
                        && session.input.as_ref().is_none_or(|input| input.paused())
                });
                if let Some(session) = retained {
                    if out_tx.send(session.job.info.clone()).await.is_err() {
                        break Ok(());
                    }
                    session.job.attach(out_tx.clone());
                    if let Some(input) = &session.input {
                        input.resume();
                    }
                    job = Some(session.job);
                    input = session.input;
                    input_disabled = false;
                    resume_offered = resume_token.is_some();
                    resumable = false;
                    stream_display = display;
                    info!("resumed retained capture/control session");
                } else {
                    out_tx.send(ServerMessage::ResumeRejected).await.ok();
                }
            }
            message @ (ClientMessage::StartStream { .. }
            | ClientMessage::StartResumableStream { .. }) => {
                let (display, opted_in) = match message {
                    ClientMessage::StartStream { display } => (display, false),
                    ClientMessage::StartResumableStream { display } => (display, true),
                    _ => unreachable!(),
                };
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
                    Ok(new_job) => {
                        job = Some(new_job);
                        input_disabled = false;
                        resume_offered = opted_in && resume_token.is_some();
                        resumable = false;
                        stream_display = config.display.unwrap_or(display);
                    }
                    Err(message) => {
                        out_tx.send(ServerMessage::Error { message }).await.ok();
                    }
                }
            }
            ClientMessage::StopStream => {
                portal_consent = None;
                if portal_clipboard {
                    clipboard = None;
                    image_enabled = false;
                    image_receiver.reset();
                }
                if let Some(endpoint) = clipboard.as_mut() {
                    image_enabled = false;
                    image_receiver.reset();
                    endpoint.reset(None);
                }
                if resume_offered {
                    if let Some(token) = &resume_token {
                        leases.revoke(token);
                    }
                }
                resumable = false;
                resume_offered = false;
                audio.stop();
                drop(input.take());
                stop_stream(&mut job).await;
                if out_tx.send(ServerMessage::StreamStopped).await.is_err() {
                    break Ok(());
                }
            }
            ClientMessage::Input { event } => {
                let Some(stream) = job
                    .as_ref()
                    .filter(|stream| !stream.input_cancel.load(Ordering::Acquire))
                else {
                    drop(input.take());
                    continue;
                };
                if !config.no_input && !input_disabled {
                    let starting = input.is_none();
                    let worker = input.get_or_insert_with(|| {
                        start_input_worker(
                            config.input_backend.clone(),
                            InputConnection {
                                peer,
                                cancelled: Arc::clone(&stream.input_cancel),
                                monitor: stream.monitor.clone(),
                                pixel_size: Some(stream.pixel_size),
                                portal_clipboard,
                            },
                        )
                    });
                    // The first event only starts initialization. Do not queue
                    // input while a local approval or portal request is open.
                    if starting || worker.ready.load(Ordering::Acquire) {
                        match enqueue_input(&worker.sender, event) {
                            InputQueued::Sent => {}
                            // The worker is behind. Stateless events are
                            // superseded by the next one, so dropping them
                            // keeps the stream alive; warn once so a wedged
                            // worker leaves a trace instead of a silent freeze.
                            InputQueued::Dropped => {
                                if !queue_drop_warned {
                                    queue_drop_warned = true;
                                    warn!("input queue full; dropping superseded events");
                                }
                            }
                            InputQueued::Failed => {
                                warn!("input queue unavailable; disabling input for this stream");
                                input_disabled = true;
                                drop(input.take());
                            }
                        }
                    }
                }
            }
            ClientMessage::Auth { .. } => {
                // The gate runs before the session loop, so a token here is a
                // duplicate rather than a late promotion of the connection.
                out_tx
                    .send(ServerMessage::AuthDenied {
                        reason: if config.auth.is_some() {
                            "already authenticated".into()
                        } else {
                            "this server does not require an auth token".into()
                        },
                    })
                    .await
                    .ok();
            }
            ClientMessage::Hello { .. } => {
                warn!("duplicate hello ignored");
            }
            ClientMessage::Bye => {
                unexpected_loss = false;
                drop(input.take());
                out_tx.send(ServerMessage::Bye).await.ok();
                break Ok(());
            }
        }
    };

    // --- Teardown ------------------------------------------------------
    // Cancel before awaiting capture teardown: a permission prompt must not
    // remain live after the connection has gone away.
    audio.stop();
    let mut writer_joined = false;
    if let Some(endpoint) = clipboard.as_mut() {
        endpoint.reset(None);
    }
    if unexpected_loss && resumable && !input_disabled {
        if let Some(active) = job.as_ref() {
            active.detach();
        }
        // Do not drain an old transport's queued frames concurrently with a
        // new owner. Detach first so a blocked worker sees a route change,
        // not a fatal channel closure, when this writer is cancelled.
        writer_task.abort();
        let _ = (&mut writer_task).await;
        writer_joined = true;
        // No queued/offline event may cross the transport generation. The
        // synchronous injector acknowledges release before it becomes claimable.
        let released = match input.as_ref() {
            Some(worker) => worker.pause().await,
            None => true,
        };
        if released
            && job
                .as_ref()
                .is_some_and(|active| !active.input_cancel.load(Ordering::Acquire))
        {
            if let (Some(token), Some(active)) = (resume_token, job.take()) {
                let retained = RetainedSession {
                    job: active,
                    input: input.take(),
                };
                if leases.park(token, stream_display, retained) {
                    info!("retaining approved session for at most 30 seconds after transport loss");
                }
            }
        }
    }
    drop(clipboard);
    drop(input.take());
    stop_stream(&mut job).await;
    drop(out_tx);
    if !writer_joined {
        writer_task.await.ok();
    }
    result
}

static ACTIVE_STREAM_WORKERS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
static INPUT_WORKER_READY_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

struct StreamWorkerLifetime;

impl StreamWorkerLifetime {
    fn new() -> Self {
        let active = ACTIVE_STREAM_WORKERS.fetch_add(1, Ordering::SeqCst) + 1;
        info!(active_stream_workers = active, "stream worker acquired");
        Self
    }
}

impl Drop for StreamWorkerLifetime {
    fn drop(&mut self) {
        let active = ACTIVE_STREAM_WORKERS.fetch_sub(1, Ordering::SeqCst) - 1;
        info!(active_stream_workers = active, "stream worker released");
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// Cancellation-aware blocking-side queue admission. Never discard an H.264
// delta frame and then continue the stream: admission failure ends the worker.
fn reserve_stream<'a>(
    tx: &'a mpsc::Sender<ServerMessage>,
    stop: &AtomicBool,
) -> Result<mpsc::Permit<'a, ServerMessage>, ()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err(());
        }
        match tx.try_reserve() {
            Ok(permit) => return Ok(permit),
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(()),
            Err(mpsc::error::TrySendError::Full(_)) => {}
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

const MAX_VIDEO_BYTES: usize = 2 * 1024 * 1024;

fn enqueue_stream(
    tx: &mpsc::Sender<ServerMessage>,
    message: ServerMessage,
    stop: &AtomicBool,
) -> Result<(), ()> {
    if matches!(&message, ServerMessage::VideoFrame { data, .. } if data.len() > MAX_VIDEO_BYTES) {
        warn!("encoded frame exceeds 2 MiB admission limit; ending stream");
        return Err(());
    }
    reserve_stream(tx, stop)?.send(message);
    Ok(())
}

/// A running capture→encode→send pipeline.
type StreamRoute = Arc<Mutex<Option<mpsc::Sender<ServerMessage>>>>;

struct StreamJob {
    route: StreamRoute,
    refresh: Arc<AtomicBool>,
    info: ServerMessage,
    stop: Arc<AtomicBool>,
    input_cancel: Arc<AtomicBool>,
    monitor: Option<WaylandMonitor>,
    /// Frame geometry of the captured desktop in pixels. Pointer positions on
    /// a scaled desktop live in this space, while the portal reports and
    /// range-checks a smaller logical stream size.
    pixel_size: (u32, u32),
    handle: tokio::task::JoinHandle<()>,
    finished: oneshot::Receiver<()>,
}

impl StreamJob {
    fn detach(&self) {
        *self.route.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    fn attach(&self, tx: mpsc::Sender<ServerMessage>) {
        self.refresh.store(true, Ordering::Release);
        *self.route.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }
}
impl Drop for StreamJob {
    fn drop(&mut self) {
        self.input_cancel.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
    }
}

struct NotifyWorkerExit(Option<oneshot::Sender<()>>);

impl Drop for NotifyWorkerExit {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

// Propagate stream termination (including panic) to any pending input prompt.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Set up capture + encoder, announce the stream, spawn the stream task.
async fn start_stream(
    display_index: u32,
    out_tx: &mpsc::Sender<ServerMessage>,
    config: &cli::Config,
) -> Result<StreamJob, String> {
    let backend = config.capture_backend.clone();
    start_stream_with_capture(display_index, out_tx, config, move || {
        platform::create_capture(backend.as_deref(), display_index).map_err(|e| e.to_string())
    })
    .await
}

async fn start_stream_with_capture(
    display_index: u32,
    out_tx: &mpsc::Sender<ServerMessage>,
    config: &cli::Config,
    open_capture: impl FnOnce() -> Result<Box<dyn Capture>, String> + Send + 'static,
) -> Result<StreamJob, String> {
    let fps = config.fps;
    let bitrate = config.bitrate;
    let cap = config.max_video_size;
    let x264 = config.x264.clone();
    let encoder_preset = config.encoder_preset;
    let encoder_tuning = config.encoder_tuning;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_task = stop.clone();
    let input_cancel = Arc::new(AtomicBool::new(false));
    let input_cancel_task = Arc::clone(&input_cancel);
    let tx = out_tx.clone();
    let route = Arc::new(Mutex::new(Some(tx.clone())));
    let worker_route = Arc::clone(&route);
    let refresh = Arc::new(AtomicBool::new(false));
    let worker_refresh = Arc::clone(&refresh);
    let (ready_tx, ready_rx) = oneshot::channel();
    let (finished_tx, finished_rx) = oneshot::channel();
    // Capture setup, use, and drop must all run outside async tasks: the
    // Wayland backend owns a Tokio runtime and blocks on portal operations.
    let handle = tokio::task::spawn_blocking(move || {
        let _notify_exit = NotifyWorkerExit(Some(finished_tx));
        let _worker_lifetime = StreamWorkerLifetime::new();
        let _cancel_input_on_exit = CancelOnDrop(Arc::clone(&input_cancel_task));
        let setup = || -> Result<_, String> {
            let capture = open_capture()?;
            let (source_width, source_height) = capture.dimensions();
            let scale = frame_scale::FrameScale::new((source_width, source_height), cap)?;
            let (width, height) = scale.output();
            let encoder = match x264.as_deref() {
                Some((helper, profile)) => StreamEncoder::X264(x264::X264::new(
                    helper,
                    profile,
                    (width, height),
                    fps,
                    bitrate,
                )?),
                None => StreamEncoder::OpenH264(
                    OpenH264Encoder::with_tuning(fps, bitrate, encoder_preset, encoder_tuning)
                        .map(Box::new)
                        .map_err(|e| e.to_string())?,
                ),
            };
            if (width, height) != (source_width, source_height) {
                info!(
                    source_width,
                    source_height, width, height, "fitting capture to coded dimensions"
                );
            }
            let session_id = format!(
                "m1-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let stream_info = ServerMessage::StreamStarted {
                session_id: session_id.clone(),
                width,
                height,
                fps,
                codec: "h264".into(),
            };
            enqueue_stream(&tx, stream_info.clone(), &stop_task)
                .map_err(|_| "connection closed".to_string())?;
            if let Some((_, profile)) = x264.as_deref() {
                info!(%session_id, encoder="x264", profile, frame_skip="disabled", "stream started: display {display_index} {width}x{height} @ {fps} fps, {bitrate} bps");
            } else {
                info!(%session_id, "stream started: display {display_index} {width}x{height} @ {fps} fps, {bitrate} bps, {encoder_preset:?} preset, usage={} requested_threads={} slices={} frame_skip={}",encoder_tuning.usage.name(),encoder_tuning.threads.name(),encoder_tuning.slices.name(),encoder_tuning.frame_skip.name());
            }
            Ok((
                capture,
                StreamVideo {
                    encoder,
                    scale,
                    session_id,
                },
                stream_info,
                (source_width, source_height),
            ))
        };
        match setup() {
            Ok((capture, video, stream_info, pixel_size)) => {
                // If the session disappeared during setup, drop capture here.
                if ready_tx
                    .send(Ok((capture.wayland_monitor(), stream_info, pixel_size)))
                    .is_ok()
                {
                    drop(tx);
                    stream_loop(
                        capture,
                        video,
                        fps,
                        stop_task,
                        input_cancel_task,
                        worker_route,
                        worker_refresh,
                    );
                }
            }
            Err(err) => {
                let _ = ready_tx.send(Err(err));
            }
        }
    });
    match ready_rx.await {
        Ok(Ok((monitor, info, pixel_size))) => Ok(StreamJob {
            route,
            refresh,
            info,
            stop,
            input_cancel,
            monitor,
            pixel_size,
            handle,
            finished: finished_rx,
        }),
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
    sender: std::sync::mpsc::SyncSender<InputEvent>,
    cancel: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    clipboard: Arc<std::sync::Mutex<Option<ClipboardBackend>>>,
    // 0 running, 1 pause requested, 2 release acknowledged, 3 unsafe/ended.
    suspension: Arc<AtomicU8>,
    // Dropping this handle detaches the blocking task. A portal request can
    // take time to finish, so disconnect must not wait for it.
    _handle: tokio::task::JoinHandle<()>,
}

impl InputJob {
    fn clipboard(&self) -> Option<ClipboardBackend> {
        self.clipboard.lock().ok()?.as_ref()?;
        Some(Box::new(SharedPortalClipboard(Arc::clone(&self.clipboard))))
    }

    async fn pause(&self) -> bool {
        if !self.ready.load(Ordering::Acquire) {
            return false;
        }
        self.suspension.store(1, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            match self.suspension.load(Ordering::Acquire) {
                2 => return !self.cancel.load(Ordering::Acquire),
                3 => return false,
                _ => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
        false
    }
    fn paused(&self) -> bool {
        self.ready.load(Ordering::Acquire)
            && !self.cancel.load(Ordering::Acquire)
            && self.suspension.load(Ordering::Acquire) == 2
    }
    fn resume(&self) {
        self.suspension.store(0, Ordering::Release);
    }
}

impl Drop for InputJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// Collapse a run of queued absolute pointer moves to its newest position.
/// Moves carry no state, so superseded positions can never be missed; replaying
/// them would only add portal round-trips and cursor lag. Returns the event to
/// inject now plus the first stateful event found behind the run, which the
/// worker injects next so press/release ordering stays intact.
fn coalesce_pointer_moves(
    mut event: InputEvent,
    receiver: &std::sync::mpsc::Receiver<InputEvent>,
) -> (InputEvent, Option<InputEvent>) {
    if !matches!(event, InputEvent::PointerMove { .. }) {
        return (event, None);
    }
    loop {
        match receiver.try_recv() {
            Ok(next @ InputEvent::PointerMove { .. }) => event = next,
            Ok(other) => return (event, Some(other)),
            Err(_) => return (event, None),
        }
    }
}

/// Hand one input event to the worker, reporting whether input can continue.
/// Absolute moves and wheel deltas carry no state and are superseded by the
/// next event of their kind, so a full queue may drop them instead of tearing
/// the stream down; buttons and keys must be delivered or the injected
/// held-state desynchronizes.
fn enqueue_input(
    sender: &std::sync::mpsc::SyncSender<InputEvent>,
    event: InputEvent,
) -> InputQueued {
    match sender.try_send(event) {
        Ok(()) => InputQueued::Sent,
        Err(std::sync::mpsc::TrySendError::Full(event)) => {
            if matches!(
                event,
                InputEvent::PointerMove { .. } | InputEvent::Wheel { .. }
            ) {
                InputQueued::Dropped
            } else {
                InputQueued::Failed
            }
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => InputQueued::Failed,
    }
}

/// Outcome of handing one event to the input worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputQueued {
    Sent,
    /// A stateless event was dropped: the worker is behind, and the next
    /// event of the same kind carries the newer state.
    Dropped,
    /// The queue is closed, or a stateful event could not be delivered.
    Failed,
}

fn start_input_worker(backend: Option<String>, connection: InputConnection) -> InputJob {
    start_input_worker_with(Arc::clone(&connection.cancelled), move |_| {
        platform::create_input_injector_for_connection(backend.as_deref(), connection)
    })
}

fn start_input_worker_with(
    cancel: Arc<AtomicBool>,
    create: impl FnOnce(Arc<AtomicBool>) -> Result<Box<dyn InputInjector>, InputError> + Send + 'static,
) -> InputJob {
    use std::sync::mpsc::RecvTimeoutError;
    let (sender, receiver) = std::sync::mpsc::sync_channel::<InputEvent>(64);
    let ready = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let worker_ready = Arc::clone(&ready);
    let clipboard = Arc::new(std::sync::Mutex::new(None));
    let worker_clipboard = Arc::clone(&clipboard);
    let suspension = Arc::new(AtomicU8::new(0));
    let worker_suspension = Arc::clone(&suspension);
    let handle = tokio::task::spawn_blocking(move || {
        // The first event starts initialization, but is not replayed after
        // approval: a press may have been released while the prompt was open.
        loop {
            if worker_cancel.load(Ordering::Acquire) {
                return;
            }
            match receiver.recv_timeout(Duration::from_millis(20)) {
                Ok(_) => break,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if worker_cancel.load(Ordering::Acquire) {
            return;
        }
        let mut injector = match create(Arc::clone(&worker_cancel)) {
            Ok(injector) => injector,
            Err(err) => {
                warn!(
                    "input backend unavailable: {err}; remote input is disabled for this stream, but video can continue"
                );
                return;
            }
        };
        if worker_cancel.load(Ordering::Acquire) {
            return;
        }
        info!(backend = injector.backend_name(), "input backend ready");
        #[cfg(test)]
        INPUT_WORKER_READY_COUNT.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut clipboard) = worker_clipboard.lock() {
            *clipboard = injector.take_clipboard();
        }
        worker_ready.store(true, Ordering::Release);
        let mut inject_failure_streak: u32 = 0;
        let mut pending: Option<InputEvent> = None;
        loop {
            if worker_cancel.load(Ordering::Acquire) {
                break;
            }
            match worker_suspension.load(Ordering::Acquire) {
                1 => {
                    pending = None;
                    while receiver.try_recv().is_ok() {}
                    if injector.release_all().is_err() {
                        worker_suspension.store(3, Ordering::Release);
                        break;
                    }
                    worker_suspension.store(2, Ordering::Release);
                    continue;
                }
                2 => {
                    pending = None;
                    while receiver.try_recv().is_ok() {}
                    if injector.poll().is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                _ => {}
            }
            let received = match pending.take() {
                Some(event) => Ok(event),
                None => receiver.recv_timeout(Duration::from_millis(20)),
            };
            match received {
                Ok(event) => {
                    if worker_cancel.load(Ordering::Acquire) {
                        break;
                    }
                    if worker_suspension.load(Ordering::Acquire) != 0 {
                        continue;
                    }
                    // A slow portal call lets moves pile up. Inject only the
                    // newest position; retain the first stateful event behind
                    // the run for the next pass so ordering survives.
                    let (event, deferred) = coalesce_pointer_moves(event, &receiver);
                    pending = deferred;
                    if let Err(err) = injector.inject(&event) {
                        // Position and scroll events carry no state: dropping
                        // one is safe because the next absolute pointer move
                        // supersedes it, and a backend may reject events only
                        // briefly. Button and key failures stay fatal because
                        // dropping one desynchronizes the held-identity set.
                        match event {
                            InputEvent::PointerMove { .. } | InputEvent::Wheel { .. } => {
                                inject_failure_streak += 1;
                                if inject_failure_streak == 1 {
                                    warn!(
                                        "input injection failed; dropping stateless events while injection recovers: {err}"
                                    );
                                }
                                if inject_failure_streak >= INPUT_INJECTION_TOLERANCE {
                                    warn!(
                                        "input injection failed for {INPUT_INJECTION_TOLERANCE} consecutive stateless events; disabling input for this stream"
                                    );
                                    break;
                                }
                                continue;
                            }
                            _ => {
                                warn!(
                                    "input injection failed; disabling input for this stream: {err}"
                                );
                                break;
                            }
                        }
                    }
                    inject_failure_streak = 0;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Err(err) = injector.poll() {
                        warn!("input backend stopped; disabling input for this stream: {err}");
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = injector.release_all();
        worker_ready.store(false, Ordering::Release);
        if let Ok(mut clipboard) = worker_clipboard.lock() {
            *clipboard = None;
        }
        worker_suspension.store(3, Ordering::Release);
        worker_cancel.store(true, Ordering::Release);
        // `injector` drops here, not on an async runtime worker.
    });
    InputJob {
        sender,
        cancel,
        ready,
        clipboard,
        suspension,
        _handle: handle,
    }
}

/// Stop a running stream, if any, and wait for its thread to finish.
async fn stop_stream(job: &mut Option<StreamJob>) {
    if let Some(mut job) = job.take() {
        job.input_cancel.store(true, Ordering::Release);
        job.stop.store(true, Ordering::Relaxed);
        let _ = (&mut job.handle).await;
    }
}

/// Capture → encode → send loop, running on a blocking thread.
///
/// Paced to a fixed frame rate; when the loop falls behind it resets the
/// schedule instead of bursting (no catch-up stampede after a stall).
enum StreamEncoder {
    OpenH264(Box<OpenH264Encoder>),
    X264(x264::X264),
}

struct StreamVideo {
    encoder: StreamEncoder,
    scale: frame_scale::FrameScale,
    session_id: String,
}

fn stream_loop(
    mut capture: Box<dyn Capture>,
    mut video: StreamVideo,
    fps: u32,
    stop: Arc<AtomicBool>,
    input_cancel: Arc<AtomicBool>,
    route: StreamRoute,
    refresh: Arc<AtomicBool>,
) {
    // This guard drops before the capture argument, whose portal shutdown can
    // block; input must be cancelled as soon as streaming stops.
    let _cancel_input_on_exit = CancelOnDrop(input_cancel);
    let period = Duration::from_nanos(1_000_000_000 / u64::from(fps));
    let mut next = Instant::now();
    let origin = Instant::now();
    let initial_dimensions = capture.dimensions();
    let mut policy = frame_policy::FramePolicy::new();
    let mut metrics = pipeline_metrics::PipelineMetrics::new(
        std::mem::take(&mut video.session_id),
        initial_dimensions,
        video.scale.output(),
        fps,
    );

    while !stop.load(Ordering::Relaxed) {
        let tx = route.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tx) = tx else {
            // Keep observing capture revocation/geometry during the grace
            // period, but do not encode, queue, or replay offline frames.
            match capture.capture_shared_if_changed(true) {
                Ok(Some(frame))
                    if (frame.pixels.width, frame.pixels.height) != initial_dimensions =>
                {
                    break;
                }
                Err(_) => break,
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let force_refresh = refresh.swap(false, Ordering::AcqRel);
        // Reserve BEFORE capture/encode, so congestion waits do not age a
        // freshly encoded frame. Never drop encoded deltas to catch up.
        let reservation_at = Instant::now();
        let reserved = reserve_stream(&tx, &stop);
        metrics.admission.observe(reservation_at.elapsed());
        let Ok(permit) = reserved else {
            let current = route.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if current
                .as_ref()
                .is_none_or(|current| !current.same_channel(&tx))
            {
                continue;
            }
            break;
        };
        let now = origin.elapsed();
        let t0 = Instant::now();
        let refresh_due = policy.refresh_due(now);
        let captured = capture.capture_shared_if_changed(force_refresh || refresh_due);
        metrics.capture.observe(t0.elapsed());
        metrics.attempts += 1;
        let outcome: Result<Option<(u64, foss_rdp_core::codec::EncodedFrame)>, String> = (|| {
            let Some(frame) = captured.map_err(|e| e.to_string())? else {
                metrics.native_skipped += 1;
                return Ok(None);
            };
            if stop.load(Ordering::Acquire) {
                return Ok(None);
            }
            let pts_us = frame.timestamp_us;
            let frame = frame.pixels;
            if (frame.width, frame.height) != initial_dimensions {
                return Err("capture geometry changed; fresh authorization required".into());
            }
            if !force_refresh && !refresh_due && policy.same_publication(&frame) {
                metrics.same_publication_skipped += 1;
                metrics.unchanged_skipped += 1;
                return Ok(None);
            }
            let compare_at = Instant::now();
            let needed = policy
                .needs_encode(&frame, now)
                .map_err(|e| e.to_string())?;
            metrics.compare.observe(compare_at.elapsed());
            if !needed && !force_refresh {
                metrics.unchanged_skipped += 1;
                return Ok(None);
            }
            if force_refresh || refresh_due {
                match &mut video.encoder {
                    StreamEncoder::OpenH264(encoder) => encoder.force_keyframe(),
                    StreamEncoder::X264(encoder) => encoder.force_keyframe(),
                }
            }
            let encode_at = Instant::now();
            let input = match video.encoder {
                StreamEncoder::OpenH264(_) => video.scale.prepare(&frame),
                StreamEncoder::X264(_) => video.scale.prepare_planar(&frame).map(Some),
            }
            .map_err(|e| e.to_string())?;
            let codec_at = Instant::now();
            let result = match (&mut video.encoder, input) {
                (StreamEncoder::OpenH264(encoder), Some(planar)) => {
                    encoder.encode_prepared(planar, pts_us)
                }
                (StreamEncoder::OpenH264(encoder), None) => encoder.encode(&frame),
                (StreamEncoder::X264(encoder), Some(planar)) => encoder.encode(planar, pts_us),
                (StreamEncoder::X264(_), None) => unreachable!("x264 always prepares I420"),
            }
            .map_err(|e| e.to_string())?;
            let finished = Instant::now();
            if input.is_some() {
                metrics.scale_and_convert.observe(codec_at - encode_at);
            }
            metrics.codec_path.observe(finished - codec_at);
            metrics.encode.observe(finished - encode_at);
            let Some(encoded) = result else {
                return Ok(None);
            };
            policy.encoded(frame, now, encoded.key_frame);
            metrics.encoded += 1;
            metrics.encoded_bytes += encoded.data.len() as u64;
            metrics.keyframes += u64::from(encoded.key_frame);
            Ok(Some((pts_us, encoded)))
        })(
        );
        match outcome {
            Ok(Some((pts_us, encoded))) => {
                let msg = ServerMessage::VideoFrame {
                    pts_us,
                    key_frame: encoded.key_frame,
                    data: encoded.data,
                };
                if matches!(&msg, ServerMessage::VideoFrame { data, .. } if data.len() > MAX_VIDEO_BYTES)
                {
                    warn!("encoded frame exceeds 2 MiB admission limit; ending stream");
                    break;
                }
                permit.send(msg);
            }
            Ok(None) => {
                drop(permit);
            }
            Err(err) => {
                warn!("stream stopped: {err}");
                permit.send(ServerMessage::Error {
                    message: format!("stream aborted: {err}"),
                });
                break;
            }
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

    #[tokio::test]
    async fn oversized_capture_announces_and_encodes_fitted_pixels_but_keeps_monitor() {
        use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
        struct OversizedCapture(bool);
        impl Capture for OversizedCapture {
            fn backend_name(&self) -> &'static str {
                "oversized-fixture"
            }
            fn dimensions(&self) -> (u32, u32) {
                (3840, 2400)
            }
            fn wayland_monitor(&self) -> Option<WaylandMonitor> {
                Some(WaylandMonitor {
                    position: Some((10, 20)),
                    size: Some((1920, 1200)),
                    mapping_id: None,
                })
            }
            fn capture(
                &mut self,
            ) -> Result<foss_rdp_core::Frame, foss_rdp_core::capture::CaptureError> {
                // Even a source resize that would round to the same output is fatal.
                let width = if self.0 { 3842 } else { 3840 };
                self.0 = true;
                Ok(foss_rdp_core::Frame {
                    width,
                    height: 2400,
                    stride: width as usize * 4,
                    data: vec![100; width as usize * 2400 * 4],
                    format: foss_rdp_core::PixelFormat::Bgra8,
                    timestamp_us: 123,
                })
            }
        }

        tokio::time::timeout(Duration::from_secs(45), async {
            let cli::Action::Run(mut config) = cli::parse_args(
                [
                    "--fps",
                    "90",
                    "--encoder-usage",
                    "camera",
                    "--encoder-threads",
                    "2",
                    "--encoder-slices",
                    "2",
                    "--encoder-frame-skip",
                    "disabled",
                    "--bitrate",
                    "7000000",
                ]
                .into_iter()
                .map(str::to_owned),
                |_| None,
            )
            .unwrap() else {
                panic!("expected server config")
            };
            for (cap, expected) in [(None, (3456, 2160)), (Some((1920, 1200)), (1920, 1200))] {
                config.max_video_size = cap;
                let (tx, mut rx) = mpsc::channel(4);
                let job = start_stream_with_capture(0, &tx, &config, || {
                    Ok(Box::new(OversizedCapture(false)))
                })
                .await
                .unwrap();
                let monitor = job.monitor.as_ref().unwrap();
                assert_eq!(monitor.size, Some((1920, 1200)));
                assert_eq!(monitor.position, Some((10, 20)));
                let Some(ServerMessage::StreamStarted { width, height, .. }) = rx.recv().await
                else {
                    panic!("missing stream announcement");
                };
                assert_eq!((width, height), expected);
                let Some(ServerMessage::VideoFrame {
                    data,
                    key_frame,
                    pts_us,
                }) = rx.recv().await
                else {
                    panic!("missing oversized capture's first encoded frame");
                };
                assert!(key_frame);
                assert_eq!(pts_us, 123);
                let decoded = OpenH264Decoder::new()
                    .unwrap()
                    .decode(&EncodedFrame {
                        codec: CodecId::H264,
                        data,
                        key_frame,
                        pts_us,
                    })
                    .unwrap();
                assert_eq!((decoded.width, decoded.height), (width, height));
                let Some(ServerMessage::Error { message }) = rx.recv().await else {
                    panic!("source geometry change must stop the stream");
                };
                assert!(message.contains("capture geometry changed"));
            }
        })
        .await
        .unwrap();
    }

    /// Production stream-loop contract control, not a live desktop fixture.
    struct LifecycleCapture {
        revoked: bool,
        drops: Arc<AtomicUsize>,
    }
    impl Capture for LifecycleCapture {
        fn backend_name(&self) -> &'static str {
            "lifecycle-contract"
        }
        fn dimensions(&self) -> (u32, u32) {
            (16, 16)
        }
        fn capture(
            &mut self,
        ) -> Result<foss_rdp_core::Frame, foss_rdp_core::capture::CaptureError> {
            if self.revoked {
                return Err(foss_rdp_core::capture::CaptureError::PermissionDenied(
                    "contract revocation".into(),
                ));
            }
            Ok(foss_rdp_core::Frame {
                width: 32,
                height: 16,
                stride: 128,
                data: vec![0; 32 * 16 * 4],
                format: foss_rdp_core::capture::PixelFormat::Bgra8,
                timestamp_us: 0,
            })
        }
    }
    impl Drop for LifecycleCapture {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    #[test]
    fn geometry_and_permission_loss_cancel_input_and_drop_capture_even_offline() {
        for revoked in [false, true] {
            for offline in [false, true] {
                let drops = Arc::new(AtomicUsize::new(0));
                let cancelled = Arc::new(AtomicBool::new(false));
                let (tx, mut rx) = mpsc::channel(2);
                let route = Arc::new(Mutex::new(if offline { None } else { Some(tx) }));
                stream_loop(
                    Box::new(LifecycleCapture {
                        revoked,
                        drops: drops.clone(),
                    }),
                    StreamVideo {
                        encoder: StreamEncoder::OpenH264(Box::new(
                            OpenH264Encoder::new(30, 1_000_000).unwrap(),
                        )),
                        scale: frame_scale::FrameScale::new((16, 16), None).unwrap(),
                        session_id: "lifecycle-test".into(),
                    },
                    30,
                    Arc::new(AtomicBool::new(false)),
                    cancelled.clone(),
                    route,
                    Arc::new(AtomicBool::new(false)),
                );
                assert!(cancelled.load(Ordering::Acquire));
                assert_eq!(drops.load(Ordering::SeqCst), 1);
                if !offline {
                    let ServerMessage::Error { message } = rx.try_recv().unwrap() else {
                        panic!("must not encode changed/unauthorized pixels");
                    };
                    assert!(message.contains(if revoked {
                        "permission denied"
                    } else {
                        "geometry changed"
                    }));
                }
            }
        }
    }

    #[tokio::test]
    async fn full_stream_queue_cancels_without_a_reader() {
        let (tx, _rx) = mpsc::channel(1);
        tx.send(ServerMessage::Pong { seq: 1 }).await.unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker = tokio::task::spawn_blocking(move || {
            enqueue_stream(&tx, ServerMessage::Pong { seq: 2 }, &worker_stop)
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        stop.store(true, Ordering::Release);
        assert!(tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap()
            .is_err());
    }

    #[tokio::test]
    async fn oversized_video_is_not_queued() {
        let (tx, mut rx) = mpsc::channel(1);
        let message = ServerMessage::VideoFrame {
            pts_us: 0,
            key_frame: true,
            data: vec![0; 2 * 1024 * 1024 + 1],
        };
        assert!(enqueue_stream(&tx, message, &AtomicBool::new(false)).is_err());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn full_stream_queue_expires_without_cancel() {
        let (tx, _rx) = mpsc::channel(1);
        tx.send(ServerMessage::Pong { seq: 1 }).await.unwrap();
        let worker = tokio::task::spawn_blocking(move || {
            enqueue_stream(&tx, ServerMessage::Pong { seq: 2 }, &AtomicBool::new(false))
        });
        assert!(tokio::time::timeout(Duration::from_secs(7), worker)
            .await
            .unwrap()
            .unwrap()
            .is_err());
    }

    #[tokio::test]
    async fn closed_stream_queue_releases_worker() {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        assert!(
            enqueue_stream(&tx, ServerMessage::Pong { seq: 1 }, &AtomicBool::new(false)).is_err()
        );
    }

    #[tokio::test]
    async fn writer_guard_aborts_detached_task() {
        let task = tokio::spawn(std::future::pending::<()>());
        let guard = AbortOnDrop(task.abort_handle());
        drop(guard);
        assert!(task.await.unwrap_err().is_cancelled());
    }

    #[test]
    fn queued_pointer_moves_collapse_to_the_newest_position() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(8);
        sender
            .try_send(InputEvent::PointerMove { x: 0.1, y: 0.1 })
            .unwrap();
        sender
            .try_send(InputEvent::PointerMove { x: 0.2, y: 0.2 })
            .unwrap();
        sender
            .try_send(InputEvent::Key {
                keysym: 0xff0d,
                pressed: true,
                modifiers: 0,
            })
            .unwrap();
        let (event, deferred) =
            coalesce_pointer_moves(InputEvent::PointerMove { x: 0.0, y: 0.0 }, &receiver);
        assert!(matches!(event, InputEvent::PointerMove { x, y } if x == 0.2 && y == 0.2));
        assert!(matches!(deferred, Some(InputEvent::Key { .. })));
    }

    #[test]
    fn coalescing_keeps_a_stateful_head_and_queued_moves_intact() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(8);
        sender
            .try_send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .unwrap();
        let (event, deferred) = coalesce_pointer_moves(
            InputEvent::PointerButton {
                button: 1,
                pressed: true,
            },
            &receiver,
        );
        assert!(matches!(
            event,
            InputEvent::PointerButton {
                button: 1,
                pressed: true
            }
        ));
        assert!(deferred.is_none());
        assert!(matches!(
            receiver.try_recv(),
            Ok(InputEvent::PointerMove { .. })
        ));
    }

    #[test]
    fn coalescing_returns_the_newest_move_when_the_queue_is_empty() {
        let (_sender, receiver) = std::sync::mpsc::sync_channel(8);
        let (event, deferred) =
            coalesce_pointer_moves(InputEvent::PointerMove { x: 0.7, y: 0.3 }, &receiver);
        assert!(matches!(event, InputEvent::PointerMove { x, y } if x == 0.7 && y == 0.3));
        assert!(deferred.is_none());
    }

    #[test]
    fn a_full_queue_drops_stateless_events_but_not_stateful_ones() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender
            .try_send(InputEvent::PointerMove { x: 0.0, y: 0.0 })
            .unwrap();

        let move_event = InputEvent::PointerMove { x: 1.0, y: 1.0 };
        let wheel = InputEvent::Wheel { dx: 1.0, dy: 1.0 };
        let key = InputEvent::Key {
            keysym: 0x61,
            pressed: true,
            modifiers: 0,
        };
        let button = InputEvent::PointerButton {
            button: 1,
            pressed: true,
        };
        assert_eq!(enqueue_input(&sender, move_event), InputQueued::Dropped);
        assert_eq!(enqueue_input(&sender, wheel), InputQueued::Dropped);
        assert_eq!(enqueue_input(&sender, key), InputQueued::Failed);
        assert_eq!(enqueue_input(&sender, button), InputQueued::Failed);

        // A disconnected worker is still fatal: nothing can be injected.
        drop(receiver);
        assert_eq!(enqueue_input(&sender, move_event), InputQueued::Failed);
    }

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

    async fn wait_until(mut predicate: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while !predicate() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker did not reach expected state");
    }

    #[tokio::test]
    async fn input_runtime_lifecycle_stays_on_blocking_worker() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = start_input_worker_with(cancel, move |_| {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {});
            Ok(Box::new(RuntimeInput {
                runtime,
                calls: worker_calls,
            }))
        });
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .unwrap();
        wait_until(|| worker.ready.load(Ordering::Acquire)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "trigger must not be replayed"
        );
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.3, y: 0.3 })
            .unwrap();
        wait_until(|| calls.load(Ordering::SeqCst) == 1).await;
        drop(worker);
        wait_until(|| calls.load(Ordering::SeqCst) == 2).await;
    }

    #[tokio::test]
    async fn cancelled_initialization_cannot_inject_its_trigger() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let started = Arc::new(AtomicBool::new(false));
        let worker_started = started.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker = start_input_worker_with(cancelled.clone(), move |cancel| {
            worker_started.store(true, Ordering::Release);
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(Box::new(RuntimeInput {
                runtime: tokio::runtime::Runtime::new().unwrap(),
                calls: worker_calls,
            }))
        });
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .unwrap();
        wait_until(|| started.load(Ordering::Acquire)).await;
        drop(worker);
        assert!(cancelled.load(Ordering::Acquire));
        // The sole call is Drop; no input was injected after cancellation.
        wait_until(|| calls.load(Ordering::SeqCst) == 1).await;
    }

    #[tokio::test]
    async fn stream_termination_cancels_pending_input_initialization() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let started = Arc::new(AtomicBool::new(false));
        let worker_started = started.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker = start_input_worker_with(cancelled.clone(), move |cancel| {
            worker_started.store(true, Ordering::Release);
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(Box::new(RuntimeInput {
                runtime: tokio::runtime::Runtime::new().unwrap(),
                calls: worker_calls,
            }))
        });
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .unwrap();
        wait_until(|| started.load(Ordering::Acquire)).await;
        drop(CancelOnDrop(cancelled));
        wait_until(|| calls.load(Ordering::SeqCst) == 1).await;
        assert!(!worker.ready.load(Ordering::Acquire));
        drop(worker);
    }

    #[tokio::test]
    async fn input_creation_is_lazy_and_failure_does_not_retry() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let worker_attempts = Arc::clone(&attempts);
        let worker = start_input_worker_with(Arc::new(AtomicBool::new(false)), move |_| {
            worker_attempts.fetch_add(1, Ordering::SeqCst);
            Err(InputError::Failed("portal unavailable".into()))
        });
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .unwrap();
        wait_until(|| attempts.load(Ordering::SeqCst) == 1).await;
        assert!(!worker.ready.load(Ordering::Acquire));
        drop(worker);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }

    struct RetainableInput {
        injected: Arc<AtomicUsize>,
        releases: Arc<AtomicUsize>,
    }
    impl InputInjector for RetainableInput {
        fn backend_name(&self) -> &'static str {
            "retention-test"
        }
        fn inject(&mut self, _: &InputEvent) -> Result<(), InputError> {
            self.injected.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn release_all(&mut self) -> Result<(), InputError> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn retained_input_releases_before_resume_and_never_reprompts() {
        let approvals = Arc::new(AtomicUsize::new(0));
        let injected = Arc::new(AtomicUsize::new(0));
        let releases = Arc::new(AtomicUsize::new(0));
        let approvals_worker = Arc::clone(&approvals);
        let injected_worker = Arc::clone(&injected);
        let releases_worker = Arc::clone(&releases);
        let worker = start_input_worker_with(Arc::new(AtomicBool::new(false)), move |_| {
            approvals_worker.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(RetainableInput {
                injected: injected_worker,
                releases: releases_worker,
            }))
        });
        let event = InputEvent::PointerMove { x: 0.2, y: 0.3 };
        worker.sender.try_send(event).unwrap();
        wait_until(|| worker.ready.load(Ordering::Acquire)).await;
        for cycle in 0..3 {
            worker.sender.try_send(event).unwrap();
            wait_until(|| injected.load(Ordering::SeqCst) == cycle + 1).await;
            assert!(worker.pause().await);
            assert!(worker.paused());
            assert_eq!(releases.load(Ordering::SeqCst), cycle + 1);
            worker.sender.try_send(event).unwrap();
            tokio::time::sleep(Duration::from_millis(40)).await;
            assert_eq!(
                injected.load(Ordering::SeqCst),
                cycle + 1,
                "offline input replayed"
            );
            worker.resume();
        }
        assert_eq!(approvals.load(Ordering::SeqCst), 1);
        drop(worker);
    }

    #[tokio::test]
    async fn unsupported_non_destructive_release_refuses_retention() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker = start_input_worker_with(Arc::new(AtomicBool::new(false)), move |_| {
            Ok(Box::new(RuntimeInput {
                runtime: tokio::runtime::Runtime::new().unwrap(),
                calls,
            }))
        });
        worker
            .sender
            .try_send(InputEvent::PointerMove { x: 0.0, y: 0.0 })
            .unwrap();
        wait_until(|| worker.ready.load(Ordering::Acquire)).await;
        assert!(!worker.pause().await);
        assert!(!worker.paused());
    }

    /// Authentication is decided before the session loop, so it needs no
    /// desktop: correct, missing, wrong and post-auth cases are all observable
    /// with a loopback socket. The connection carries no clipboard backend, so
    /// a native desktop probe can never stand in for an authentication verdict.
    #[tokio::test]
    async fn auth_token_gates_every_connection() {
        // Well under the gate's own 10 s auth deadline, so a missing answer is
        // reported as a stall rather than as the gate timing out.
        const STEP: Duration = Duration::from_secs(5);

        /// Bound one exchange and name it, so a stall fails with the exchange
        /// that never completed instead of an anonymous outer timeout.
        async fn step<T>(label: &str, exchange: impl std::future::Future<Output = T>) -> T {
            match tokio::time::timeout(STEP, exchange).await {
                Ok(value) => value,
                Err(_) => panic!("{label}: no answer within {STEP:?}"),
            }
        }

        let path =
            std::env::temp_dir().join(format!("foss-rdp-server-auth-{}.token", std::process::id()));
        std::fs::write(&path, "shared-secret\n").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let token_path = path.to_string_lossy().to_string();
        // Whether a connection ended is observed through its handler returning,
        // not through the peer seeing EOF: socket EOF is no acknowledgement
        // here (see `bye_and_drain` in the client tests), because teardown and
        // compatibility layers are free to delay it.
        let (ended_tx, mut ended) = mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let args: Vec<String> = vec![
                    "--auth-token-file".into(),
                    token_path.clone(),
                    "--no-input".into(),
                ];
                let cli::Action::Run(config) = cli::parse_args(args.into_iter(), |_| None).unwrap()
                else {
                    panic!("expected config")
                };
                let ended_tx = ended_tx.clone();
                tokio::spawn(async move {
                    let _ = handle_client_with_clipboard(
                        socket,
                        Arc::new(config),
                        Arc::default(),
                        None,
                    )
                    .await;
                    let _ = ended_tx.send(());
                });
            }
        });

        /// Send Hello and read the server's Hello.
        async fn greet(address: &str) -> FramedConnection {
            let mut connection = step("connect", FramedConnection::connect(address))
                .await
                .unwrap();
            step(
                "send hello",
                connection.send(&ClientMessage::Hello {
                    version: PROTOCOL_VERSION,
                    client_name: "auth-gate-test".into(),
                }),
            )
            .await
            .unwrap();
            let Some(ServerMessage::Hello { auth_required, .. }) =
                step("receive hello", connection.recv_message::<ServerMessage>())
                    .await
                    .unwrap()
            else {
                panic!("expected hello")
            };
            assert!(auth_required, "a configured token must be advertised");
            connection
        }

        // 1. The configured token is accepted.
        let mut accepted = greet(&address).await;
        step(
            "send the configured token",
            accepted.send(&ClientMessage::Auth {
                token: "shared-secret".into(),
            }),
        )
        .await
        .unwrap();
        assert!(matches!(
            step("receive AuthOk", accepted.recv_message::<ServerMessage>())
                .await
                .unwrap(),
            Some(ServerMessage::AuthOk { .. })
        ));

        // 2. A wrong token is refused and the connection ends.
        let mut refused = greet(&address).await;
        step(
            "send a wrong token",
            refused.send(&ClientMessage::Auth {
                token: "wrong-secret".into(),
            }),
        )
        .await
        .unwrap();
        assert!(matches!(
            step(
                "receive AuthDenied",
                refused.recv_message::<ServerMessage>()
            )
            .await
            .unwrap(),
            Some(ServerMessage::AuthDenied { .. })
        ));
        // Case 1 is still open, so the first connection to end is this one: a
        // refused peer must not be retained for the session loop.
        assert!(
            step("end the refused connection", ended.recv())
                .await
                .is_some(),
            "the refusal left the connection open"
        );

        // 3. A command before the token is refused too: the gate runs
        //    before the session loop, so nothing is reachable unauthenticated.
        let mut early = greet(&address).await;
        step(
            "send a command before authenticating",
            early.send(&ClientMessage::StartStream { display: 0 }),
        )
        .await
        .unwrap();
        assert!(matches!(
            step(
                "receive AuthDenied for an unauthenticated command",
                early.recv_message::<ServerMessage>()
            )
            .await
            .unwrap(),
            Some(ServerMessage::AuthDenied { .. })
        ));
        assert!(
            step("end the connection that sent a command early", ended.recv())
                .await
                .is_some(),
            "a command sent before the token left the connection open"
        );

        server.abort();
        std::fs::remove_file(path).ok();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires isolated X11 or Wayland desktop"]
    async fn server_resumption_with_desktop() {
        tokio::time::timeout(Duration::from_secs(60), async {
            let with_input = std::env::var_os("FOSS_RDP_RESUME_INPUT_TEST").is_some();
            let ready_before = INPUT_WORKER_READY_COUNT.load(Ordering::SeqCst);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let leases = Arc::new(SessionLeases::default());
            let server_leases = Arc::clone(&leases);
            let server = tokio::spawn(async move {
                loop {
                    let (socket, _) = listener.accept().await.unwrap();
                    let args = if with_input {
                        vec!["--fps", "10"]
                    } else {
                        vec!["--fps", "10", "--no-input"]
                    };
                    let cli::Action::Run(config) =
                        cli::parse_args(args.into_iter().map(str::to_owned), |_| None).unwrap()
                    else {
                        panic!("expected config")
                    };
                    let leases = Arc::clone(&server_leases);
                    tokio::spawn(async move {
                        let _ = handle_client_with_leases(socket, Arc::new(config), leases).await;
                    });
                }
            });
            async fn hello(address: &str) -> (FramedConnection, String) {
                let mut connection = FramedConnection::connect(address).await.unwrap();
                connection
                    .send(&ClientMessage::Hello {
                        version: PROTOCOL_VERSION,
                        client_name: "lease-test".into(),
                    })
                    .await
                    .unwrap();
                let Some(ServerMessage::Hello {
                    resumption: Some(token),
                    ..
                }) = connection.recv_message::<ServerMessage>().await.unwrap()
                else {
                    panic!("missing capability")
                };
                (connection, token)
            }
            async fn started(connection: &mut FramedConnection) -> String {
                let Some(ServerMessage::StreamStarted { session_id, .. }) =
                    connection.recv_message::<ServerMessage>().await.unwrap()
                else {
                    panic!("missing stream parameters")
                };
                connection
                    .send(&ClientMessage::ConfirmResumption)
                    .await
                    .unwrap();
                let Some(ServerMessage::VideoFrame {
                    key_frame: true,
                    data,
                    pts_us,
                }) = connection.recv_message::<ServerMessage>().await.unwrap()
                else {
                    panic!("resume must start with a fresh IDR")
                };
                use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
                let mut decoder = OpenH264Decoder::new().unwrap();
                decoder
                    .decode(&EncodedFrame {
                        codec: CodecId::H264,
                        data,
                        key_frame: true,
                        pts_us,
                    })
                    .unwrap()
                    .sanity_check()
                    .unwrap();
                session_id
            }
            let (mut connection, mut token) = hello(&address).await;
            connection
                .send(&ClientMessage::StartResumableStream { display: 0 })
                .await
                .unwrap();
            let original = started(&mut connection).await;
            if with_input {
                connection
                    .send(&ClientMessage::Input {
                        event: InputEvent::PointerMove { x: 0.5, y: 0.5 },
                    })
                    .await
                    .unwrap();
                wait_until(|| INPUT_WORKER_READY_COUNT.load(Ordering::SeqCst) == ready_before + 1)
                    .await;
            }
            for _ in 0..3 {
                // Keep the old socket open: recovery must safely detach even
                // when the server TCP stack has not detected a black hole.
                let (mut next, next_token) = hello(&address).await;
                next.send(&ClientMessage::ResumeStream {
                    token: token.clone(),
                    display: 0,
                })
                .await
                .unwrap();
                assert_eq!(started(&mut next).await, original, "capture was recreated");
                if with_input {
                    assert_eq!(
                        INPUT_WORKER_READY_COUNT.load(Ordering::SeqCst),
                        ready_before + 1,
                        "control approval repeated"
                    );
                    next.send(&ClientMessage::Input {
                        event: InputEvent::PointerMove { x: 0.6, y: 0.6 },
                    })
                    .await
                    .unwrap();
                }
                drop(connection);
                connection = next;
                let (mut replay, _) = hello(&address).await;
                replay
                    .send(&ClientMessage::ResumeStream { token, display: 0 })
                    .await
                    .unwrap();
                assert!(matches!(
                    replay.recv_message::<ServerMessage>().await.unwrap(),
                    Some(ServerMessage::ResumeRejected)
                ));
                token = next_token;
            }
            // Stop/revocation must never leave an authorization to resume.
            connection.send(&ClientMessage::StopStream).await.unwrap();
            loop {
                match connection.recv_message::<ServerMessage>().await.unwrap() {
                    Some(ServerMessage::StreamStopped) => break,
                    Some(ServerMessage::VideoFrame { .. }) => {}
                    other => panic!("unexpected stop reply: {other:?}"),
                }
            }
            let (mut rejected, _) = hello(&address).await;
            rejected
                .send(&ClientMessage::ResumeStream { token, display: 0 })
                .await
                .unwrap();
            assert!(matches!(
                rejected.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::ResumeRejected)
            ));
            if with_input {
                rejected
                    .send(&ClientMessage::StartResumableStream { display: 0 })
                    .await
                    .unwrap();
                assert_ne!(started(&mut rejected).await, original);
                rejected
                    .send(&ClientMessage::Input {
                        event: InputEvent::PointerMove { x: 0.5, y: 0.5 },
                    })
                    .await
                    .unwrap();
                wait_until(|| INPUT_WORKER_READY_COUNT.load(Ordering::SeqCst) == ready_before + 2)
                    .await;
            }
            rejected.send(&ClientMessage::Bye).await.unwrap();
            server.abort();
        })
        .await
        .expect("resumption acceptance timed out");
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
                let Some(ServerMessage::StreamStarted {
                    width,
                    height,
                    fps: 11,
                    ..
                }) = started
                else {
                    panic!("expected initialized stream geometry: {started:?}");
                };
                let frame = client.recv_message::<ServerMessage>().await.unwrap();
                let Some(ServerMessage::VideoFrame {
                    data,
                    key_frame,
                    pts_us,
                }) = frame
                else {
                    panic!("expected first video frame");
                };
                assert!(
                    key_frame,
                    "each new/restarted stream needs an independent first frame"
                );
                use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
                let mut decoder = OpenH264Decoder::new().unwrap();
                let decoded = decoder
                    .decode(&EncodedFrame {
                        codec: CodecId::H264,
                        data,
                        key_frame,
                        pts_us,
                    })
                    .unwrap();
                decoded.sanity_check().unwrap();
                assert_eq!((width, height), (decoded.width, decoded.height));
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

#[cfg(all(test, target_os = "linux"))]
mod clipboard_test {
    use super::*;
    use foss_rdp_client::{live, Client};
    use foss_rdp_protocol::clipboard::ClipboardBackend as _;
    use std::sync::Mutex;

    struct Memory(Arc<Mutex<TextItem>>, Arc<Mutex<Option<Vec<u8>>>>);
    impl foss_rdp_protocol::clipboard::ClipboardBackend for Memory {
        type Error = ();

        fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
            Ok(Some(self.0.lock().unwrap().text.clone()))
        }

        fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
            *self.0.lock().unwrap() = text.clone().into();
            Ok(())
        }

        fn supports_png(&self) -> bool {
            true
        }

        fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
            Ok(self.1.lock().unwrap().clone())
        }

        fn write_png(&mut self, bytes: &[u8]) -> Result<bool, ()> {
            foss_rdp_protocol::clipboard_png::decode_clipboard_png(bytes).map_err(|_| ())?;
            *self.1.lock().unwrap() = Some(bytes.to_vec());
            Ok(true)
        }

        fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
            Ok(Some(self.0.lock().unwrap().clone()))
        }

        fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
            *self.0.lock().unwrap() = item.clone();
            Ok(())
        }
    }

    fn text(value: &str) -> ClipboardText {
        ClipboardText::try_from(value.to_owned()).unwrap()
    }

    async fn wait(mut condition: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(8), async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("clipboard condition timed out");
    }

    #[tokio::test]
    #[ignore = "requires isolated X11; exercised by Linux workspace CI under Xvfb"]
    async fn real_server_and_shared_viewer_sync_clipboard() {
        let remote = Arc::new(Mutex::new(text("server baseline").into()));
        let png = Arc::new(Mutex::new(None));
        run(
            Memory(remote.clone(), png.clone()),
            Some(Box::new(Memory(remote, png))),
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "requires two isolated X11 displays"]
    async fn production_server_and_viewer_paste_rich_selections_on_two_x11_displays() {
        use foss_rdp_client::viewer_clipboard::ViewerClipboard;
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        use platform::clipboard::SystemClipboard;

        let Ok(viewer_display) = env::var("FOSS_RDP_TEST_VIEWER_X11_DISPLAY") else {
            return;
        };
        let server_display = env::var("DISPLAY").unwrap();
        assert_ne!(server_display, viewer_display);
        let mut remote = SystemClipboard::for_x11_display(&server_display).unwrap();
        let mut local = SystemClipboard::for_x11_display(&viewer_display).unwrap();
        let local_backend = SystemClipboard::for_x11_display(&viewer_display).unwrap();
        remote.write_text(&text("server baseline")).unwrap();
        local.write_text(&text("viewer baseline")).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let cli::Action::Run(config) = cli::parse_args(
                ["--fps", "10", "--no-input", "--capture-backend", "x11"]
                    .into_iter()
                    .map(str::to_owned),
                |_| None,
            )
            .unwrap() else {
                panic!("expected server configuration")
            };
            handle_client_with_leases(stream, Arc::new(config), Arc::default()).await
        });
        tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let (client, info) = runtime.block_on(async {
                let mut client = Client::connect(&address, "native-clipboard-test")
                    .await
                    .unwrap();
                let info = client.request_stream(0).await.unwrap();
                (client, info)
            });
            let viewer = live::LiveSession::start(
                runtime,
                client,
                info,
                live::Options {
                    address,
                    name: "native-clipboard-test".into(),
                    display: 0,
                    timeout: Duration::from_secs(5),
                    recording: None,
                    auth_token: None,
                },
            )
            .unwrap();
            let mut engine = ViewerClipboard::with_backend(Some(local_backend));
            let mut tick = || {
                let (generation, connected) = {
                    let status = viewer.status.lock().unwrap();
                    (status.generation, status.phase == "connected")
                };
                engine.tick(&viewer, generation, connected);
            };
            tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .unwrap()
                .block_on(async {
                    wait(|| {
                        tick();
                        viewer.clipboard_active()
                    })
                    .await;
                    let until = std::time::Instant::now() + Duration::from_millis(700);
                    wait(|| {
                        tick();
                        std::time::Instant::now() >= until
                    })
                    .await;
                    assert_eq!(remote.read_text(), Ok(Some(text("server baseline"))));
                    assert_eq!(local.read_text(), Ok(Some(text("viewer baseline"))));

                    let outgoing = TextItem {
                        text: text("remote"),
                        html: Some(text("<b>remote</b>")),
                    };
                    local.write_item(&outgoing).unwrap();
                    wait(|| {
                        tick();
                        remote.read_item() == Ok(Some(outgoing.clone()))
                    })
                    .await;
                    assert_eq!(remote.read_text(), Ok(Some(outgoing.text)));
                    let rich = TextItem {
                        text: text("viewer"),
                        html: Some(text("<i>viewer</i>")),
                    };
                    remote.write_item(&rich).unwrap();
                    wait(|| {
                        tick();
                        local.read_item() == Ok(Some(rich.clone()))
                    })
                    .await;
                    assert_eq!(local.read_text(), Ok(Some(rich.text)));

                    let mut expected = vec![1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 0];
                    for direction in 0..2 {
                        expected[0] += 1;
                        let png = encode_clipboard_png(&RgbaImage {
                            width: 3,
                            height: 1,
                            rgba: expected.clone(),
                        })
                        .unwrap();
                        let (source, destination) = if direction == 0 {
                            (&mut local, &mut remote)
                        } else {
                            (&mut remote, &mut local)
                        };
                        source.write_png(&png).unwrap();
                        wait(|| {
                            tick();
                            destination.read_png().ok().flatten().as_deref() == Some(png.as_slice())
                        })
                        .await;
                        let image = decode_clipboard_png(&destination.read_png().unwrap().unwrap())
                            .unwrap();
                        assert_eq!((image.width, image.height), (3, 1));
                        assert_eq!(image.rgba, expected);
                        assert_eq!(destination.read_text(), Ok(None));
                    }
                });
        })
        .await
        .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(8), server)
            .await
            .unwrap()
            .unwrap();
        match result {
            Ok(()) => {}
            Err(TransportError::Io(error))
                if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            Err(other) => panic!("unexpected server teardown error: {other}"),
        }
    }

    #[tokio::test]
    #[ignore = "requires isolated Wayland data-control and Xvfb for video"]
    async fn production_server_syncs_native_wayland_clipboard() {
        if env::var_os("FOSS_RDP_TEST_WAYLAND_CLIPBOARD").is_none() {
            return;
        }
        assert!(env::var_os("FOSS_RDP_SERVER_CLIPBOARD").is_none());
        assert!(env::var_os("WAYLAND_DISPLAY").is_some());
        // An independent local desktop app owns this selection. The server
        // must detect and open a separate production data-control connection.
        let mut remote = platform::clipboard::SystemClipboard::detect().expect("Wayland clipboard");
        remote.write_text(&text("server baseline")).unwrap();
        run(remote, None).await;
    }

    #[tokio::test]
    #[ignore = "requires an isolated Wayland compositor without clipboard data-control"]
    async fn production_server_disables_clipboard_without_data_control() {
        if env::var_os("FOSS_RDP_TEST_WAYLAND_NO_DATA_CONTROL").is_none() {
            return;
        }
        assert_eq!(env::var("FOSS_RDP_SERVER_CLIPBOARD").as_deref(), Ok("1"));
        assert!(env::var_os("WAYLAND_DISPLAY").is_some());
        assert!(platform::clipboard::SystemClipboard::detect().is_none());
        tokio::time::timeout(Duration::from_secs(8), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let cli::Action::Run(config) =
                    cli::parse_args(std::iter::empty(), |_| None).unwrap()
                else {
                    panic!("expected server configuration")
                };
                handle_client(stream, Arc::new(config)).await.unwrap();
            });
            let mut client = FramedConnection::connect(&address).await.unwrap();
            client
                .send(&ClientMessage::Hello {
                    version: PROTOCOL_VERSION,
                    client_name: "clipboard-unavailable-test".into(),
                })
                .await
                .unwrap();
            assert!(matches!(
                client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Hello {
                    clipboard: None,
                    ..
                })
            ));
            client
                .send(&ClientMessage::ClipboardConsent {
                    enabled: true,
                    png: false,
                })
                .await
                .unwrap();
            client
                .send(&ClientMessage::ClipboardUpdate {
                    html: None,
                    text: text("unsolicited"),
                })
                .await
                .unwrap();
            client.send(&ClientMessage::Ping { seq: 9 }).await.unwrap();
            assert!(matches!(
                client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Pong { seq: 9 })
            ));
            client.send(&ClientMessage::Bye).await.unwrap();
            assert!(matches!(
                client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Bye)
            ));
            server.await.unwrap();
        })
        .await
        .expect("clipboard capability check timed out");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires clean GNOME Wayland, a real Clipboard portal and Xvfb video"]
    async fn production_server_syncs_gnome_portal_clipboard_over_tcp() {
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        let Some(reader) = env::var_os("FOSS_RDP_GNOME_CLIPBOARD_READER") else {
            return;
        };
        let runtime_dir = std::path::PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap());
        assert!(platform::clipboard::SystemClipboard::detect().is_none());
        let png = encode_clipboard_png(&RgbaImage {
            width: 1,
            height: 2,
            rgba: vec![12, 24, 36, 128, 48, 60, 72, 255],
        })
        .unwrap();
        std::fs::write(runtime_dir.join("foss-rdp-clipboard-out.png"), &png).unwrap();
        let mut reader = std::process::Command::new("/usr/bin/python3")
            .arg(reader)
            .env("FOSS_RDP_GNOME_CLIPBOARD_LIVE", "1")
            .env("GDK_BACKEND", "wayland")
            .spawn()
            .expect("start independent GTK copy/paste peer");
        let exchange = tokio::time::timeout(Duration::from_secs(55), async {
            let handle = runtime_dir.join("foss-rdp-clipboard-reader-handle");
            while !handle.exists() {
                assert!(
                    reader.try_wait().unwrap().is_none(),
                    "GTK peer exited before mapping"
                );
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let cli::Action::Run(config) = cli::parse_args(
                    [
                        "--fps",
                        "10",
                        "--capture-backend",
                        "x11",
                        "--input-backend",
                        "wayland",
                    ]
                    .into_iter()
                    .map(str::to_owned),
                    |_| None,
                )
                .unwrap() else {
                    panic!("expected server configuration")
                };
                handle_client(stream, Arc::new(config)).await.unwrap();
            });
            let mut client = FramedConnection::connect(&address).await.unwrap();
            client
                .send(&ClientMessage::Hello {
                    version: PROTOCOL_VERSION,
                    client_name: "live-gnome-clipboard-test".into(),
                })
                .await
                .unwrap();
            assert!(
                matches!(client.recv_message::<ServerMessage>().await.unwrap(),
                Some(ServerMessage::Hello { clipboard: Some(capability), .. })
                    if capability == foss_rdp_protocol::clipboard::CAPABILITY)
            );
            client
                .send(&ClientMessage::StartStream { display: 0 })
                .await
                .unwrap();
            loop {
                match client
                    .recv_message::<ServerMessage>()
                    .await
                    .unwrap()
                    .unwrap()
                {
                    ServerMessage::StreamStarted { .. } => break,
                    ServerMessage::Error { message } => panic!("start stream: {message}"),
                    _ => {}
                }
            }
            client
                .send(&ClientMessage::ClipboardConsent {
                    enabled: true,
                    png: true,
                })
                .await
                .unwrap();
            client
                .send(&ClientMessage::Input {
                    event: InputEvent::PointerMove { x: 0.5, y: 0.5 },
                })
                .await
                .unwrap();
            loop {
                match client
                    .recv_message::<ServerMessage>()
                    .await
                    .unwrap()
                    .unwrap()
                {
                    ServerMessage::ClipboardConsent {
                        enabled: true,
                        png: true,
                    } => break,
                    ServerMessage::ClipboardUpdate { .. }
                    | ServerMessage::ClipboardImage { .. } => {
                        panic!("clipboard exported before consent was acknowledged");
                    }
                    _ => {}
                }
            }
            eprintln!("Live GNOME server granted clipboard consent");
            client
                .send(&ClientMessage::ClipboardUpdate {
                    text: text("Portal clipboard"),
                    html: Some(text("<b>Portal clipboard</b>")),
                })
                .await
                .unwrap();
            loop {
                if let ServerMessage::ClipboardUpdate { text: plain, html } = client
                    .recv_message::<ServerMessage>()
                    .await
                    .unwrap()
                    .unwrap()
                {
                    assert_eq!(plain, text("GTK clipboard"));
                    assert_eq!(html, Some(text("<i>GTK clipboard</i>")));
                    break;
                }
            }
            eprintln!("Live GNOME server verified reverse HTML and plain text");
            for transfer in clipboard_transfer::outgoing(1, &[(Format::Png, &png)]).unwrap() {
                client
                    .send(&ClientMessage::ClipboardImage { transfer })
                    .await
                    .unwrap();
            }
            let mut receiver = clipboard_transfer::Receiver::default();
            loop {
                if let ServerMessage::ClipboardImage { transfer } = client
                    .recv_message::<ServerMessage>()
                    .await
                    .unwrap()
                    .unwrap()
                {
                    if let Some(item) = receiver.receive(transfer).unwrap() {
                        let image = decode_clipboard_png(&item.into_png().unwrap()).unwrap();
                        assert_eq!((image.width, image.height), (2, 1));
                        assert_eq!(image.rgba, [33, 44, 55, 0, 100, 110, 120, 128]);
                        break;
                    }
                }
            }
            eprintln!("Live GNOME server verified reverse PNG dimensions and RGBA");
            std::fs::write(runtime_dir.join("foss-rdp-clipboard-reverse-verified"), []).unwrap();
            client
                .send(&ClientMessage::ClipboardConsent {
                    enabled: false,
                    png: false,
                })
                .await
                .unwrap();
            loop {
                match client
                    .recv_message::<ServerMessage>()
                    .await
                    .unwrap()
                    .unwrap()
                {
                    ServerMessage::ClipboardConsent {
                        enabled: false,
                        png: false,
                    } => break,
                    ServerMessage::ClipboardUpdate { .. }
                    | ServerMessage::ClipboardImage { .. } => {
                        panic!("unexpected clipboard data after round trip");
                    }
                    _ => {}
                }
            }
            client.send(&ClientMessage::Bye).await.unwrap();
            while let Some(message) = client.recv_message::<ServerMessage>().await.unwrap() {
                if matches!(message, ServerMessage::Bye) {
                    break;
                }
            }
            server.await.unwrap();
            while reader.try_wait().unwrap().is_none() {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await;
        if exchange.is_err() {
            let _ = reader.kill();
        }
        let status = reader.wait().unwrap();
        exchange.expect("live GNOME portal clipboard exchange timed out");
        assert!(status.success(), "GTK clipboard peer failed: {status}");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires a disposable X11 server and the live Android clipboard probe"]
    async fn production_server_syncs_android_clipboard_over_tcp() {
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        let Some(port_file) = env::var_os("FOSS_RDP_ANDROID_CLIPBOARD_PORT_FILE") else {
            return;
        };
        let mut desktop = platform::clipboard::SystemClipboard::detect().expect("X11 clipboard");
        desktop.write_text(&text("host baseline")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(port_file, listener.local_addr().unwrap().port().to_string()).unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let cli::Action::Run(config) = cli::parse_args(
                ["--fps", "10", "--no-input", "--capture-backend", "x11"]
                    .into_iter()
                    .map(str::to_owned),
                |_| None,
            )
            .unwrap() else {
                panic!("expected server configuration")
            };
            handle_client(stream, Arc::new(config)).await.unwrap();
        });
        tokio::time::timeout(Duration::from_secs(70), async {
            let expected = TextItem {
                text: text("Android formatted 📝"),
                html: Some(text("<b>Android formatted 📝</b>")),
            };
            while desktop.read_item() != Ok(Some(expected.clone())) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            eprintln!("Live server verified Android HTML and plain text");
            desktop
                .write_item(&TextItem {
                    text: text("Server formatted 📝"),
                    html: Some(text("<i>Server formatted 📝</i>")),
                })
                .unwrap();
            let received = loop {
                if let Ok(Some(bytes)) = desktop.read_png() {
                    break decode_clipboard_png(&bytes).unwrap();
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            assert_eq!((received.width, received.height), (3, 1));
            assert_eq!(
                received.rgba,
                [10, 20, 30, 255, 255, 0, 255, 128, 91, 20, 73, 0]
            );
            eprintln!("Live server verified Android PNG dimensions, color and alpha");
            let png = encode_clipboard_png(&RgbaImage {
                width: 2,
                height: 1,
                rgba: vec![255, 0, 255, 128, 30, 60, 90, 255],
            })
            .unwrap();
            desktop.write_png(&png).unwrap();
            server.await.unwrap();
        })
        .await
        .expect("Android live clipboard fixture timed out");
    }

    async fn run(
        mut remote: impl foss_rdp_protocol::clipboard::ClipboardBackend<Error = ()> + Send + 'static,
        injected: Option<ClipboardBackend>,
    ) {
        let test_html = remote.supports_png();
        let native = injected.is_none();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let cli::Action::Run(config) = cli::parse_args(
                ["--fps", "10", "--no-input", "--capture-backend", "x11"]
                    .into_iter()
                    .map(str::to_owned),
                |_| None,
            )
            .unwrap() else {
                panic!("expected server configuration")
            };
            let leases = Arc::new(SessionLeases::default());
            if let Some(backend) = injected {
                handle_client_with_clipboard(stream, Arc::new(config), leases, Some(backend)).await
            } else {
                handle_client_with_leases(stream, Arc::new(config), leases).await
            }
        });
        // Build, run and drop the viewer runtime outside the test's Tokio runtime.
        let viewer_test = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let (client, info) = runtime.block_on(async {
                let mut client = Client::connect(&address, "clipboard-test").await.unwrap();
                let info = client.request_stream(0).await.unwrap();
                (client, info)
            });
            let viewer = live::LiveSession::start(
                runtime,
                client,
                info,
                live::Options {
                    address,
                    name: "clipboard-test".into(),
                    display: 0,
                    timeout: Duration::from_secs(5),
                    recording: None,
                    auth_token: None,
                },
            )
            .unwrap();
            tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .unwrap()
                .block_on(async {
                    wait(|| viewer.clipboard_supported()).await;
                    assert!(!viewer.observe_clipboard(text("not opted in")));
                    assert!(viewer.set_clipboard_formats(true, test_html));
                    wait(|| viewer.clipboard_active()).await;
                    assert!(!viewer.observe_clipboard(text("client baseline")));
                    assert_eq!(remote.read_text(), Ok(Some(text("server baseline"))));
                    assert!(viewer.observe_clipboard(text("client copy")));
                    wait(|| remote.read_text() == Ok(Some(text("client copy")))).await;
                    remote.write_text(&text("server copy")).unwrap();
                    let mut received = None;
                    wait(|| {
                        received = viewer.take_clipboard();
                        received.is_some()
                    })
                    .await;
                    let (generation, id, update) = received.unwrap();
                    assert_eq!(update, text("server copy"));
                    assert!(viewer.take_clipboard().is_none());
                    viewer.finish_clipboard(generation, id, true);
                    assert!(!viewer.observe_clipboard(text("server copy")));
                    if test_html {
                        let rich = TextItem {
                            text: text("server copy"),
                            html: Some(text("<b>server copy</b>")),
                        };
                        assert!(viewer.observe_clipboard_item(rich.clone()));
                        wait(|| remote.read_item() == Ok(Some(rich.clone()))).await;
                        let reply = TextItem {
                            text: text("server copy"),
                            html: Some(text("<i>server copy</i>")),
                        };
                        remote.write_item(&reply).unwrap();
                        let mut delivery = None;
                        wait(|| {
                            delivery = viewer.take_clipboard_item();
                            delivery.is_some()
                        })
                        .await;
                        let (epoch, id, incoming) = delivery.unwrap();
                        assert_eq!(incoming, reply);
                        viewer.finish_clipboard(epoch, id, true);
                        assert!(!viewer.observe_clipboard_item(reply));
                        use foss_rdp_protocol::clipboard_png::{
                            decode_clipboard_png, encode_clipboard_png, RgbaImage,
                        };
                        let pixels = vec![1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 0];
                        let png = encode_clipboard_png(&RgbaImage {
                            width: 3,
                            height: 1,
                            rgba: pixels.clone(),
                        })
                        .unwrap();
                        viewer.observe_clipboard_png(None);
                        viewer.observe_clipboard_png(Some(png.clone()));
                        wait(|| remote.read_png() == Ok(Some(png.clone()))).await;
                        let received =
                            decode_clipboard_png(&remote.read_png().unwrap().unwrap()).unwrap();
                        assert_eq!((received.width, received.height), (3, 1));
                        assert_eq!(received.rgba, pixels);
                        let mut reply = pixels.clone();
                        reply[0] = 42;
                        let png = encode_clipboard_png(&RgbaImage {
                            width: 3,
                            height: 1,
                            rgba: reply.clone(),
                        })
                        .unwrap();
                        assert!(remote.write_png(&png).unwrap());
                        wait(|| {
                            viewer.apply_clipboard_png(|bytes| {
                                let received = decode_clipboard_png(bytes).unwrap();
                                assert_eq!((received.width, received.height), (3, 1));
                                assert_eq!(received.rgba, reply);
                                true
                            })
                        })
                        .await;
                    }
                    assert!(viewer.set_clipboard(false));
                    assert!(!viewer.observe_clipboard(text("after opt-out")));
                    let expected = if test_html && native {
                        None // An image replaces all prior text representations.
                    } else {
                        Some(text("server copy"))
                    };
                    assert_eq!(remote.read_text(), Ok(expected));
                    remote.write_text(&text("after server opt-out")).unwrap();
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    assert!(viewer.take_clipboard().is_none());
                    assert!(viewer.take_clipboard_png().is_none());
                });
        });
        viewer_test.await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(8), server)
            .await
            .unwrap()
            .unwrap();
        // LiveSession aborts its transport on drop. An unread final video
        // frame can make the kernel report RST rather than EOF to the server.
        match result {
            Ok(()) => {}
            Err(TransportError::Io(error))
                if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            Err(other) => panic!("unexpected server teardown error: {other}"),
        }
    }
}
