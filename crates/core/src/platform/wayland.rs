//! Wayland desktop capture and input through the freedesktop portals.
//!
//! ScreenCast negotiates consent and a PipeWire remote through ashpd; the
//! PipeWire stream is kept on its own thread so capture remains synchronous
//! at the `Capture` trait boundary without blocking the portal's Tokio runtime.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
};
use ashpd::desktop::PersistMode;
use pipewire as pw;
use pw::{properties::properties, spa};
use tokio::runtime::Runtime;

use super::portal_token::PortalKind;

use crate::capture::{
    now_us, Capture, CaptureError, Frame, PixelFormat, SharedFrame, WaylandMonitor,
};
use crate::input::{InputError, InputInjector};
use foss_rdp_protocol::InputEvent;
use futures_util::StreamExt;

// The capture loop only sees the boolean outcome of the closure watch; print
// the actual terminal cause with the portal kind so operator logs can
// distinguish a real portal `Closed` signal (compositor or user revocation)
// from a watch stream that ended without one.
fn portal_closure_receipt(label: &str, reason: &str) {
    eprintln!(
        "PORTAL_SESSION_CLOSED {{\"schema_version\":1,\"label\":\"{label}\",\"reason\":\"{reason}\"}}"
    );
}

struct PortalWatch {
    closed: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}
impl PortalWatch {
    async fn new<T: ashpd::desktop::SessionPortal + Send + Sync + 'static>(
        runtime: &Runtime,
        session: Arc<ashpd::desktop::Session<T>>,
        label: &'static str,
    ) -> Result<Self, String> {
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&closed);
        let (ready, subscribed) = tokio::sync::oneshot::channel();
        let task = runtime.spawn(async move {
            match session.receive_closed().await {
                Ok(stream) => {
                    futures_util::pin_mut!(stream);
                    let _ = ready.send(Ok(()));
                    match stream.next().await {
                        Some(_) => portal_closure_receipt(label, "portal-closed-signal"),
                        None => portal_closure_receipt(label, "closure-watch-stream-ended"),
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                }
            }
            flag.store(true, std::sync::atomic::Ordering::Release);
        });
        let watch = Self { closed, task };
        subscribed
            .await
            .map_err(|_| "portal closure subscription ended".to_owned())??;
        Ok(watch)
    }
    fn closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::Acquire)
    }
}
impl Drop for PortalWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// ashpd/zbus may share a session-bus connection across portal proxies. Its
// background tasks must outlive individual capture/input sessions; dropping a
// per-session runtime can strand the shared connection on the next session.
fn portal_runtime() -> Result<&'static Runtime, String> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| Runtime::new().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

pub(super) async fn clipboard_portal_available() -> bool {
    let Ok(runtime) = portal_runtime() else {
        return false;
    };
    runtime
        .spawn(async {
            let result = tokio::time::timeout(Duration::from_secs(3), async {
                let bus = ashpd::zbus::Connection::session().await?;
                let proxy = ashpd::zbus::Proxy::new(
                    &bus,
                    "org.freedesktop.portal.Desktop",
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.portal.Clipboard",
                )
                .await?;
                proxy.get_property::<u32>("version").await
            })
            .await;
            matches!(result, Ok(Ok(version)) if version >= 1)
        })
        .await
        .unwrap_or(false)
}

// zbus proxy destruction may enqueue removal of a D-Bus match rule by
// spawning a Tokio task. Keep the runtime entered through actual field drop,
// not just through Session::close(), even on synchronous capture threads.
struct PortalResource<T> {
    runtime: &'static Runtime,
    resource: Option<T>,
}

impl<T> PortalResource<T> {
    fn new(runtime: &'static Runtime, resource: T) -> Self {
        Self {
            runtime,
            resource: Some(resource),
        }
    }
}

impl<T> std::ops::Deref for PortalResource<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.resource.as_ref().expect("portal resource is live")
    }
}

impl<T> Drop for PortalResource<T> {
    fn drop(&mut self) {
        let _entered = self.runtime.enter();
        drop(self.resource.take());
    }
}

/// What one ScreenCast attach produces, before the PipeWire worker starts.
type ScreenCastAttach = (
    u32,
    OwnedFd,
    (i32, i32),
    Option<WaylandMonitor>,
    Arc<ashpd::desktop::Session<Screencast>>,
    PortalWatch,
);

/// Attach (or re-attach) the ScreenCast portal.
///
/// `restore_token` is what turns a repeat connection into a silent re-attach:
/// with a persisted grant the portal answers without a dialog, and without one
/// every reconnect needs a human at the host.
async fn attach_screencast(
    runtime: &'static Runtime,
    restore_token: Option<&str>,
) -> Result<ScreenCastAttach, CaptureError> {
    let mut phase = "connecting to ScreenCast portal";
    tokio::time::timeout(Duration::from_secs(30), async {
        let portal = Screencast::new()
            .await
            .map_err(|error| failed(format!("{phase}: {error}")))?;
        phase = "creating ScreenCast session";
        let session = Arc::new(
            portal
                .create_session(Default::default())
                .await
                .map_err(|error| failed(format!("{phase}: {error}")))?,
        );
        let watch = PortalWatch::new(runtime, Arc::clone(&session), "screencast")
            .await
            .map_err(|error| failed(format!("{phase}: {error}")))?;
        phase = "selecting screen sources";
        portal
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::Embedded)
                    .set_sources(ashpd::enumflags2::BitFlags::from_flag(SourceType::Monitor))
                    .set_multiple(false)
                    // Persist until the user revokes it: a fleet server cannot
                    // staff a dialog on every reconnect (ARCHITECTURE.md §3.1).
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(restore_token),
            )
            .await
            .map_err(|error| failed(format!("{phase}: {error}")))?;
        phase = "waiting for screen-sharing approval";
        let response = portal
            .start(&session, None, Default::default())
            .await
            .map_err(|error| failed(format!("{phase}: {error}")))?
            .response()
            .map_err(|error| failed(format!("{phase}: {error}")))?;
        remember_restore_token(
            PortalKind::ScreenCast,
            restore_token,
            response.restore_token(),
        );
        let stream = response.streams().first().ok_or(CaptureError::Failed(
            "portal returned no screen streams".into(),
        ))?;
        let node_id = stream.pipe_wire_node_id();
        let size = stream.size().unwrap_or((0, 0));
        let monitor =
            if response.streams().len() == 1 && stream.source_type() == Some(SourceType::Monitor) {
                Some(WaylandMonitor {
                    position: stream.position(),
                    size: stream.size(),
                    mapping_id: stream.mapping_id().map(str::to_owned),
                })
            } else {
                None
            };
        phase = "opening PipeWire remote";
        let fd = portal
            .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
            .await
            .map_err(|error| failed(format!("{phase}: {error}")))?;
        Ok::<_, CaptureError>((node_id, fd, size, monitor, session, watch))
    })
    .await
    .map_err(|_| CaptureError::Failed(format!("portal timed out while {phase}")))?
}

/// Save the token the portal just issued, so the next connection is silent.
/// An unchanged token is not rewritten, so a healthy reconnect touches no file.
fn remember_restore_token(kind: PortalKind, presented: Option<&str>, issued: Option<&str>) {
    let Some(issued) = issued else { return };
    if presented == Some(issued) {
        return;
    }
    match super::portal_token::store(kind, issued) {
        Ok(()) => tracing::info!("portal issued a restore token; saved it for {kind:?}"),
        Err(error) => tracing::warn!("could not save the portal restore token: {error}"),
    }
}

/// Open a portal ScreenCast session, including the OS consent flow.
pub(crate) fn open_capture() -> Result<Box<dyn Capture>, CaptureError> {
    let runtime = portal_runtime().map_err(failed)?;
    let stored = super::portal_token::load(PortalKind::ScreenCast);
    let (node_id, fd, _portal_size, monitor, session, watch) = runtime.block_on(async {
        match attach_screencast(runtime, stored.as_deref()).await {
            Ok(attached) => Ok(attached),
            Err(error) => match stored.as_deref() {
                // A token the portal no longer honours — revoked by the user, or
                // issued for a permission that has since expired — must not wedge
                // every later connection: forget it and let consent run once.
                Some(_) => {
                    tracing::warn!(
                        "screen-cast restore token was rejected ({error}); clearing it and prompting again"
                    );
                    super::portal_token::clear(PortalKind::ScreenCast);
                    attach_screencast(runtime, None).await
                }
                None => Err(error),
            },
        }
    })?;

    let session = PortalResource::new(runtime, session);
    let shared = Arc::new((Mutex::new(PublicationSlot::default()), Condvar::new()));
    let worker_shared = Arc::clone(&shared);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("foss-rdp-pipewire".into())
        .spawn(move || {
            if let Err(error) =
                run_pipewire(node_id, fd, worker_shared, worker_stop, ready_tx.clone())
            {
                let _ = ready_tx.send(Err(error));
            }
        })
        .map_err(failed)?;
    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = worker.join();
            let _ = runtime.block_on(session.close());
            return Err(CaptureError::Failed(error));
        }
        Err(error) => {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = worker.join();
            let _ = runtime.block_on(session.close());
            return Err(CaptureError::Failed(format!(
                "PipeWire stream did not become ready: {error}"
            )));
        }
    }
    let mut capture = WaylandCapture {
        shared,
        worker: Some(worker),
        stop,
        runtime,
        session,
        monitor,
        watch,
        // Portal source size can be logical desktop coordinates (e.g. 1920x1200
        // for a 3840x2400 buffer). Never advertise it as encoded pixel geometry.
        width: 0,
        height: 0,
    };
    let (width, height) = initial_pixel_dimensions(&mut capture)?;
    capture.width = width;
    capture.height = height;
    Ok(Box::new(capture))
}

