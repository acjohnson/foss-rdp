//! Receiver observations, not a hardware A/V synchronization measurement.
//! Compare clock *deltas*, never absolute client and server timestamps.
use serde_json::{json, Value};
use std::time::Instant;

const FRESH_US: u64 = 2_000_000;

fn bounded(value: i128) -> i64 {
    value.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

#[derive(Default)]
struct SignedRange {
    samples: u64,
    mean: f64,
    min: i64,
    max: i64,
}
impl SignedRange {
    fn observe(&mut self, value: i64) {
        if self.samples == 0 {
            self.min = value;
            self.max = value;
        }
        self.samples = self.samples.saturating_add(1);
        self.mean += (value as f64 - self.mean) / self.samples as f64;
        self.min = self.min.min(value);
        self.max = self.max.max(value);
    }
    fn json(&self) -> Value {
        json!({"samples":self.samples,
            "mean_us":(self.samples > 0).then_some(self.mean),
            "min_us":(self.samples > 0).then_some(self.min),
            "max_us":(self.samples > 0).then_some(self.max)})
    }
}

#[derive(Default)]
struct Track {
    first: Option<(u64, u64)>,
    last: Option<(u64, u64)>,
    observations: u64,
    discontinuities: u64,
    repeated_stamps: u64,
    variation: SignedRange,
    relative_change: Option<i64>,
}
impl Track {
    fn observe(&mut self, pts: u64, arrival: u64) {
        self.observations = self.observations.saturating_add(1);
        if let Some((previous_pts, previous_arrival)) = self.last {
            if pts == previous_pts {
                self.repeated_stamps = self.repeated_stamps.saturating_add(1);
            }
            if pts < previous_pts || arrival < previous_arrival {
                self.discontinuities = self.discontinuities.saturating_add(1);
                self.first = None;
            } else {
                self.variation.observe(bounded(
                    (arrival - previous_arrival) as i128 - (pts - previous_pts) as i128,
                ));
            }
        }
        let (first_pts, first_arrival) = *self.first.get_or_insert((pts, arrival));
        self.relative_change = Some(bounded(
            (arrival - first_arrival) as i128 - (pts - first_pts) as i128,
        ));
        self.last = Some((pts, arrival));
    }
    fn fresh(&self, now: u64) -> bool {
        self.last
            .and_then(|(_, arrival)| now.checked_sub(arrival))
            .is_some_and(|age| age <= FRESH_US)
    }
    fn json(&self) -> Value {
        json!({"observations":self.observations,"discontinuities":self.discontinuities,
            "repeated_stamps":self.repeated_stamps,
            "observation_delta_minus_stamp_delta":self.variation.json(),
            "relative_change_from_segment_start_us":self.relative_change})
    }
}

pub struct MediaTiming {
    origin: Instant,
    generation: u64,
    audio_epoch: u64,
    video: Track,
    audio: Track,
}
impl Default for MediaTiming {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            generation: 0,
            audio_epoch: 0,
            video: Track::default(),
            audio: Track::default(),
        }
    }
}
impl MediaTiming {
    pub fn reset(&mut self, generation: u64) {
        *self = Self::default();
        self.generation = generation;
    }
    pub fn disconnect(&mut self) {
        self.video.last = None;
        self.audio.last = None;
    }
    pub fn restart_audio(&mut self) {
        self.audio_epoch = self.audio_epoch.saturating_add(1);
        self.clear_audio();
    }
    pub fn clear_audio(&mut self) {
        self.audio = Track::default();
    }
    fn elapsed(&self) -> u64 {
        self.origin.elapsed().as_micros().min(u64::MAX as u128) as u64
    }
    pub fn video(&mut self, pts: u64) {
        let elapsed = self.elapsed();
        self.video.observe(pts, elapsed);
    }
    pub fn audio(&mut self, pts: u64) {
        let elapsed = self.elapsed();
        self.audio.observe(pts, elapsed);
    }
    pub fn json(&self) -> Value {
        self.json_at(self.elapsed())
    }
    fn json_at(&self, now: u64) -> Value {
        let gap = if self.video.fresh(now) && self.audio.fresh(now) {
            self.video
                .last
                .zip(self.audio.last)
                .map(|(video, audio)| bounded(video.0 as i128 - audio.0 as i128))
        } else {
            None
        };
        json!({"schema_version":1,"generation":self.generation,"audio_epoch":self.audio_epoch,
            "measurement":"receiver_observation_not_playout_sync",
            "video_endpoint":"successful_decode","audio_endpoint":"playback_queue_admission",
            "freshness_limit_us":FRESH_US,"latest_server_stamp_gap_video_minus_audio_us":gap,
            "video":self.video.json(),"audio":self.audio.json()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_clock_offsets_cancel_but_arrival_changes_remain() {
        let mut track = Track::default();
        track.observe(9_000_000, 100);
        track.observe(9_020_000, 20_100);
        assert_eq!(track.relative_change, Some(0));
        track.observe(9_040_000, 45_100);
        assert_eq!(track.relative_change, Some(5000));
        assert_eq!(track.variation.json()["min_us"], 0);
        assert_eq!(track.variation.json()["max_us"], 5000);
        track.observe(9_060_000, 60_100);
        assert_eq!(track.relative_change, Some(0));
        assert_eq!(track.variation.json()["min_us"], -5000);
    }

    #[test]
    fn repeated_stamps_are_valid_but_backward_clocks_reanchor_without_underflow() {
        let mut track = Track::default();
        for (pts, arrival) in [(100, 100), (100, 110), (50, 120), (60, 10)] {
            track.observe(pts, arrival);
        }
        assert_eq!(track.discontinuities, 2);
        assert_eq!(track.repeated_stamps, 1);
        assert_eq!(track.variation.samples, 1);
        assert_eq!(track.relative_change, Some(0));
        track.observe(80, 30);
        assert_eq!(track.variation.samples, 2);
        assert_eq!(track.relative_change, Some(0));
    }

    #[test]
    fn gap_requires_both_fresh_streams_and_is_not_a_playout_offset() {
        let mut timing = MediaTiming::default();
        assert!(timing.json_at(0)["latest_server_stamp_gap_video_minus_audio_us"].is_null());
        timing.video.observe(1000, 10);
        timing.audio.observe(1200, 20);
        assert_eq!(
            timing.json_at(20)["latest_server_stamp_gap_video_minus_audio_us"],
            -200
        );
        assert!(
            timing.json_at(2_000_011)["latest_server_stamp_gap_video_minus_audio_us"].is_null()
        );
        assert!(timing.json_at(0)["latest_server_stamp_gap_video_minus_audio_us"].is_null());
        assert_eq!(
            timing.json_at(20)["measurement"],
            "receiver_observation_not_playout_sync"
        );
        timing.disconnect();
        assert!(timing.json_at(20)["latest_server_stamp_gap_video_minus_audio_us"].is_null());
        assert_eq!(timing.video.observations, 1);
        assert_eq!(timing.audio.observations, 1);
    }

    #[test]
    fn reconnect_and_audio_restart_do_not_mix_epochs() {
        let mut timing = MediaTiming::default();
        timing.video.observe(100, 0);
        timing.audio.observe(90, 0);
        timing.restart_audio();
        assert_eq!(timing.audio_epoch, 1);
        assert_eq!(timing.video.observations, 1);
        assert_eq!(timing.audio.observations, 0);
        timing.audio.observe(200, 1);
        timing.clear_audio();
        assert!(timing.json_at(1)["latest_server_stamp_gap_video_minus_audio_us"].is_null());
        timing.reset(2);
        assert_eq!(timing.generation, 2);
        assert_eq!(timing.audio_epoch, 0);
        assert_eq!(timing.video.observations, 0);
        assert_eq!(timing.audio.observations, 0);
    }

    #[test]
    fn extreme_untrusted_stamps_and_long_sequences_remain_bounded() {
        assert_eq!(bounded(u64::MAX as i128), i64::MAX);
        assert_eq!(bounded(-(u64::MAX as i128)), i64::MIN);
        let mut track = Track::default();
        track.observe(0, 0);
        track.observe(u64::MAX, 1);
        assert_eq!(track.relative_change, Some(i64::MIN));
        for n in 0..10_000 {
            track.observe(n, n);
        }
        assert_eq!(track.observations, 10_002);
    }
}
