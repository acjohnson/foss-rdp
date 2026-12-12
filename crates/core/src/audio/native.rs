//! Small dynamically loaded libpulse ABI surface. All objects stay on one owner
//! thread; mainloop iteration never blocks. No system libpulse development files.
use super::AUDIO_PACKET_BYTES;
use libloading::Library;
use std::{
    ffi::{c_char, c_int, c_void, CString},
    io, ptr,
    time::{Duration, Instant},
};

type Ptr = *mut c_void;
// Apply fragsize/tlength to the device as well as the per-stream queue. Without
// this flag a source may deliver multi-second bursts into a short record queue.
const ADJUST_LATENCY: c_int = 0x2000;
const STREAM_TIMING: c_int = 0x0002 | 0x0008; // INTERPOLATE_TIMING | AUTO_TIMING_UPDATE

fn capture_time(now: u64, latency: Option<i64>, peek_offset: usize) -> Option<u64> {
    let offset = peek_offset as i128 * 1_000_000 / 192_000;
    u64::try_from(now as i128 - latency? as i128 + offset).ok()
}

fn signed_latency(value: u64, negative: bool) -> i64 {
    let value = if negative {
        -(value as i128)
    } else {
        value as i128
    };
    value.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}
#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}
macro_rules! api {
    ($($name:ident: $ty:ty),* $(,)?) => {
        struct Api { $($name: $ty,)* _library: Library }
        impl Api {
            fn load() -> io::Result<Self> {
                // SAFETY: load the system ABI by its stable SONAME. Symbols below
                // have the signatures specified by the public PulseAudio C API.
                unsafe {
                    let library = Library::new("libpulse.so.0").map_err(|e| io::Error::other(format!("native audio needs libpulse.so.0 (libpulse0 on Debian/Ubuntu): {e}")))?;
                    Ok(Self { $($name: *library.get::<$ty>(concat!(stringify!($name), "\0").as_bytes()).map_err(io::Error::other)?,)* _library: library })
                }
            }
        }
    }
}
api! {
    pa_mainloop_new: unsafe extern "C" fn() -> Ptr,
    pa_mainloop_get_api: unsafe extern "C" fn(Ptr) -> Ptr,
    pa_mainloop_iterate: unsafe extern "C" fn(Ptr, c_int, *mut c_int) -> c_int,
    pa_mainloop_free: unsafe extern "C" fn(Ptr),
    pa_context_new: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    pa_context_connect: unsafe extern "C" fn(Ptr, *const c_char, c_int, Ptr) -> c_int,
    pa_context_get_state: unsafe extern "C" fn(Ptr) -> c_int,
    pa_context_errno: unsafe extern "C" fn(Ptr) -> c_int,
    pa_strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    pa_context_disconnect: unsafe extern "C" fn(Ptr),
    pa_context_unref: unsafe extern "C" fn(Ptr),
    pa_stream_new: unsafe extern "C" fn(Ptr, *const c_char, *const SampleSpec, Ptr) -> Ptr,
    pa_stream_connect_playback: unsafe extern "C" fn(Ptr, *const c_char, *const BufferAttr, c_int, Ptr, Ptr) -> c_int,
    pa_stream_connect_record: unsafe extern "C" fn(Ptr, *const c_char, *const BufferAttr, c_int) -> c_int,
    pa_stream_get_state: unsafe extern "C" fn(Ptr) -> c_int,
    pa_stream_get_time: unsafe extern "C" fn(Ptr, *mut u64) -> c_int,
    pa_stream_get_latency: unsafe extern "C" fn(Ptr, *mut u64, *mut c_int) -> c_int,
    pa_stream_writable_size: unsafe extern "C" fn(Ptr) -> usize,
    pa_stream_write: unsafe extern "C" fn(Ptr, *const c_void, usize, Option<unsafe extern "C" fn(Ptr)>, i64, c_int) -> c_int,
    pa_stream_peek: unsafe extern "C" fn(Ptr, *mut *const c_void, *mut usize) -> c_int,
    pa_stream_drop: unsafe extern "C" fn(Ptr) -> c_int,
    pa_stream_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    pa_stream_unref: unsafe extern "C" fn(Ptr),
}