/// Resolve the initial pixel contract before StreamStarted is constructed.
/// The backend keeps this frame in its shared slot, so the streaming loop can
/// still encode a first keyframe without waiting for further desktop damage.
/// Errors drop the owning capture, stopping the worker and closing the portal.
fn initial_pixel_dimensions(capture: &mut dyn Capture) -> Result<(u32, u32), CaptureError> {
    let frame = capture
        .capture_shared_if_changed(true)?
        .ok_or_else(|| failed("forced initial capture returned no frame"))?;
    frame.pixels.sanity_check()?;
    Ok((frame.pixels.width, frame.pixels.height))
}

fn run_pipewire(
    node_id: u32,
    fd: OwnedFd,
    shared: SharedCapture,
    stop: Arc<std::sync::atomic::AtomicBool>,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;

    pw::init();
    let mainloop = pw::main_loop::MainLoopBox::new(None).map_err(|e| e.to_string())?;
    let context =
        pw::context::ContextBox::new(mainloop.loop_(), None).map_err(|e| e.to_string())?;
    let core = context.connect_fd(fd, None).map_err(|e| e.to_string())?;

    let listener_shared = Arc::clone(&shared);
    let user_data = PipeWireData {
        format: Default::default(),
        shared: listener_shared,
        recycled: Vec::new(),
        prefer_mapped_memfd: std::env::var_os("FOSS_RDP_PIPEWIRE_MEMFD").as_deref()
            != Some(std::ffi::OsStr::new("pread")),
    };
    let stream = pw::stream::StreamBox::new(
        &core,
        "foss-rdp-screen-capture",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .map_err(|e| e.to_string())?;
    let _listener = stream
        .add_local_listener_with_user_data(user_data)
        .state_changed(|_, _, old, new| {
            eprintln!("PipeWire stream state: {old:?} -> {new:?}");
        })
        .param_changed(|_, data, id, param| {
            eprintln!("PipeWire stream parameter changed: id={id}");
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else {
                eprintln!("PipeWire stream format parameter was empty");
                return;
            };
            if let Ok((
                spa::param::format::MediaType::Video,
                spa::param::format::MediaSubtype::Raw,
            )) = spa::param::format_utils::parse_format(param)
            {
                if data.format.parse(param).is_ok() {
                    let size = data.format.size();
                    let fps = data.format.framerate();
                    eprintln!(
                        "PipeWire negotiated frame: {}x{} framerate={}/{} (zero means unspecified)",
                        size.width, size.height, fps.num, fps.denom
                    );
                }
            } else {
                eprintln!("PipeWire stream negotiated an unsupported format");
            }
        })
        .process(|stream, data| {
            let entered = Instant::now();
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let arrived = Instant::now();
            let diagnostic = data.shared.0.lock().is_ok_and(|mut slot| {
                slot.dequeued.record(arrived);
                slot.frame.is_none()
            });
            let Some(plane) = buffer.datas_mut().first_mut() else {
                return;
            };
            let chunk_offset = plane.chunk().offset() as usize;
            let chunk_size = plane.chunk().size() as usize;
            let stride = plane.chunk().stride().unsigned_abs() as usize;
            let raw = plane.as_raw();
            let max_size = raw.maxsize as usize;
            let Some(chunk_end) = chunk_offset.checked_add(chunk_size) else {
                return;
            };
            if chunk_end > max_size {
                return;
            }
            let map_offset = raw.mapoffset as i64;
            let fd = raw.fd;
            let size = data.format.size();
            let width = size.width;
            let height = size.height;
            if width == 0 || height == 0 {
                return;
            }
            let pixel_format = data.format.format();
            let format = match pixel_format {
                spa::param::video::VideoFormat::BGRA => PixelFormat::Bgra8,
                spa::param::video::VideoFormat::BGRx => PixelFormat::Bgrx8,
                spa::param::video::VideoFormat::RGBA => PixelFormat::Rgba8,
                spa::param::video::VideoFormat::RGBx => PixelFormat::Rgbx8,
                _ => return,
            };
            let swap = matches!(format, PixelFormat::Rgba8 | PixelFormat::Rgbx8);
            let opaque = format.has_unused_alpha();
            let memfd = plane.type_() == spa::buffer::DataType::MemFd;
            let mapped_start = Instant::now();
            let mapping = if !memfd {
                Err("not_memfd")
            } else if !data.prefer_mapped_memfd {
                Err("forced_pread")
            } else {
                (|| {
                    let fd = libc::c_int::try_from(fd).map_err(|_| "invalid_fd")?;
                    let offset = map_offset
                        .checked_add(i64::try_from(chunk_offset).map_err(|_| "invalid_range")?)
                        .ok_or("invalid_range")?;
                    MemFdMapping::new(fd, offset, chunk_size)
                })()
            };
            let fallback_reason = mapping.as_ref().err().copied();
            let native_mapped = mapping.as_ref().is_ok_and(|mapping| {
                native_capture_layout(
                    mapping.bytes().len(),
                    width as usize,
                    height as usize,
                    stride,
                )
            });
            let (pixels, row_bytes, frame_format, read_time, normalize_time, mapped_time) =
                if let Ok(mapping) = mapping {
                    let mut pixels = std::mem::take(&mut data.recycled);
                    let bytes = mapping.bytes();
                    let (row_bytes, frame_format) = if native_mapped {
                        pixels.clear();
                        pixels.extend_from_slice(&bytes[..stride * height as usize]);
                        (stride, format)
                    } else {
                        let Some(row_bytes) = copy_capture_pixels(
                            bytes,
                            &mut pixels,
                            width as usize,
                            height as usize,
                            stride,
                            swap,
                            opaque,
                        ) else {
                            return;
                        };
                        (row_bytes, PixelFormat::Bgra8)
                    };
                    // Include mapping setup and teardown in the mapped stage.
                    drop(mapping);
                    (
                        pixels,
                        row_bytes,
                        frame_format,
                        None,
                        None,
                        Some(mapped_start.elapsed()),
                    )
                } else {
                    let read_started = Instant::now();
                    let mut pixels = match plane.type_() {
                        spa::buffer::DataType::MemPtr => {
                            let Some(bytes) = plane.data() else {
                                return;
                            };
                            let Some(bytes) = bytes.get(chunk_offset..chunk_end) else {
                                return;
                            };
                            let mut pixels = std::mem::take(&mut data.recycled);
                            pixels.clear();
                            pixels.extend_from_slice(bytes);
                            pixels
                        }
                        spa::buffer::DataType::MemFd => {
                            if diagnostic {
                                eprintln!(
                            "PipeWire memfd read: fd={fd} offset={map_offset} len={chunk_size}"
                        );
                            }
                            let Ok(fd) = libc::c_int::try_from(fd) else {
                                return;
                            };
                            let Some(file_offset) = i64::try_from(chunk_offset)
                                .ok()
                                .and_then(|offset| map_offset.checked_add(offset))
                            else {
                                return;
                            };
                            if let Err(error) =
                                pread_capture_bytes(fd, file_offset, chunk_size, &mut data.recycled)
                            {
                                if diagnostic {
                                    eprintln!("PipeWire memfd pread failed: {error}");
                                }
                                return;
                            }
                            let bytes = std::mem::take(&mut data.recycled);
                            if diagnostic {
                                eprintln!("PipeWire memfd frame copied: {} bytes", bytes.len());
                            }
                            bytes
                        }
                        _ => return,
                    };
                    let read_time = read_started.elapsed();
                    // Keep native layout for streaming consumers when the full
                    // declared stride is present. Partial trailing padding is
                    // valid for the legacy compact path, but not Frame's contract.
                    if memfd
                        && native_capture_layout(
                            pixels.len(),
                            width as usize,
                            height as usize,
                            stride,
                        )
                    {
                        pixels.truncate(stride * height as usize);
                        (pixels, stride, format, Some(read_time), None, None)
                    } else {
                        let normalize_started = Instant::now();
                        let Some(row_bytes) = normalize_capture_pixels(
                            &mut pixels,
                            width as usize,
                            height as usize,
                            stride,
                            swap,
                            opaque,
                        ) else {
                            return;
                        };
                        (
                            pixels,
                            row_bytes,
                            PixelFormat::Bgra8,
                            Some(read_time),
                            Some(normalize_started.elapsed()),
                            None,
                        )
                    }
                };
            let normalized = Instant::now();
            let frame = Frame {
                width,
                height,
                format: frame_format,
                stride: row_bytes,
                data: pixels,
                timestamp_us: now_us(),
            };
            let (lock, ready) = &*data.shared;
            if let Ok(mut slot) = lock.lock() {
                let previous = slot.frame.replace(Arc::new(frame));
                let published = Instant::now();
                slot.published.record(published);
                if let Some(time) = mapped_time {
                    slot.mapped_copy_time.record(time);
                    slot.memfd_mapped_frames += 1;
                    slot.native_mapped_frames += u64::from(native_mapped);
                }
                if let Some(read) = read_time {
                    slot.read_time.record(read);
                    slot.memfd_pread_frames += u64::from(memfd);
                }
                if let Some(normalize) = normalize_time {
                    slot.normalize_time.record(normalize);
                } else if memfd && mapped_time.is_none() {
                    slot.native_pread_frames += 1;
                }
                slot.to_slot_time.record(published - normalized);
                slot.process_to_publish_time.record(published - entered);
                let first_memfd_path =
                    if memfd && mapped_time.is_some() && slot.memfd_mapped_frames == 1 {
                        Some("PipeWire MemFd capture path=mapped")
                    } else if memfd && mapped_time.is_none() && slot.memfd_pread_frames == 1 {
                        Some("PipeWire MemFd capture path=pread")
                    } else {
                        None
                    };
                ready.notify_all();
                drop(slot);
                if let Some(message) = first_memfd_path {
                    if let Some(reason) = fallback_reason {
                        eprintln!("{message} reason={reason}");
                    } else {
                        eprintln!("{message}");
                    }
                }
                if let Some(previous) = previous.and_then(|frame| Arc::try_unwrap(frame).ok()) {
                    // Reuse only a uniquely owned allocation. A consumer or
                    // the comparison history may still hold the preceding frame.
                    data.recycled = previous.data;
                }
            }
        })
        .register()
        .map_err(|e| e.to_string())?;

    let format_bytes = video_format_pod();
    let mut params =
        [spa::pod::Pod::from_bytes(&format_bytes).ok_or("invalid PipeWire format pod")?];
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|e| e.to_string())?;
    let _ = ready.send(Ok(()));
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(2)));
    }
    Ok(())
}

