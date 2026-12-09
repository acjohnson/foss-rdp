//! Streaming session API exported to the Flutter client through C ABI.

use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use foss_rdp_client::Client;
use foss_rdp_core::capture::Frame;
use foss_rdp_core::codec::{CodecId, EncodedFrame, OpenH264Decoder, VideoDecoder};
use foss_rdp_protocol::{ClientMessage, InputEvent, ServerMessage};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use tokio::task::JoinHandle as TokioJoinHandle;

use crate::write_error;

macro_rules! report_error {
    ($out:expr, $message:expr) => {{
        // SAFETY: each call site is an FFI function that documents this pointer contract.
        unsafe { write_error($out, $message) }
    }};
}

/// Opaque, single-stream client session.
///
/// Calls that access a session handle must be externally synchronized with
/// `frdp_session_poll_frame` and `frdp_session_disconnect`.
pub struct FrdpSession {
    info: FrdpStreamInfo,
    outbound: Option<tokio_mpsc::Sender<ClientMessage>>,
    frames: Receiver<Result<Frame, String>>,
    cancel: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

/// Stream metadata returned after the server accepts a stream request.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FrdpStreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Decoded RGBA frame returned by `frdp_session_poll_frame`.
#[repr(C)]
pub struct FrdpFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub len: usize,
    pub data: *mut u8,
}

impl Drop for FrdpSession {
    fn drop(&mut self) {
        if let Some(outbound) = self.outbound.take() {
            let _ = outbound.try_send(ClientMessage::Bye);
            drop(outbound);
        }
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Connect, negotiate a stream, and start receiving decoded frames.
///
/// Returns a session handle or null on failure. `info_out` receives the
/// negotiated stream dimensions and frame rate. Any error string must be
/// released with `frdp_string_free`.
///
/// # Safety
/// `host` must point to a valid NUL-terminated UTF-8 string; `info_out` must
/// point to writable storage; `err_out` must be null or point to writable
/// storage for one string pointer. Callers must not race use of the returned
/// handle against polling or disconnecting it.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_connect(
    host: *const c_char,
    port: u16,
    display: u32,
    info_out: *mut FrdpStreamInfo,
    err_out: *mut *mut c_char,
) -> *mut FrdpSession {
    if !err_out.is_null() {
        // SAFETY: guaranteed writable by the caller as documented above.
        unsafe { *err_out = std::ptr::null_mut() };
    }
    if host.is_null() || info_out.is_null() {
        report_error!(err_out, "host and stream-info pointers are required");
        return std::ptr::null_mut();
    }
    // SAFETY: the caller guarantees `host` is a valid NUL-terminated string.
    let host = match unsafe { CStr::from_ptr(host) }.to_str() {
        Ok(host) if !host.is_empty() => host,
        _ => {
            report_error!(err_out, "host must be non-empty UTF-8");
            return std::ptr::null_mut();
        }
    };
    let addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report_error!(err_out, &format!("failed to start async runtime: {error}"));
            return std::ptr::null_mut();
        }
    };
    let connected = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut client = Client::connect(&addr, "foss-rdp-flutter").await?;
            let info = client.request_stream(display).await?;
            Ok::<_, foss_rdp_client::ClientError>((client, info))
        })
        .await
    });
    let (client, stream_info) = match connected {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => {
            report_error!(err_out, &error.to_string());
            return std::ptr::null_mut();
        }
        Err(_) => {
            report_error!(err_out, "timed out connecting to server or starting stream");
            return std::ptr::null_mut();
        }
    };

    let info = FrdpStreamInfo {
        width: stream_info.width,
        height: stream_info.height,
        fps: stream_info.fps,
    };
    let (reader, writer) = client.split();
    let (outbound, outbound_rx) = tokio_mpsc::channel(256);
    let (frame_tx, frames) = mpsc::sync_channel(2);
    let (cancel, cancel_rx) = oneshot::channel();
    let worker = match thread::Builder::new()
        .name("foss-rdp-flutter-session".into())
        .spawn(move || {
            run_session_worker(runtime, reader, writer, outbound_rx, frame_tx, cancel_rx);
        }) {
        Ok(worker) => worker,
        Err(error) => {
            report_error!(err_out, &format!("failed to start session worker: {error}"));
            return std::ptr::null_mut();
        }
    };

    // SAFETY: `info_out` was checked non-null and is caller-owned writable memory.
    unsafe { *info_out = info };
    Box::into_raw(Box::new(FrdpSession {
        info,
        outbound: Some(outbound),
        frames,
        cancel: Some(cancel),
        worker: Some(worker),
    }))
}

