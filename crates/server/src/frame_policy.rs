//! Visible-pixel equality fallback; timestamps and row padding are not damage.
use foss_rdp_core::capture::{CaptureError, Frame};
use std::time::Duration;

pub struct FramePolicy {
    previous: Option<Frame>,
    last_key: Option<Duration>,
}

impl FramePolicy {
    pub fn new() -> Self {
        Self {
            previous: None,
            last_key: None,
        }
    }

    pub fn refresh_due(&self, now: Duration) -> bool {
        self.last_key
            .is_none_or(|last| now.saturating_sub(last) >= Duration::from_secs(1))
    }

    pub fn needs_encode(&self, frame: &Frame, now: Duration) -> Result<bool, CaptureError> {
        frame.sanity_check()?;
        if self.refresh_due(now) {
            return Ok(true);
        }
        let Some(previous) = &self.previous else {
            return Ok(true);
        };
        if (frame.width, frame.height, frame.format)
            != (previous.width, previous.height, previous.format)
        {
            return Ok(true);
        }
        let width = frame.width as usize * 4;
        Ok((0..frame.height as usize).any(|y| {
            frame.data[y * frame.stride..y * frame.stride + width]
                != previous.data[y * previous.stride..y * previous.stride + width]
        }))
    }

    // Commit only an actual encoder output, never a buffered/failed attempt.
    pub fn encoded(&mut self, frame: Frame, now: Duration, key: bool) {
        self.previous = Some(frame);
        if key {
            self.last_key = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foss_rdp_core::capture::PixelFormat;
    fn frame() -> Frame {
        Frame {
            width: 2,
            height: 2,
            format: PixelFormat::Bgra8,
            stride: 12,
            data: vec![0; 24],
            timestamp_us: 1,
        }
    }

    #[test]
    fn first_refresh_and_reconnect_are_never_suppressed() {
        let mut policy = FramePolicy::new();
        assert!(policy.needs_encode(&frame(), Duration::ZERO).unwrap());
        policy.encoded(frame(), Duration::ZERO, true);
        assert!(!policy
            .needs_encode(&frame(), Duration::from_millis(999))
            .unwrap());
        assert!(policy
            .needs_encode(&frame(), Duration::from_secs(1))
            .unwrap());
        assert!(FramePolicy::new()
            .needs_encode(&frame(), Duration::ZERO)
            .unwrap());
    }

    #[test]
    fn timestamps_and_padding_do_not_trigger_encoding_but_pixels_do() {
        let mut policy = FramePolicy::new();
        policy.encoded(frame(), Duration::ZERO, true);
        let mut next = frame();
        next.timestamp_us = 999;
        next.data[8] = 1;
        assert!(!policy
            .needs_encode(&next, Duration::from_millis(10))
            .unwrap());
        next.data[12] = 1;
        assert!(policy
            .needs_encode(&next, Duration::from_millis(10))
            .unwrap());
    }

    #[test]
    fn invalid_geometry_is_rejected_and_changes_encode() {
        let mut policy = FramePolicy::new();
        policy.encoded(frame(), Duration::ZERO, true);
        let mut next = frame();
        next.stride = 1;
        assert!(policy.needs_encode(&next, Duration::ZERO).is_err());
        next = frame();
        next.format = PixelFormat::Rgba8;
        assert!(policy.needs_encode(&next, Duration::ZERO).unwrap());
    }

    #[test]
    fn deltas_do_not_postpone_periodic_keyframes() {
        let mut policy = FramePolicy::new();
        policy.encoded(frame(), Duration::ZERO, true);
        policy.encoded(frame(), Duration::from_millis(900), false);
        assert!(policy.refresh_due(Duration::from_secs(1)));
    }
}