fn video_format_pod() -> Vec<u8> {
    let object = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::RGBA
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1280,
                height: 720
            },
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 4096,
                height: 4096
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction {
                num: 1000,
                denom: 1
            }
        )
    );
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map(|value| value.0.into_inner())
    .unwrap_or_default()
}

fn native_capture_layout(len: usize, width: usize, height: usize, stride: usize) -> bool {
    width > 0
        && height > 0
        && width.checked_mul(4).is_some_and(|row| stride >= row)
        && stride
            .checked_mul(height)
            .is_some_and(|needed| len >= needed)
}

fn normalize_capture_pixels(
    pixels: &mut Vec<u8>,
    width: usize,
    height: usize,
    stride: usize,
    swap: bool,
    opaque: bool,
) -> Option<usize> {
    let row_bytes = width.checked_mul(4)?;
    let source_len = height
        .checked_sub(1)?
        .checked_mul(stride)?
        .checked_add(row_bytes)?;
    let output_len = row_bytes.checked_mul(height)?;
    if width == 0 || stride < row_bytes || pixels.len() < source_len {
        return None;
    }
    // Keep the allocation already filled by PipeWire's copy/pread. Padded
    // rows can compact forward without allocating a second frame.
    if stride != row_bytes {
        for y in 1..height {
            let source = y * stride;
            pixels.copy_within(source..source + row_bytes, y * row_bytes);
        }
    }
    pixels.truncate(output_len);
    match (swap, opaque) {
        (true, true) => {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
        }
        (true, false) => {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        (false, true) => {
            for px in pixels.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        (false, false) => {}
    }
    Some(row_bytes)
}

/// Fill owned storage without initializing it before the kernel overwrites it.
/// A short or failed read never exposes partially initialized pixels.
fn pread_capture_bytes(
    fd: libc::c_int,
    offset: i64,
    len: usize,
    bytes: &mut Vec<u8>,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    bytes.clear();
    let invalid_range = || Error::new(ErrorKind::InvalidInput, "invalid capture read range");
    let end = i64::try_from(len)
        .ok()
        .and_then(|len| offset.checked_add(len));
    if offset < 0
        || end
            .and_then(|end| libc::off_t::try_from(end).ok())
            .is_none()
    {
        return Err(invalid_range());
    }
    bytes.try_reserve(len).map_err(Error::other)?;
    let mut read = 0;
    while read < len {
        let at = libc::off_t::try_from(offset + read as i64).map_err(|_| invalid_range())?;
        // SAFETY: capacity covers len bytes; pread writes at most len-read
        // bytes to the remaining spare capacity. No reference to uninitialized
        // bytes is created, and ownership remains local to this callback.
        let result =
            unsafe { libc::pread(fd, bytes.as_mut_ptr().add(read).cast(), len - read, at) };
        if result < 0 {
            let error = Error::last_os_error();
            if error.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if result == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        read += result as usize;
    }
    // SAFETY: successful reads initialized the entire prefix of length len.
    unsafe { bytes.set_len(len) };
    Ok(())
}

struct MemFdMapping {
    base: std::ptr::NonNull<u8>,
    mapped_len: usize,
    prefix: usize,
    len: usize,
}

impl MemFdMapping {
    fn new(fd: libc::c_int, offset: i64, len: usize) -> Result<Self, &'static str> {
        if len == 0 || offset < 0 {
            return Err("invalid_range");
        }
        // Check the shrink seal before inspecting size so the producer cannot
        // invalidate a validated range. Unsealed FDs use pread.
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        if seals < 0 {
            return Err("get_seals_failed");
        }
        if seals & libc::F_SEAL_SHRINK == 0 {
            return Err("missing_shrink_seal");
        }
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat initializes the output on success.
        if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
            return Err("fstat_failed");
        }
        let stat = unsafe { stat.assume_init() };
        let end = libc::off_t::try_from(
            offset
                .checked_add(i64::try_from(len).map_err(|_| "invalid_range")?)
                .ok_or("invalid_range")?,
        )
        .map_err(|_| "invalid_range")?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFREG || end > stat.st_size {
            return Err("invalid_range");
        }
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
            .map_err(|_| "invalid_range")?;
        if page == 0 || !page.is_power_of_two() {
            return Err("invalid_page_size");
        }
        let page = i64::try_from(page).map_err(|_| "invalid_range")?;
        let prefix = usize::try_from(offset % page).map_err(|_| "invalid_range")?;
        let mapped_len = prefix.checked_add(len).ok_or("invalid_range")?;
        if mapped_len > isize::MAX as usize {
            return Err("invalid_range");
        }
        let aligned = libc::off_t::try_from(offset - prefix as i64).map_err(|_| "invalid_range")?;
        // SAFETY: mapping a checked, sealed FD range as read-only. The mapping
        // is local to the callback and no view outlives this owner.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                mapped_len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd,
                aligned,
            )
        };
        if base == libc::MAP_FAILED {
            return Err("mmap_failed");
        }
        let Some(base) = std::ptr::NonNull::new(base.cast()) else {
            unsafe { libc::munmap(base, mapped_len) };
            return Err("null_mapping");
        };
        Ok(Self {
            base,
            mapped_len,
            prefix,
            len,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the range is inside our live mapping. The caller holds the
        // dequeued buffer while reading, so the producer cannot reuse it yet.
        unsafe { std::slice::from_raw_parts(self.base.as_ptr().add(self.prefix), self.len) }
    }
}

impl Drop for MemFdMapping {
    fn drop(&mut self) {
        // SAFETY: this is the original address and length from mmap.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.mapped_len) };
    }
}

// Copy only visible bytes. Convert channels/alpha as part of the copy, so a
// mapped producer buffer stays read-only and the result owns its storage.
fn copy_capture_pixels(
    source: &[u8],
    pixels: &mut Vec<u8>,
    width: usize,
    height: usize,
    stride: usize,
    swap: bool,
    opaque: bool,
) -> Option<usize> {
    let row_bytes = width.checked_mul(4)?;
    let source_len = height
        .checked_sub(1)?
        .checked_mul(stride)?
        .checked_add(row_bytes)?;
    if width == 0 || stride < row_bytes || source.len() < source_len {
        return None;
    }
    let len = row_bytes.checked_mul(height)?;
    pixels.resize(len, 0);
    if !swap && !opaque && stride == row_bytes {
        pixels.copy_from_slice(&source[..len]);
    } else {
        for (src, dst) in source[..source_len]
            .chunks(stride)
            .zip(pixels.chunks_exact_mut(row_bytes))
        {
            let src = &src[..row_bytes];
            if !swap && !opaque {
                dst.copy_from_slice(src);
                continue;
            }
            let pairs = src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0);
            match (swap, opaque) {
                (false, true) => {
                    for (p, q) in pairs {
                        *q = [p[0], p[1], p[2], 255];
                    }
                }
                (true, false) => {
                    for (p, q) in pairs {
                        *q = [p[2], p[1], p[0], p[3]];
                    }
                }
                (true, true) => {
                    for (p, q) in pairs {
                        *q = [p[2], p[1], p[0], 255];
                    }
                }
                (false, false) => unreachable!(),
            }
        }
    }
    Some(row_bytes)
}

