//! Synchronous CoreGraphics display snapshots. No Objective-C run loop is
//! required on the server capture thread. Screen Recording consent is checked
//! without opening a permission dialog on behalf of an unauthenticated peer.
use std::ffi::c_void;

use crate::capture::{now_us, Capture, CaptureError, Frame, PixelFormat};
use crate::platform::macos_frame::packed_layout;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}
#[repr(C)]
struct Rect {
    origin: Point,
    size: Size,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGDisplayIsActive(display: u32) -> bool;
    fn CGDisplayCreateImage(display: u32) -> *mut c_void;
    fn CGImageGetWidth(image: *mut c_void) -> usize;
    fn CGImageGetHeight(image: *mut c_void) -> usize;
    fn CGImageRelease(image: *mut c_void);
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        stride: usize,
        space: *mut c_void,
        info: u32,
    ) -> *mut c_void;
    fn CGContextDrawImage(context: *mut c_void, rect: Rect, image: *mut c_void);
    fn CGContextRelease(context: *mut c_void);
    #[cfg(test)]
    fn CGBitmapContextCreateImage(context: *mut c_void) -> *mut c_void;
}

struct Image(*mut c_void);
impl Drop for Image {
    fn drop(&mut self) {
        unsafe { CGImageRelease(self.0) }
    }
}
struct ColorSpace(*mut c_void);
impl Drop for ColorSpace {
    fn drop(&mut self) {
        unsafe { CGColorSpaceRelease(self.0) }
    }
}
struct Context(*mut c_void);
impl Drop for Context {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.0) }
    }
}

pub(super) struct DisplayCapture {
    display: u32,
    dimensions: (u32, u32),
    geometry: [f64; 4],
}

pub(super) fn permission() -> Result<(), CaptureError> {
    if unsafe { CGPreflightScreenCaptureAccess() } {
        Ok(())
    } else {
        Err(CaptureError::PermissionDenied(
            "Enable Screen Recording for the server/terminal in System Settings, then restart it"
                .into(),
        ))
    }
}

/// Only a local, explicit server startup option may invoke a consent dialog.
pub(super) fn request_permission() -> Result<(), CaptureError> {
    if unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() } {
        permission()
    } else {
        Err(CaptureError::PermissionDenied(
            "Screen Recording request declined; grant access locally and restart the server".into(),
        ))
    }
}

pub(super) fn display_id(index: u32) -> Result<u32, CaptureError> {
    permission()?;
    // A bounded enumeration avoids an untrusted remote display index becoming
    // an allocation request. Hotplug is checked again by capture itself.
    let mut displays = [0u32; 128];
    let mut count = 0;
    let status = unsafe { CGGetActiveDisplayList(128, displays.as_mut_ptr(), &mut count) };
    if status != 0 || count > 128 || index >= count {
        return Err(CaptureError::DisplayUnavailable(format!(
            "active display index {index} unavailable (count {count}, CGError {status})"
        )));
    }
    Ok(displays[index as usize])
}

pub(super) fn display_state(display: u32) -> Result<[f64; 4], CaptureError> {
    permission()?;
    if !unsafe { CGDisplayIsActive(display) } {
        return Err(CaptureError::DisplayUnavailable(
            "captured display disconnected".into(),
        ));
    }
    let bounds = unsafe { CGDisplayBounds(display) };
    let state = [
        bounds.origin.x,
        bounds.origin.y,
        bounds.size.width,
        bounds.size.height,
    ];
    if state.iter().any(|value| !value.is_finite()) || state[2] <= 0.0 || state[3] <= 0.0 {
        return Err(CaptureError::DisplayUnavailable(
            "invalid capture display bounds".into(),
        ));
    }
    Ok(state)
}
pub(super) fn validate_display(display: u32, expected: [f64; 4]) -> Result<(), CaptureError> {
    if display_state(display)? != expected {
        return Err(CaptureError::DisplayUnavailable(
            "display geometry changed; reconnect with fresh authorization".into(),
        ));
    }
    Ok(())
}

pub(super) fn monitor(display: u32) -> Option<crate::capture::WaylandMonitor> {
    let bounds = unsafe { CGDisplayBounds(display) };
    Some(crate::capture::WaylandMonitor {
        position: Some((bounds.origin.x as i32, bounds.origin.y as i32)),
        size: Some((bounds.size.width as i32, bounds.size.height as i32)),
        mapping_id: Some(format!("coregraphics:{}", display)),
    })
}

impl DisplayCapture {
    pub(super) fn open(index: u32) -> Result<Self, CaptureError> {
        let display = display_id(index)?;
        let mut capture = Self {
            display,
            dimensions: (0, 0),
            geometry: display_state(display)?,
        };
        // Validate consent, image availability and actual pixel dimensions before
        // advertising geometry to the encoder; no cached startup image survives.
        capture.capture()?;
        Ok(capture)
    }
}

