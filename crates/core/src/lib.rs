//! Platform abstractions for foss-rdp.
//!
//! Everything platform-specific — how a frame is captured, how input is
//! injected, how video is encoded/decoded, how frames are rendered — lives
//! behind the traits in this crate. The server and client compose these
//! traits; they never talk to a display API directly.
//!
//! The trait seams are the most important design decision in the project:
//! they are what makes Wayland, X11, Xlibre, Windows, and macOS equal
//! citizens, and what makes adding a new platform a matter of writing one
//! module rather than restructuring the pipeline.

/// Twelve hex digits from the commit used to compile this build.
pub const BUILD_COMMIT: &str = env!("FOSS_RDP_BUILD_COMMIT");

pub mod capture;
pub mod cli;
pub mod codec;
pub mod input;
pub mod platform;
pub mod render;

pub use capture::{Capture, Frame, PixelFormat};
pub use codec::{CodecId, EncodedFrame, VideoDecoder, VideoEncoder};
pub use input::InputInjector;
pub use render::FrameRenderer;

#[cfg(target_os = "linux")]
pub mod audio;