type SharedCapture = Arc<(Mutex<PublicationSlot>, Condvar)>;

// Non-cumulative interval buckets, with a separate overflow bucket.
const TIMING_BOUNDS_US: [u128; 8] = [1_000, 4_000, 8_000, 16_667, 25_000, 35_000, 50_000, 100_000];

#[derive(Default)]
struct TimingBuckets([u64; TIMING_BOUNDS_US.len() + 1]);

impl TimingBuckets {
    fn record(&mut self, duration: Duration) {
        let index = TIMING_BOUNDS_US.partition_point(|&upper| duration.as_nanos() > upper * 1_000);
        self.0[index] += 1;
    }
}

#[derive(Default)]
struct Cadence {
    count: u64,
    first: Option<Instant>,
    last: Option<Instant>,
    max_interval: Duration,
    intervals: TimingBuckets,
}

impl Cadence {
    fn record(&mut self, now: Instant) {
        self.count += 1;
        self.first.get_or_insert(now);
        if let Some(last) = self.last.replace(now) {
            let interval = now.duration_since(last);
            self.max_interval = self.max_interval.max(interval);
            self.intervals.record(interval);
        }
    }

    fn span_us(&self) -> u128 {
        self.first
            .zip(self.last)
            .map_or(0, |(first, last)| last.duration_since(first).as_micros())
    }
}

#[derive(Default)]
struct PublicationSlot {
    frame: Option<Arc<Frame>>,
    dequeued: Cadence,
    published: Cadence,
    observed: Cadence,
    last_observed_sequence: u64,
    unobserved_before_latest: u64,
    repeated_observations: u64,
    read_time: TimingBuckets,
    mapped_copy_time: TimingBuckets,
    memfd_mapped_frames: u64,
    memfd_pread_frames: u64,
    native_pread_frames: u64,
    native_mapped_frames: u64,
    normalize_time: TimingBuckets,
    to_slot_time: TimingBuckets,
    process_to_publish_time: TimingBuckets,
}

impl PublicationSlot {
    fn observe_latest(&mut self, now: Instant) {
        let sequence = self.published.count;
        if sequence == self.last_observed_sequence {
            self.repeated_observations += 1;
        } else {
            self.unobserved_before_latest += sequence - self.last_observed_sequence - 1;
            self.last_observed_sequence = sequence;
            self.observed.record(now);
        }
    }
}

struct PipeWireData {
    recycled: Vec<u8>,
    prefer_mapped_memfd: bool,
    format: spa::param::video::VideoInfoRaw,
    shared: SharedCapture,
}

struct WaylandCapture {
    shared: SharedCapture,
    worker: Option<JoinHandle<()>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    runtime: &'static Runtime,
    watch: PortalWatch,
    session: PortalResource<Arc<ashpd::desktop::Session<Screencast>>>,
    monitor: Option<WaylandMonitor>,
    width: u32,
    height: u32,
}

impl Capture for WaylandCapture {
    fn backend_name(&self) -> &'static str {
        "wayland-portal-pipewire"
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn wayland_monitor(&self) -> Option<WaylandMonitor> {
        self.monitor.clone()
    }

    fn capture(&mut self) -> Result<Frame, CaptureError> {
        let shared = self
            .capture_shared_if_changed(true)?
            .ok_or_else(|| failed("forced capture returned no frame"))?;
        let mut frame = (*shared.pixels).clone();
        // The owning capture API still returns tightly packed BGRA, including
        // opaque alpha for X layouts. Streaming uses the shared native layout.
        frame.stride = normalize_capture_pixels(
            &mut frame.data,
            frame.width as usize,
            frame.height as usize,
            frame.stride,
            matches!(frame.format, PixelFormat::Rgba8 | PixelFormat::Rgbx8),
            frame.format.has_unused_alpha(),
        )
        .ok_or_else(|| failed("invalid captured pixels"))?;
        frame.format = PixelFormat::Bgra8;
        frame.timestamp_us = shared.timestamp_us;
        Ok(frame)
    }

    fn capture_shared_if_changed(
        &mut self,
        _force: bool,
    ) -> Result<Option<SharedFrame>, CaptureError> {
        if self.watch.closed() {
            return Err(failed("screen-sharing permission revoked"));
        }
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return Err(CaptureError::Failed("PipeWire worker stopped".into()));
        }
        let (lock, ready) = &*self.shared;
        let mut frame = lock
            .lock()
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        while frame.frame.is_none() {
            let (next, timeout) = ready
                .wait_timeout(frame, Duration::from_secs(15))
                .map_err(|e| CaptureError::Failed(e.to_string()))?;
            frame = next;
            if timeout.timed_out() && frame.frame.is_none() {
                return Err(CaptureError::Failed(
                    "timed out waiting for the first PipeWire frame".into(),
                ));
            }
        }
        let next = Arc::clone(
            frame
                .frame
                .as_ref()
                .ok_or_else(|| failed("PipeWire frame disappeared"))?,
        );
        frame.observe_latest(Instant::now());
        drop(frame);
        if self.watch.closed() {
            return Err(failed("screen-sharing permission revoked"));
        }
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return Err(failed("PipeWire worker stopped"));
        }
        self.width = next.width;
        self.height = next.height;
        next.sanity_check()?;
        // Static desktop refreshes reuse pixels but still get an observation
        // timestamp, just as they did before sharing the allocation.
        Ok(Some(SharedFrame {
            pixels: next,
            timestamp_us: now_us(),
        }))
    }
}

impl Drop for WaylandCapture {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Ok(slot) = self.shared.0.lock() {
            eprintln!(
                concat!(
                    "PIPEWIRE_CAPTURE_JSON {{\"schema_version\":1,",
                    "\"buffers_dequeued\":{},\"dequeue_span_us\":{},\"dequeue_max_interval_us\":{},",
                    "\"frames_published\":{},\"publication_span_us\":{},\"publication_max_interval_us\":{},",
                    "\"distinct_publications_observed\":{},\"observation_span_us\":{},\"observation_max_interval_us\":{},",
                    "\"repeated_observations\":{},\"unobserved_before_latest\":{},\"unobserved_tail\":{}}}"
                ),
                slot.dequeued.count,
                slot.dequeued.span_us(),
                slot.dequeued.max_interval.as_micros(),
                slot.published.count,
                slot.published.span_us(),
                slot.published.max_interval.as_micros(),
                slot.observed.count,
                slot.observed.span_us(),
                slot.observed.max_interval.as_micros(),
                slot.repeated_observations,
                slot.unobserved_before_latest,
                slot.published.count - slot.last_observed_sequence,
            );
            eprintln!(
                concat!(
                    "PIPEWIRE_CALLBACK_JSON {{\"schema_version\":2,\"upper_bounds_us\":{:?},",
                    "\"dequeue_intervals\":{:?},\"read\":{:?},\"normalize\":{:?},",
                    "\"normalize_end_to_slot\":{:?},\"process_entry_to_slot\":{:?},",
                    "\"mapped_copy\":{:?},\"memfd_mapped_frames\":{},\"memfd_pread_frames\":{},\"native_pread_frames\":{},\"native_mapped_frames\":{}}}"
                ),
                TIMING_BOUNDS_US,
                slot.dequeued.intervals.0,
                slot.read_time.0,
                slot.normalize_time.0,
                slot.to_slot_time.0,
                slot.process_to_publish_time.0,
                slot.mapped_copy_time.0,
                slot.memfd_mapped_frames,
                slot.memfd_pread_frames,
                slot.native_pread_frames,
                slot.native_mapped_frames,
            );
        }
        let _ = self.runtime.block_on(self.session.close());
    }
}

