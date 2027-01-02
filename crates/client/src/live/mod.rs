//! One reconnecting interactive session engine shared by the Rust and Flutter viewers.
//! Headless smoke/frame commands deliberately remain finite, non-retrying checks.
pub mod audio;
mod input_gate;
pub mod mailbox;
mod media_timing;
pub mod metrics;
mod playout;
pub mod recording;

use crate::{Client, ClientError, StreamInfo};
use foss_rdp_core::capture::Frame;
use foss_rdp_core::codec::openh264::Yuv420Frame;
use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
use foss_rdp_protocol::clipboard::{ClipboardSync, ClipboardText, TextItem, CAPABILITY};
use foss_rdp_protocol::clipboard_transfer::{self, Format};
use foss_rdp_protocol::{audio::AUDIO_FORMAT, ClientMessage, InputEvent, ServerMessage};
use foss_rdp_transport::FramedWriter;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

#[derive(Clone)]
pub struct Options {
    pub address: String,
    pub name: String,
    pub display: u32,
    pub timeout: Duration,
    pub recording: Option<Arc<Mutex<recording::Recording>>>,
    /// Presented on every reconnect attempt; `None` means the server is open.
    pub auth_token: Option<Arc<foss_rdp_protocol::auth::AuthToken>>,
}
#[derive(Clone)]
pub struct Status {
    pub phase: &'static str,
    pub generation: u64,
    pub reconnect_attempts: u64,
    pub reason: Option<String>,
    pub info: StreamInfo,
}
impl Status {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"state":self.phase,"generation":self.generation,
            "reconnect_attempts":self.reconnect_attempts,"reason":self.reason,
            "width":self.info.width,"height":self.info.height,"fps":self.info.fps})
    }
}
enum Command {
    Input(u64, InputEvent),
    Audio,
    ClipboardConsent(u64, bool, bool),
    ClipboardPng(u64, Vec<u8>),
    ClipboardText(u64, TextItem),
}

#[derive(Default)]
struct ViewerClipboard {
    generation: u64,
    supported: bool,
    sync: ClipboardSync,
    pending: Option<TextItem>,
    image_enabled: bool,
    image_baseline: Option<Option<Vec<u8>>>,
    pending_png: Option<Vec<u8>>,
    image_in_flight: Option<(u64, Vec<u8>)>,
    delivery_id: u64,
    in_flight: Option<(u64, TextItem)>,
}

