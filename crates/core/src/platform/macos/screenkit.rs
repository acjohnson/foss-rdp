//! Public-API ScreenCaptureKit bridge. Runtime-loaded so absence on older or
//! compatibility runtimes is a hard, explicit error rather than a fake stream.
use super::capture;
use crate::capture::{now_us, Capture, CaptureError, Frame, PixelFormat, WaylandMonitor};
use std::{ffi::c_void, ptr::NonNull};
extern "C" {
    fn foss_sck_available(audio: i32) -> i32;
    fn foss_sck_open(display: u32, audio: i32) -> *mut c_void;
    fn foss_sck_clock_us() -> u64;
    fn foss_sck_video(
        handle: *mut c_void,
        previous: u64,
        force: i32,
        timeout: u32,
        pixels: *mut *mut u8,
        width: *mut u32,
        height: *mut u32,
        length: *mut usize,
        generation: *mut u64,
        timestamp: *mut u64,
    ) -> i32;
    fn foss_sck_audio(handle: *mut c_void, packet: *mut u8) -> i32;
    fn foss_sck_free(pixels: *mut c_void);
    fn foss_sck_close(handle: *mut c_void);
}
struct Handle(NonNull<c_void>);
// The bridge serializes native callbacks and reads with NSCondition. Ownership
// moves to one server worker; no Rust reference is retained by Objective-C.
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            foss_sck_close(self.0.as_ptr());
        }
    }
}
impl Handle {
    fn open(display: u32, audio: bool) -> Result<Self, CaptureError> {
        capture::permission()?;
        if unsafe { foss_sck_available(i32::from(audio)) } == 0 {
            return Err(CaptureError::Failed(
                "ScreenCaptureKit runtime unavailable (audio requires macOS 13+)".into(),
            ));
        }
        NonNull::new(unsafe { foss_sck_open(display, i32::from(audio)) }).map(Self)
            .ok_or_else(|| CaptureError::Failed("ScreenCaptureKit startup failed or timed out; authorize Screen Recording locally".into()))
    }
}
pub(super) struct ScreenCapture {
    handle: Handle,
    display: u32,
    dimensions: (u32, u32),
    geometry: [f64; 4],
    pending: Option<Frame>,
    generation: u64,
    native_origin: u64,
    rust_origin: u64,
}
impl ScreenCapture {
    pub(super) fn open(index: u32) -> Result<Self, CaptureError> {
        let display = capture::display_id(index)?;
        let native_origin = unsafe { foss_sck_clock_us() };
        let rust_origin = now_us();
        let mut capture = Self {
            handle: Handle::open(display, false)?,
            display,
            dimensions: (0, 0),
            geometry: capture::display_state(display)?,
            pending: None,
            generation: 0,
            native_origin,
            rust_origin,
        };
        let first = capture.capture()?;
        capture.pending = Some(first);
        Ok(capture)
    }
}
impl ScreenCapture {
    fn read(&mut self, force: bool, timeout: u32) -> Result<Option<Frame>, CaptureError> {
        capture::validate_display(self.display, self.geometry)?;
        if let Some(frame) = self.pending.take() {
            return Ok(Some(frame));
        }
        let mut pixels = std::ptr::null_mut();
        let (mut width, mut height, mut length) = (0, 0, 0);
        let (mut generation, mut timestamp) = (0, 0);
        let result = unsafe {
            foss_sck_video(
                self.handle.0.as_ptr(),
                self.generation,
                i32::from(force),
                timeout,
                &mut pixels,
                &mut width,
                &mut height,
                &mut length,
                &mut generation,
                &mut timestamp,
            )
        };
        struct Buffer(*mut u8);
        impl Drop for Buffer {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe {
                        foss_sck_free(self.0.cast());
                    }
                }
            }
        }
        let pixels = Buffer(pixels);
        if result == 0 {
            return Ok(None);
        }
        let layout = crate::platform::macos_frame::packed_layout(width as usize, height as usize);
        if result != 1
            || pixels.0.is_null()
            || !matches!(layout, Ok((_, _, _, bytes)) if bytes == length)
        {
            return Err(CaptureError::DisplayUnavailable(
                "ScreenCaptureKit stopped, timed out, or returned invalid frame geometry".into(),
            ));
        }
        let stride = width as usize * 4;
        let data = unsafe { std::slice::from_raw_parts(pixels.0, length) }.to_vec();
        capture::validate_display(self.display, self.geometry)?;
        self.dimensions = (width, height);
        self.generation = generation;
        Ok(Some(Frame {
            width,
            height,
            stride,
            data,
            format: PixelFormat::Bgra8,
            timestamp_us: self
                .rust_origin
                .saturating_add(timestamp.saturating_sub(self.native_origin)),
        }))
    }
}
impl Capture for ScreenCapture {
    fn backend_name(&self) -> &'static str {
        "screenkit"
    }
    fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }
    fn wayland_monitor(&self) -> Option<WaylandMonitor> {
        capture::monitor(self.display)
    }
    fn capture(&mut self) -> Result<Frame, CaptureError> {
        self.read(true, 5000)?.ok_or_else(|| {
            CaptureError::DisplayUnavailable("ScreenCaptureKit produced no initial frame".into())
        })
    }
    fn capture_if_changed(&mut self, force: bool) -> Result<Option<Frame>, CaptureError> {
        self.read(force, 20)
    }
}
pub struct CapturedAudio {
    pub data: Vec<u8>,
    pub sample_time_us: Option<u64>,
}
pub struct SystemAudioCapture {
    handle: Handle,
}
/// Availability does not request permission or open any capture stream.
pub fn audio_available() -> bool {
    unsafe { foss_sck_available(1) != 0 }
}
impl SystemAudioCapture {
    pub fn open() -> Result<Self, CaptureError> {
        let display = capture::display_id(0)?;
        Ok(Self {
            handle: Handle::open(display, true)?,
        })
    }
    pub fn read_packet(&mut self) -> Result<Option<CapturedAudio>, CaptureError> {
        capture::permission()?;
        let mut data = vec![0u8; foss_rdp_protocol::audio::AUDIO_PACKET_BYTES];
        match unsafe { foss_sck_audio(self.handle.0.as_ptr(), data.as_mut_ptr()) } {
            1 => Ok(Some(CapturedAudio {
                data,
                sample_time_us: None,
            })),
            0 => Ok(None),
            _ => Err(CaptureError::Failed(
                "ScreenCaptureKit system-output audio stopped".into(),
            )),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unapproved_screenkit_and_audio_fail_before_native_startup() {
        if std::env::var_os("FOSS_RDP_TEST_CAPTURE_DENIED").is_some() {
            assert!(matches!(
                ScreenCapture::open(0),
                Err(CaptureError::PermissionDenied(_))
            ));
            assert!(matches!(
                SystemAudioCapture::open(),
                Err(CaptureError::PermissionDenied(_))
            ));
            println!("SCK_NATIVE_DENIAL_CHECKED");
        }
    }
    #[test]
    fn absent_runtime_does_not_become_a_fake_capture() {
        if unsafe { foss_sck_available(0) } == 0 {
            assert!(!audio_available());
            assert!(matches!(
                Handle::open(0, false),
                Err(CaptureError::Failed(_)) | Err(CaptureError::PermissionDenied(_))
            ));
        }
    }
}
