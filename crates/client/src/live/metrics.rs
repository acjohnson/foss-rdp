//! Fixed-space, client-clock-only stage distributions. No video or addresses.
use serde_json::{json, Value};
use std::time::{Duration, Instant};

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
            "mean_us":(self.count > 0).then_some(self.total as f64 / self.count as f64),
            "max_us":(self.count > 0).then_some(self.max),
            "p50_upper_us":self.percentile(50),"p95_upper_us":self.percentile(95)})
    }
}
/// Observation cadence, excluding startup/drain before first/after last sample.
/// It is not physical presentation cadence or an encode throughput estimate.
#[derive(Default)]
pub struct Cadence {
    first: Option<Instant>,
    last: Option<Instant>,
    samples: u64,
}
impl Cadence {
    pub fn observe(&mut self) {
        self.observe_at(Instant::now());
    }
    fn observe_at(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
        self.samples += 1;
    }
    pub fn json(&self) -> Value {
        let span = self
            .first
            .zip(self.last)
            .map(|(a, b)| b.duration_since(a).as_secs_f64());
        json!({"samples":self.samples,"span_seconds":span,"interval_hz":span.filter(|s| *s > 0.0).map(|s| self.samples.saturating_sub(1) as f64/s)})
    }
}
/// Scope timer includes early breaks/continues, with no frame retention.
pub struct ScopedObservation<'a> {
    distribution: &'a mut Distribution,
    start: Instant,
}
impl<'a> ScopedObservation<'a> {
    pub fn new(distribution: &'a mut Distribution) -> Self {
        Self {
            distribution,
            start: Instant::now(),
        }
    }
}
impl Drop for ScopedObservation<'_> {
    fn drop(&mut self) {
        self.distribution.observe(self.start.elapsed());
    }
}
#[derive(Default)]
pub struct ClientMetrics {
    pub(super) video_playout: super::playout::Stats,
    pub(super) media_timing: super::media_timing::MediaTiming,
    pub decode: Distribution,
    pub successful_decode_cadence: Cadence,
    pub queue_residence: Distribution,
    pub decoded: u64,
    pub decode_errors: u64,
    pub superseded: u64,
    pub polled: u64,
}
impl ClientMetrics {
    pub fn json(&self) -> Value {
        json!({"schema_version":1,"decoded_frames":self.decoded,
            "decode_errors":self.decode_errors,"successful_decode_cadence":self.successful_decode_cadence.json(),"decoded_frames_superseded":self.superseded,
            "polled_frames":self.polled,"decode":self.decode.json(),
            "decoded_queue_residence":self.queue_residence.json(),
            "media_timing":self.media_timing.json(),"video_playout":self.video_playout.json()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cadence_uses_intervals_and_empty_is_not_a_zero_rate() {
        let mut c = Cadence::default();
        assert!(c.json()["interval_hz"].is_null());
        let t = Instant::now();
        c.observe_at(t);
        assert!(c.json()["interval_hz"].is_null());
        c.observe_at(t + Duration::from_millis(10));
        c.observe_at(t + Duration::from_millis(20));
        assert_eq!(c.json()["samples"], 3);
        assert_eq!(c.json()["interval_hz"], 100.0);
    }
    #[test]
    fn scoped_observation_records_on_early_exit() {
        let mut d = Distribution::default();
        for _ in 0..2 {
            let _scope = ScopedObservation::new(&mut d);
            continue;
        }
        assert_eq!(d.json()["samples"], 2);
    }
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