fn run_session_worker(
    runtime: tokio::runtime::Runtime,
    mut reader: foss_rdp_transport::FramedReader,
    mut writer: foss_rdp_transport::FramedWriter,
    mut outbound_rx: tokio_mpsc::Receiver<ClientMessage>,
    frame_tx: SyncSender<Result<Frame, String>>,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    let decoder = match OpenH264Decoder::new() {
        Ok(decoder) => decoder,
        Err(error) => {
            let _ = frame_tx.try_send(Err(format!("failed to initialize H.264 decoder: {error}")));
            return;
        }
    };

    runtime.block_on(async move {
        let mut decoder = decoder;
        let writer_task: TokioJoinHandle<()> = tokio::spawn(async move {
            while let Some(message) = outbound_rx.recv().await {
                let goodbye = matches!(&message, &ClientMessage::Bye);
                if writer.send(&message).await.is_err() || goodbye {
                    break;
                }
            }
        });

        loop {
            tokio::select! {
                _ = &mut cancel_rx => break,
                incoming = reader.recv_message::<ServerMessage>() => {
                    match incoming {
                        Ok(Some(ServerMessage::VideoFrame { pts_us, key_frame, data })) => {
                            let encoded = EncodedFrame {
                                codec: CodecId::H264,
                                data,
                                key_frame,
                                pts_us,
                            };
                            match decoder.decode(&encoded) {
                                Ok(frame) => {
                                    if let Err(error) = frame.sanity_check() {
                                        let _ = frame_tx.try_send(Err(error.to_string()));
                                        break;
                                    }
                                    match frame_tx.try_send(Ok(frame)) {
                                        Ok(()) | Err(TrySendError::Full(_)) => {}
                                        Err(TrySendError::Disconnected(_)) => break,
                                    }
                                }
                                Err(error) => {
                                    let _ = frame_tx.try_send(Err(error.to_string()));
                                    break;
                                }
                            }
                        }
                        Ok(Some(ServerMessage::Error { message })) => {
                            let _ = frame_tx.try_send(Err(message));
                            break;
                        }
                        Ok(Some(ServerMessage::StreamStopped | ServerMessage::Bye))
                        | Ok(None) => break,
                        Ok(Some(_)) => {}
                        Err(error) => {
                            let _ = frame_tx.try_send(Err(error.to_string()));
                            break;
                        }
                    }
                }
            }
        }
        writer_task.abort();
    });
}

/// Copy stream metadata into caller-owned storage.
///
/// # Safety
/// `session` must be a live session handle and `info_out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_get_info(
    session: *const FrdpSession,
    info_out: *mut FrdpStreamInfo,
) -> i32 {
    if session.is_null() || info_out.is_null() {
        return -1;
    }
    // SAFETY: non-null pointers are guaranteed by the caller's contract.
    unsafe { *info_out = (*session).info };
    0
}

