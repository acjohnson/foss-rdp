//! Streaming session API exported to the Flutter client through C ABI.

use crate::write_error;
use foss_rdp_client::{
    live::{mailbox::Poll, LiveSession, Options},
    Client,
};
use foss_rdp_protocol::InputEvent;
#[cfg(test)]
use foss_rdp_protocol::{ClientMessage, ServerMessage};
use std::ffi::CStr;
use std::os::raw::c_char;
use std::time::Duration;
#[cfg(test)]
use std::{sync::mpsc, thread, time::Instant};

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
    live: LiveSession,
    #[cfg(all(
        feature = "desktop-clipboard",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    desktop_clipboard: Option<foss_rdp_client::viewer_clipboard::ViewerClipboard>,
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
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report_error!(err_out, &format!("failed to start async runtime: {error}"));
            return std::ptr::null_mut();
        }
    };
    // Read once so the reconnect path inside `LiveSession` reuses the token the
    // stream was opened with, not whatever the host application sets later.
    let auth_token = crate::auth_token();
    let connected = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(45), async {
            let mut client = Client::connect_with_auth(
                &addr,
                "foss-rdp-flutter",
                auth_token.as_deref().map(|token| token.expose()),
            )
            .await?;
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
    let live = match LiveSession::start(
        runtime,
        client,
        stream_info,
        Options {
            recording: None,
            address: addr,
            name: "foss-rdp-flutter".into(),
            display,
            timeout: Duration::from_secs(45),
            auth_token,
        },
    ) {
        Ok(live) => live,
        Err(error) => {
            report_error!(err_out, &error.to_string());
            return std::ptr::null_mut();
        }
    };
    // SAFETY: caller provides writable output storage.
    unsafe { *info_out = info };
    Box::into_raw(Box::new(FrdpSession {
        live,
        #[cfg(all(
            feature = "desktop-clipboard",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        desktop_clipboard: None,
    }))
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
    let info = unsafe { &*session }
        .live
        .status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .info
        .clone();
    unsafe {
        *info_out = FrdpStreamInfo {
            width: info.width,
            height: info.height,
            fps: info.fps,
        }
    };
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
        .live
        .frames
        .poll(Duration::from_millis(u64::from(timeout_ms)))
    {
        Poll::Frame(queued) => {
            {
                let mut stats = session
                    .live
                    .metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                stats.polled += 1;
                stats.queue_residence.observe(queued.queued_at.elapsed());
            }
            let frame = queued.frame;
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
        Poll::Error(message) => {
            report_error!(err_out, &message);
            -1
        }
        Poll::Timeout => 1,
        Poll::Closed => {
            report_error!(err_out, "stream ended before another frame arrived");
            -1
        }
    }
}

/// Return an owned JSON snapshot of client-local timing/counters, or null.
/// Free it with `frdp_string_free`. No server-clock or screen data is included.
///
/// # Safety
/// `session` must be null or a live synchronized session, never raced with disconnect.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_metrics_json(session: *const FrdpSession) -> *mut c_char {
    if session.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: caller guarantees a live synchronized handle.
    let session = unsafe { &*session };
    let value = session.live.snapshot();
    std::ffi::CString::new(value.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Enable/disable negotiated Linux system-output playback (enabled by default). Returns -1 if unavailable/queue full.
/// Server may disable audio. Missing/unsupported capability remains video-only.
/// # Safety
/// Session must be live, synchronized and not raced with disconnect.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_set_audio(session: *mut FrdpSession, enabled: u8) -> i32 {
    if session.is_null() {
        return -1;
    }
    // SAFETY: caller guarantees a live synchronized session.
    let session = unsafe { &*session };
    if session.live.set_audio(enabled != 0) {
        0
    } else {
        -1
    }
}

/// Clipboard capability flags: bit 0 supported, bit 1 mutually enabled.
/// # Safety
/// `session` must be null or a synchronized live session handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_clipboard_flags(session: *const FrdpSession) -> u8 {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return 0;
    };
    u8::from(session.live.clipboard_supported()) | (u8::from(session.live.clipboard_active()) << 1)
}