pub(super) struct Stream {
    api: Api,
    mainloop: Ptr,
    context: Ptr,
    stream: Ptr,
    monitor: Option<CString>,
    started: Instant,
    ready: bool,
    peek_offset: usize,
}
// SAFETY: libpulse's non-threaded mainloop permits moving ownership between
// threads, but not concurrent access. Every operation requires &mut self and no
// callbacks or pointers escape this owner. Shared engine access is mutex-guarded.
unsafe impl Send for Stream {}
impl Stream {
    pub fn open(monitor: Option<&str>) -> io::Result<Self> {
        let api = Api::load()?;
        let monitor = monitor
            .map(CString::new)
            .transpose()
            .map_err(io::Error::other)?;
        // SAFETY: all native allocations are checked before use and owned by
        // Stream, whose Drop releases in reverse order, including error paths.
        unsafe {
            let mainloop = (api.pa_mainloop_new)();
            if mainloop.is_null() {
                return Err(io::Error::other("audio mainloop allocation failed"));
            }
            let mut owner = Self {
                api,
                mainloop,
                context: ptr::null_mut(),
                stream: ptr::null_mut(),
                monitor,
                started: Instant::now(),
                ready: false,
                peek_offset: 0,
            };
            owner.context = (owner.api.pa_context_new)(
                (owner.api.pa_mainloop_get_api)(mainloop),
                c"foss-rdp".as_ptr(),
            );
            if owner.context.is_null() {
                return Err(io::Error::other("audio context allocation failed"));
            }
            // NOAUTOSPAWN: do not start a replacement daemon; use the desktop's
            // Pulse-compatible service and respect PULSE_SERVER/PULSE_SINK.
            if (owner.api.pa_context_connect)(owner.context, ptr::null(), 1, ptr::null_mut()) < 0 {
                return Err(owner.error());
            }
            owner.poll()?;
            Ok(owner)
        }
    }
    fn error(&self) -> io::Error {
        // SAFETY: context is live; pa_strerror returns a static NUL-terminated string.
        unsafe {
            let message =
                std::ffi::CStr::from_ptr((self.api.pa_strerror)((self.api.pa_context_errno)(
                    self.context,
                )))
                .to_string_lossy();
            io::Error::other(format!("native Pulse audio: {message}; check the user PulseAudio or pipewire-pulse service"))
        }
    }
    pub fn poll(&mut self) -> io::Result<()> {
        // SAFETY: unique owner, live mainloop/context, nonblocking iteration;
        // stream is only used after allocation and state validation.
        unsafe {
            for _ in 0..8 {
                let result = (self.api.pa_mainloop_iterate)(self.mainloop, 0, ptr::null_mut());
                if result < 0 {
                    return Err(self.error());
                }
                if result == 0 {
                    break;
                }
            }
            match (self.api.pa_context_get_state)(self.context) {
                5 | 6 => return Err(self.error()),
                4 if self.stream.is_null() => {
                    let spec = SampleSpec {
                        format: 3,
                        rate: 48000,
                        channels: 2,
                    }; // PA_SAMPLE_S16LE
                    self.stream = (self.api.pa_stream_new)(
                        self.context,
                        c"remote system output".as_ptr(),
                        &spec,
                        ptr::null_mut(),
                    );
                    if self.stream.is_null() {
                        return Err(self.error());
                    }
                    let attr = BufferAttr {
                        maxlength: (AUDIO_PACKET_BYTES * 5) as u32,
                        tlength: (AUDIO_PACKET_BYTES * 2) as u32,
                        prebuf: u32::MAX,
                        minreq: AUDIO_PACKET_BYTES as u32,
                        fragsize: AUDIO_PACKET_BYTES as u32,
                    };
                    let result = if let Some(monitor) = &self.monitor {
                        (self.api.pa_stream_connect_record)(
                            self.stream,
                            monitor.as_ptr(),
                            &attr,
                            ADJUST_LATENCY | STREAM_TIMING,
                        )
                    } else {
                        (self.api.pa_stream_connect_playback)(
                            self.stream,
                            ptr::null(),
                            &attr,
                            ADJUST_LATENCY | STREAM_TIMING,
                            ptr::null_mut(),
                            ptr::null_mut(),
                        )
                    };
                    if result < 0 {
                        return Err(self.error());
                    }
                }
                _ => {}
            }
            if !self.stream.is_null() {
                match (self.api.pa_stream_get_state)(self.stream) {
                    2 => self.ready = true,
                    3 | 4 => return Err(self.error()),
                    _ => {}
                }
            }
        }
        if !self.ready && self.started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "native audio connection timed out; check the user PulseAudio or pipewire-pulse service"));
        }
        Ok(())
    }
    /// Server-estimated, interpolated stream clock/latency, NOT a physical
    /// speaker timestamp. Timing may be unavailable during startup/underrun.
    pub fn timing(&mut self) -> (Option<u64>, Option<i64>) {
        if !self.ready {
            return (None, None);
        }
        // SAFETY: unique owner and ready stream, correctly sized
        // output pointers. NODATA is normal; never substitute zero as a sample.
        unsafe {
            let mut time = 0;
            let mut latency = 0;
            let mut negative = 0;
            let time = ((self.api.pa_stream_get_time)(self.stream, &mut time) == 0).then_some(time);
            let latency =
                ((self.api.pa_stream_get_latency)(self.stream, &mut latency, &mut negative) == 0)
                    .then(|| signed_latency(latency, negative != 0));
            (time, latency)
        }
    }
    /// Estimate the time of the next unconsumed sample, accounting for a
    /// partially consumed peek block. Capture latency includes the native read
    /// queue but not this owner-local offset. Invalid/early timing stays absent.
    pub fn capture_sample_time(&mut self) -> Option<u64> {
        let (_, latency) = self.timing();
        capture_time(crate::capture::now_us(), latency, self.peek_offset)
    }
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.ready {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // SAFETY: ready playback stream; pa_stream_write copies bytes when the
        // free callback is NULL. Writes remain stereo sample-frame aligned.
        unsafe {
            let available = (self.api.pa_stream_writable_size)(self.stream);
            if available == usize::MAX {
                return Err(self.error());
            }
            let count = bytes.len().min(available) / 4 * 4;
            if count == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if (self.api.pa_stream_write)(self.stream, bytes.as_ptr().cast(), count, None, 0, 0) < 0
            {
                return Err(self.error());
            }
            Ok(count)
        }
    }
    pub fn read(&mut self, bytes: &mut Vec<u8>) -> io::Result<()> {
        if !self.ready {
            return Ok(());
        }
        // SAFETY: peek storage belongs to libpulse until drop. Only the copied
        // bounded segment escapes. A NULL data pointer with length is a hole
        // (silence), not a microphone fallback. Keep offset across packet reads.
        unsafe {
            let mut data = ptr::null();
            let mut length = 0;
            if (self.api.pa_stream_peek)(self.stream, &mut data, &mut length) < 0 {
                return Err(self.error());
            }
            if length == 0 {
                return Ok(());
            }
            if self.peek_offset > length || length > 1024 * 1024 {
                return Err(io::Error::other("invalid native audio capture buffer"));
            }
            let count = (length - self.peek_offset).min(AUDIO_PACKET_BYTES - bytes.len());
            if data.is_null() {
                bytes.resize(bytes.len() + count, 0);
            } else {
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    data.cast::<u8>().add(self.peek_offset),
                    count,
                ));
            }
            self.peek_offset += count;
            if self.peek_offset == length {
                if (self.api.pa_stream_drop)(self.stream) < 0 {
                    return Err(self.error());
                }
                self.peek_offset = 0;
            }
            Ok(())
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: unique ownership; release streams before their context and
        // mainloop. The dynamically loaded library outlives all these calls.
        unsafe {
            if !self.stream.is_null() {
                (self.api.pa_stream_disconnect)(self.stream);
                (self.api.pa_stream_unref)(self.stream);
            }
            if !self.context.is_null() {
                (self.api.pa_context_disconnect)(self.context);
                (self.api.pa_context_unref)(self.context);
            }
            (self.api.pa_mainloop_free)(self.mainloop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_timestamp_accounts_for_latency_and_consumed_peek_offset() {
        assert_eq!(capture_time(1_000_000, Some(40_000), 0), Some(960_000));
        assert_eq!(capture_time(1_000_000, Some(40_000), 1920), Some(970_000));
        assert_eq!(capture_time(100, Some(1000), 0), None);
        assert_eq!(capture_time(100, None, 0), None);
        assert_eq!(capture_time(u64::MAX, Some(-1), 0), None);
        assert_eq!(capture_time(1000, Some(-100), 0), Some(1100));
    }
    #[test]
    fn native_latency_sign_and_extremes_are_preserved() {
        assert_eq!(signed_latency(123, false), 123);
        assert_eq!(signed_latency(123, true), -123);
        assert_eq!(signed_latency(u64::MAX, false), i64::MAX);
        assert_eq!(signed_latency(u64::MAX, true), i64::MIN);
        assert_eq!(signed_latency(0, true), 0);
    }
}