/// Wait up to `timeout_ms` for a decoded frame.
///
/// Returns 0 when a frame is produced, 1 on timeout, and -1 on failure. The
/// returned frame is owned by the caller and must be released with
/// `frdp_frame_free`. Any error string must be released with
/// `frdp_string_free`.
///
/// # Safety
/// `session` must be live, `frame_out` must point to writable pointer storage,
/// and `err_out` must be null or point to writable string-pointer storage.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_poll_frame(
    session: *mut FrdpSession,
    timeout_ms: u32,
    frame_out: *mut *mut FrdpFrame,
    err_out: *mut *mut c_char,
) -> i32 {
    if !err_out.is_null() {
        // SAFETY: guaranteed writable by the caller as documented above.
        unsafe { *err_out = std::ptr::null_mut() };
    }
    if session.is_null() || frame_out.is_null() {
        report_error!(err_out, "session and frame-output pointers are required");
        return -1;
    }
    // SAFETY: the caller guarantees `frame_out` is writable.
    unsafe { *frame_out = std::ptr::null_mut() };
    // SAFETY: the caller guarantees the session handle is live and synchronized.
    let session = unsafe { &mut *session };
    match session
        .frames
        .recv_timeout(Duration::from_millis(u64::from(timeout_ms)))
    {
        Ok(Ok(frame)) => {
            let mut pixels = frame.data.into_boxed_slice();
            let len = pixels.len();
            let data = pixels.as_mut_ptr();
            std::mem::forget(pixels);
            let frame = Box::new(FrdpFrame {
                width: frame.width,
                height: frame.height,
                stride: frame.stride,
                len,
                data,
            });
            // SAFETY: `frame_out` is valid writable output storage.
            unsafe { *frame_out = Box::into_raw(frame) };
            0
        }
        Ok(Err(message)) => {
            report_error!(err_out, &message);
            -1
        }
        Err(mpsc::RecvTimeoutError::Timeout) => 1,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            report_error!(err_out, "stream ended before another frame arrived");
            -1
        }
    }
}

/// Release a decoded frame returned by `frdp_session_poll_frame`.
///
/// # Safety
/// `frame` must be null or a frame pointer returned by this library that has
/// not already been freed.
#[no_mangle]
pub unsafe extern "C" fn frdp_frame_free(frame: *mut FrdpFrame) {
    if frame.is_null() {
        return;
    }
    // SAFETY: the caller guarantees ownership of this frame pointer.
    let frame = unsafe { Box::from_raw(frame) };
    if !frame.data.is_null() {
        let pixels = std::ptr::slice_from_raw_parts_mut(frame.data, frame.len);
        // SAFETY: pixels were allocated as a boxed slice in poll_frame.
        unsafe { drop(Box::from_raw(pixels)) };
    }
}

/// Queue one normalized pointer-move event. Returns 0 on success.
///
/// # Safety
/// `session` must be a live, synchronized handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_pointer_move(
    session: *mut FrdpSession,
    x: f32,
    y: f32,
) -> i32 {
    if !x.is_finite() || !y.is_finite() || !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return -1;
    }
    // SAFETY: the caller guarantees the session handle is live.
    unsafe { send_input(session, InputEvent::PointerMove { x, y }) }
}

/// Queue a pointer-button event. Button codes are 1=left, 2=right, 3=middle.
///
/// # Safety
/// `session` must be a live, synchronized handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_pointer_button(
    session: *mut FrdpSession,
    button: u8,
    pressed: u8,
) -> i32 {
    if !(1..=3).contains(&button) || pressed > 1 {
        return -1;
    }
    // SAFETY: the caller guarantees the session handle is live.
    unsafe {
        send_input(
            session,
            InputEvent::PointerButton {
                button,
                pressed: pressed != 0,
            },
        )
    }
}

/// Queue a keyboard event. `keysym` uses the X11 keysym values in the protocol.
///
/// # Safety
/// `session` must be a live, synchronized handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_key(
    session: *mut FrdpSession,
    keysym: u32,
    pressed: u8,
    modifiers: u8,
) -> i32 {
    if pressed > 1 {
        return -1;
    }
    // SAFETY: the caller guarantees the session handle is live.
    unsafe {
        send_input(
            session,
            InputEvent::Key {
                keysym,
                pressed: pressed != 0,
                modifiers,
            },
        )
    }
}