/// Pump the native desktop clipboard worker. Returns 1 if the desktop
/// backend handles this session, 0 if the caller should use a text fallback.
///
/// # Safety
/// `session` must be null or a live session. Calls must be serialized with
/// other operations on the session, including disconnect.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_desktop_clipboard_tick(
    session: *mut FrdpSession,
    wanted: u8,
) -> u8 {
    #[cfg(all(
        feature = "desktop-clipboard",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    {
        use foss_rdp_client::viewer_clipboard::ViewerClipboard;
        // SAFETY: the caller serializes access to the live session.
        let Some(session) = (unsafe { session.as_mut() }) else {
            return 0;
        };
        if wanted == 0 && session.desktop_clipboard.is_none() {
            return 0;
        }
        let clipboard = session
            .desktop_clipboard
            .get_or_insert_with(|| ViewerClipboard::new(true));
        if !clipboard.available() {
            return 0;
        }
        let (generation, connected) = {
            let status = session
                .live
                .status
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (status.generation, status.phase == "connected")
        };
        clipboard.set_wanted(&session.live, wanted != 0);
        clipboard.tick(&session.live, generation, connected);
        1
    }
    #[cfg(not(all(
        feature = "desktop-clipboard",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    {
        let _ = (session, wanted);
        0
    }
}

/// Set clipboard consent for the current stream. Returns -1 if unavailable.
/// # Safety
/// `session` must be null or a synchronized live session handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_set_clipboard(
    session: *const FrdpSession,
    enabled: u8,
) -> i32 {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return -1;
    };
    if session.live.set_clipboard(enabled != 0) {
        0
    } else {
        -1
    }
}

/// Observe local UTF-8 text. Returns 1 if queued, 0 for no change or inactive
/// sync, and -1 for invalid arguments. No ownership is transferred.
/// # Safety
/// `session` must be null or a synchronized live session handle. `data` must
/// point to `len` readable bytes for the duration of the call; null is only
/// permitted for empty text.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_observe_clipboard(
    session: *const FrdpSession,
    data: *const u8,
    len: usize,
) -> i32 {
    use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};

    let Some(session) = (unsafe { session.as_ref() }) else {
        return -1;
    };
    if len > MAX_TEXT_BYTES || (len != 0 && data.is_null()) {
        return -1;
    }
    let bytes = if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data, len) }
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return -1;
    };
    let Ok(text) = ClipboardText::try_from(text.to_owned()) else {
        return -1;
    };
    i32::from(session.live.observe_clipboard(text))
}

/// Reserve the latest remote clipboard write. Returns an owned UTF-8 string
/// (free with `frdp_string_free`) or null. Complete a non-null result with
/// `frdp_session_finish_clipboard`, even when the platform write fails.
/// # Safety
/// `session` must be null or a synchronized live session handle. Both output
/// pointers must be valid, separate writable `u64` locations, or null.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_take_clipboard(
    session: *const FrdpSession,
    generation: *mut u64,
    delivery_id: *mut u64,
) -> *mut c_char {
    if generation.is_null() || delivery_id.is_null() {
        return std::ptr::null_mut();
    }
    let Some(session) = (unsafe { session.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let Some((epoch, id, text)) = session.live.take_clipboard() else {
        return std::ptr::null_mut();
    };
    let Ok(text) = std::ffi::CString::new(String::from(text)) else {
        session.live.finish_clipboard(epoch, id, false);
        return std::ptr::null_mut();
    };
    unsafe {
        generation.write(epoch);
        delivery_id.write(id);
    }
    text.into_raw()
}

/// Complete a reserved remote clipboard write.
/// # Safety
/// `session` must be null or a synchronized live session handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_finish_clipboard(
    session: *const FrdpSession,
    generation: u64,
    delivery_id: u64,
    written: u8,
) {
    if let Some(session) = unsafe { session.as_ref() } {
        session
            .live
            .finish_clipboard(generation, delivery_id, written != 0);
    }
}

/// Negotiate rich clipboard formats for a native mobile clipboard adapter.
/// # Safety
/// `session` must be null or a synchronized live session handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_set_rich_clipboard(
    session: *const FrdpSession,
    enabled: u8,
) -> i32 {
    match unsafe { session.as_ref() } {
        Some(session)
            if session
                .live
                .set_clipboard_formats(enabled != 0, enabled != 0) =>
        {
            0
        }
        _ => -1,
    }
}

