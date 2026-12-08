//! Windows capture/input backends.
//!
//! * **Capture:** DXGI Desktop Duplication API — GPU-to-GPU frame access
//!   with no CPU readback; the hardware cursor is composited from the
//!   duplication's pointer-shape updates.
//! * **Input:** `SendInput` for pointer/keyboard/wheel.

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available Windows capture backends, best first.
pub const BACKENDS: &[&str] = &["dxgi"];

/// Create the Windows capture backend.
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    let _display = display;
    // Planned (ARCHITECTURE.md §3.3): DXGI Desktop Duplication.
    Err(CaptureError::NotImplemented("windows capture"))
}

/// Create the Windows input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    // Planned (ARCHITECTURE.md §3.3): SendInput.
    Err(InputError::NotImplemented("windows input"))
}