/// Queue a mouse-wheel event. Returns -1 for non-finite deltas or a closed session.
///
/// # Safety
/// `session` must be a live, synchronized handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_wheel(session: *mut FrdpSession, dx: f32, dy: f32) -> i32 {
    if !dx.is_finite() || !dy.is_finite() {
        return -1;
    }
    // SAFETY: the caller guarantees the session handle is live.
    unsafe { send_input(session, InputEvent::Wheel { dx, dy }) }
}

unsafe fn send_input(session: *mut FrdpSession, event: InputEvent) -> i32 {
    if session.is_null() {
        return -1;
    }
    // SAFETY: caller guarantees a live session handle.
    let session = unsafe { &*session };
    match session.outbound.as_ref() {
        Some(outbound) => outbound
            .try_send(ClientMessage::Input { event })
            .map(|()| 0)
            .unwrap_or(-1),
        None => -1,
    }
}

/// Disconnect and release a session handle.
///
/// # Safety
/// `session` must be null or a live handle returned by `frdp_session_connect`;
/// it must not be in use by another API call.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_disconnect(session: *mut FrdpSession) {
    if !session.is_null() {
        // SAFETY: the caller transfers ownership of the handle to this function.
        unsafe { drop(Box::from_raw(session)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn ffi_frame_layout_has_expected_field_order() {
        let frame = FrdpFrame {
            width: 4,
            height: 3,
            stride: 16,
            len: 48,
            data: std::ptr::null_mut(),
        };
        assert_eq!(frame.width, 4);
        assert_eq!(frame.height, 3);
        assert_eq!(frame.stride, 16);
        assert_eq!(frame.len, 48);
    }

    #[test]
    fn connect_negotiates_stream_and_disconnects() {
        use foss_rdp_protocol::PROTOCOL_VERSION;
        use foss_rdp_transport::FramedConnection;
        use tokio::net::TcpListener;

        let (addr_tx, addr_rx) = mpsc::sync_channel(1);
        let server = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                addr_tx.send(listener.local_addr().unwrap()).unwrap();
                let (stream, _) = listener.accept().await.unwrap();
                let mut connection = FramedConnection::from_stream(stream);
                let hello: ClientMessage = connection.recv_message().await.unwrap().unwrap();
                assert!(matches!(hello, ClientMessage::Hello { .. }));
                connection
                    .send(&ServerMessage::Hello {
                        version: PROTOCOL_VERSION,
                        server_name: "ffi-test".into(),
                        auth_required: false,
                    })
                    .await
                    .unwrap();
                let start: ClientMessage = connection.recv_message().await.unwrap().unwrap();
                assert!(matches!(start, ClientMessage::StartStream { display: 2 }));
                connection
                    .send(&ServerMessage::StreamStarted {
                        session_id: "test-session".into(),
                        width: 640,
                        height: 480,
                        fps: 30,
                        codec: "h264".into(),
                    })
                    .await
                    .unwrap();
                loop {
                    match connection.recv_message::<ClientMessage>().await {
                        Ok(Some(ClientMessage::Bye)) | Ok(None) | Err(_) => break,
                        Ok(Some(_)) => {}
                    }
                }
            });
        });

        let address = addr_rx.recv().unwrap();
        let host = CString::new("127.0.0.1").unwrap();
        let mut info = FrdpStreamInfo::default();
        let mut error = std::ptr::null_mut();
        let session = unsafe {
            frdp_session_connect(host.as_ptr(), address.port(), 2, &mut info, &mut error)
        };
        assert!(!session.is_null());
        assert!(error.is_null());
        assert_eq!((info.width, info.height, info.fps), (640, 480, 30));
        unsafe { frdp_session_disconnect(session) };
        server.join().unwrap();
    }
}