/// Observe a packed clipboard item: empty for no selection, 1 followed by
/// a big-endian u32 text length, UTF-8 text and optional HTML, or 2 followed by PNG.
/// # Safety
/// `session` must be null or a synchronized live session handle. `data` must
/// point to `len` readable bytes unless `len` is zero.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_observe_rich_clipboard(
    session: *const FrdpSession,
    data: *const u8,
    len: usize,
    explicit: u8,
) -> i32 {
    use foss_rdp_protocol::clipboard::{ClipboardText, TextItem, MAX_TEXT_BYTES};
    use foss_rdp_protocol::clipboard_html::sanitize_fragment;
    use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};

    let Some(session) = (unsafe { session.as_ref() }) else {
        return -1;
    };
    if len == 0 {
        session.live.observe_clipboard_png(None);
        return 0;
    }
    if data.is_null() || len > MAX_PNG_BYTES + 1 {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    match bytes {
        [2, png @ ..] if decode_clipboard_png(png).is_ok() => {
            if explicit != 0 {
                return i32::from(session.live.send_clipboard_png(png.to_vec()));
            }
            session.live.observe_clipboard_png(Some(png.to_vec()));
            0
        }
        [1, a, b, c, d, body @ ..] => {
            let boundary = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
            let Some((text, html)) = body.split_at_checked(boundary) else {
                return -1;
            };
            if text.len() > MAX_TEXT_BYTES || html.len() > MAX_TEXT_BYTES {
                return -1;
            }
            let Some(text) = std::str::from_utf8(text)
                .ok()
                .and_then(|text| ClipboardText::try_from(text.to_owned()).ok())
            else {
                return -1;
            };
            let html = (!html.is_empty())
                .then(|| std::str::from_utf8(html).ok())
                .flatten()
                .and_then(|html| sanitize_fragment(html).ok())
                .and_then(|html| ClipboardText::try_from(html).ok());
            session.live.observe_clipboard_png(None);
            let item = TextItem { text, html };
            if explicit != 0 {
                i32::from(session.live.send_clipboard_item(item))
            } else {
                i32::from(session.live.observe_clipboard_item(item))
            }
        }
        _ => -1,
    }
}

/// Reserve the next remote PNG or text item in the packed clipboard format.
/// Free a returned allocation with `frdp_clipboard_bytes_free` and acknowledge
/// the write with `frdp_session_finish_rich_clipboard`.
/// # Safety
/// `session` must be null or a synchronized live session handle. `length`,
/// `generation`, and `delivery_id` must be separate writable outputs or null.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_take_rich_clipboard(
    session: *const FrdpSession,
    length: *mut usize,
    generation: *mut u64,
    delivery_id: *mut u64,
) -> *mut u8 {
    if length.is_null() || generation.is_null() || delivery_id.is_null() {
        return std::ptr::null_mut();
    }
    let Some(session) = (unsafe { session.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let (epoch, id, bytes) = if let Some((epoch, id, png)) = session.live.take_clipboard_png() {
        if foss_rdp_protocol::clipboard_png::decode_clipboard_png(&png).is_err() {
            session.live.finish_clipboard_png(epoch, id, false);
            return std::ptr::null_mut();
        }
        let mut bytes = Vec::with_capacity(1 + png.len());
        bytes.push(2);
        bytes.extend(png);
        (epoch, id, bytes)
    } else if let Some((epoch, id, item)) = session.live.take_clipboard_item() {
        let text = String::from(item.text);
        let html = item.html.and_then(|html| {
            foss_rdp_protocol::clipboard_html::sanitize_fragment(&String::from(html)).ok()
        });
        let mut bytes = Vec::with_capacity(5 + text.len() + html.as_ref().map_or(0, String::len));
        bytes.push(1);
        bytes.extend_from_slice(&(text.len() as u32).to_be_bytes());
        bytes.extend(text.into_bytes());
        if let Some(html) = html {
            bytes.extend(html.into_bytes());
        }
        (epoch, id, bytes)
    } else {
        return std::ptr::null_mut();
    };
    let bytes = bytes.into_boxed_slice();
    unsafe {
        length.write(bytes.len());
        generation.write(epoch);
        delivery_id.write(id);
    }
    Box::into_raw(bytes).cast::<u8>()
}

/// Free a packed clipboard item returned by `frdp_session_take_rich_clipboard`.
/// # Safety
/// `data` must be null or the original, not-yet-freed pointer with its exact length.
#[no_mangle]
pub unsafe extern "C" fn frdp_clipboard_bytes_free(data: *mut u8, length: usize) {
    if !data.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                data, length,
            )))
        };
    }
}

