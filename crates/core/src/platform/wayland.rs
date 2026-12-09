//! Wayland desktop capture and input through the freedesktop portals.
//!
//! ScreenCast negotiates consent and a PipeWire remote through ashpd; the
//! PipeWire stream is kept on its own thread so capture remains synchronous
//! at the `Capture` trait boundary without blocking the portal's Tokio runtime.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
};
use ashpd::desktop::PersistMode;
use pipewire as pw;
use pw::{properties::properties, spa};
use tokio::runtime::Runtime;

use crate::capture::{now_us, Capture, CaptureError, Frame, PixelFormat};
use crate::input::{InputError, InputInjector};
use foss_rdp_protocol::InputEvent;

/// Open a portal ScreenCast session, including the OS consent flow.
pub(crate) fn open_capture() -> Result<Box<dyn Capture>, CaptureError> {
    let runtime = Runtime::new().map_err(failed)?;
    let (node_id, fd, size, session) = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            let portal = Screencast::new().await.map_err(failed)?;
            let session = portal
                .create_session(Default::default())
                .await
                .map_err(failed)?;
            portal
                .select_sources(
                    &session,
                    SelectSourcesOptions::default()
                        .set_cursor_mode(CursorMode::Embedded)
                        .set_sources(ashpd::enumflags2::BitFlags::from_flag(SourceType::Monitor))
                        .set_multiple(false)
                        .set_persist_mode(PersistMode::DoNot),
                )
                .await
                .map_err(failed)?;
            let response = portal
                .start(&session, None, Default::default())
                .await
                .map_err(failed)?
                .response()
                .map_err(failed)?;
            let stream = response.streams().first().ok_or(CaptureError::Failed(
                "portal returned no screen streams".into(),
            ))?;
            let node_id = stream.pipe_wire_node_id();
            let size = stream.size().unwrap_or((0, 0));
            let fd = portal
                .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
                .await
                .map_err(failed)?;
            Ok::<_, CaptureError>((node_id, fd, size, session))
        })
        .await
        .map_err(failed)?
    })?;

    let shared = Arc::new((Mutex::new(None), Condvar::new()));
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
    Ok(Box::new(WaylandCapture {
        shared,
        worker: Some(worker),
        stop,
        runtime,
        session,
        width: size.0.max(0) as u32,
        height: size.1.max(0) as u32,
    }))
}

