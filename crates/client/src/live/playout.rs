//! Bounded audio-master *release* scheduling, not display/speaker certification.
//! H.264 is decoded in order before entering this single-slot scheduler.
use serde_json::{json, Value};
const TOLERANCE_US: i128 = 20_000;
const MAX_SKEW_US: i128 = 250_000;
const MAX_HOLD_US: u64 = 100_000;
const STALLED_CLOCK_US: u64 = 50_000;

#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    pub offered: u64,
    pub held: u64,
    pub superseded: u64,
    pub aligned: u64,
    pub late: u64,
    pub fallback: u64,
    pub deadline: u64,
    pub held_releases: u64,
    pub cadence_bypass_releases: u64,
    pub cadence_bypass_active: bool,
    pub max_hold_us: u64,
    pub pending: bool,
    pub last_release_skew_us: Option<i64>,
}
impl Stats {
    pub fn json(&self) -> Value {
        json!({"policy":"bounded_audio_master_video_release_not_physical_sync",
            "tolerance_us":TOLERANCE_US as u64,"max_hold_us":MAX_HOLD_US,
            "max_correctable_skew_us":MAX_SKEW_US as u64,"stalled_clock_us":STALLED_CLOCK_US,
            "offered_frames":self.offered,"held_frames":self.held,"superseded_frames":self.superseded,
            "aligned_releases":self.aligned,"late_releases":self.late,"fallback_releases":self.fallback,
            "deadline_releases":self.deadline,"held_releases":self.held_releases,
            "maximum_observed_hold_us":self.max_hold_us,"cadence_bypass_releases":self.cadence_bypass_releases,
            "cadence_bypass_active":self.cadence_bypass_active,"pending_frames":u8::from(self.pending),
            "last_release_video_minus_audio_estimate_us":self.last_release_skew_us})
    }
}
#[derive(Default)]
struct Clock {
    last: Option<(u64, u64)>,
    high_water: u64,
    progressed_at: u64,
    established: bool,
}
impl Clock {
    fn observe(&mut self, source: Option<u64>, now: u64) -> Option<u64> {
        let Some(source) = source else {
            *self = Self::default();
            return None;
        };
        let Some((previous, previous_at)) = self.last else {
            self.last = Some((source, now));
            self.high_water = source;
            self.progressed_at = now;
            return None;
        };
        let delta = source as i128 - previous as i128;
        let elapsed = now.checked_sub(previous_at);
        if elapsed.is_none()
            || delta < -(STALLED_CLOCK_US as i128)
            || delta > elapsed.unwrap_or(0) as i128 + MAX_SKEW_US
        {
            *self = Self::default();
            self.last = Some((source, now));
            self.high_water = source;
            self.progressed_at = now;
            return None;
        }
        self.last = Some((source, now));
        if source > self.high_water {
            self.high_water = source;
            self.progressed_at = now;
            self.established = true;
        }
        (self.established && now.saturating_sub(self.progressed_at) <= STALLED_CLOCK_US)
            .then_some(source)
    }
}
struct Pending<T> {
    value: T,
    pts: u64,
    since: u64,
    held: bool,
    replaced: bool,
}
pub(super) struct Scheduler<T> {
    slot: Option<Pending<T>>,
    clock: Clock,
    stats: Stats,
}
impl<T> Default for Scheduler<T> {
    fn default() -> Self {
        Self {
            slot: None,
            clock: Clock::default(),
            stats: Stats::default(),
        }
    }
}
impl<T> Scheduler<T> {
    pub fn pending(&self) -> bool {
        self.slot.is_some()
    }
    pub fn reset_clock(&mut self) {
        self.clock = Clock::default();
        self.stats.cadence_bypass_active = false;
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn offer(&mut self, value: T, pts: u64, now: u64) -> bool {
        // Replacing a held frame must NOT extend the batch's maximum hold.
        let since = self.slot.as_ref().map_or(now, |old| old.since);
        let replaced = self.slot.is_some();
        if replaced {
            self.stats.superseded = self.stats.superseded.saturating_add(1);
        }
        self.slot = Some(Pending {
            value,
            pts,
            since,
            held: false,
            replaced,
        });
        self.stats.offered = self.stats.offered.saturating_add(1);
        self.stats.pending = true;
        replaced
    }
    pub fn poll(&mut self, source: Option<u64>, now: u64) -> Option<T> {
        let source = self.clock.observe(source, now);
        let pending = self.slot.as_mut()?;
        let skew = source.map(|audio| pending.pts as i128 - audio as i128);
        let age = now.checked_sub(pending.since).unwrap_or(u64::MAX);
        // Recover alignment only from a qualified clock inside the sync
        // window. Missing or erratic samples must not re-arm repeated holds.
        if skew.is_some_and(|skew| skew.abs() <= TOLERANCE_US) {
            self.stats.cadence_bypass_active = false;
        }
        if let Some(skew) = skew {
            if !self.stats.cadence_bypass_active
                && skew.abs() <= MAX_SKEW_US
                && age < MAX_HOLD_US
                && skew > TOLERANCE_US
            {
                if !pending.held {
                    self.stats.held = self.stats.held.saturating_add(1);
                    pending.held = true;
                }
                return None;
            }
        }
        match skew {
            None => self.stats.fallback = self.stats.fallback.saturating_add(1),
            Some(skew) if skew.abs() > MAX_SKEW_US => {
                self.stats.fallback = self.stats.fallback.saturating_add(1)
            }
            Some(skew) if skew > TOLERANCE_US => {
                if self.stats.cadence_bypass_active {
                    self.stats.cadence_bypass_releases =
                        self.stats.cadence_bypass_releases.saturating_add(1);
                } else {
                    self.stats.deadline = self.stats.deadline.saturating_add(1);
                    // An advancing clock missed alignment even after a newer
                    // update arrived. Do not pay that deadline on every batch.
                    if pending.replaced && age >= MAX_HOLD_US {
                        self.stats.cadence_bypass_active = true;
                    }
                }
            }
            Some(skew) if skew < -TOLERANCE_US => {
                self.stats.late = self.stats.late.saturating_add(1)
            }
            _ => self.stats.aligned = self.stats.aligned.saturating_add(1),
        }
        self.stats.last_release_skew_us =
            skew.map(|v| v.clamp(i64::MIN as i128, i64::MAX as i128) as i64);
        if pending.held {
            self.stats.held_releases = self.stats.held_releases.saturating_add(1);
            self.stats.max_hold_us = self.stats.max_hold_us.max(age);
        }
        self.stats.pending = false;
        self.slot.take().map(|pending| pending.value)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ready<T>(scheduler: &mut Scheduler<T>) {
        assert!(scheduler.poll(Some(1_000_000), 0).is_none());
        assert!(scheduler.poll(Some(1_005_000), 5_000).is_none());
    }
    #[test]
    fn early_video_waits_for_audio_while_late_video_catches_up_immediately() {
        let mut scheduler = Scheduler::default();
        ready(&mut scheduler);
        scheduler.offer(1, 1_080_000, 5_000);
        assert_eq!(scheduler.poll(Some(1_005_000), 5_000), None);
        assert_eq!(scheduler.poll(Some(1_040_000), 40_000), None);
        assert_eq!(scheduler.poll(Some(1_060_000), 60_000), Some(1));
        assert_eq!(scheduler.stats().aligned, 1);
        assert_eq!(scheduler.stats().held_releases, 1);
        scheduler.offer(2, 1_000_000, 65_000);
        assert_eq!(scheduler.poll(Some(1_065_000), 65_000), Some(2));
        assert_eq!(scheduler.stats().late, 1);
    }
    #[test]
    fn replacement_is_single_slot_and_cannot_extend_hold_deadline() {
        let mut scheduler = Scheduler::default();
        ready(&mut scheduler);
        for n in 0..20 {
            scheduler.offer(n, 1_200_000 + n * 5_000, 5_000 + n * 5_000);
            assert_eq!(
                scheduler.poll(Some(1_005_000 + n * 5_000), 5_000 + n * 5_000),
                None
            );
        }
        assert_eq!(scheduler.poll(Some(1_105_000), 105_000), Some(19));
        assert_eq!(scheduler.stats().superseded, 19);
        assert_eq!(scheduler.stats().deadline, 1);
        assert!(!scheduler.pending());
    }
    #[test]
    fn sustained_video_lead_no_longer_repeats_video_starvation() {
        let mut scheduler = Scheduler::default();
        ready(&mut scheduler);
        let mut releases = 0;
        // About 27 video frames per second; an advancing audio estimate stays
        // 140 ms behind video. Poll on the production 5 ms audio tick.
        for now in (5_000..=1_005_000).step_by(5_000) {
            if (now - 5_000) % 35_000 == 0 {
                scheduler.offer(now, 1_000_000 + now + 140_000, now);
            }
            releases += usize::from(scheduler.poll(Some(1_000_000 + now), now).is_some());
        }
        let stats = scheduler.stats();
        assert_eq!(stats.offered, 29);
        assert_eq!(stats.deadline, 1);
        assert_eq!(stats.superseded, 2);
        assert_eq!(releases, 27);
        assert!(stats.cadence_bypass_active);
        assert_eq!(stats.cadence_bypass_releases, 26);

        // Valid alignment requalifies the normal short-wait path. A missing
        // clock still releases immediately, as required on mute and stop.
        scheduler.offer(2, 2_015_000, 1_010_000);
        assert_eq!(scheduler.poll(Some(2_010_000), 1_010_000), Some(2));
        assert!(!scheduler.stats().cadence_bypass_active);
        scheduler.offer(3, 2_040_000, 1_015_000);
        assert_eq!(scheduler.poll(Some(2_015_000), 1_015_000), None);
        assert_eq!(scheduler.poll(Some(2_020_000), 1_020_000), Some(3));
        scheduler.offer(4, 2_100_000, 1_025_000);
        assert_eq!(scheduler.poll(None, 1_025_000), Some(4));
    }

    #[test]
    fn missing_frozen_discontinuous_and_extreme_clocks_never_freeze_video() {
        let mut scheduler = Scheduler::default();
        ready(&mut scheduler);
        scheduler.offer(1, 1_200_000, 5_000);
        assert_eq!(scheduler.poll(Some(1_005_000), 5_000), None);
        assert_eq!(scheduler.poll(Some(1_005_000), 60_000), Some(1));
        scheduler.offer(2, u64::MAX, 65_000);
        assert_eq!(scheduler.poll(Some(1_065_000), 65_000), Some(2));
        scheduler.offer(3, 1, 70_000);
        assert_eq!(scheduler.poll(Some(u64::MAX), 70_000), Some(3));
        scheduler.offer(4, 1_200_000, 75_000);
        assert_eq!(scheduler.poll(None, 75_000), Some(4));
        assert_eq!(scheduler.stats().fallback, 4);
    }
    #[test]
    fn restart_and_small_clock_jitter_have_bounded_safe_fallbacks() {
        let mut scheduler = Scheduler::default();
        ready(&mut scheduler);
        scheduler.offer(1, 1_080_000, 5_000);
        assert_eq!(scheduler.poll(Some(1_004_000), 6_000), None);
        scheduler.reset_clock();
        assert_eq!(scheduler.poll(Some(1_010_000), 10_000), Some(1));
        scheduler.offer(2, 1_080_000, 20_000);
        assert_eq!(scheduler.poll(Some(1_020_000), 20_000), None);
        // A backwards local clock forces release, never unsigned underflow.
        assert_eq!(scheduler.poll(Some(1_021_000), 19_000), Some(2));
    }
}