struct ClipboardReset<'a>(&'a Mutex<ViewerClipboard>);
impl Drop for ClipboardReset<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = ViewerClipboard::default();
    }
}
pub struct LiveSession {
    pub frames: Arc<mailbox::FrameMailbox>,
    pub yuv_frames: Option<Arc<mailbox::FrameMailbox<Yuv420Frame>>>,
    pub metrics: Arc<Mutex<metrics::ClientMetrics>>,
    pub audio: Arc<Mutex<audio::AudioStatus>>,
    pub status: Arc<Mutex<Status>>,
    input_gate: Mutex<input_gate::InputGate>,
    commands: mpsc::Sender<Command>,
    clipboard: Arc<Mutex<ViewerClipboard>>,
    desired_audio: Arc<AtomicBool>,
    congested: Arc<AtomicBool>,
    cancel: watch::Sender<bool>,
    worker: Option<JoinHandle<()>>,
}
impl LiveSession {
    pub fn start(
        runtime: tokio::runtime::Runtime,
        client: Client,
        info: StreamInfo,
        options: Options,
    ) -> std::io::Result<Self> {
        Self::start_output(runtime, client, info, options, false)
    }
    /// Rust renderer opt-in; shared reconnect/audio/input scheduling is retained.
    #[cfg(feature = "native-gl")]
    pub fn start_yuv(
        runtime: tokio::runtime::Runtime,
        client: Client,
        info: StreamInfo,
        options: Options,
    ) -> std::io::Result<Self> {
        Self::start_output(runtime, client, info, options, true)
    }
    fn start_output(
        runtime: tokio::runtime::Runtime,
        client: Client,
        info: StreamInfo,
        options: Options,
        yuv: bool,
    ) -> std::io::Result<Self> {
        let yuv_frames = yuv.then(|| Arc::new(mailbox::FrameMailbox::default()));
        let frames = Arc::new(mailbox::FrameMailbox::default());
        let metrics = Arc::new(Mutex::new(metrics::ClientMetrics::default()));
        let available = audio_available(&client);
        let audio = Arc::new(Mutex::new(audio::AudioStatus {
            available,
            requested: available && options.recording.is_none(),
            ..Default::default()
        }));
        let status = Arc::new(Mutex::new(Status {
            phase: "connecting",
            generation: 0,
            reconnect_attempts: 0,
            reason: None,
            info: info.clone(),
        }));
        let desired_audio = Arc::new(AtomicBool::new(options.recording.is_none()));
        let clipboard = Arc::new(Mutex::new(ViewerClipboard::default()));
        let congested = Arc::new(AtomicBool::new(false));
        let (commands, rx) = mpsc::channel(256);
        let (cancel, mut cancelled) = watch::channel(false);
        let shared = Shared {
            recording: options.recording.clone(),
            frames: frames.clone(),
            yuv_frames: yuv_frames.clone(),
            metrics: metrics.clone(),
            audio: audio.clone(),
            status: status.clone(),
            clipboard: clipboard.clone(),
            desired_audio: desired_audio.clone(),
            congested: congested.clone(),
            resume_tokens: Mutex::new(client.resume_token.iter().cloned().collect()),
        };
        let worker = std::thread::Builder::new()
            .name("foss-rdp-live-session".into())
            .spawn(move || {
                runtime.block_on(async {
                    // Cancelling drops the entire connection/future, including a partial
                    // send, rather than ever reusing a half-written framed transport.
                    tokio::select! {
                        _ = cancelled.changed() => {},
                        _ = supervise(client, info, options.clone(), rx, &shared) => {},
                    }
                    // This also handles intentional close while disconnected or
                    // during a handshake. Revocation can race parking safely.
                    let tokens = shared
                        .resume_tokens
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if !tokens.is_empty() {
                        let _ = tokio::time::timeout(Duration::from_secs(2), async {
                            if let Ok(mut cleanup) = Client::connect_with_auth(
                                &options.address,
                                &options.name,
                                options.auth_token.as_deref().map(|token| token.expose()),
                            )
                            .await
                            {
                                for token in tokens {
                                    let _ = cleanup.revoke_resume(token).await;
                                }
                            }
                        })
                        .await;
                    }
                });
                shared
                    .metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .media_timing
                    .disconnect();
                shared.frames.close();
                if let Some(frames) = &shared.yuv_frames {
                    frames.close();
                }
            })?;
        Ok(Self {
            frames,
            yuv_frames,
            metrics,
            audio,
            status,
            input_gate: Mutex::default(),
            commands,
            clipboard,
            desired_audio,
            congested,
            cancel,
            worker: Some(worker),
        })
    }
    pub fn input(&self, event: InputEvent) -> bool {
        let state = self.status.lock().unwrap_or_else(|e| e.into_inner());
        let Some(event) = self
            .input_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .accept(state.phase == "connected", state.generation, event)
        else {
            return false;
        };
        if self
            .commands
            .try_send(Command::Input(state.generation, event))
            .is_err()
        {
            // Do not silently lose a key/button release on a saturated queue:
            // tear down the old session, letting server cleanup release input.
            self.congested.store(true, Ordering::Release);
            false
        } else {
            true
        }
    }
    pub fn clipboard_supported(&self) -> bool {
        self.clipboard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .supported
    }

    pub fn clipboard_active(&self) -> bool {
        self.clipboard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sync
            .can_transfer()
    }

    /// Apply the viewer clipboard setting to the current stream generation.
    pub fn set_clipboard(&self, enabled: bool) -> bool {
        self.set_clipboard_formats(enabled, false)
    }

    pub fn set_clipboard_formats(&self, enabled: bool, png: bool) -> bool {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.supported {
            return false;
        }
        if self
            .commands
            .try_send(Command::ClipboardConsent(state.generation, enabled, png))
            .is_err()
        {
            if !enabled {
                state.sync.set_local(false);
                state.pending = None;
                state.in_flight = None;
                state.image_enabled = false;
                state.pending_png = None;
                state.image_in_flight = None;
                state.image_baseline = None;
                self.congested.store(true, Ordering::Release);
            }
            return false;
        }
        state.sync.set_local(enabled);
        if !enabled {
            state.pending = None;
            state.in_flight = None;
            state.image_enabled = false;
            state.image_baseline = None;
            state.pending_png = None;
            state.image_in_flight = None;
        }
        true
    }