/// Initialize the RemoteDesktop portal and hold its authorized session.
///
/// `frame_size` is the captured desktop's pixel geometry. The portal reports
/// and range-checks monitor sizes in logical coordinates, which on a scaled
/// desktop are smaller than the space pointer positions live in.
pub(crate) fn open_input(
    frame_size: Option<(u32, u32)>,
) -> Result<Box<dyn InputInjector>, InputError> {
    open_input_session(frame_size, false, false, None)
        .map(|input| Box::new(input) as Box<dyn InputInjector>)
}

pub(super) fn open_input_with_clipboard(
    frame_size: Option<(u32, u32)>,
    clipboard: bool,
) -> Result<Box<dyn InputInjector>, InputError> {
    open_input_session(frame_size, clipboard, false, None)
        .map(|input| Box::new(input) as Box<dyn InputInjector>)
}

/// What one RemoteDesktop attach produces, before it is wrapped for use.
type RemoteDesktopAttach = (
    ashpd::desktop::remote_desktop::RemoteDesktop,
    Arc<ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>>,
    u32,
    (f64, f64),
    (f64, f64),
    PortalWatch,
    Option<super::clipboard_portal::PortalClipboard>,
);

/// Attach (or re-attach) the RemoteDesktop portal for input and clipboard.
///
/// `restore_token` is what turns a repeat connection into a silent re-attach;
/// without it every reconnect needs a human to approve the dialog.
async fn attach_remote_desktop(
    runtime: &'static Runtime,
    restore_token: Option<&str>,
    frame_size: Option<(u32, u32)>,
    request_clipboard: bool,
    require_clipboard: bool,
    parent: Option<&ashpd::WindowIdentifier>,
) -> Result<RemoteDesktopAttach, InputError> {
    use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    // Only a definite absence of this interface is eligible for a
    // future alternative backend. Denials and all later portal failures
    // must remain errors, not authorization to bypass the portal.
    let portal = RemoteDesktop::new()
        .await
        .map_err(remote_desktop_init_failed)?;
    let screencast = Screencast::new().await.map_err(input_failed)?;
    let session = Arc::new(
        portal
            .create_session(Default::default())
            .await
            .map_err(input_failed)?,
    );
    let watch = PortalWatch::new(runtime, Arc::clone(&session), "remote-desktop")
        .await
        .map_err(input_failed)?;
    portal
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(DeviceType::Keyboard | DeviceType::Pointer)
                // Persist until the user revokes it: a fleet server cannot
                // staff a consent dialog on every reconnect.
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(restore_token),
        )
        .await
        .map_err(input_failed)?;
    // The RemoteDesktop grant above covers this whole session, so the
    // stream selection adds no second permission to persist — and no
    // second token, since the portal issues one per session.
    screencast
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::Embedded)
                .set_sources(ashpd::enumflags2::BitFlags::from_flag(SourceType::Monitor))
                .set_multiple(false)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .map_err(input_failed)?;
    let clipboard = if request_clipboard {
        let request = async {
            let clipboard = ashpd::desktop::clipboard::Clipboard::new().await?;
            clipboard.request(&session, Default::default()).await?;
            Ok::<_, ashpd::Error>(clipboard)
        };
        match request.await {
            Ok(clipboard) => Some(clipboard),
            Err(error) if require_clipboard => return Err(input_failed(error)),
            Err(_) => None,
        }
    } else {
        None
    };
    let response = portal
        .start(&session, parent, Default::default())
        .await
        .map_err(input_failed)?
        .response()
        .map_err(input_failed)?;
    remember_restore_token(
        PortalKind::RemoteDesktop,
        restore_token,
        response.restore_token(),
    );
    if require_clipboard && !response.is_clipboard_enabled() {
        return Err(InputError::Failed(
            "RemoteDesktop portal did not grant clipboard access".into(),
        ));
    }
    let stream = response.streams().first().ok_or(InputError::Failed(
        "portal returned no screen streams".into(),
    ))?;
    let (portal_width, portal_height) = stream.size().unwrap_or((1, 1));
    let portal_size = (portal_width.max(1) as f64, portal_height.max(1) as f64);
    let frame = pointer_space(portal_size, frame_size);
    tracing::info!(
        portal_width = portal_size.0,
        portal_height = portal_size.1,
        frame_width = frame.0,
        frame_height = frame.1,
        "remote desktop input: portal box vs pointer space"
    );
    let clipboard = if response.is_clipboard_enabled() && !require_clipboard {
        if let Some(clipboard) = clipboard {
            super::clipboard_portal::PortalClipboard::start(
                runtime,
                clipboard,
                Arc::clone(&session),
            )
            .await
            .ok()
        } else {
            None
        }
    } else {
        None
    };
    Ok::<_, InputError>((
        portal,
        session,
        stream.pipe_wire_node_id(),
        portal_size,
        frame,
        watch,
        clipboard,
    ))
}

fn open_input_session(
    frame_size: Option<(u32, u32)>,
    request_clipboard: bool,
    require_clipboard: bool,
    parent: Option<&ashpd::WindowIdentifier>,
) -> Result<PortalInput, InputError> {
    let runtime = portal_runtime().map_err(input_failed)?;
    let stored = super::portal_token::load(PortalKind::RemoteDesktop);
    let result = runtime.block_on(async {
        let attempt = attach_remote_desktop(
            runtime,
            stored.as_deref(),
            frame_size,
            request_clipboard,
            require_clipboard,
            parent,
        )
        .await;
        match attempt {
            Ok(attached) => Ok(attached),
            Err(error) => match stored.as_deref() {
                // A revoked or expired token must not wedge every later
                // connection: forget it and let consent run once.
                Some(_) => {
                    tracing::warn!(
                        "remote-desktop restore token was rejected ({error}); clearing it and prompting again"
                    );
                    super::portal_token::clear(PortalKind::RemoteDesktop);
                    attach_remote_desktop(
                        runtime,
                        None,
                        frame_size,
                        request_clipboard,
                        require_clipboard,
                        parent,
                    )
                    .await
                }
                None => Err(error),
            },
        }
    });
    let (portal, session, stream_id, portal_size, frame, watch, clipboard) = result?;
    Ok(PortalInput {
        runtime,
        portal: PortalResource::new(runtime, portal),
        session: PortalResource::new(runtime, session),
        stream_id,
        portal_size,
        frame,
        held: Vec::new(),
        watch,
        clipboard,
    })
}

struct PortalInput {
    clipboard: Option<super::clipboard_portal::PortalClipboard>,
    runtime: &'static Runtime,
    portal: PortalResource<ashpd::desktop::remote_desktop::RemoteDesktop>,
    session:
        PortalResource<Arc<ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>>>,
    stream_id: u32,
    /// Stream size the portal reported, and the range it accepts absolute
    /// positions in.
    portal_size: (f64, f64),
    /// Space injected pointer positions live in: the captured frame's pixels
    /// whenever the desktop is scaled, otherwise the portal's own size.
    frame: (f64, f64),
    held: Vec<InputEvent>,
    watch: PortalWatch,
}

/// Pointer space the compositor uses for injected positions.
///
/// The portal reports monitor sizes in logical coordinates and range-checks
/// absolute positions against them, but a scaled desktop's pointer space is
/// the physical one (2240 pixels behind a 1680-wide report at 1.33x). The
/// frame size wins whenever it is larger, so a scaled layout still maps 1:1;
/// an unscaled layout agrees either way, and before the first frame arrives
/// the portal size is the only option.
fn pointer_space(portal_size: (f64, f64), frame: Option<(u32, u32)>) -> (f64, f64) {
    match frame {
        Some((width, height)) if width > 1 && height > 1 => (
            f64::from(width).max(portal_size.0),
            f64::from(height).max(portal_size.1),
        ),
        _ => (portal_size.0.max(1.0), portal_size.1.max(1.0)),
    }
}

