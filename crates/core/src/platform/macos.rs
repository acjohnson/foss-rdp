//! macOS capture/input backends.
//!
//! * **Capture:** ScreenCaptureKit (macOS 12.3+); legacy CGDisplayStream as
//!   a fallback for older systems.
//! * **Input:** CGEventTap injection (requires Accessibility permission).
//!
//! A macOS *server* is a stretch goal; these seams exist so the platform
//! slots in without refactoring.

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available macOS capture backends, best first.
pub const BACKENDS: &[&str] = &["screenkit"];

/// Create the macOS capture backend.
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    let _display = display;
    // Planned (ARCHITECTURE.md §3.4): ScreenCaptureKit.
    Err(CaptureError::NotImplemented("macos capture"))
}

/// Create the macOS input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    // Planned (ARCHITECTURE.md §3.4): CGEventTap.
    Err(InputError::NotImplemented("macos input"))
}
