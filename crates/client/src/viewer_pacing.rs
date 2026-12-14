//! Explicit diagnostic pacing; normal viewer target/cap semantics unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pacing {
    Target,
    Unpaced,
}
impl std::str::FromStr for Pacing {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "target" => Ok(Self::Target),
            "unpaced" => Ok(Self::Unpaced),
            _ => Err("FOSS_RDP_RUST_PACING must be target or unpaced"),
        }
    }
}
impl Pacing {
    pub fn window_fps(self, target: u32) -> usize {
        match self {
            Self::Target => target.max(1) as usize,
            Self::Unpaced => 0,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Target => "target",
            Self::Unpaced => "unpaced",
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