/// Split a pointer target into the absolute position the portal accepts and
/// the relative motion that carries it past the reported box.
///
/// `check_position` rejects an absolute position at or beyond the reported
/// stream size, which on a scaled desktop is the logical size, so absolute
/// motion alone stops a quarter short of the far edge on a 1.33x display.
/// Relative motion is never range-checked and moves the pointer by exactly the
/// remainder, and because every pointer event re-sends the absolute part the
/// result stays a function of the target alone rather than of history.
fn pointer_steps(target: (f64, f64), portal_size: (f64, f64)) -> ((f64, f64), (f64, f64)) {
    let limit = (portal_size.0.max(1.0) - 1.0, portal_size.1.max(1.0) - 1.0);
    let absolute = (target.0.min(limit.0), target.1.min(limit.1));
    (absolute, (target.0 - absolute.0, target.1 - absolute.1))
}

/// Maps a normalized pointer coordinate onto Mutter's remote-desktop
/// viewport, whose range check rejects a position that lands exactly on the
/// far edge ("Invalid position"), so normalized 1.0 resolves to the last
/// pixel's position instead of the boundary.
fn portal_position(coordinate: f32, size: f64) -> f64 {
    let size = size.max(1.0);
    (coordinate.clamp(0.0, 1.0) as f64 * size).min(size - 1.0)
}

impl InputInjector for PortalInput {
    fn take_clipboard(&mut self) -> Option<crate::input::InputClipboard> {
        self.clipboard
            .take()
            .map(|clipboard| Box::new(clipboard) as _)
    }

    fn poll(&mut self) -> Result<(), InputError> {
        if self.watch.closed() {
            return Err(input_failed("control permission revoked"));
        }
        Ok(())
    }
    fn release_all(&mut self) -> Result<(), InputError> {
        let held = self.held.clone();
        let mut failure = None;
        for event in held.into_iter().rev() {
            let release = match event {
                InputEvent::Key { keysym, .. } => InputEvent::Key {
                    keysym,
                    pressed: false,
                    modifiers: 0,
                },
                InputEvent::PointerButton { button, .. } => InputEvent::PointerButton {
                    button,
                    pressed: false,
                },
                _ => continue,
            };
            if let Err(error) = self.inject(&release) {
                failure = Some(error);
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn backend_name(&self) -> &'static str {
        "wayland-remote-desktop-portal"
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        self.poll()?;
        // Record attempted presses before the portal call: a lost reply can
        // mean the event was applied. Failed releases remain eligible to retry.
        let identity = |a: &InputEvent, b: &InputEvent| match (a, b) {
            (InputEvent::Key { keysym: a, .. }, InputEvent::Key { keysym: b, .. }) => a == b,
            (
                InputEvent::PointerButton { button: a, .. },
                InputEvent::PointerButton { button: b, .. },
            ) => a == b,
            _ => false,
        };
        if matches!(
            event,
            InputEvent::Key { pressed: true, .. } | InputEvent::PointerButton { pressed: true, .. }
        ) && !self.held.iter().any(|held| identity(held, event))
        {
            if self.held.len() >= 512 {
                return Err(input_failed("too many held input identities"));
            }
            self.held.push(*event);
        }
        use ashpd::desktop::remote_desktop::{KeyState, NotifyPointerAxisOptions};
        let portal = &self.portal;
        let session = &self.session;
        let result = self.runtime.block_on(async {
            match *event {
                InputEvent::PointerMove { x, y } => {
                    let target = (
                        portal_position(x, self.frame.0),
                        portal_position(y, self.frame.1),
                    );
                    let (absolute, residual) = pointer_steps(target, self.portal_size);
                    portal
                        .notify_pointer_motion_absolute(
                            session,
                            self.stream_id,
                            absolute.0,
                            absolute.1,
                            Default::default(),
                        )
                        .await
                        .map_err(input_failed)?;
                    if residual.0 <= 0.0 && residual.1 <= 0.0 {
                        Ok(())
                    } else {
                        portal
                            .notify_pointer_motion(
                                session,
                                residual.0,
                                residual.1,
                                Default::default(),
                            )
                            .await
                            .map_err(input_failed)
                    }
                }
                InputEvent::PointerButton { button, pressed } => {
                    if !(1..=9).contains(&button) {
                        return Err(InputError::Failed(format!(
                            "unsupported mouse button {button}"
                        )));
                    }
                    portal
                        .notify_pointer_button(
                            session,
                            evdev_button(button),
                            if pressed {
                                KeyState::Pressed
                            } else {
                                KeyState::Released
                            },
                            Default::default(),
                        )
                        .await
                        .map_err(input_failed)
                }
                InputEvent::Key {
                    keysym, pressed, ..
                } => portal
                    .notify_keyboard_keysym(
                        session,
                        keysym as i32,
                        if pressed {
                            KeyState::Pressed
                        } else {
                            KeyState::Released
                        },
                        Default::default(),
                    )
                    .await
                    .map_err(input_failed),
                InputEvent::Wheel { dx, dy } => portal
                    .notify_pointer_axis(
                        session,
                        dx as f64,
                        dy as f64,
                        NotifyPointerAxisOptions::default().set_finish(true),
                    )
                    .await
                    .map_err(input_failed),
            }
        });
        if result.is_ok()
            && matches!(
                event,
                InputEvent::Key { pressed: false, .. }
                    | InputEvent::PointerButton { pressed: false, .. }
            )
        {
            self.held.retain(|held| !identity(held, event));
        }
        result
    }
}

impl Drop for PortalInput {
    fn drop(&mut self) {
        let _ = self.release_all();
        let _ = self.runtime.block_on(self.session.close());
    }
}

fn evdev_button(button: u8) -> i32 {
    match button {
        1 => 0x110, // BTN_LEFT
        2 => 0x112, // BTN_MIDDLE
        3 => 0x111, // BTN_RIGHT
        n => 0x110 + i32::from(n.saturating_sub(1)),
    }
}

fn failed(error: impl std::fmt::Display) -> CaptureError {
    let message = error.to_string();
    let lower = message.to_lowercase();
    if lower.contains("denied") || lower.contains("cancel") {
        CaptureError::PermissionDenied(message)
    } else {
        CaptureError::Failed(message)
    }
}

fn remote_desktop_init_failed(error: ashpd::Error) -> InputError {
    match &error {
        ashpd::Error::PortalNotFound(interface)
            if interface.as_str() == "org.freedesktop.portal.RemoteDesktop" =>
        {
            InputError::RemoteDesktopUnavailable(error.to_string())
        }
        _ => input_failed(error),
    }
}

fn input_failed(error: impl std::fmt::Display) -> InputError {
    let message = error.to_string();
    let lower = message.to_lowercase();
    if lower.contains("denied") || lower.contains("cancel") {
        InputError::PermissionDenied(message)
    } else {
        InputError::Failed(message)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_layout_requires_full_stride_and_rejects_overflow() {
        assert!(native_capture_layout(24, 2, 2, 12));
        assert!(!native_capture_layout(20, 2, 2, 12));
        assert!(!native_capture_layout(24, 4, 2, 12));
        assert!(!native_capture_layout(24, 2, 2, usize::MAX));
    }

    #[test]
    fn pread_capture_reuses_storage_and_does_not_publish_a_short_read() {
        use std::io::{ErrorKind, Write};
        use std::os::fd::FromRawFd;
        let fd = unsafe { libc::memfd_create(c"foss-pread-test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0);
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(b"abcdef").unwrap();
        let mut pixels = Vec::with_capacity(16);
        let storage = pixels.as_ptr();
        pread_capture_bytes(fd, 2, 3, &mut pixels).unwrap();
        assert_eq!(pixels, b"cde");
        assert_eq!(pixels.as_ptr(), storage);
        assert_eq!(
            pread_capture_bytes(fd, 4, 3, &mut pixels)
                .unwrap_err()
                .kind(),
            ErrorKind::UnexpectedEof
        );
        assert!(pixels.is_empty());
        pread_capture_bytes(fd, 0, 2, &mut pixels).unwrap();
        assert_eq!(pixels, b"ab");
        assert_eq!(pixels.as_ptr(), storage);
    }

    #[test]
    fn memfd_mapping_requires_seal_and_validates_unaligned_range() {
        use std::io::Write;
        use std::os::fd::{AsRawFd, FromRawFd};
        let fd =
            unsafe { libc::memfd_create(c"foss-capture-test".as_ptr(), libc::MFD_ALLOW_SEALING) };
        assert!(fd >= 0);
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(b"abcd").unwrap();
        assert_eq!(
            MemFdMapping::new(file.as_raw_fd(), 1, 2).err(),
            Some("missing_shrink_seal")
        );
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_SHRINK) },
            0
        );
        assert_eq!(MemFdMapping::new(fd, 1, 4).err(), Some("invalid_range"));
        assert_eq!(MemFdMapping::new(fd, 1, 2).unwrap().bytes(), b"bc");
    }

    #[test]
    fn mapped_copy_matches_legacy_normalization_with_padding_and_alpha() {
        for stride in [8, 12] {
            let source: Vec<u8> = (0..stride + 8).map(|n| n as u8).collect();
            for (swap, opaque) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut expected = source.clone();
                let mut actual = vec![99; 100];
                assert_eq!(
                    normalize_capture_pixels(&mut expected, 2, 2, stride, swap, opaque),
                    Some(8)
                );
                assert_eq!(
                    copy_capture_pixels(&source, &mut actual, 2, 2, stride, swap, opaque),
                    Some(8)
                );
                assert_eq!(actual, expected);
                assert_eq!(
                    copy_capture_pixels(
                        &source[..source.len() - 1],
                        &mut actual,
                        2,
                        2,
                        stride,
                        swap,
                        opaque
                    ),
                    None
                );
            }
        }
    }

    #[test]
    fn capture_timing_buckets_separate_frame_budget_and_overflow() {
        let mut buckets = TimingBuckets::default();
        buckets.record(Duration::from_micros(16_667));
        buckets.record(Duration::from_nanos(16_667_001));
        buckets.record(Duration::from_millis(33));
        buckets.record(Duration::from_millis(400));
        assert_eq!(buckets.0, [0, 0, 0, 1, 1, 1, 0, 0, 1]);
    }

    #[test]
    fn capture_cadence_distinguishes_duplicate_polls_and_missed_publications() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut slot = PublicationSlot::default();
        for ms in [0, 10, 20, 30, 40] {
            slot.dequeued.record(at(ms));
        }
        slot.published.record(at(1));
        slot.observe_latest(at(2));
        slot.observe_latest(at(5));
        slot.published.record(at(11));
        slot.published.record(at(21));
        slot.observe_latest(at(22));
        slot.published.record(at(41));
        assert_eq!(slot.dequeued.count, 5);
        assert_eq!(slot.published.count, 4);
        assert_eq!(slot.observed.count, 2);
        assert_eq!(slot.repeated_observations, 1);
        assert_eq!(slot.unobserved_before_latest, 1);
        assert_eq!(slot.published.count - slot.last_observed_sequence, 1);
        assert_eq!(slot.dequeued.span_us(), 40_000);
        assert_eq!(slot.dequeued.intervals.0.iter().sum::<u64>(), 4);
        assert_eq!(slot.published.max_interval, Duration::from_millis(20));
        assert_eq!(slot.observed.span_us(), 20_000);
    }