    /// Explicit user-initiated paste from the local clipboard.
    pub fn send_clipboard_png(&self, png: Vec<u8>) -> bool {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer() || !state.image_enabled {
            return false;
        }
        if self
            .commands
            .try_send(Command::ClipboardPng(state.generation, png.clone()))
            .is_err()
        {
            return false;
        }
        state.image_baseline = Some(Some(png));
        true
    }

    /// Explicit user-initiated paste from the local clipboard.
    pub fn send_clipboard_item(&self, item: TextItem) -> bool {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer() {
            return false;
        }
        if self
            .commands
            .try_send(Command::ClipboardText(state.generation, item.clone()))
            .is_err()
        {
            return false;
        }
        state.sync.record_remote_item(item);
        true
    }

    pub fn observe_clipboard_png(&self, png: Option<Vec<u8>>) {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer()
            || !state.image_enabled
            || state.pending_png.is_some()
            || state.image_in_flight.is_some()
        {
            return;
        }
        if state.image_baseline.as_ref() == Some(&png) {
            return;
        }
        if state.image_baseline.is_some() {
            if let Some(bytes) = &png {
                if self
                    .commands
                    .try_send(Command::ClipboardPng(state.generation, bytes.clone()))
                    .is_err()
                {
                    return;
                }
            }
        }
        state.image_baseline = Some(png);
    }

    /// Reserve an image for an asynchronous platform clipboard write.
    pub fn take_clipboard_png(&self) -> Option<(u64, u64, Vec<u8>)> {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer()
            || !state.image_enabled
            || state.image_in_flight.is_some()
            || state.in_flight.is_some()
        {
            return None;
        }
        let bytes = state.pending_png.take()?;
        state.delivery_id = state.delivery_id.wrapping_add(1);
        let id = state.delivery_id;
        state.image_in_flight = Some((id, bytes.clone()));
        Some((state.generation, id, bytes))
    }

    pub fn finish_clipboard_png(&self, generation: u64, id: u64, written: bool) {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation
            || state
                .image_in_flight
                .as_ref()
                .is_none_or(|(active, _)| *active != id)
        {
            return;
        }
        if let Some((_, bytes)) = state.image_in_flight.take() {
            if written && state.image_enabled && state.sync.can_transfer() {
                state.image_baseline = Some(Some(bytes));
            }
        }
    }

    pub fn apply_clipboard_png(&self, write: impl FnOnce(&[u8]) -> bool) -> bool {
        let Some((generation, id, bytes)) = self.take_clipboard_png() else {
            return false;
        };
        let written = write(&bytes);
        self.finish_clipboard_png(generation, id, written);
        written
    }

    /// Observe text read from the operating system on the viewer thread.
    pub fn observe_clipboard(&self, text: ClipboardText) -> bool {
        self.observe_clipboard_item(text.into())
    }

    pub fn observe_clipboard_item(&self, item: TextItem) -> bool {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(slot) = self.commands.try_reserve() else {
            return false;
        };
        if state.in_flight.is_some() || state.image_in_flight.is_some() {
            return false;
        }
        if let Some(update) = state.sync.observe_item(item) {
            slot.send(Command::ClipboardText(state.generation, update));
            return true;
        }
        false
    }

    /// Reserve a remote write for an asynchronous OS clipboard API.
    pub fn take_clipboard(&self) -> Option<(u64, u64, ClipboardText)> {
        self.take_clipboard_item()
            .map(|(epoch, id, item)| (epoch, id, item.text))
    }

    pub fn take_clipboard_item(&self) -> Option<(u64, u64, TextItem)> {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer()
            || state.in_flight.is_some()
            || state.image_in_flight.is_some()
        {
            return None;
        }
        let text = state.pending.take()?;
        state.delivery_id = state.delivery_id.wrapping_add(1);
        let id = state.delivery_id;
        state.in_flight = Some((id, text.clone()));
        Some((state.generation, id, text))
    }

