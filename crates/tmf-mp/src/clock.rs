//! Session clock: the server's time, estimated from pings. The sample with the shortest round trip has the smallest
//! error (at most half of that round trip).

use std::collections::VecDeque;

const SAMPLES: usize = 16;
/// Pings under way.
const OPEN: usize = 8;
const MIN_SAMPLES: usize = 4;
/// Beyond this the estimate jumps, below it is moved smoothly.
const JUMP_US: i64 = 20_000;
const MAX_ROUND_TRIP_US: u64 = 2_000_000;

#[derive(Debug, Default)]
pub struct ClockSync {
    open: VecDeque<u64>,
    /// Round trip and offset (session time minus local time), us.
    samples: VecDeque<(u64, i64)>,
    offset: Option<i64>,
}

impl ClockSync {
    pub fn ping_sent(&mut self, now_us: u64) {
        if self.open.len() >= OPEN {
            self.open.pop_front();
        }
        self.open.push_back(now_us);
    }

    /// Only the answer to an own ping counts, and only once.
    pub fn pong(&mut self, sent_us: u64, server_us: u64, now_us: u64) {
        let Some(at) = self.open.iter().position(|t| *t == sent_us) else { return };
        self.open.remove(at);
        let trip = now_us.saturating_sub(sent_us);
        let Ok(server) = i64::try_from(server_us) else { return };
        if trip > MAX_ROUND_TRIP_US || server > i64::MAX / 4 {
            return;
        }
        if self.samples.len() >= SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back((trip, server + (trip / 2) as i64 - now_us as i64));
        let Some(&(_, best)) = self.samples.iter().min_by_key(|(t, _)| *t) else { return };
        self.offset = Some(match self.offset {
            Some(o) if (best - o).abs() <= JUMP_US => o + (best - o) / 4,
            _ => best,
        });
    }

    /// Session minus local time, once there are enough samples.
    pub fn offset_us(&self) -> Option<i64> {
        self.offset.filter(|_| self.samples.len() >= MIN_SAMPLES)
    }

    pub fn session_us(&self, local_us: u64) -> Option<u64> {
        local_us.checked_add_signed(self.offset_us()?)
    }

    pub fn round_trip_us(&self) -> Option<u64> {
        self.samples.iter().map(|(t, _)| *t).min()
    }
}

/// Session time of simulation states. The simulation ticks evenly, its states are read at uneven moments: the stamp
/// follows the tick count and is only corrected when both drift apart (a hitch, a restart).
#[derive(Clone, Copy, Debug, Default)]
pub struct Stamper {
    start_ms: Option<i64>,
}

const MAX_DRIFT_MS: i64 = 30;

impl Stamper {
    pub fn stamp(&mut self, session_ms: u64, sim_ms: u64) -> u64 {
        let (now, sim) = (session_ms as i64, sim_ms as i64);
        let start = self.start_ms.filter(|s| (s + sim - now).abs() <= MAX_DRIFT_MS).unwrap_or(now - sim);
        self.start_ms = Some(start);
        (start + sim).max(0) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_is_found_despite_jitter() {
        let mut c = ClockSync::default();
        let truth = 7_000_000i64;
        for i in 0..40u64 {
            let sent = i * 100_000;
            let (there, back) = (20_000 + i * 7919 % 30_000, 20_000 + i * 104_729 % 30_000);
            c.ping_sent(sent);
            c.pong(sent, (sent + there) as i64 as u64 + truth as u64, sent + there + back);
        }
        let err = c.offset_us().unwrap() - truth;
        assert!(err.abs() < 8_000, "{err}");
        assert!(c.round_trip_us().unwrap() >= 40_000);
        assert_eq!(c.session_us(1_000_000), Some((8_000_000 + err) as u64));
    }

    #[test]
    fn invented_answers_do_not_count() {
        let mut c = ClockSync::default();
        for i in 0..20 {
            c.pong(i, 1 << 40, i + 5);
        }
        c.ping_sent(100);
        c.pong(100, u64::MAX, 110);
        assert!(c.offset_us().is_none() && c.samples.is_empty());
        for i in 0..100 {
            c.ping_sent(i);
        }
        assert_eq!(c.open.len(), OPEN);
    }

    #[test]
    fn stamps_are_even_until_the_simulation_hitches() {
        let mut s = Stamper::default();
        assert_eq!(s.stamp(1000, 0), 1000);
        assert_eq!(s.stamp(1013, 10), 1010);
        assert_eq!(s.stamp(1016, 20), 1020);
        assert_eq!(s.stamp(1200, 30), 1200, "after a hitch");
        assert_eq!(s.stamp(1212, 40), 1210);
        assert_eq!(s.stamp(5000, 0), 5000, "restart");
    }
}
