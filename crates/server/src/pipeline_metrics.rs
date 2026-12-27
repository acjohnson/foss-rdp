//! Fixed-space, stream-local stage measurements. No remote clock subtraction.
use serde_json::{json, Value};
use std::time::Duration;

const LIMITS: [u64; 15] = [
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
pub struct Histogram {
    count: u64,
    sum: u128,
    max: u64,
    buckets: [u64; 15],
}
impl Histogram {
    pub fn observe(&mut self, elapsed: Duration) {
        let value = elapsed.as_micros().min(u64::MAX as u128) as u64;
        self.count += 1;
        self.sum += value as u128;
        self.max = self.max.max(value);
        self.buckets[LIMITS.iter().position(|limit| value <= *limit).unwrap()] += 1;
    }
    fn percentile(&self, percent: u64) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let rank = (self.count * percent).div_ceil(100);
        let mut seen = 0;
        for (count, limit) in self.buckets.iter().zip(LIMITS) {
            seen += count;
            if seen >= rank {
                return Some(limit.min(self.max));
            }
        }
        None
    }
    pub fn json(&self) -> Value {
        json!({"samples": self.count, "mean_us": (self.count > 0).then_some(self.sum as f64 / self.count as f64),
            "max_us": (self.count > 0).then_some(self.max),
            "p50_upper_us": self.percentile(50), "p95_upper_us": self.percentile(95)})
    }
}

#[derive(Default)]
pub struct PipelineMetrics {
    pub capture: Histogram,
    pub compare: Histogram,
    pub encode: Histogram,
    pub scale_and_convert: Histogram,
    pub codec_path: Histogram,
    pub session_id: String,
    pub source_size: (u32, u32),
    pub coded_size: (u32, u32),
    pub target_fps: u32,
    pub admission: Histogram,
    pub attempts: u64,
    pub native_skipped: u64,
    pub unchanged_skipped: u64,
    pub same_publication_skipped: u64,
    pub encoded: u64,
    pub encoded_bytes: u64,
    pub keyframes: u64,
}
impl PipelineMetrics {
    pub fn new(
        session_id: String,
        source_size: (u32, u32),
        coded_size: (u32, u32),
        target_fps: u32,
    ) -> Self {
        let mut metrics = Self::default();
        (
            metrics.session_id,
            metrics.source_size,
            metrics.coded_size,
            metrics.target_fps,
        ) = (session_id, source_size, coded_size, target_fps);
        metrics
    }

    pub fn json(&self) -> Value {
        json!({"schema_version": 1,
            "session_id": self.session_id, "source_size": self.source_size,
            "coded_size": self.coded_size, "target_fps": self.target_fps,
            "scale_and_convert": self.scale_and_convert.json(), "codec_path": self.codec_path.json(),
            "capture_attempts": self.attempts, "native_damage_skipped": self.native_skipped,
            "same_publication_skipped": self.same_publication_skipped,
            "unchanged_skipped": self.unchanged_skipped, "encoded_frames": self.encoded,
            "encoded_bytes": self.encoded_bytes, "codec_skipped": self.encode.count.saturating_sub(self.encoded),
            "keyframes": self.keyframes, "capture_or_damage_poll": self.capture.json(),
            "pixel_compare": self.compare.json(), "encode": self.encode.json(),
            "queue_reservation_wait": self.admission.json()})
    }
}
impl Drop for PipelineMetrics {
    fn drop(&mut self) {
        tracing::info!("M4_PIPELINE_JSON {}", self.json());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codec_skips_and_payload_bytes_are_separate_from_capture_suppression() {
        let mut metrics =
            PipelineMetrics::new("test-stream".into(), (3840, 2400), (3456, 2160), 90);
        (
            metrics.attempts,
            metrics.native_skipped,
            metrics.unchanged_skipped,
            metrics.encoded,
            metrics.encoded_bytes,
        ) = (8, 3, 2, 2, 1234);
        for _ in 0..3 {
            metrics.encode.observe(Duration::from_micros(100));
        }
        metrics.codec_path.observe(Duration::from_micros(70));
        let unscaled = metrics.json();
        assert_eq!(unscaled["scale_and_convert"]["samples"], 0);
        assert!(unscaled["scale_and_convert"]["mean_us"].is_null());
        metrics.scale_and_convert.observe(Duration::from_micros(30));
        let row = metrics.json();
        assert_eq!(row["session_id"], "test-stream");
        assert_eq!(row["source_size"], json!([3840, 2400]));
        assert_eq!(row["coded_size"], json!([3456, 2160]));
        assert_eq!(row["target_fps"], 90);
        assert_eq!(row["scale_and_convert"]["mean_us"], 30.0);
        assert_eq!(row["codec_path"]["mean_us"], 70.0);
        assert_eq!(row["encode"]["samples"], 3);
        assert_eq!(row["codec_skipped"], 1);
        assert_eq!(row["encoded_frames"], 2);
        assert_eq!(row["encoded_bytes"], 1234);
        assert_eq!(row["native_damage_skipped"], 3);
        assert_eq!(row["unchanged_skipped"], 2);
    }
    #[test]
    fn histogram_is_bounded_and_empty_is_not_zero_latency() {
        let mut h = Histogram::default();
        assert!(h.json()["p95_upper_us"].is_null());
        for n in 1..=100 {
            h.observe(Duration::from_micros(n));
        }
        assert_eq!(h.count, 100);
        assert_eq!(h.percentile(95), Some(100));
        assert_eq!(h.json()["max_us"], 100);
        assert_eq!(h.json()["mean_us"], 50.5);
    }
}
