//! Explicit diagnostic pacing; normal viewer target/cap semantics unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pacing {
    Target,
    Unpaced,
    CachedTarget,
    FrameAware,
}
impl std::str::FromStr for Pacing {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "target" => Ok(Self::Target),
            "unpaced" => Ok(Self::Unpaced),
            "target-cached" => Ok(Self::CachedTarget),
            "frame-aware" => Ok(Self::FrameAware),
            _ => Err("FOSS_RDP_RUST_PACING must be target, unpaced, target-cached or frame-aware"),
        }
    }
}
impl Pacing {
    pub fn cached(self) -> bool {
        matches!(self, Self::CachedTarget | Self::FrameAware)
    }
    pub fn window_fps(self, target: u32) -> usize {
        match self {
            Self::Target | Self::CachedTarget => target.max(1) as usize,
            Self::Unpaced | Self::FrameAware => 0,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Target => "target",
            Self::Unpaced => "unpaced",
            Self::CachedTarget => "target-cached",
            Self::FrameAware => "frame-aware",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_preserves_caps_and_unpaced_is_explicit() {
        for fps in [0, 30, 60, 120, 240] {
            assert_eq!(Pacing::Target.window_fps(fps), fps.max(1) as usize);
            assert_eq!(Pacing::Unpaced.window_fps(fps), 0);
        }
        assert_eq!("target".parse::<Pacing>().unwrap(), Pacing::Target);
        assert_eq!("unpaced".parse::<Pacing>().unwrap(), Pacing::Unpaced);
        for bad in ["", "0", "fast", "off"] {
            assert!(bad.parse::<Pacing>().is_err());
        }
    }
}

/// Absolute decode-consumption slots. No catch-up bursts after a stall and no
/// frame retention: the existing latest mailbox is polled only when eligible.
/// Idle UI pumps remain bounded to 2ms sleeps; no spin or sleep in minifb.
pub struct FrameClock {
    next: std::time::Instant,
    period: std::time::Duration,
}
impl FrameClock {
    pub fn new(now: std::time::Instant, fps: u32) -> Self {
        Self {
            next: now,
            period: std::time::Duration::from_secs_f64(1.0 / fps.max(1) as f64),
        }
    }
    pub fn due(&self, now: std::time::Instant) -> bool {
        now >= self.next
    }
    pub fn consumed(&mut self, now: std::time::Instant) {
        self.next += self.period;
        if self.next <= now {
            self.next = now + self.period;
        }
    }
    pub fn wait(&self, now: std::time::Instant) -> std::time::Duration {
        if self.due(now) {
            std::time::Duration::from_millis(1)
        } else {
            self.next
                .duration_since(now)
                .min(std::time::Duration::from_millis(2))
        }
    }
}
#[cfg(test)]
mod clock_tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn deadlines_caps_stalls_and_idle_pump_are_bounded() {
        for fps in [30, 60, 90, 120, 240] {
            let t = Instant::now();
            let mut c = FrameClock::new(t, fps);
            assert!(c.due(t));
            c.consumed(t);
            assert!(!c.due(t));
            assert!(c.wait(t) <= Duration::from_millis(2));
            assert!(c.due(t + c.period));
            let late = t + Duration::from_secs(1);
            c.consumed(late);
            assert!(!c.due(late));
            assert_eq!(c.next, late + c.period);
        }
    }
    #[test]
    fn cached_control_is_independent_of_frame_clock() {
        assert!(Pacing::CachedTarget.cached());
        assert_eq!(Pacing::CachedTarget.window_fps(90), 90);
        assert!(Pacing::FrameAware.cached());
        assert_eq!(Pacing::FrameAware.window_fps(90), 0);
        assert!(!Pacing::Target.cached());
        for mode in [
            Pacing::Target,
            Pacing::Unpaced,
            Pacing::CachedTarget,
            Pacing::FrameAware,
        ] {
            assert_eq!(mode.name().parse::<Pacing>().unwrap(), mode);
        }
    }
}