fn run_pipewire(
    node_id: u32,
    fd: OwnedFd,
    shared: Arc<(Mutex<Option<Frame>>, Condvar)>,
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
                    eprintln!("PipeWire negotiated frame: {}x{}", size.width, size.height);
                }
            } else {
                eprintln!("PipeWire stream negotiated an unsupported format");
            }
        })
        .process(|stream, data| {
            let diagnostic = data
                .shared
                .0
                .lock()
                .map(|slot| slot.is_none())
                .unwrap_or(false);
            if diagnostic {
                eprintln!("PipeWire process callback entered");
            }
            if diagnostic {
                eprintln!("PipeWire callback: dequeuing buffer");
            }
            let Some(mut buffer) = stream.dequeue_buffer() else {
                if diagnostic {
                    eprintln!("PipeWire process callback had no buffer");
                }
                return;
            };
            if diagnostic {
                eprintln!("PipeWire callback: buffer dequeued");
            }
            let datas = buffer.datas_mut();
            if diagnostic {
                eprintln!("PipeWire callback: {} planes", datas.len());
            }
            let Some(plane) = datas.first_mut() else {
                return;
            };
            if diagnostic {
                eprintln!("PipeWire callback: reading chunk metadata");
            }
            let offset = plane.chunk().offset() as usize;
            let len = plane.chunk().size() as usize;
            let stride = plane.chunk().stride().unsigned_abs() as usize;
            if diagnostic {
                eprintln!(
                    "PipeWire callback: data type={:?} pointer={:?}",
                    plane.type_(),
                    plane.as_raw().data
                );
                eprintln!("PipeWire callback: data flags={:?}", plane.flags());
                eprintln!(
                    "PipeWire callback: raw fd={} mapoffset={} maxsize={}",
                    plane.as_raw().fd,
                    plane.as_raw().mapoffset,
                    plane.as_raw().maxsize
                );
            }
            if diagnostic {
                eprintln!("PipeWire callback: chunk offset={offset} size={len} stride={stride}");
            }
            let Some(bytes) = plane.data() else {
                if diagnostic {
                    eprintln!("PipeWire callback: plane has no mapped data");
                }
                return;
            };
            if diagnostic {
                eprintln!("PipeWire callback: mapped {} bytes", bytes.len());
            }
            let end = offset.saturating_add(len).min(bytes.len());
            if offset >= end {
                return;
            }
            let size = data.format.size();
            let width = size.width;
            let height = size.height;
            if width == 0 || height == 0 {
                return;
            }
            let pixel_format = data.format.format();
            if diagnostic {
                eprintln!(
                    "PipeWire callback: dimensions={width}x{height}, format={pixel_format:?}"
                );
            }
            if !matches!(
                pixel_format,
                spa::param::video::VideoFormat::BGRA
                    | spa::param::video::VideoFormat::BGRx
                    | spa::param::video::VideoFormat::RGBA
                    | spa::param::video::VideoFormat::RGBx
            ) {
                return;
            }
            let Some(row_bytes) = (width as usize).checked_mul(4) else {
                return;
            };
            let Some(source_len) = (height as usize - 1)
                .checked_mul(stride)
                .and_then(|rows| rows.checked_add(row_bytes))
            else {
                return;
            };
            let Some(output_len) = row_bytes.checked_mul(height as usize) else {
                return;
            };
            if stride < row_bytes || end - offset < source_len {
                return;
            }
            let mut pixels = vec![0; output_len];
            if diagnostic {
                eprintln!("PipeWire callback: converting {output_len} bytes");
            }
            for y in 0..height as usize {
                if diagnostic && y % 64 == 0 {
                    eprintln!("PipeWire callback: converting row {y}");
                }
                for x in 0..width as usize {
                    let source = offset + y * stride + x * 4;
                    let target = y * row_bytes + x * 4;
                    if diagnostic && y == 0 && x == 0 {
                        eprintln!("PipeWire callback: reading source pixel at {source}");
                    }
                    let c0 = bytes[source];
                    let c1 = bytes[source + 1];
                    let c2 = bytes[source + 2];
                    let c3 = bytes[source + 3];
                    if diagnostic && y == 0 && x == 0 {
                        eprintln!("PipeWire callback: source pixel read");
                    }
                    let bgra = match pixel_format {
                        spa::param::video::VideoFormat::BGRA => [c0, c1, c2, c3],
                        spa::param::video::VideoFormat::BGRx => [c0, c1, c2, 255],
                        spa::param::video::VideoFormat::RGBA => [c2, c1, c0, c3],
                        spa::param::video::VideoFormat::RGBx => [c2, c1, c0, 255],
                        _ => return,
                    };
                    if diagnostic && y == 0 && x == 0 {
                        eprintln!("PipeWire callback: writing destination pixel");
                    }
                    pixels[target..target + 4].copy_from_slice(&bgra);
                    if diagnostic && y == 0 && x == 0 {
                        eprintln!("PipeWire callback: destination pixel written");
                    }
                }
            }
            if diagnostic {
                eprintln!("PipeWire callback: conversion complete");
            }
            let frame = Frame {
                width,
                height,
                format: PixelFormat::Bgra8,
                stride: row_bytes,
                data: pixels,
                timestamp_us: now_us(),
            };
            let (lock, ready) = &*data.shared;
            if diagnostic {
                eprintln!("PipeWire callback: locking shared frame slot");
            }
            if let Ok(mut slot) = lock.lock() {
                *slot = Some(frame);
                ready.notify_all();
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

struct PipeWireData {
    format: spa::param::video::VideoInfoRaw,
    shared: Arc<(Mutex<Option<Frame>>, Condvar)>,
}

struct WaylandCapture {
    shared: Arc<(Mutex<Option<Frame>>, Condvar)>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    runtime: Runtime,
    session: ashpd::desktop::Session<Screencast>,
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

    fn capture(&mut self) -> Result<Frame, CaptureError> {
        let (lock, ready) = &*self.shared;
        let mut frame = lock
            .lock()
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        while frame.is_none() {
            let (next, timeout) = ready
                .wait_timeout(frame, Duration::from_secs(15))
                .map_err(|e| CaptureError::Failed(e.to_string()))?;
            frame = next;
            if timeout.timed_out() && frame.is_none() {
                return Err(CaptureError::Failed(
                    "timed out waiting for the first PipeWire frame".into(),
                ));
            }
        }
        let next = frame
            .take()
            .ok_or(CaptureError::Failed("PipeWire frame disappeared".into()))?;
        self.width = next.width;
        self.height = next.height;
        next.sanity_check()?;
        Ok(next)
    }
}

impl Drop for WaylandCapture {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = self.runtime.block_on(self.session.close());
    }
}

/// Initialize the RemoteDesktop portal and hold its authorized session.
pub(crate) fn open_input() -> Result<Box<dyn InputInjector>, InputError> {
    use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
    let runtime = Runtime::new().map_err(input_failed)?;
    let (portal, session, stream_id, width, height) = runtime.block_on(async {
        use ashpd::desktop::screencast::{
            CursorMode, Screencast, SelectSourcesOptions, SourceType,
        };
        let portal = RemoteDesktop::new().await.map_err(input_failed)?;
        let screencast = Screencast::new().await.map_err(input_failed)?;
        let session = portal
            .create_session(Default::default())
            .await
            .map_err(input_failed)?;
        portal
            .select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::Keyboard | DeviceType::Pointer),
            )
            .await
            .map_err(input_failed)?;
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
        let response = portal
            .start(&session, None, Default::default())
            .await
            .map_err(input_failed)?
            .response()
            .map_err(input_failed)?;
        let stream = response.streams().first().ok_or(InputError::Failed(
            "portal returned no screen streams".into(),
        ))?;
        let (width, height) = stream.size().unwrap_or((1, 1));
        Ok::<_, InputError>((
            portal,
            session,
            stream.pipe_wire_node_id(),
            width.max(1) as f64,
            height.max(1) as f64,
        ))
    })?;
    Ok(Box::new(PortalInput {
        runtime,
        portal,
        session,
        stream_id,
        width,
        height,
    }))
}