    /// Acknowledge the exact asynchronous write. Stale completions must not
    /// alter the baseline after opt-out, disconnect, or a generation change.
    pub fn finish_clipboard(&self, generation: u64, id: u64, written: bool) {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation
            || state
                .in_flight
                .as_ref()
                .is_none_or(|(active, _)| *active != id)
        {
            return;
        }
        if let Some((_, text)) = state.in_flight.take() {
            if written {
                state.sync.record_remote_item(text);
            }
        }
    }

    /// Apply the latest remote value synchronously. A failed OS write does
    /// not update the echo-suppression baseline.
    pub fn apply_clipboard(&self, write: impl FnOnce(&ClipboardText) -> bool) -> bool {
        let mut state = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if !state.sync.can_transfer()
            || state.in_flight.is_some()
            || state.image_in_flight.is_some()
        {
            return false;
        }
        let Some(text) = state.pending.take() else {
            return false;
        };
        if !write(&text.text) {
            return false;
        }
        state.sync.record_remote_write(text.text);
        true
    }

    pub fn set_audio(&self, enabled: bool) -> bool {
        let mut audio = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        if !audio.available {
            return false;
        }
        self.desired_audio.store(enabled, Ordering::Release);
        audio.requested = enabled;
        audio.error = None;
        // Desired state is authoritative, so coalescing notifications is safe.
        let _ = self.commands.try_send(Command::Audio);
        true
    }
    pub fn snapshot(&self) -> serde_json::Value {
        let mut value = self
            .metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .json();
        value["audio"] = self.audio.lock().unwrap_or_else(|e| e.into_inner()).json();
        value["connection"] = self.status.lock().unwrap_or_else(|e| e.into_inner()).json();
        value
    }
}
impl Drop for LiveSession {
    fn drop(&mut self) {
        let _ = self.cancel.send(true);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
struct Shared {
    recording: Option<Arc<Mutex<recording::Recording>>>,
    frames: Arc<mailbox::FrameMailbox>,
    yuv_frames: Option<Arc<mailbox::FrameMailbox<Yuv420Frame>>>,
    metrics: Arc<Mutex<metrics::ClientMetrics>>,
    audio: Arc<Mutex<audio::AudioStatus>>,
    status: Arc<Mutex<Status>>,
    clipboard: Arc<Mutex<ViewerClipboard>>,
    desired_audio: Arc<AtomicBool>,
    congested: Arc<AtomicBool>,
    resume_tokens: Mutex<Vec<String>>,
}
enum Decoded {
    Rgba(Frame),
    Yuv(Yuv420Frame),
}
impl Shared {
    fn publish(&self, frame: Decoded) -> bool {
        match frame {
            Decoded::Rgba(frame) => self.frames.publish(Ok(frame)),
            Decoded::Yuv(frame) => self
                .yuv_frames
                .as_ref()
                .expect("YUV output selected")
                .publish(Ok(frame)),
        }
    }
    fn failed(&self, reason: String) {
        if let Some(frames) = &self.yuv_frames {
            frames.publish(Err(reason.clone()));
        }
        self.frames.publish(Err(reason));
    }

    fn clear_audio_timing(&self) {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .media_timing
            .clear_audio();
    }
    fn restart_audio_timing(&self) {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .media_timing
            .restart_audio();
    }
}
fn audio_available(client: &Client) -> bool {
    cfg!(target_os = "linux") && client.audio_format.as_deref() == Some(AUDIO_FORMAT)
}
#[derive(Debug)]
enum End {
    Retry(String),
    Stop(String),
}
impl From<String> for End {
    fn from(error: String) -> Self {
        Self::Retry(error)
    }
}
async fn send(writer: &mut FramedWriter, message: ClientMessage) -> Result<(), End> {
    tokio::time::timeout(Duration::from_secs(5), writer.send(&message))
        .await
        .map_err(|_| End::Retry("socket write deadline".into()))?
        .map_err(|e| End::Retry(e.to_string()))
}
async fn connect(
    options: &Options,
    resume: Option<&str>,
    shared: &Shared,
) -> Result<(Client, StreamInfo), End> {
    let result = tokio::time::timeout(options.timeout, async {
        let mut client = Client::connect_with_auth(
            &options.address,
            &options.name,
            options.auth_token.as_deref().map(|token| token.expose()),
        )
        .await?;
        if let Some(token) = &client.resume_token {
            let mut tokens = shared
                .resume_tokens
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            tokens.truncate(1);
            tokens.push(token.clone());
        }
        let info = if client.resume_token.is_some() {
            match resume {
                Some(token) => client.resume_stream(token, options.display).await?,
                None => client.request_stream(options.display).await?,
            }
        } else {
            client.request_stream(options.display).await?
        };
        Ok::<_, ClientError>((client, info))
    })
    .await
    .map_err(|_| End::Retry("connect/handshake/stream deadline".into()))?;
    result.map_err(|e| match e {
        ClientError::Transport(_) | ClientError::Closed => End::Retry(e.to_string()),
        _ => End::Stop(e.to_string()),
    })
}
async fn supervise(
    mut client: Client,
    mut info: StreamInfo,
    options: Options,
    mut commands: mpsc::Receiver<Command>,
    shared: &Shared,
) {
    let mut delay = Duration::from_millis(500);
    loop {
        let generation = {
            let mut state = shared.status.lock().unwrap_or_else(|e| e.into_inner());
            state.phase = "connected";
            state.generation += 1;
            state.info = info.clone();
            state.reason = None;
            // Count attempts per outage; the viewer reports "attempt N" for the
            // outage in progress, not for the life of the session.
            state.reconnect_attempts = 0;
            state.generation
        };
        shared
            .metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .media_timing
            .reset(generation);
        let resume_token = client.resume_token.clone();
        let started = Instant::now();
        let end = connected(client, &mut commands, shared, generation).await;
        {
            let mut metrics = shared.metrics.lock().unwrap_or_else(|e| e.into_inner());
            metrics.media_timing.disconnect();
            metrics.video_playout.pending = false;
            metrics.video_playout.last_release_skew_us = None;
        }
        shared.frames.clear();
        if let Some(frames) = &shared.yuv_frames {
            frames.clear();
        }
        if started.elapsed() >= Duration::from_secs(30) {
            delay = Duration::from_millis(500);
        }
        let reason = match end {
            End::Stop(reason) => {
                shared
                    .status
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .phase = "stopped";
                shared.failed(reason);
                return;
            }
            End::Retry(reason) => reason,
        };
        {
            let mut state = shared.status.lock().unwrap_or_else(|e| e.into_inner());
            state.phase = "reconnecting";
            state.reason = Some(reason.clone());
        }
        eprintln!("connection lost: {reason}; reconnecting");
        loop {
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(5));
            shared
                .status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reconnect_attempts += 1;
            match connect(&options, resume_token.as_deref(), shared).await {
                Ok((next, next_info)) => {
                    *shared
                        .resume_tokens
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) =
                        next.resume_token.iter().cloned().collect();
                    client = next;
                    info = next_info;
                    break;
                }
                Err(End::Retry(reason)) => {
                    shared
                        .status
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .reason = Some(reason)
                }
                Err(End::Stop(reason)) => {
                    shared
                        .status
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .phase = "stopped";
                    shared.failed(reason);
                    return;
                }
            }
        }
    }
}
async fn connected(
    client: Client,
    commands: &mut mpsc::Receiver<Command>,
    shared: &Shared,
    generation: u64,
) -> End {
    match run_connected(client, commands, shared, generation).await {
        Ok(()) => End::Stop("remote stream ended".into()),
        Err(end) => end,
    }
}
async fn run_connected(
    client: Client,
    commands: &mut mpsc::Receiver<Command>,
    shared: &Shared,
    generation: u64,
) -> Result<(), End> {
    let mut image_receiver = clipboard_transfer::Receiver::default();
    let mut image_id = 0u64;
    let _reset = ClipboardReset(&shared.clipboard);
    {
        let mut state = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        state.generation = generation;
        state.supported = client.clipboard_supported();
        state
            .sync
            .negotiate(client.clipboard_supported().then_some(CAPABILITY));
    }
    let available = audio_available(&client);
    {
        let mut audio = shared.audio.lock().unwrap_or_else(|e| e.into_inner());
        audio.available = available;
        audio.requested = available && shared.desired_audio.load(Ordering::Acquire);
        audio.error = None;
    }
    let mut playback = audio::Playback::new(shared.audio.clone());
    let mut scheduler = playout::Scheduler::default();
    let playout_origin = Instant::now();
    shared
        .metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .video_playout = Default::default();
    let (mut reader, mut writer) = client.split();
    let mut decoder = OpenH264Decoder::new().map_err(|e| End::Stop(e.to_string()))?;
    let mut audio_tick = tokio::time::interval(Duration::from_millis(5));
    audio_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut heartbeat = tokio::time::interval(Duration::from_secs(2));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut pending_ping: Option<(u64, Instant)> = None;
    let mut sequence = 0;
    let mut last_frame = Instant::now();
    let mut applied_audio = available && shared.desired_audio.load(Ordering::Acquire);
    if applied_audio {
        send(
            &mut writer,
            ClientMessage::StartAudio {
                format: AUDIO_FORMAT.into(),
            },
        )
        .await?;
    }
    loop {
        if shared.congested.swap(false, Ordering::AcqRel) {
            return Err(End::Retry("input queue saturated".into()));
        }
        tokio::select! {
            _ = audio_tick.tick(), if playback.active() || scheduler.pending() => {
                if let Err(error) = playback.tick() { shared.clear_audio_timing(); playback.fail(error); send(&mut writer,ClientMessage::StopAudio).await?; applied_audio = false; }
            }
            _ = heartbeat.tick() => {
                if pending_ping.is_some_and(|(_,at)| at.elapsed() >= Duration::from_secs(6)) { return Err(End::Retry("heartbeat timeout".into())); }
                if last_frame.elapsed() >= Duration::from_secs(10) { return Err(End::Retry("video stalled".into())); }
                if pending_ping.is_none() { sequence += 1; send(&mut writer,ClientMessage::Ping {seq:sequence}).await?; pending_ping = Some((sequence,Instant::now())); }
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Input(epoch,event)) if epoch == generation => send(&mut writer,ClientMessage::Input {event}).await?,
                    Some(Command::ClipboardConsent(epoch, enabled, png)) if epoch == generation => {
                        image_receiver.reset();
                        send(&mut writer, ClientMessage::ClipboardConsent { enabled, png }).await?;
                    }
                    Some(Command::ClipboardPng(epoch, bytes)) if epoch == generation => {
                        let enabled = {
                            let state = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner());
                            state.image_enabled && state.sync.can_transfer()
                        };
                        if enabled {
                            image_id = image_id.wrapping_add(1);
                            if let Ok(messages) = clipboard_transfer::outgoing(image_id, &[(Format::Png, &bytes)]) {
                                for transfer in messages {
                                    send(&mut writer, ClientMessage::ClipboardImage { transfer }).await?;
                                }
                            }
                        }
                    }
                    Some(Command::ClipboardText(epoch, TextItem { text, html })) if epoch == generation => {
                        let enabled = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner()).sync.can_transfer();
                        if enabled {
                            send(&mut writer, ClientMessage::ClipboardUpdate { text, html }).await?;
                        }
                    }
                    Some(Command::Audio) => {
                        let wanted = available && shared.desired_audio.load(Ordering::Acquire);
                        applied_audio = wanted;
                        if !wanted { shared.clear_audio_timing(); }
                        if available { send(&mut writer, if wanted {ClientMessage::StartAudio {format:AUDIO_FORMAT.into()}} else {ClientMessage::StopAudio}).await?; }
                    }
                    Some(_) => {}, None => return Ok(()),
                }
            }
            incoming = reader.recv_message::<ServerMessage>() => {
                match incoming {
                    Ok(Some(ServerMessage::ClipboardConsent { enabled, png })) => {
                        let mut state = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner());
                        state.sync.set_peer(enabled);
                        state.image_enabled = png && state.sync.can_transfer();
                        state.image_baseline = None;
                        state.pending_png = None;
                        state.image_in_flight = None;
                        image_receiver.reset();
                        if !enabled { state.pending = None; state.in_flight = None; }
                    }
                    Ok(Some(ServerMessage::ClipboardImage { transfer })) => {
                        let mut state = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner());
                        if state.image_enabled && state.sync.can_transfer() {
                            if let Ok(Some(item)) = image_receiver.receive(transfer) {
                                state.pending = None;
                                state.pending_png = item.into_png();
                            }
                        }
                    }
                    Ok(Some(ServerMessage::ClipboardUpdate { text, html })) => {
                        let mut state = shared.clipboard.lock().unwrap_or_else(|e| e.into_inner());
                        if state.sync.can_transfer() { state.pending_png = None; state.pending = Some(TextItem { text, html }); }
                    }
                    Ok(Some(ServerMessage::Pong {seq})) => { if pending_ping.is_some_and(|(expected,_)| expected == seq) {pending_ping = None;} }
                    Ok(Some(ServerMessage::AudioStarted {format})) => { scheduler.reset_clock(); shared.restart_audio_timing(); if let Err(error) = playback.start(&format) {playback.fail(error); send(&mut writer,ClientMessage::StopAudio).await?; applied_audio = false;} }
                    Ok(Some(ServerMessage::AudioPacket {packet})) => {
                        let pts_us = packet.pts_us;
                        match playback.packet(packet) {
                            Ok(true) => shared.metrics.lock().unwrap_or_else(|e| e.into_inner()).media_timing.audio(pts_us),
                            Ok(false) => {},
                            Err(error) => {
                                shared.clear_audio_timing();
                                playback.fail(error);
                                send(&mut writer,ClientMessage::StopAudio).await?;
                                applied_audio = false;
                            }
                        }
                    }
                    Ok(Some(ServerMessage::AudioStopped)) => { shared.clear_audio_timing(); playback.stop(); },
                    Ok(Some(ServerMessage::AudioError {message})) => {shared.clear_audio_timing(); playback.fail(message); applied_audio = false;}
                    Ok(Some(ServerMessage::VideoFrame {pts_us,key_frame,data})) => {
                        let at = Instant::now();
                        let encoded=EncodedFrame {codec:CodecId::H264, data,key_frame,pts_us};
                        if let Some(recording) = shared.recording.as_ref().filter(|_| generation == 1) {
                            recording.lock().unwrap_or_else(|e| e.into_inner()).observe(&encoded, at);
                        }
                        let at = Instant::now();
                        let frame = if shared.yuv_frames.is_some() {decoder.decode_yuv(&encoded).map(Decoded::Yuv)} else {decoder.decode(&encoded).map(Decoded::Rgba)};
                        { let mut metrics = shared.metrics.lock().unwrap_or_else(|e| e.into_inner()); metrics.decode.observe(at.elapsed()); if frame.is_ok() {metrics.decoded += 1; metrics.successful_decode_cadence.observe();} else {metrics.decode_errors += 1;} }
                        let frame = frame.map_err(|e| End::Retry(e.to_string()))?;
                        if let Decoded::Rgba(frame)=&frame {frame.sanity_check().map_err(|e| End::Stop(e.to_string()))?;}
                        shared.metrics.lock().unwrap_or_else(|e| e.into_inner()).media_timing.video(pts_us);
                        last_frame = Instant::now();
                        if scheduler.offer(frame, pts_us, playout_origin.elapsed().as_micros().min(u64::MAX as u128) as u64) {
                            shared.metrics.lock().unwrap_or_else(|e| e.into_inner()).superseded += 1;
                        }
                    }
                    Ok(Some(ServerMessage::Bye | ServerMessage::StreamStopped)) => return Ok(()),
                    Ok(Some(ServerMessage::Error {message})) => return Err(End::Stop(message)),
                    Ok(None) => return Err(End::Retry("peer closed connection".into())),
                    Err(error) => return Err(End::Retry(error.to_string())),
                    _ => {},
                }
            }
        }
        // Recover a coalesced/full control-channel audio notification without
        // retrying a device error automatically on every tick.
        let wanted = available && shared.desired_audio.load(Ordering::Acquire);
        let requested = shared
            .audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .requested;
        if wanted != applied_audio && requested == wanted {
            applied_audio = wanted;
            if !wanted {
                shared.clear_audio_timing();
                playback.stop();
            }
            send(
                &mut writer,
                if wanted {
                    ClientMessage::StartAudio {
                        format: AUDIO_FORMAT.into(),
                    }
                } else {
                    ClientMessage::StopAudio
                },
            )
            .await?;
        }
        let source = playback.source_time();
        let now = playout_origin.elapsed().as_micros().min(u64::MAX as u128) as u64;
        let released = scheduler.poll(source, now);
        shared
            .metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .video_playout = scheduler.stats();
        if let Some(frame) = released {
            if shared.publish(frame) {
                shared
                    .metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .superseded += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