impl Capture for DisplayCapture {
    fn backend_name(&self) -> &'static str {
        "coregraphics"
    }
    fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }
    fn wayland_monitor(&self) -> Option<crate::capture::WaylandMonitor> {
        monitor(self.display)
    }
    fn capture(&mut self) -> Result<Frame, CaptureError> {
        validate_display(self.display, self.geometry)?;
        let raw = unsafe { CGDisplayCreateImage(self.display) };
        if raw.is_null() {
            return Err(CaptureError::DisplayUnavailable(
                "CoreGraphics returned no display image".into(),
            ));
        }
        let image = Image(raw);
        let frame = render_image(&image)?;
        validate_display(self.display, self.geometry)?;
        self.dimensions = (frame.width, frame.height);
        Ok(frame)
    }
}

fn render_image(image: &Image) -> Result<Frame, CaptureError> {
    let (width, height, stride, length) =
        packed_layout(unsafe { CGImageGetWidth(image.0) }, unsafe {
            CGImageGetHeight(image.0)
        })
        .map_err(|e| CaptureError::Failed(e.into()))?;
    let mut data = vec![0u8; length];
    let space = unsafe { CGColorSpaceCreateDeviceRGB() };
    if space.is_null() {
        return Err(CaptureError::Failed("RGB color space unavailable".into()));
    }
    let space = ColorSpace(space);
    // 32-bit little-endian, alpha-none-skip-first => bytes B,G,R,X.
    // Drawing normalizes arbitrary source stride/format/color-space instead
    // of assuming the display image's provider is already BGRA8.
    let context = unsafe {
        CGBitmapContextCreate(
            data.as_mut_ptr().cast(),
            width as usize,
            height as usize,
            8,
            stride,
            space.0,
            (2 << 12) | 6,
        )
    };
    if context.is_null() {
        return Err(CaptureError::Failed(
            "BGRA bitmap context unavailable".into(),
        ));
    }
    let context = Context(context);
    unsafe {
        CGContextDrawImage(
            context.0,
            Rect {
                origin: Point { x: 0., y: 0. },
                size: Size {
                    width: width as f64,
                    height: height as f64,
                },
            },
            image.0,
        )
    };
    // Drop the context before exposing its borrowed backing storage.
    drop(context);
    let frame = Frame {
        width,
        height,
        stride,
        data,
        format: PixelFormat::Bgra8,
        timestamp_us: now_us(),
    };
    frame.sanity_check()?;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unapproved_capture_fails_closed_before_display_enumeration() {
        // The isolated CI guest never requests capture permission. This tests
        // the actual native preflight call, not a substituted permission API.
        if std::env::var_os("FOSS_RDP_TEST_CAPTURE_DENIED").is_some() {
            assert!(!unsafe { CGPreflightScreenCaptureAccess() });
            assert!(matches!(
                DisplayCapture::open(0),
                Err(CaptureError::PermissionDenied(_))
            ));
            assert!(matches!(
                DisplayCapture::open(u32::MAX),
                Err(CaptureError::PermissionDenied(_))
            ));
            println!("CG_CAPTURE_NATIVE_DENIAL_CHECKED");
        }
    }

    #[test]
    fn native_rgba_source_converts_to_bgra_without_swapping_rows() {
        let mut pixels = vec![210u8, 20, 3, 255, 15, 40, 90, 255];
        let space = ColorSpace(unsafe { CGColorSpaceCreateDeviceRGB() });
        assert!(!space.0.is_null());
        // Big-endian, alpha-last source bytes are R,G,B,A, unlike capture output.
        let context = Context(unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                1,
                2,
                8,
                4,
                space.0,
                (4 << 12) | 5,
            )
        });
        assert!(!context.0.is_null());
        let image = Image(unsafe { CGBitmapContextCreateImage(context.0) });
        assert!(!image.0.is_null());
        for _ in 0..16 {
            let frame = render_image(&image).unwrap();
            assert_eq!((frame.width, frame.height, frame.stride), (1, 2, 4));
            assert_eq!(&frame.data[..3], &[3, 20, 210]);
            assert_eq!(&frame.data[4..7], &[90, 40, 15]);
        }
    }

    #[test]
    fn native_bitmap_conversion_preserves_rows_colors_and_odd_stride() {
        // A padded, asymmetric image catches channel swapping, vertical flips,
        // accidental padding copies and confusion between logical/pixel sizes.
        let mut pixels = vec![
            3u8, 20, 210, 255, 80, 170, 9, 255, 11, 12, 13, 255, 99, 99, 99, 99, 90, 40, 15, 255,
            31, 32, 33, 255, 201, 51, 101, 255, 88, 88, 88, 88,
        ];
        let space = ColorSpace(unsafe { CGColorSpaceCreateDeviceRGB() });
        assert!(!space.0.is_null());
        let context = Context(unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                3,
                2,
                8,
                16,
                space.0,
                (2 << 12) | 6,
            )
        });
        assert!(!context.0.is_null());
        let image = Image(unsafe { CGBitmapContextCreateImage(context.0) });
        assert!(!image.0.is_null());
        let frame = render_image(&image).unwrap();
        assert_eq!((frame.width, frame.height, frame.stride), (3, 2, 12));
        assert_eq!(frame.format, PixelFormat::Bgra8);
        let expected = [&pixels[..12], &pixels[16..28]].concat();
        // Alpha is deliberately skipped; only actual BGR channels are contractual.
        for (actual, expected) in frame.data.chunks_exact(4).zip(expected.chunks_exact(4)) {
            assert_eq!(&actual[..3], &expected[..3]);
        }
    }
}
