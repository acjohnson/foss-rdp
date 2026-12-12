//! Fixed-space, client-clock-only stage distributions. No video or addresses.
use serde_json::{json, Value};
use std::time::Duration;

const BOUNDS: [u64; 15] = [
    100,
    250,
    500,
    1000,
    2000,
    5000,
    10_000,
    20_000,
    50_000,
    100_000,
    250_000,
    500_000,
    1_000_000,
    5_000_000,
    u64::MAX,
];
#[derive(Default)]
pub struct Distribution {
    count: u64,
    total: u128,
    max: u64,
    buckets: [u64; 15],
}
impl Distribution {
    pub fn observe(&mut self, elapsed: Duration) {
        let us = elapsed.as_micros().min(u64::MAX as u128) as u64;
        self.count += 1;
        self.total += us as u128;
        self.max = self.max.max(us);
        self.buckets[BOUNDS.iter().position(|limit| us <= *limit).unwrap()] += 1;
    }
    fn percentile(&self, percent: u64) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let rank = (self.count * percent).div_ceil(100);
        let mut count = 0;
        for (n, limit) in self.buckets.iter().zip(BOUNDS) {
            count += n;
            if count >= rank {
                return Some(limit.min(self.max));
            }
        }
        None
    }
    pub fn json(&self) -> Value {
        json!({"samples":self.count,
            "mean_us":(self.count > 0).then(|| self.total as f64 / self.count as f64),
            "max_us":(self.count > 0).then_some(self.max),
            "p50_upper_us":self.percentile(50),"p95_upper_us":self.percentile(95)})
    }
}
#[derive(Default)]
pub struct ClientMetrics {
    pub(super) video_playout: super::playout::Stats,
    pub(super) media_timing: super::media_timing::MediaTiming,
    pub decode: Distribution,
    pub queue_residence: Distribution,
    pub decoded: u64,
    pub decode_errors: u64,
    pub superseded: u64,
    pub polled: u64,
}
impl ClientMetrics {
    pub fn json(&self) -> Value {
        json!({"schema_version":1,"decoded_frames":self.decoded,
            "decode_errors":self.decode_errors,"decoded_frames_superseded":self.superseded,
            "polled_frames":self.polled,"decode":self.decode.json(),
            "decoded_queue_residence":self.queue_residence.json(),
            "media_timing":self.media_timing.json(),"video_playout":self.video_playout.json()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_and_bucket_bounds_are_explicit() {
        let mut d = Distribution::default();
        assert!(d.json()["p95_upper_us"].is_null());
        d.observe(Duration::from_micros(123));
        d.observe(Duration::from_micros(300));
        assert_eq!(d.json()["samples"], 2);
        assert_eq!(d.json()["p95_upper_us"], 300);
        assert_eq!(d.json()["mean_us"], 211.5);
    }
}
