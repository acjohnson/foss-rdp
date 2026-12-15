//! Desktop frame capture (server side).

use thiserror::Error;

/// Pixel formats produced by capture backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8 bits per channel, blue first — the native format of DXGI and most
    /// Linux capture paths.
    Bgra8,
    /// 8 bits per channel, red first — common on Wayland/GL paths.
    Rgba8,
    /// Blue first, with an undefined fourth byte.
    Bgrx8,
    /// Red first, with an undefined fourth byte.
    Rgbx8,
}

impl PixelFormat {
    pub fn has_unused_alpha(self) -> bool {
        matches!(self, Self::Bgrx8 | Self::Rgbx8)
    }

    pub fn bytes_per_pixel(self) -> usize {
        4
    }
}

/// A single captured desktop frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// Bytes per row; may exceed `width * bpp` for alignment padding.
    pub stride: usize,
    pub data: Vec<u8>,
    /// Monotonic capture timestamp in microseconds.
    pub timestamp_us: u64,
}

impl Frame {
    /// Validate that the buffer is large enough for its declared geometry.
    pub fn sanity_check(&self) -> Result<(), CaptureError> {
        let row = (self.width as usize)
            .checked_mul(4)
            .ok_or_else(|| CaptureError::Failed("row geometry overflow".into()))?;
        if self.width == 0 || self.height == 0 || self.stride < row {
            return Err(CaptureError::Failed(
                "invalid frame dimensions or stride".into(),
            ));
        }
        let needed = self
            .stride
            .checked_mul(self.height as usize)
            .ok_or_else(|| CaptureError::Failed("frame geometry overflow".into()))?;
        if self.data.len() < needed {
            return Err(CaptureError::Failed(format!(
                "frame buffer too small: {} < {}",
                self.data.len(),
                needed
            )));
        }
        Ok(())
    }
}

/// A capture observation: immutable pixels can be reused across observations,
/// but each observation can carry its own presentation timestamp.
pub struct SharedFrame {
    pub pixels: std::sync::Arc<Frame>,
    pub timestamp_us: u64,
}

impl From<Frame> for SharedFrame {
    fn from(frame: Frame) -> Self {
        Self {
            timestamp_us: frame.timestamp_us,
            pixels: std::sync::Arc::new(frame),
        }
    }
}

/// Capture-confirmed output identity (Wayland portal or native macOS display).
/// Every field is optional in the portal specification. Consumers must fail
/// closed when the available metadata does not uniquely identify an output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaylandMonitor {
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub mapping_id: Option<String>,
}

/// A source of desktop frames.
///
/// Implementations exist per display stack — see [`crate::platform`].
/// The trait is synchronous by design: backends are driven by their own
/// threads/loops and hand frames to the encoder; the transport layer owns
/// asynchrony.
pub trait Capture: Send {
    /// Stable identifier of the backend, e.g. `"wayland"`, `"x11"`, `"dxgi"`.
    fn backend_name(&self) -> &'static str;

    /// Current frame dimensions (may change on resize; backends should
    /// re-report dimensions through the next [`Frame`]).
    fn dimensions(&self) -> (u32, u32);

    /// Output metadata, if capture has confirmed a single monitor.
    /// Other capture sources return `None` and cannot authorize Wayland direct
    /// input against an assumed output.
    fn wayland_monitor(&self) -> Option<WaylandMonitor> {
        None
    }

    /// Capture the next frame.
    ///
    /// Blocking is allowed (backends may wait on vsync/damage); callers run
    /// captures on dedicated threads.
    fn capture(&mut self) -> Result<Frame, CaptureError>;

    /// Optional native damage hint. `None` means no pixels need reading now.
    /// `force` bypasses the hint for first frames and periodic refreshes.
    /// Backends without reliable damage notifications retain full capture.
    fn capture_if_changed(&mut self, _force: bool) -> Result<Option<Frame>, CaptureError> {
        self.capture().map(Some)
    }

    /// Observe pixels without copying them when the backend shares ownership.
    /// Preserve the existing native damage decision on other backends.
    fn capture_shared_if_changed(
        &mut self,
        force: bool,
    ) -> Result<Option<SharedFrame>, CaptureError> {
        self.capture_if_changed(force)
            .map(|frame| frame.map(Into::into))
    }
}

/// Monotonic microsecond timestamp for frames (process-relative).
///
/// Used for `Frame::timestamp_us`; monotonic across the process lifetime.
pub fn now_us() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_micros() as u64
}

/// Capture failures.
#[derive(Debug, Error)]
pub enum CaptureError {
    /// The backend exists as a seam but is not implemented yet.
    #[error("capture backend not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("capture failed: {0}")]
    Failed(String),
    /// The user or the compositor denied capture (e.g. a Wayland portal
    /// consent dialog was dismissed).
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    /// The display/session went away (screen locked, compositor restarted).
    #[error("display unavailable: {0}")]
    DisplayUnavailable(String),
}