    #[test]
    fn pipewire_normalization_reuses_allocation_and_preserves_visible_pixels() {
        for (swap, opaque, expected) in [
            (false, false, [1, 2, 3, 4, 5, 6, 7, 8]),
            (false, true, [1, 2, 3, 255, 5, 6, 7, 255]),
            (true, false, [3, 2, 1, 4, 7, 6, 5, 8]),
            (true, true, [3, 2, 1, 255, 7, 6, 5, 255]),
        ] {
            let mut pixels = vec![1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8];
            let allocation = pixels.as_ptr();
            assert_eq!(
                super::normalize_capture_pixels(&mut pixels, 1, 2, 8, swap, opaque),
                Some(4)
            );
            assert_eq!(pixels.as_ptr(), allocation);
            assert_eq!(pixels, expected);
        }
        assert_eq!(
            super::normalize_capture_pixels(&mut vec![0; 11], 1, 2, 8, false, false),
            None
        );
    }

    #[test]
    fn portal_resource_drops_with_tokio_entered_on_sync_thread() {
        struct NeedsRuntime;
        impl Drop for NeedsRuntime {
            fn drop(&mut self) {
                std::mem::drop(tokio::spawn(async {}));
            }
        }

        assert!(tokio::runtime::Handle::try_current().is_err());
        drop(super::PortalResource::new(
            super::portal_runtime().unwrap(),
            NeedsRuntime,
        ));
        assert!(tokio::runtime::Handle::try_current().is_err());
    }

    use super::*;

    #[test]
    fn only_missing_remote_desktop_interface_is_eligible_for_detection() {
        let missing = ashpd::Error::PortalNotFound(
            "org.freedesktop.portal.RemoteDesktop".try_into().unwrap(),
        );
        assert!(matches!(
            remote_desktop_init_failed(missing),
            InputError::RemoteDesktopUnavailable(_)
        ));
        let other =
            ashpd::Error::PortalNotFound("org.freedesktop.portal.ScreenCast".try_into().unwrap());
        assert!(matches!(
            remote_desktop_init_failed(other),
            InputError::Failed(_)
        ));
        assert!(matches!(
            remote_desktop_init_failed(ashpd::Error::NoResponse),
            InputError::Failed(_)
        ));
        assert!(matches!(
            remote_desktop_init_failed(ashpd::Error::Response(
                ashpd::desktop::ResponseError::Cancelled
            )),
            InputError::PermissionDenied(_)
        ));
    }

