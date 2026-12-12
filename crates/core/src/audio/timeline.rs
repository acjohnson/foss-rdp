//! Bounded mapping of actually submitted native write spans into server sample
//! time. Never extrapolate through an underrun, missing metadata or a queue drop.
use std::collections::VecDeque;
const MAX_SPANS: usize = 128;
#[derive(Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    server_start: u64,
}
#[derive(Default)]
pub(super) struct Timeline {
    spans: VecDeque<Span>,
}
impl Timeline {
    pub fn submitted(
        &mut self,
        server_start: Option<u64>,
        frames: usize,
        stream_time: Option<u64>,
        latency: Option<i64>,
    ) {
        let (Some(server_start), Some(time), Some(latency)) = (server_start, stream_time, latency)
        else {
            return;
        };
        // A clamped zero latency can hide an underrun beyond the native write
        // cursor. No mapping is defensible in that case. Never invent one.
        if latency <= 0 || frames == 0 {
            return;
        }
        let Some(duration) = (frames as u64).checked_mul(1_000_000).map(|v| v / 48_000) else {
            return;
        };
        let Some(end) = time.checked_add(latency as u64) else {
            return;
        };
        let Some(start) = end.checked_sub(duration) else {
            return;
        };
        if duration == 0 || server_start.checked_add(duration).is_none() {
            return;
        }
        if self.spans.len() == MAX_SPANS {
            self.spans.pop_front();
        }
        self.spans.push_back(Span {
            start,
            end,
            server_start,
        });
    }
    pub fn at(&self, time: Option<u64>) -> Option<u64> {
        let time = time?;
        // Timing corrections can overlap estimates. Prefer the newest write
        // span, but do not bridge a gap or extrapolate beyond a submitted span.
        self.spans
            .iter()
            .rev()
            .find(|span| time >= span.start && time < span.end)
            .and_then(|span| span.server_start.checked_add(time - span.start))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_only_written_intervals_without_bridging_dropped_audio() {
        let mut map = Timeline::default();
        map.submitted(Some(1_000_000), 960, Some(0), Some(20_000));
        map.submitted(Some(1_060_000), 480, Some(10_000), Some(30_000));
        assert_eq!(map.at(Some(0)), Some(1_000_000));
        assert_eq!(map.at(Some(19_999)), Some(1_019_999));
        assert_eq!(map.at(Some(20_000)), None);
        assert_eq!(map.at(Some(30_000)), Some(1_060_000));
        assert_eq!(map.at(Some(40_000)), None);
        assert_eq!(map.at(None), None);
    }
    #[test]
    fn absent_timing_metadata_underruns_and_overflows_do_not_create_spans() {
        let mut map = Timeline::default();
        for (server, clock, latency) in [
            (None, Some(0), Some(20_000)),
            (Some(1), None, Some(20_000)),
            (Some(1), Some(0), None),
            (Some(1), Some(0), Some(0)),
            (Some(1), Some(0), Some(-1)),
            (Some(u64::MAX), Some(0), Some(20_000)),
            (Some(1), Some(u64::MAX), Some(20_000)),
        ] {
            map.submitted(server, 960, clock, latency);
        }
        map.submitted(Some(1), 0, Some(0), Some(20_000));
        map.submitted(Some(1), 960, Some(0), Some(1));
        assert!(map.spans.is_empty());
    }
    #[test]
    fn storage_is_bounded_and_overlapping_corrections_prefer_newest() {
        let mut map = Timeline::default();
        for n in 0..10_000 {
            map.submitted(Some(n), 960, Some(0), Some(20_000));
        }
        assert_eq!(map.spans.len(), MAX_SPANS);
        assert_eq!(map.at(Some(5)), Some(10_004));
        let reset = Timeline::default();
        assert_eq!(reset.at(Some(5)), None);
    }
}