/// Complete a reserved native clipboard write. `kind` is 1 for text, 2 for PNG.
/// # Safety
/// `session` must be null or a synchronized live session handle.
#[no_mangle]
pub unsafe extern "C" fn frdp_session_finish_rich_clipboard(
    session: *const FrdpSession,
    generation: u64,
    delivery_id: u64,
    kind: u8,
    written: u8,
) {
    if let Some(session) = unsafe { session.as_ref() } {
        match kind {
            1 => session
                .live
                .finish_clipboard(generation, delivery_id, written != 0),
            2 => session
                .live
                .finish_clipboard_png(generation, delivery_id, written != 0),
            _ => {}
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
    if session.live.input(event) {
        0
    } else {
        -1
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
                        audio: None,
                        resumption: None,
                        clipboard: None,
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
                use foss_rdp_core::capture::{Frame, PixelFormat};
                use foss_rdp_core::codec::{OpenH264Encoder, VideoEncoder};
                let mut encoder = OpenH264Encoder::new(30, 4_000_000).unwrap();
                for i in 0..16 {
                    let pixel = if i % 2 == 0 {
                        [0, 0, 255, 255]
                    } else {
                        [255, 0, 0, 255]
                    };
                    let frame = Frame {
                        width: 64,
                        height: 48,
                        stride: 256,
                        format: PixelFormat::Bgra8,
                        data: pixel.repeat(64 * 48),
                        timestamp_us: i,
                    };
                    let encoded = encoder.encode(&frame).unwrap().unwrap();
                    connection
                        .send(&ServerMessage::VideoFrame {
                            pts_us: i,
                            key_frame: encoded.key_frame,
                            data: encoded.data,
                        })
                        .await
                        .unwrap();
                }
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
        // An old/video-only Hello must never receive even StopAudio controls.
        assert_eq!(unsafe { frdp_session_set_audio(session, 1) }, -1);
        assert_eq!(unsafe { frdp_session_set_audio(session, 0) }, -1);
        assert_eq!(unsafe { frdp_session_clipboard_flags(session) }, 0);
        assert_eq!(unsafe { frdp_session_set_clipboard(session, 1) }, -1);
        assert_eq!(
            unsafe { frdp_session_observe_clipboard(session, b"text".as_ptr(), 4) },
            0
        );
        assert_eq!(
            unsafe { frdp_session_observe_clipboard(session, [0xff].as_ptr(), 1) },
            -1
        );
        assert!(error.is_null());
        assert_eq!((info.width, info.height, info.fps), (640, 480, 30));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let done = {
                let stats = unsafe { &*session }.live.metrics.lock().unwrap();
                stats.decoded == 16 && stats.superseded == 15
            };
            if done {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "native decoder did not process all ordered frames"
            );
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(20));
        let mut frame = std::ptr::null_mut();
        assert_eq!(
            unsafe { frdp_session_poll_frame(session, 0, &mut frame, &mut error) },
            0
        );
        assert!(!frame.is_null());
        let pixel = unsafe { std::slice::from_raw_parts((*frame).data, (*frame).len) };
        assert!(
            pixel[2] > 180 && pixel[0] < 80,
            "latest decoded image must be blue"
        );
        unsafe { frdp_frame_free(frame) };
        let snapshot = unsafe { frdp_session_metrics_json(session) };
        assert!(!snapshot.is_null());
        let stats: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(snapshot) }.to_str().unwrap()).unwrap();
        unsafe { crate::frdp_string_free(snapshot) };
        assert_eq!(stats["decoded_frames"], 16);
        assert_eq!(stats["decoded_frames_superseded"], 15);
        assert_eq!(stats["polled_frames"], 1);
        assert_eq!(stats["decode"]["samples"], 16);
        assert!(stats["decoded_queue_residence"]["max_us"].as_u64().unwrap() >= 10_000);
        assert!(unsafe { frdp_session_metrics_json(std::ptr::null()) }.is_null());
        unsafe { frdp_session_disconnect(session) };
        server.join().unwrap();
    }
}
