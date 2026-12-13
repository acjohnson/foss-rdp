//! Native macOS server backends. CoreGraphics capture is synchronous and
//! requires pre-granted Screen Recording permission. ScreenCaptureKit and
//! Accessibility-authorized input are opt-in native backends.

#[cfg(feature = "macos-server")]
mod capture;
#[cfg(feature = "macos-server")]
mod input;
#[cfg(feature = "macos-server")]
pub mod screenkit;

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available macOS capture backends, best first.
#[cfg(feature = "macos-server")]
pub const BACKENDS: &[&str] = &["coregraphics", "screenkit"];
#[cfg(not(feature = "macos-server"))]
pub const BACKENDS: &[&str] = &[];

/// Create the macOS capture backend.
#[cfg(feature = "macos-server")]
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    if backend == Some("screenkit") {
        return Ok(Box::new(screenkit::ScreenCapture::open(display)?));
    }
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

/// Create the macOS input injector backend. No permission prompt is issued.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    create_input(backend, None)
}
pub(super) fn create_input_for_connection(
    backend: Option<&str>,
    connection: crate::input::InputConnection,
) -> Result<Box<dyn InputInjector>, InputError> {
    create_input(backend, Some(connection))
}
fn create_input(
    backend: Option<&str>,
    connection: Option<crate::input::InputConnection>,
) -> Result<Box<dyn InputInjector>, InputError> {
    if backend.is_some_and(|name| name != "cgevent") {
        return Err(InputError::Failed("unknown macOS input backend".into()));
    }
    #[cfg(feature = "macos-server")]
    {
        Ok(Box::new(input::NativeInput::open(connection)?))
    }
    #[cfg(not(feature = "macos-server"))]
    {
        let _ = connection;
        Err(InputError::NotImplemented("macOS server feature disabled"))
    }
}