struct PortalInput {
    runtime: Runtime,
    portal: ashpd::desktop::remote_desktop::RemoteDesktop,
    session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
    stream_id: u32,
    width: f64,
    height: f64,
}

impl InputInjector for PortalInput {
    fn backend_name(&self) -> &'static str {
        "wayland-remote-desktop-portal"
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        use ashpd::desktop::remote_desktop::{KeyState, NotifyPointerAxisOptions};
        let portal = &self.portal;
        let session = &self.session;
        self.runtime.block_on(async {
            match *event {
                InputEvent::PointerMove { x, y } => portal
                    .notify_pointer_motion_absolute(
                        session,
                        self.stream_id,
                        x.clamp(0.0, 1.0) as f64 * self.width,
                        y.clamp(0.0, 1.0) as f64 * self.height,
                        Default::default(),
                    )
                    .await
                    .map_err(input_failed),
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
        })
    }
}

impl Drop for PortalInput {
    fn drop(&mut self) {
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
    use super::*;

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
        eprintln!("Wayland ScreenCast test: capturing first PipeWire frame");
        let frame = capture.capture().expect("capture PipeWire frame");
        frame.sanity_check().expect("frame geometry");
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
        let mut input = open_input().expect("open portal remote desktop input");
        input
            .inject(&InputEvent::PointerMove { x: 0.5, y: 0.5 })
            .expect("inject portal pointer event");
    }
}
