//! Native macOS server backends. CoreGraphics capture is synchronous and
//! requires pre-granted Screen Recording permission. ScreenCaptureKit and
//! Accessibility-authorized input remain separate parity work.

mod capture;

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available macOS capture backends, best first.
pub const BACKENDS: &[&str] = &["coregraphics"];

/// Create the macOS capture backend.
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

/// Create the macOS input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    // Planned (ARCHITECTURE.md §3.4): CGEventTap.
    Err(InputError::NotImplemented("macos input"))
}
