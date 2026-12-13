//! Frame rendering (client side).
//!
//! Consumes decoded [`Frame`]s and presents them. On Flutter clients the
//! renderer produces a native texture handed to Flutter's texture registry;
//! the CLI and future native clients render directly.

use crate::capture::Frame;
use thiserror::Error;

/// Presents decoded frames to the user.
pub trait FrameRenderer: Send {
    /// Stable identifier, e.g. `"wgpu"`, `"metal"`, `"d3d11"`.
    fn backend_name(&self) -> &'static str;

    fn render(&mut self, frame: &Frame) -> Result<(), RenderError>;
}

/// Render failures.
#[derive(Debug, Error)]
pub enum RenderError {
    /// The backend exists as a seam but is not implemented yet.
    #[error("render backend not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("render failed: {0}")]
    Failed(String),
}

/// Experimental renderer-owned EGL reference path; no UI framework context.
#[cfg(all(target_os = "linux", feature = "native-gl"))]
pub mod native_gl;
