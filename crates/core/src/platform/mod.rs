//! Platform backend selection.
//!
//! Each OS module exposes factories for the [`Capture`] and [`InputInjector`]
//! backends available on that OS. Backends are implemented incrementally —
//! see `ARCHITECTURE.md` §3 for the plan per display stack.
//!
//! Xlibre is not a separate module: it is API-compatible with X11 and shares
//! the X11 backend (verification, not divergence).

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    all(target_os = "macos", feature = "macos-clipboard")
))]
pub mod clipboard;
#[cfg(target_os = "linux")]
mod clipboard_gnome;
#[cfg(target_os = "linux")]
mod clipboard_portal;
#[cfg(target_os = "linux")]
mod clipboard_wayland;
#[cfg(target_os = "windows")]
mod clipboard_windows;
#[cfg(target_os = "linux")]
mod clipboard_x11;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(any(all(target_os = "macos", feature = "macos-server"), test))]
mod macos_frame;
#[cfg(any(all(target_os = "macos", feature = "macos-server"), test))]
mod macos_keys;
#[cfg(target_os = "linux")]
mod portal_token;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod wayland_consent;
#[cfg(target_os = "linux")]
mod wayland_input_probe;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "linux")]
mod wlroots_input;
#[cfg(target_os = "linux")]
mod wlroots_keymap;
#[cfg(target_os = "linux")]
mod wlroots_protocols;

// Android and iOS are client-only platforms: they contribute render and
// input-*capture* backends (added together with the mobile clients), never
// server capture/injector backends.

use crate::capture::{Capture, CaptureError};
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use crate::input::InputConnection;
use crate::input::{InputError, InputInjector};

/// Create an input backend for a live stream, using connection metadata for
/// per-connection Wayland approval and capture/output matching.
#[cfg(target_os = "linux")]
pub fn create_input_injector_for_connection(
    backend: Option<&str>,
    connection: InputConnection,
) -> Result<Box<dyn InputInjector>, InputError> {
    linux::create_input_injector_for_connection(backend, connection)
}

/// Create an input backend for a live stream on non-Linux desktop platforms.
#[cfg(target_os = "windows")]
pub fn create_input_injector_for_connection(
    backend: Option<&str>,
    _connection: InputConnection,
) -> Result<Box<dyn InputInjector>, InputError> {
    create_input_injector(backend)
}

/// macOS input must target the display confirmed by capture, not an assumed main output.
#[cfg(target_os = "macos")]
pub fn create_input_injector_for_connection(
    backend: Option<&str>,
    connection: InputConnection,
) -> Result<Box<dyn InputInjector>, InputError> {
    macos::create_input_for_connection(backend, connection)
}

/// Names of the capture backends available on this platform, best first.
#[cfg(target_os = "linux")]
pub fn available_capture_backends() -> &'static [&'static str] {
    linux::BACKENDS
}

/// Names of the capture backends available on this platform, best first.
#[cfg(target_os = "windows")]
pub fn available_capture_backends() -> &'static [&'static str] {
    windows::BACKENDS
}

/// Names of the capture backends available on this platform, best first.
#[cfg(target_os = "macos")]
pub fn available_capture_backends() -> &'static [&'static str] {
    macos::BACKENDS
}

/// Create a capture backend for this platform.
///
/// * `backend` — select a specific backend by name (see
///   [`available_capture_backends`]); `None` picks the platform default.
/// * `display` — display/screen index from the client's `StartStream`
///   request (X11 screen number; ignored by backends with a single screen).
#[cfg(target_os = "linux")]
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    linux::create_capture(backend, display)
}

/// Create a capture backend for this platform.
#[cfg(target_os = "windows")]
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    windows::create_capture(backend, display)
}

/// Create a capture backend for this platform.
#[cfg(target_os = "macos")]
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    macos::create_capture(backend, display)
}

/// Create an input injector for this platform.
#[cfg(target_os = "linux")]
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    linux::create_input_injector(backend)
}

/// Create an input injector for this platform.
#[cfg(target_os = "windows")]
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    windows::create_input_injector(backend)
}

/// Create an input injector for this platform.
#[cfg(target_os = "macos")]
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    macos::create_input_injector(backend)
}
