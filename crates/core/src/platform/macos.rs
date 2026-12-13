//! Native macOS server backends. CoreGraphics capture is synchronous and
//! requires pre-granted Screen Recording permission. ScreenCaptureKit and
//! Accessibility-authorized input remain separate parity work.

#[cfg(feature = "macos-server")]
mod capture;

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available macOS capture backends, best first.
#[cfg(feature = "macos-server")]
pub const BACKENDS: &[&str] = &["coregraphics"];
#[cfg(not(feature = "macos-server"))]
pub const BACKENDS: &[&str] = &[];

/// Create the macOS capture backend.
#[cfg(feature = "macos-server")]
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    if backend.is_some_and(|name| name != "coregraphics") {
        return Err(CaptureError::Failed(format!(
            "unknown macOS capture backend: {}",
            backend.unwrap_or_default()
        )));
    }
    Ok(Box::new(capture::DisplayCapture::open(display)?))
}

/// Client-only builds deliberately omit native server framework dependencies.
#[cfg(not(feature = "macos-server"))]
pub fn create_capture(
    _backend: Option<&str>,
    _display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    Err(CaptureError::NotImplemented(
        "macOS server feature disabled",
    ))
}

/// Explicit local startup consent; never called by a network request.
#[cfg(feature = "macos-server")]
pub fn request_capture_permission() -> Result<(), CaptureError> {
    capture::request_permission()
}

/// Create the macOS input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    let _requested = backend;
    // Planned (ARCHITECTURE.md §3.4): CGEventTap.
    Err(InputError::NotImplemented("macos input"))
}