    struct InitialFrameCapture {
        portal_size: (u32, u32),
        frame_size: (u32, u32),
        denied: bool,
    }
    impl Capture for InitialFrameCapture {
        fn backend_name(&self) -> &'static str {
            "initial-frame-contract"
        }
        fn dimensions(&self) -> (u32, u32) {
            self.portal_size
        }
        fn capture(&mut self) -> Result<Frame, CaptureError> {
            if self.denied {
                return Err(CaptureError::PermissionDenied(
                    "revoked during setup".into(),
                ));
            }
            let (width, height) = self.frame_size;
            Ok(Frame {
                width,
                height,
                stride: width as usize * 4,
                data: vec![0; width as usize * height as usize * 4],
                format: PixelFormat::Bgra8,
                timestamp_us: 0,
            })
        }
    }

    #[test]
    fn initial_geometry_uses_buffer_pixels_not_portal_logical_size() {
        for (portal_size, frame_size) in [
            ((1920, 1200), (3840, 2400)),
            ((1920, 1200), (1920, 1200)),
            ((0, 0), (64, 32)),
        ] {
            let mut capture = InitialFrameCapture {
                portal_size,
                frame_size,
                denied: false,
            };
            assert_eq!(initial_pixel_dimensions(&mut capture).unwrap(), frame_size);
            // Pixel initialization must not reinterpret portal input coordinates.
            assert_eq!(capture.dimensions(), portal_size);
        }
    }

    #[test]
    fn initial_geometry_rejects_permission_loss_and_invalid_frames() {
        let mut capture = InitialFrameCapture {
            portal_size: (1920, 1200),
            frame_size: (0, 0),
            denied: false,
        };
        assert!(initial_pixel_dimensions(&mut capture).is_err());
        capture.denied = true;
        assert!(matches!(
            initial_pixel_dimensions(&mut capture),
            Err(CaptureError::PermissionDenied(_))
        ));
    }

    /// End-to-end headless ScreenCast/PipeWire check. The wlroots portal can
    /// select its configured output without a chooser; other backends may
    /// require pre-authorized ScreenCast permissions.
    #[test]
    #[ignore = "requires headless Wayland, PipeWire, and a ScreenCast portal"]
    fn portal_screencast_returns_a_valid_frame() {
        if std::env::var_os("FOSS_RDP_RUN_WAYLAND_TESTS").is_none()
            || std::env::var_os("WAYLAND_DISPLAY").is_none()
        {
            eprintln!(
                "skipping: set FOSS_RDP_RUN_WAYLAND_TESTS=1 inside a pre-authorized Wayland session"
            );
            return;
        }
        eprintln!("Wayland ScreenCast test: opening portal capture");
        let mut capture = open_capture().expect("open portal capture");
        let advertised_pixels = capture.dimensions();
        let monitor = capture.wayland_monitor().expect("single monitor metadata");
        assert!(monitor.size.is_some(), "portal must report monitor size");
        assert!(
            monitor.position.is_some(),
            "portal must report monitor position"
        );
        eprintln!("Wayland ScreenCast test: monitor {monitor:?}");
        assert_eq!(
            super::super::wayland_input_probe::probe_monitor(Some(&monitor)).unwrap(),
            super::super::wayland_input_probe::ProbeResult::Candidate
        );
        eprintln!("Wayland ScreenCast test: capturing first PipeWire frame");
        let frame = capture.capture().expect("capture PipeWire frame");
        frame.sanity_check().expect("frame geometry");
        assert_eq!(advertised_pixels, (frame.width, frame.height));
        if let Ok(expected) = std::env::var("FOSS_RDP_EXPECT_CAPTURE_PIXELS") {
            assert_eq!(format!("{}x{}", frame.width, frame.height), expected);
        }
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.format, PixelFormat::Bgra8);
        assert_eq!(frame.stride, frame.width as usize * 4);
    }

    /// RemoteDesktop is not provided by xdg-desktop-portal-wlr. Run this only
    /// against a portal backend that implements RemoteDesktop, with its
    /// permission store pre-seeded or its consent dialog handled explicitly.
    #[test]
    #[ignore = "requires a RemoteDesktop-capable portal and pre-authorized input permission"]
    fn remote_desktop_portal_injects_pointer() {
        if std::env::var_os("FOSS_RDP_RUN_WAYLAND_INPUT_TESTS").is_none()
            || std::env::var_os("WAYLAND_DISPLAY").is_none()
        {
            eprintln!(
                "skipping: set FOSS_RDP_RUN_WAYLAND_INPUT_TESTS=1 in an authorized Wayland session"
            );
            return;
        }
        let mut input = open_input(None).expect("open portal remote desktop input");
        input
            .inject(&InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .expect("inject portal pointer event");
    }

    /// Exercise the actual server-side RemoteDesktop session setup. A portal
    /// exposing the Clipboard interface does not necessarily grant access.
    #[test]
    #[ignore = "requires an authorized GNOME Wayland RemoteDesktop session"]
    fn remote_desktop_portal_grants_clipboard() {
        use super::super::clipboard_portal::{
            read_item, read_png, write_selection, HTML, PNG, TEXT,
        };
        use ashpd::desktop::clipboard::{Clipboard, SetSelectionOptions};
        use ashpd::desktop::remote_desktop::RemoteDesktop;
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };

        let Some(reader) = std::env::var_os("FOSS_RDP_GNOME_CLIPBOARD_READER") else {
            open_input_session(None, true, true, None)
                .expect("grant clipboard on RemoteDesktop session");
            return;
        };
        let runtime_dir = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
        let png = encode_clipboard_png(&RgbaImage {
            width: 1,
            height: 2,
            rgba: vec![12, 24, 36, 128, 48, 60, 72, 255],
        })
        .expect("encode portal PNG fixture");
        std::fs::write(runtime_dir.join("foss-rdp-clipboard-out.png"), &png)
            .expect("write expected PNG bytes for GTK reader");
        let handle_file = runtime_dir.join("foss-rdp-clipboard-reader-handle");
        let mut reader = std::process::Command::new("/usr/bin/python3")
            .arg(reader)
            .env("GDK_BACKEND", "wayland")
            .spawn()
            .expect("start independent GTK clipboard reader");
        // Parent the real consent dialog to the reader's Wayland toplevel.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle_file.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        if !handle_file.exists() {
            let _ = reader.kill();
            let _ = reader.wait();
            panic!("GTK Wayland reader did not export a window handle");
        }
        let handle = std::fs::read_to_string(handle_file).expect("read Wayland parent handle");
        let parent = ashpd::WindowIdentifier::from(ashpd::WindowIdentifierType::Wayland(handle));
        let input = match open_input_session(None, true, true, Some(&parent)) {
            Ok(input) => input,
            Err(error) => {
                let _ = reader.kill();
                let _ = reader.wait();
                panic!("grant clipboard on RemoteDesktop session: {error}");
            }
        };
        input.runtime.block_on(async {
            let clipboard = Clipboard::new().await.expect("connect to Clipboard portal");
            let transfers = clipboard
                .receive_selection_transfer::<RemoteDesktop>()
                .await
                .expect("subscribe to clipboard transfers");
            futures_util::pin_mut!(transfers);
            let owners = clipboard
                .receive_selection_owner_changed::<RemoteDesktop>()
                .await
                .expect("subscribe to clipboard owner changes");
            futures_util::pin_mut!(owners);
            let formats = [HTML, TEXT, PNG];
            let result = tokio::time::timeout(Duration::from_secs(20), async {
                clipboard
                    .set_selection(
                        &input.session,
                        SetSelectionOptions::default().set_mime_types(&formats),
                    )
                    .await
                    .expect("offer HTML, plain text, and PNG on one selection");

                let mut served = std::collections::HashSet::new();
                let (gtk_owner, gtk_formats) = loop {
                    assert!(
                        reader.try_wait().expect("reader status").is_none(),
                        "GTK peer exited before copying"
                    );
                    let (session, mime, serial) = tokio::select! {
                        request = transfers.next() => request.expect("transfer signal"),
                        change = owners.next() => {
                            let (session, owner) = change.expect("owner change signal");
                            if owner.session_is_owner() == Some(false)
                                && formats.iter().all(|mime| owner.mime_types().iter().any(|offered| offered == mime))
                            {
                                break (session, owner.mime_types().to_vec());
                            }
                            continue;
                        }
                        _ = tokio::time::sleep(Duration::from_millis(20)) => continue,
                    };
                    eprintln!("GTK clipboard request {serial}: {mime}");
                    let payload = match mime.as_str() {
                        HTML => b"<b>Portal clipboard</b>".as_slice(),
                        TEXT => b"Portal clipboard".as_slice(),
                        PNG => &png,
                        _ => panic!("unexpected MIME request: {mime}"),
                    };
                    write_selection(&clipboard, &session, serial, payload)
                        .await
                        .expect("serve clipboard transfer");
                    served.insert(mime);
                };
                assert!(
                    formats.iter().all(|mime| served.contains(*mime)),
                    "GTK did not request each advertised MIME type: {served:?}"
                );
                let item = read_item(&clipboard, &gtk_owner, &gtk_formats)
                    .await
                    .expect("read GTK rich text")
                    .expect("GTK offered text");
                assert_eq!(String::from(item.text), "GTK clipboard");
                assert_eq!(
                    String::from(item.html.expect("GTK offered HTML")),
                    "<i>GTK clipboard</i>"
                );
                let bytes = read_png(&clipboard, &gtk_owner, &gtk_formats)
                    .await
                    .expect("read GTK PNG")
                    .expect("GTK offered PNG");
                let image = decode_clipboard_png(&bytes).expect("decode GTK clipboard PNG");
                assert_eq!((image.width, image.height), (2, 1));
                assert_eq!(image.rgba, [33, 44, 55, 0, 100, 110, 120, 128]);
                eprintln!("Portal verified GTK Wayland plain text, HTML, and PNG");
                std::fs::write(runtime_dir.join("foss-rdp-clipboard-reverse-verified"), [])
                    .expect("signal GTK reader to exit");
                while reader.try_wait().expect("reader status").is_none() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await;
            if result.is_err() {
                let _ = reader.kill();
            }
            let status = reader.wait().expect("reap GTK clipboard reader");
            result.expect("GTK clipboard read timed out");
            assert!(status.success(), "GTK reader failed: {status}");
        });
    }

    #[test]
    fn portal_position_maps_the_far_edge_pixel_instead_of_the_boundary() {
        assert_eq!(portal_position(0.0, 2240.0), 0.0);
        assert_eq!(portal_position(0.5, 2240.0), 1120.0);
        assert_eq!(portal_position(1.0, 2240.0), 2239.0);
        assert_eq!(portal_position(1.0, 1400.0), 1399.0);
        assert_eq!(portal_position(-0.25, 2240.0), 0.0);
        assert_eq!(portal_position(1.0, 1.0), 0.0);
    }

    #[test]
    fn scaled_desktop_reaches_the_far_edge_by_relative_motion() {
        // 1.33x scaling on a 2240x1400 panel: the portal reports and
        // range-checks 1680x1050 logical pixels, and absolute motion alone
        // stops the pointer 25% short of the right edge.
        let portal = (1680.0, 1050.0);
        assert_eq!(pointer_space(portal, Some((2240, 1400))), (2240.0, 1400.0));
        assert_eq!(portal_position(1.0, 1680.0), 1679.0);

        let (absolute, residual) = pointer_steps((2239.0, 1399.0), portal);
        assert_eq!(absolute, (1679.0, 1049.0));
        assert_eq!(residual, (560.0, 350.0));

        // Targets inside the reported box stay pure absolute motion.
        assert_eq!(
            pointer_steps((1120.0, 700.0), portal),
            ((1120.0, 700.0), (0.0, 0.0))
        );

        // An unscaled desktop needs no relative motion at all.
        assert_eq!(
            pointer_space((1920.0, 1200.0), Some((1920, 1200))),
            (1920.0, 1200.0)
        );
        assert_eq!(
            pointer_steps((1919.0, 1199.0), (1920.0, 1200.0)),
            ((1919.0, 1199.0), (0.0, 0.0))
        );

        // Before the first frame arrives the portal size is the only option,
        // and a degenerate size never yields an empty pointer space.
        assert_eq!(pointer_space(portal, None), portal);
        assert_eq!(pointer_space((0.0, 0.0), Some((0, 0))), (1.0, 1.0));
        assert_eq!(
            pointer_space((0.0, 0.0), Some((2240, 1400))),
            (2240.0, 1400.0)
        );
    }
}
