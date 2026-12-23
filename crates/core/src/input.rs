//! Input injection (server side).
//!
//! Turns [`InputEvent`]s received from a client into real pointer/keyboard
//! activity on the server's session.

use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use foss_rdp_protocol::InputEvent;
use thiserror::Error;

use crate::capture::WaylandMonitor;

/// Identity and cancellation information for one live streaming connection.
/// Direct input must not use the peer address as authentication: the server
/// currently accepts unauthenticated, unencrypted connections.
#[derive(Clone)]
pub struct InputConnection {
    pub peer: SocketAddr,
    pub cancelled: Arc<AtomicBool>,
    pub monitor: Option<WaylandMonitor>,
    /// Frame geometry of the captured desktop in pixels. On a scaled desktop
    /// the portal reports a smaller logical stream size than this, so pointer
    /// positions beyond the reported box need relative motion to reach.
    pub pixel_size: Option<(u32, u32)>,
    pub portal_clipboard: bool,
}

/// Modifier bitfield used by [`InputEvent::Key`].
pub mod modifiers {
    pub const SHIFT: u8 = 1 << 0;
    pub const CTRL: u8 = 1 << 1;
    pub const ALT: u8 = 1 << 2;
    pub const META: u8 = 1 << 3;
}

pub type InputClipboard =
    Box<dyn foss_rdp_protocol::clipboard::ClipboardBackend<Error = ()> + Send>;

/// Injects input events into the server's session.
///
/// Implementations exist per display stack — see [`crate::platform`].
/// Backends must translate normalized `0.0..=1.0` pointer coordinates into
/// absolute screen coordinates using the dimensions of the stream being
/// viewed, and resolve `InputEvent::Key` keysyms to physical keys using the
/// server's own keyboard layout.
pub trait InputInjector: Send {
    /// Stable identifier, e.g. `"wayland-portal"`, `"x11-xtest"`, `"sendinput"`.
    fn backend_name(&self) -> &'static str;

    fn take_clipboard(&mut self) -> Option<InputClipboard> {
        None
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError>;

    /// Release this injector's held keys/buttons without dropping its consent
    /// resources. A retained session must not accept another transport until
    /// this succeeds. Unsupported backends fail closed: dropping/re-authorizing
    /// is safer than resuming with potentially held input.
    fn release_all(&mut self) -> Result<(), InputError> {
        Err(InputError::NotImplemented("non-destructive input release"))
    }

    /// Observe backend lifecycle changes while no input events are arriving.
    /// A failure disables input for the current stream.
    fn poll(&mut self) -> Result<(), InputError> {
        Ok(())
    }
}

/// Input injection failures.
#[derive(Debug, Error)]
pub enum InputError {
    /// The backend exists as a seam but is not implemented yet.
    #[error("input backend not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("input injection failed: {0}")]
    Failed(String),
    /// Consent was denied (e.g. Wayland RemoteDesktop portal dialog).
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    /// The RemoteDesktop portal frontend is absent. This is distinct from
    /// denied consent, a timeout, or a temporary D-Bus failure.
    #[error("RemoteDesktop portal unavailable: {0}")]
    RemoteDesktopUnavailable(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Unsupported;

    impl InputInjector for Unsupported {
        fn backend_name(&self) -> &'static str {
            "unsupported"
        }

        fn inject(&mut self, _: &InputEvent) -> Result<(), InputError> {
            Ok(())
        }
    }

    #[test]
    fn retention_requires_explicit_backend_release_support() {
        let mut input: Box<dyn InputInjector> = Box::new(Unsupported);
        assert!(matches!(
            input.release_all(),
            Err(InputError::NotImplemented(_))
        ));
    }
}
