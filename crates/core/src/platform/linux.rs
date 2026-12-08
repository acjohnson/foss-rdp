//! Linux capture/input backends — Wayland, X11, and Xlibre.
//!
//! * **Wayland** (primary target): capture via the xdg-desktop-portal
//!   `ScreenCast` interface over PipeWire; input injection via the portal's
//!   `RemoteDesktop` interface. Both present a consent dialog owned by the
//!   desktop environment. Direct wlroots protocols (`wlr-screencopy`,
//!   `wlr-virtual-pointer`) are a planned low-latency optimization for
//!   compositors that support them.
//! * **X11**: capture via MIT-SHM shared pixmaps with damage events for
//!   idle efficiency; input via XTEST fake events.
//! * **Xlibre**: X11-compatible fork of the X server — uses this same X11
//!   backend unchanged.
//!
//! Runtime backend selection (prefer Wayland when `WAYLAND_DISPLAY` is set)
//! arrives with the first working backend.

use crate::capture::{Capture, CaptureError};
use crate::input::{InputError, InputInjector};

/// Available Linux capture backends, best first.
pub const BACKENDS: &[&str] = &["wayland", "x11"];

/// Create a Linux capture backend.
pub fn create_capture(backend: Option<&str>) -> Result<Box<dyn Capture>, CaptureError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    // Planned (ARCHITECTURE.md §3.1–3.2): PipeWire+portal, then X11 MIT-SHM.
    Err(CaptureError::NotImplemented("linux capture"))
}

/// Create a Linux input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    let _requested = backend.unwrap_or(BACKENDS[0]);
    // Planned (ARCHITECTURE.md §3.1–3.2): portal RemoteDesktop, then XTEST.
    Err(InputError::NotImplemented("linux input"))
}
